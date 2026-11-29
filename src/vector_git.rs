//! Git-pinned file provenance for an operator-selected trusted local repository.
//! No checkout, network fetch, external provider, or working-tree file reads.
use crate::{err, facts, vector::Input, Result};
use sha2::{Digest, Sha256};
use std::{io::{Read, Write}, path::Path, process::{Command, Stdio}};

const MAX_BLOB: usize = 1024 * 1024;
const MAX_META: usize = 16 * 1024;

#[derive(Debug)]
pub struct FileInput {
    pub commit: String,
    pub blob: String,
    pub path: String,
    pub mode: String,
    pub source_sha256: String,
    pub bytes: Vec<u8>,
}

impl FileInput {
    pub fn as_input(&self) -> Input<'_> {
        Input { kind:"file", key:&self.path, bytes:&self.bytes }
    }
}

fn oid(s: &str) -> bool {
    matches!(s.len(),40|64) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn command(repo: &Path) -> Command {
    let mut cmd = Command::new("git");
    // Do not let inherited repository/environment overrides change object lookup.
    cmd.env_clear();
    if let Some(path) = std::env::var_os("PATH") { cmd.env("PATH", path); }
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SYSTEMROOT") { cmd.env("SYSTEMROOT", root); }
    cmd.env("GIT_CONFIG_NOSYSTEM","1")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) {"NUL"} else {"/dev/null"})
        .env("GIT_NO_REPLACE_OBJECTS","1")
        .env("GIT_NO_LAZY_FETCH","1")
        .env("GIT_TERMINAL_PROMPT","0")
        .arg("--no-replace-objects")
        .arg("--literal-pathspecs")
        .arg("-C").arg(repo)
        .stderr(Stdio::null());
    cmd
}

// Bounds captured stdout, not elapsed time. Only use trusted local Git stores
// and a trusted Git executable. A process watchdog is a separate obligation.
fn read(repo: &Path, args: &[&str], max: usize) -> Result<Vec<u8>> {
    let mut child = command(repo).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).spawn().map_err(err)?;
    let mut bytes = Vec::new();
    let result = child.stdout.take().ok_or("missing git stdout")?.take((max+1) as u64).read_to_end(&mut bytes);
    if result.is_err() || bytes.len()>max {
        let _=child.kill();
        let _=child.wait();
        return Err("git output exceeds budget or read failed".into());
    }
    if !child.wait().map_err(err)?.success() { return Err("git object read failed".into()); }
    Ok(bytes)
}

fn hash_object(repo: &Path, kind: &str, bytes: &[u8]) -> Result<String> {
    let mut child = command(repo).args(["hash-object","-t",kind,"--stdin"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(err)?;
    let result = child.stdin.take().ok_or("missing git stdin")?.write_all(bytes);
    if result.is_err() {
        let _=child.kill();
        let _=child.wait();
        return Err("git hash input failed".into());
    }
    // Trusted hash-object produces a single short OID; cap it anyway.
    let mut output=Vec::new();
    let result=child.stdout.take().ok_or("missing git stdout")?.take(129).read_to_end(&mut output);
    if result.is_err() || output.len()>128 {
        let _=child.kill();
        let _=child.wait();
        return Err("invalid git hash output".into());
    }
    if !child.wait().map_err(err)?.success() { return Err("git hash failed".into()); }
    let hash=std::str::from_utf8(&output).map_err(err)?.trim();
    if !oid(hash) { return Err("invalid git hash".into()); }
    Ok(hash.to_owned())
}

/// Resolve one literal workspace path in an exact commit and rehash the blob.
/// Git object membership is checked by the trusted local Git executable; the
/// repository identity and compiler provenance must be independently bound by
/// the caller. This is not a proof against a malicious object database or Git
/// executable. The source bytes are not read from the mutable working tree.
pub fn file(repo: &Path, commit: &str, path: &str) -> Result<FileInput> {
    facts::validate_unit_path(path)?;
    if !oid(commit) || path.len()>1024 { return Err("invalid pinned commit or path".into()); }
    let rev = format!("{commit}^{{commit}}");
    let pinned = read(repo,&["rev-parse","--verify",&rev],128)?;
    if std::str::from_utf8(&pinned).map_err(err)?.trim()!=commit {
        return Err("not an exact commit identity".into());
    }
    let raw=read(repo,&["ls-tree","-z","--full-tree",commit,"--",path],MAX_META)?;
    let record=std::str::from_utf8(&raw).map_err(err)?.strip_suffix('\0').ok_or("missing file tree record")?;
    if record.contains('\0') { return Err("ambiguous tree record".into()); }
    let (meta,actual)=record.split_once('\t').ok_or("invalid tree record")?;
    let parts:Vec<_>=meta.split(' ').collect();
    if actual!=path || parts.len()!=3 || !matches!(parts[0],"100644"|"100755")
        || parts[1]!="blob" || !oid(parts[2]) || parts[2].len()!=commit.len()
    { return Err("not an exact regular blob".into()); }
    let blob=parts[2];
    let bytes=read(repo,&["cat-file","blob",blob],MAX_BLOB)?;
    if hash_object(repo,"blob",&bytes)?!=blob { return Err("blob identity mismatch".into()); }
    if bytes.starts_with(b"version https://git-lfs.github.com/spec/v1") {
        return Err("unresolved Git LFS pointer".into());
    }
    let source_sha256=format!("{:x}",Sha256::digest(&bytes));
    Ok(FileInput { commit:commit.into(), blob:blob.into(), path:path.into(),mode:parts[0].into(),source_sha256,bytes })
}

#[derive(Debug)]
pub struct CommitInput {
    pub commit: String,
    pub tree: String,
    pub message: Vec<u8>,
}

impl CommitInput {
    pub fn as_input(&self) -> Input<'_> {
        Input { kind:"commit",key:&self.commit,bytes:&self.message }
    }
}

/// Extract the exact raw commit message, not author/email or signature headers.
/// The commit object is rehashed. The message need not be UTF-8; a text
/// provider can reject unsupported encoding explicitly.
pub fn commit(repo: &Path, id: &str) -> Result<CommitInput> {
    if !oid(id) { return Err("invalid commit identity".into()); }
    let bytes=read(repo,&["cat-file","commit",id],MAX_BLOB)?;
    if hash_object(repo,"commit",&bytes)?!=id { return Err("commit identity mismatch".into()); }
    let end=bytes.windows(2).position(|w|w==b"\n\n").ok_or("invalid commit headers")?;
    let first=bytes[..end].split(|b|*b==b'\n').next().ok_or("missing commit tree")?;
    let tree=std::str::from_utf8(first).map_err(err)?.strip_prefix("tree ").ok_or("missing commit tree")?;
    if !oid(tree) || tree.len()!=id.len() { return Err("invalid commit tree identity".into()); }
    Ok(CommitInput {commit:id.into(),tree:tree.into(),message:bytes[end+2..].to_vec()})
}

/// Bind declaration projection to the extracted file path and actual bytes.
/// Compiler authenticity still requires independently verified producer evidence.
pub fn declarations_for_file(file: &FileInput, facts_text: &str) -> Result<Vec<crate::vector_entities::SymbolInput>> {
    if facts_text.len()>64*1024*1024 { return Err("facts exceed budget".into()); }
    let unit=crate::facts::parse(facts_text)?;
    if unit.path!=file.path || unit.sha256!=file.source_sha256 {
        return Err("facts and pinned file provenance differ".into());
    }
    crate::vector_entities::declarations(facts_text,&file.bytes)
}
