//! Git-pinned file provenance for an operator-selected trusted local repository.
//! No checkout, network fetch, external provider, or working-tree file reads.
use crate::{err, facts, vector_snapshot::Input, Result};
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
    let entry=regular_entry(repo,commit,path)?.ok_or("missing file tree record")?;
    let blob=entry.blob.as_str();
    let bytes=read(repo,&["cat-file","blob",blob],MAX_BLOB)?;
    if hash_object(repo,"blob",&bytes)?!=blob { return Err("blob identity mismatch".into()); }
    if bytes.starts_with(b"version https://git-lfs.github.com/spec/v1") {
        return Err("unresolved Git LFS pointer".into());
    }
    let source_sha256=format!("{:x}",Sha256::digest(&bytes));
    Ok(FileInput { commit:commit.into(), blob:blob.into(), path:path.into(),mode:entry.mode,source_sha256,bytes })
}

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct TreeEntry {
    pub blob:String,
    pub mode:String,
}

// None means the exact literal path has no tree record. A present nonregular
// entry (directory, gitlink, symlink) is an error, never classified as absent.
fn regular_entry(repo:&Path,commit:&str,path:&str)->Result<Option<TreeEntry>>{
    facts::validate_unit_path(path)?;
    if !oid(commit)||path.len()>1024{return Err("invalid pinned commit or path".into());}
    let raw=read(repo,&["ls-tree","-z","--full-tree",commit,"--",path],MAX_META)?;
    if raw.is_empty(){return Ok(None);}
    let record=std::str::from_utf8(&raw).map_err(err)?.strip_suffix('\0').ok_or("invalid file tree record")?;
    if record.contains('\0'){return Err("ambiguous tree record".into());}
    let (meta,actual)=record.split_once('\t').ok_or("invalid tree record")?;
    let parts:Vec<_>=meta.split(' ').collect();
    if actual!=path||parts.len()!=3||!matches!(parts[0],"100644"|"100755")
        ||parts[1]!="blob"||!oid(parts[2])||parts[2].len()!=commit.len(){
        return Err("not an exact regular blob".into());
    }
    Ok(Some(TreeEntry{blob:parts[2].into(),mode:parts[0].into()}))
}

#[derive(Debug)]
pub struct CommitInput {
    pub commit: String,
    pub tree: String,
    pub parents: Vec<String>,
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
    let mut parents=Vec::new();
    let mut seen=std::collections::BTreeSet::new();
    for header in bytes[..end].split(|b|*b==b'\n').skip(1).take_while(|line|line.starts_with(b"parent ")){
        let parent=std::str::from_utf8(&header[7..]).map_err(err)?;
        if !oid(parent)||parent.len()!=id.len()||!seen.insert(parent)||parents.len()>=64{
            return Err("invalid or excessive commit parent inventory".into());
        }
        parents.push(parent.to_owned());
    }
    Ok(CommitInput {commit:id.into(),tree:tree.into(),parents,message:bytes[end+2..].to_vec()})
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

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum ChangeKind { Absent, Unchanged, Added, Deleted, Content, Mode, ContentAndMode }
impl ChangeKind {
    pub fn name(self)->&'static str{
        match self {Self::Absent=>"absent",Self::Unchanged=>"unchanged",Self::Added=>"added",Self::Deleted=>"deleted",
            Self::Content=>"content",Self::Mode=>"mode",Self::ContentAndMode=>"content_and_mode"}
    }
}
#[derive(Debug,PartialEq,Eq)]
pub struct FileChange {
    pub path:String,
    pub before:Option<TreeEntry>,
    pub after:Option<TreeEntry>,
    pub kind:ChangeKind,
}

/// Compare explicitly selected paths across a direct parent edge, including
/// any explicitly selected parent of a merge commit. This checks commit object
/// hashes and trusted Git tree membership, not blob content or rename identity.
/// It neither enumerates the full diff nor infers changed symbol bodies.
pub fn changes(repo:&Path,parent:&str,child:&str,paths:&[String])->Result<Vec<FileChange>>{
    if paths.is_empty()||paths.len()>128||parent==child||parent.len()!=child.len(){
        return Err("invalid parent comparison or path inventory".into());
    }
    let mut ordered=std::collections::BTreeSet::new();
    for path in paths{
        facts::validate_unit_path(path)?;
        if path.len()>1024||!ordered.insert(path){return Err("invalid or duplicate comparison path".into());}
    }
    let before=commit(repo,parent)?;
    let after=commit(repo,child)?;
    if !after.parents.contains(&before.commit){return Err("not a direct parent of child".into());}
    let mut out=Vec::with_capacity(paths.len());
    for path in ordered{
        let a=regular_entry(repo,parent,path)?;
        let b=regular_entry(repo,child,path)?;
        let kind=match (&a,&b){
            (None,None)=>ChangeKind::Absent,(None,Some(_))=>ChangeKind::Added,(Some(_),None)=>ChangeKind::Deleted,
            (Some(x),Some(y))=>match (x.blob!=y.blob,x.mode!=y.mode){
                (false,false)=>ChangeKind::Unchanged,(true,false)=>ChangeKind::Content,
                (false,true)=>ChangeKind::Mode,(true,true)=>ChangeKind::ContentAndMode,
            },
        };
        out.push(FileChange{path:path.clone(),before:a,after:b,kind});
    }
    Ok(out)
}

#[derive(Debug,PartialEq,Eq)]
pub struct DeclarationChange {
    pub key:String,
    pub before_sha256:Option<String>,
    pub after_sha256:Option<String>,
}
impl DeclarationChange {
    pub fn kind(&self)->&'static str {
        match (&self.before_sha256,&self.after_sha256){
            (None,Some(_))=>"added",
            (Some(_),None)=>"removed",
            (Some(a),Some(b)) if a==b=>"unchanged_projection",
            (Some(_),Some(_))=>"changed_projection",
            (None,None)=>"absent",
        }
    }
}

#[derive(Debug)]
pub struct DeclarationDelta {
    pub before_source_sha256:String,
    pub after_source_sha256:String,
    pub before_facts_sha256:String,
    pub after_facts_sha256:String,
    pub compiler:String,
    pub compiler_version:String,
    pub compiler_git_sha:String,
    pub declarations:Vec<DeclarationChange>,
}

fn sha256(bytes:&[u8])->String{format!("{:x}",Sha256::digest(bytes))}

fn producer(unit:&facts::Unit)->Result<(&str,&str,&str)> {
    let revision=unit.compiler_git_sha.as_deref().filter(|s|oid(s)).ok_or("declaration history requires a full compiler revision")?;
    for value in [&unit.compiler,&unit.compiler_version] {
        if value.trim().is_empty()||value.len()>1024||value.chars().any(char::is_control){
            return Err("invalid declaration history producer metadata".into());
        }
    }
    Ok((&unit.compiler,&unit.compiler_version,revision))
}

/// Compare canonical declaration projections for a selected file present in
/// both direct-parent revisions. Rehash both Git blobs and require matching
/// declared producer name, version and full revision. This does not authenticate
/// the compiler, its flags or receipt completeness, nor compare function bodies.
/// Renames and changed function IDs appear as removal/addition, not inferred matches.
pub fn declaration_changes(repo:&Path,parent:&str,child:&str,path:&str,before_facts:&str,after_facts:&str)->Result<DeclarationDelta>{
    if before_facts.len()>32*1024*1024||after_facts.len()>32*1024*1024 {
        return Err("declaration history facts exceed budget".into());
    }
    let change=changes(repo,parent,child,&[path.to_owned()])?.pop().ok_or("missing tree comparison")?;
    let old_entry=change.before.ok_or("declaration history requires both live files")?;
    let new_entry=change.after.ok_or("declaration history requires both live files")?;
    let old_file=file(repo,parent,path)?;
    let new_file=file(repo,child,path)?;
    if old_file.blob!=old_entry.blob||old_file.mode!=old_entry.mode||new_file.blob!=new_entry.blob||new_file.mode!=new_entry.mode {
        return Err("declaration history tree entries differ".into());
    }
    let old=facts::parse(before_facts)?;
    let new=facts::parse(after_facts)?;
    let identity=producer(&old)?;
    if identity!=producer(&new)?{return Err("declaration history producer mismatch".into());}
    let a=declarations_for_file(&old_file,before_facts)?;
    let b=declarations_for_file(&new_file,after_facts)?;
    // Equal source and declared producer with different projections is evidence
    // disagreement, not a historical declaration change.
    if old_file.source_sha256==new_file.source_sha256&&a!=b {
        return Err("equal source has contradictory declaration projections".into());
    }
    let mut rows=std::collections::BTreeMap::<String,(Option<String>,Option<String>)>::new();
    for symbol in a {
        rows.entry(symbol.key).or_default().0=Some(sha256(&symbol.bytes));
    }
    for symbol in b {
        rows.entry(symbol.key).or_default().1=Some(sha256(&symbol.bytes));
    }
    let declarations=rows.into_iter().map(|(key,(before_sha256,after_sha256))|DeclarationChange{key,before_sha256,after_sha256}).collect();
    Ok(DeclarationDelta{before_source_sha256:old_file.source_sha256,after_source_sha256:new_file.source_sha256,
        before_facts_sha256:sha256(before_facts.as_bytes()),after_facts_sha256:sha256(after_facts.as_bytes()),
        compiler:identity.0.to_owned(),compiler_version:identity.1.to_owned(),compiler_git_sha:identity.2.to_owned(),declarations})
}
