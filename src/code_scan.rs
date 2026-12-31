//! Declarations, imports, type relations and name uses, read from source
//! tokens. Works on every file, including files the compiler rejects, so the
//! results are lexical evidence and never enter a facts table. The store side
//! is in `code_map.rs`; see `docs/CODE_MAP_V1.md`.

use std::collections::BTreeMap;

const MAX_SIGNATURE: usize = 400;
const MAX_DOC: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Ident,
    Str,
    Num,
    Punct,
}

#[derive(Debug, Clone, Copy)]
struct Tok<'a> {
    kind: Kind,
    text: &'a str,
    at: usize,
    line: i64,
    col: i64,
}

impl Tok<'_> {
    fn is(&self, p: &str) -> bool {
        self.kind == Kind::Punct && self.text == p
    }
    fn word(&self, w: &str) -> bool {
        self.kind == Kind::Ident && self.text == w
    }
    fn any(&self, words: &[&str]) -> bool {
        self.kind == Kind::Ident && words.contains(&self.text)
    }
    fn end(&self) -> usize {
        self.at + self.text.len()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub parent: Option<usize>,
    pub kind: &'static str,
    pub name: String,
    pub qname: String,
    pub visibility: &'static str,
    pub signature: String,
    pub doc: String,
    pub line: i64,
    pub col: i64,
    pub end_line: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub symbol: Option<usize>,
    pub rel: &'static str,
    pub target: String,
    pub names: String,
    pub line: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Use {
    pub symbol: Option<usize>,
    pub name: String,
    pub kind: &'static str,
    pub n: i64,
    pub line: i64,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub symbols: Vec<Symbol>,
    pub links: Vec<Link>,
    pub uses: Vec<Use>,
    /// Why the scan may be incomplete, if it may be.
    pub problem: Option<String>,
}

struct Comment {
    line: i64,
    end_line: i64,
    text: String,
}

/// `"` and `'` strings end on their line, block comments nest, and `@|...|`
/// and `@@TAG|...TAG|` are pipe templates. Recovers instead of rejecting.
fn lex(source: &str) -> (Vec<Tok<'_>>, Vec<Comment>, Option<String>) {
    let b = source.as_bytes();
    let (mut toks, mut comments, mut problem) = (Vec::new(), Vec::new(), None);
    let (mut i, mut line, mut line_start) = (0usize, 1i64, 0usize);
    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            line_start = i;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let col = source[line_start..i].chars().count() as i64 + 1;
        let from = i;
        let next = b.get(i + 1).copied();
        let mut kind = Kind::Punct;
        if c == b'/' && next == Some(b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            comments.push(Comment { line, end_line: line, text: source[from..i].into() });
            continue;
        } else if c == b'/' && next == Some(b'*') {
            let (start, mut depth) = (line, 0usize);
            while i < b.len() {
                if b[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if b[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    if b[i] == b'\n' {
                        line += 1;
                        line_start = i + 1;
                    }
                    i += 1;
                }
            }
            if depth != 0 {
                problem = Some(format!("unterminated block comment at line {start}"));
            }
            comments.push(Comment { line: start, end_line: line, text: source[from..i].into() });
            continue;
        } else if c == b'"' || c == b'\'' {
            let mut end = i + 1;
            while end < b.len() && b[end] != c && b[end] != b'\n' {
                end += if b[end] == b'\\' { 2 } else { 1 };
            }
            if end < b.len() && b[end] == c {
                kind = Kind::Str;
                i = end + 1;
            } else {
                problem = Some(format!("unterminated string at line {line}"));
                i += 1;
                continue;
            }
        } else if let Some(end) = (c == b'@').then(|| template_end(b, i)).flatten() {
            kind = Kind::Str;
            i = end;
        } else {
            let ch = source[i..].chars().next().unwrap_or(' ');
            if ch.is_alphanumeric() || ch == '_' {
                kind = if ch.is_ascii_digit() { Kind::Num } else { Kind::Ident };
                i += source[i..]
                    .find(|ch: char| !ch.is_alphanumeric() && ch != '_')
                    .unwrap_or(source.len() - i);
            } else if [b"::", b"->", b"=>", b"==", b"<=", b">=", b"!="].iter().any(|p| b[i..].starts_with(*p)) {
                i += 2;
            } else {
                i += ch.len_utf8();
            }
        }
        toks.push(Tok { kind, text: &source[from..i], at: from, line, col });
        // Only a pipe template spans lines.
        if let Some(n) = source[from..i].rfind('\n') {
            line += source[from..i].matches('\n').count() as i64;
            line_start = from + n + 1;
        }
    }
    (toks, comments, problem)
}

fn template_end(b: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 2;
    let tag: &[u8] = match b.get(start + 1)? {
        b'|' => &[],
        b'@' => {
            let n = b[i..].iter().take(65).position(|c| *c == b'|')?;
            if n == 0 || b[i..i + n].iter().any(u8::is_ascii_whitespace) {
                return None;
            }
            i += n + 1;
            &b[start + 2..start + 2 + n]
        }
        _ => return None,
    };
    while i < b.len() {
        if b[i] == b'\\' {
            i += 2;
        } else if b[i..].starts_with(tag) && b.get(i + tag.len()) == Some(&b'|') {
            return Some(i + tag.len() + 1);
        } else {
            i += 1;
        }
    }
    None
}

const MODIFIERS: &[&str] = &[
    "pub", "export", "define", "private", "protected", "internal", "static", "abstract", "async",
    "susp", "shared", "final", "sealed", "open", "extern", "override", "persistent", "state", "gen",
    "inline", "unsafe", "virtual", "readonly", "mut", "default", "volatile", "nominal", "pure", "durable", "suspends", "serial", "declare", "external",
];
const CONTAINERS: &[(&str, &str)] = &[
    ("class", "class"),
    ("struct", "struct"),
    ("enum", "enum"),
    ("union", "enum"),
    ("trait", "trait"),
    ("interface", "interface"),
    ("protocol", "interface"),
    ("contract", "interface"),
    ("actor", "actor"),
    ("isoactor", "actor"),
    ("supervisor", "supervisor"),
    ("container", "container"),
    ("module", "module"),
    ("impl", "impl"),
    ("extension", "impl"),
    ("record", "struct"),
    ("architecture", "module"),
    ("arch", "module"),
    ("activity", "activity"),
    ("deployment", "deployment"),
    ("dimension", "dimension"),
    ("unit", "unit"),
];
/// Words before `(` that are not calls, and never declaration names.
const CONTROL: &[&str] = &[
    "if", "elif", "elseif", "else", "while", "for", "loop", "match", "switch", "return", "catch",
    "try", "finally", "defer", "recover", "do", "then", "new", "throw", "raise", "spawn", "await",
    "in", "and", "or", "not", "as", "over", "on", "end", "fi", "done", "self", "super", "fnc", "fn",
    "routine", "mtd", "val", "let", "const", "maybe", "when", "with", "set", "break", "continue",
];
const TYPE_KINDS: &[&str] = &[
    "class", "struct", "enum", "trait", "interface", "actor", "supervisor", "container", "type",
];

pub fn is_type(kind: &str) -> bool {
    TYPE_KINDS.contains(&kind)
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    File,
    /// Holds declarations; the symbol, or `None` for a `state { }` section.
    Members(Option<usize>, &'static str),
    Code,
}

struct Open {
    closer: &'static str,
    scope: Scope,
    symbol: Option<usize>,
}

struct Scanner<'a> {
    source: &'a str,
    t: Vec<Tok<'a>>,
    comments: BTreeMap<i64, Comment>,
    out: Scan,
    open: Vec<Open>,
}

/// One declaration header.
struct Decl {
    kind: &'static str,
    name: usize,
    /// Token after the header: an opener, `;`, or the next statement.
    stop: usize,
    /// Closing word when the header opens a body.
    closer: Option<&'static str>,
}

pub fn scan(source: &str) -> Scan {
    let (t, comments, problem) = lex(source);
    let mut s = Scanner {
        source,
        t,
        comments: comments.into_iter().map(|c| (c.end_line, c)).collect(),
        out: Scan { problem, ..Scan::default() },
        open: Vec::new(),
    };
    s.run();
    s.uses();
    s.out
}

impl<'a> Scanner<'a> {
    fn tok(&self, i: usize) -> Option<&Tok<'a>> {
        self.t.get(i)
    }
    fn is(&self, i: usize, p: &str) -> bool {
        self.tok(i).is_some_and(|t| t.is(p))
    }
    fn ident(&self, i: usize) -> bool {
        self.tok(i).is_some_and(|t| t.kind == Kind::Ident)
    }
    fn last_on_line(&self, i: usize) -> bool {
        self.tok(i + 1).is_none_or(|n| n.line > self.t[i].line)
    }
    fn scope(&self) -> Scope {
        self.open.last().map_or(Scope::File, |o| o.scope)
    }
    fn parent(&self) -> Option<usize> {
        self.open.iter().rev().find_map(|o| o.symbol)
    }

    fn run(&mut self) {
        let (mut i, mut start, mut head) = (0, true, 0);
        while i < self.t.len() {
            if start {
                head = i;
                if self.scope() != Scope::Code {
                    if let Some(next) = self.declaration(i) {
                        i = next.max(i + 1);
                        continue;
                    }
                }
            }
            let t = self.t[i];
            // A named function inside a body: `n |> fnc fib(int v): int { … }`.
            if self.scope() == Scope::Code && t.any(&["fnc", "fn"]) && self.ident(i + 1) {
                if let Some(next) = self.declaration(i) {
                    (i, start) = (next.max(i + 1), true);
                    continue;
                }
            }
            start = false;
            let ends_line = self.last_on_line(i);
            if t.is("{") {
                let section = matches!(self.scope(), Scope::Members(..))
                    && i == head + 1
                    && self.t[head].any(&["state", "init", "static"]);
                let scope = if section { Scope::Members(None, "") } else { Scope::Code };
                self.push("}", scope, None);
                start = true;
            } else if ends_line
                && (t.is("::")
                    || t.word("over")
                    || t.word("as") && !self.is(i + 1, "{") && self.t[head..i].iter().any(|t| t.any(&["match", "switch", "select", "define", "receive"])))
            {
                self.push("end", Scope::Code, None);
                start = true;
            } else if t.is("}") || t.word("end") {
                let owner = self.open.last().map(|o| (o.symbol, o.scope));
                self.close(i);
                // `define struct P { fields } with { methods }`
                if let (true, Some((symbol @ Some(_), scope @ Scope::Members(..)))) =
                    (self.tok(i + 1).is_some_and(|t| t.word("with")) && self.is(i + 2, "{"), owner)
                {
                    self.push("}", scope, symbol);
                    (i, start) = (i + 3, true);
                    continue;
                }
                start = true;
            } else if t.is(";") || t.any(&["fi", "done", "then", "else", "do"]) {
                start = true;
            } else if t.is("#") && self.is(i + 1, "[") {
                i = self.matching(i + 1) + 1;
                start = true;
                continue;
            } else if t.is("@") && self.ident(i + 1) {
                // An attribute; the declaration follows it.
                i += 2;
                if self.is(i, "(") {
                    i = self.matching(i) + 1;
                }
                start = true;
                continue;
            } else if self.scope() != Scope::Code && ends_line && self.t.get(i + 1).is_some_and(|n| n.any(MODIFIERS)) {
                start = true;
            }
            i += 1;
        }
        let last = self.t.last().map_or(1, |t| t.line);
        if !self.open.is_empty() {
            self.out.problem.get_or_insert_with(|| "unclosed block at end of file".into());
        }
        while let Some(o) = self.open.pop() {
            self.finish(o, last);
        }
    }

    fn push(&mut self, closer: &'static str, scope: Scope, symbol: Option<usize>) {
        self.open.push(Open { closer, scope, symbol });
    }

    fn close(&mut self, i: usize) {
        let t = self.t[i];
        let Some(top) = self.open.last() else { return };
        if top.closer != t.text {
            // `end` may be a name; `}` past an unclosed `end` block recovers.
            if !t.is("}") || !self.open.iter().any(|o| o.closer == "}") {
                return;
            }
            self.out.problem.get_or_insert_with(|| format!("unbalanced block at line {}", t.line));
            while self.open.last().is_some_and(|o| o.closer != "}") {
                if let Some(o) = self.open.pop() {
                    self.finish(o, t.line);
                }
            }
        }
        if let Some(o) = self.open.pop() {
            self.finish(o, t.line);
        }
    }

    fn finish(&mut self, o: Open, line: i64) {
        if let Some(s) = o.symbol {
            self.out.symbols[s].end_line = line;
        }
    }

    /// Index of the token closing the bracket at `i`, or the last token.
    fn matching(&self, i: usize) -> usize {
        let mut depth = 0;
        for (k, t) in self.t.iter().enumerate().skip(i) {
            if t.kind == Kind::Punct {
                match t.text {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => {
                        depth -= 1;
                        if depth <= 0 {
                            return k;
                        }
                    }
                    _ => {}
                }
            }
        }
        self.t.len().saturating_sub(1)
    }

    /// First `;` outside brackets, or the first token on a later line when
    /// `line_bound` and nothing is left open.
    fn statement_end(&self, i: usize, line_bound: bool) -> usize {
        let mut k = i;
        while k < self.t.len() {
            let t = &self.t[k];
            if t.is(";") || t.is("}") || (line_bound && k > i && t.line > self.t[k - 1].line && !self.t[k - 1].is(",")) {
                return k;
            }
            k = if t.is("(") || t.is("[") || t.is("{") { self.matching(k) + 1 } else { k + 1 };
        }
        k
    }

    fn declaration(&mut self, first: usize) -> Option<usize> {
        let mut i = first;
        let mut visibility = "";
        // `pub ∂ fnc main()`: a suspension mark is a modifier too.
        let mark = |k: usize| self.tok(k).is_some_and(|t| t.kind == Kind::Punct && !t.text.is_ascii());
        let known = self.keyword_ahead(first).unwrap_or(first);
        while (i < known || self.tok(i)?.any(MODIFIERS) || i > first && mark(i)) && (self.ident(i + 1) || mark(i + 1)) {
            match self.t[i].text {
                "pub" | "export" => visibility = "public",
                "private" | "protected" | "internal" => visibility = "private",
                _ => {}
            }
            i += 1;
        }
        let key = *self.tok(i)?;
        if key.word("import") {
            return Some(self.import(i));
        }
        let decl = self.header(first, i, key)?;
        let name = self.t[decl.name];
        let text = if decl.kind == "impl" {
            self.slice(i + 1, decl.stop).replace('\n', " ")
        } else {
            name.text.to_string()
        };
        let parent = self.parent();
        let qname = match parent.map(|p| &self.out.symbols[p]) {
            Some(p) => format!("{}.{text}", p.qname),
            None => text.clone(),
        };
        let line = self.t[first].line;
        let last = decl.stop.saturating_sub(1).max(first);
        let id = self.out.symbols.len();
        self.out.symbols.push(Symbol {
            parent,
            kind: decl.kind,
            name: text,
            qname,
            visibility,
            signature: self.signature(first, decl.stop),
            doc: self.doc(line),
            line,
            col: name.col,
            end_line: self.t[last].line,
        });
        if CONTAINERS.iter().any(|c| c.1 == decl.kind) {
            self.relations(id, decl.kind, decl.name, decl.stop);
        }
        let Some(closer) = decl.closer else {
            return Some(decl.stop + usize::from(self.is(decl.stop, ";") || self.is(decl.stop, ",")));
        };
        let scope = if matches!(decl.kind, "function" | "method") {
            Scope::Code
        } else {
            Scope::Members(Some(id), decl.kind)
        };
        self.push(closer, scope, Some(id));
        Some(decl.stop + 1)
    }

    /// The `fnc`, `class` or `actor` that words on this line lead up to, so a
    /// modifier this scanner has never heard of does not hide a declaration.
    fn keyword_ahead(&self, first: usize) -> Option<usize> {
        let line = self.tok(first)?.line;
        (first..self.t.len().min(first + 8))
            .take_while(|k| self.t[*k].line == line && (self.ident(*k) || !self.t[*k].text.is_ascii()))
            .take_while(|k| self.t[*k].any(&["fnc", "fn"]) || !self.t[*k].any(CONTROL) && !self.t[*k].any(&["import", "type", "newtype"]))
            .find(|k| {
                let t = &self.t[*k];
                let callable = ["fnc", "fn", "routine", "mtd"];
                t.any(&callable) && (self.ident(k + 1) || self.is(k + 1, "("))
                    || CONTAINERS.iter().any(|c| t.word(c.0)) && self.ident(k + 1) && !self.t[k + 1].any(&callable)
            })
    }

    fn header(&self, first: usize, i: usize, key: Tok<'a>) -> Option<Decl> {
        let member = match self.scope() {
            Scope::Members(_, kind) => Some(kind),
            _ => None,
        };
        if key.any(&["fnc", "fn", "routine", "mtd"]) {
            // `mtd (self: Owner) name(...)` puts the receiver first.
            let name = if self.is(i + 1, "(") { self.matching(i + 1) + 1 } else { i + 1 };
            let name = self.return_first(name).unwrap_or(name);
            return self.callable(name, if member.is_some_and(|k| k != "module") { "method" } else { "function" });
        }
        if let Some((_, kind)) = CONTAINERS.iter().find(|c| key.word(c.0)) {
            let name = i + 1;
            if !self.ident(name) || self.t[name].word("as") {
                return None;
            }
            for k in name + 1..self.t.len().min(name + 200) {
                let t = &self.t[k];
                if t.word("as") && self.is(k + 1, "{") {
                    continue;
                }
                if t.word("as") || t.is("{") {
                    let closer = if t.word("as") { "end" } else { "}" };
                    return Some(Decl { kind, name, stop: k, closer: Some(closer) });
                }
                if t.is(";") || t.is("=") {
                    if t.is("=") && *kind == "unit" {
                        let stop = self.statement_end(k, false);
                        return (first < i).then_some(Decl { kind, name, stop, closer: None });
                    }
                    return (t.is(";") || first < i).then_some(Decl { kind, name, stop: k, closer: None });
                }
            }
            return None;
        }
        if key.any(&["type", "newtype"]) && self.ident(i + 1) {
            return Some(Decl { kind: "type", name: i + 1, stop: self.statement_end(i, false), closer: None });
        }
        if key.word("namespace") {
            return None;
        }
        let kind = if member.is_some_and(|k| k != "module") { "field" } else { "constant" };
        if key.any(&["const", "val", "let"]) {
            return self.variable(i + 1, kind);
        }
        if let Some(name) = self.return_first(i).filter(|_| key.kind == Kind::Ident && !key.any(CONTROL)) {
            return self.callable(name, if member.is_some_and(|k| k != "module") { "method" } else { "function" });
        }
        let kind = member?;
        if key.kind != Kind::Ident || key.any(CONTROL) || key.any(&["extends", "implements"]) {
            return None;
        }
        if kind == "enum" {
            let mut stop = self.statement_end(i, true);
            if let Some(k) = (i..stop).find(|k| self.is(*k, ",") && !self.in_brackets(i, *k)) {
                stop = k;
            }
            return Some(Decl { kind: "variant", name: i, stop, closer: None });
        }
        if self.is(i + 1, "(") {
            return self.callable(i, "method");
        }
        if self.ident(i + 1) && self.is(i + 2, "(") && !self.t[i + 1].any(CONTROL) {
            return self.callable(i + 1, "method");
        }
        // `u64 x;` in a struct, or `Map<K, V> queues: {};` in a state section.
        let end = self.statement_end(i, false);
        (self.is(end, ";") && end > i + 1 && self.t[end].line - key.line <= 3 && kind != "module")
            .then(|| self.variable(i, "field"))
            .flatten()
    }

    /// The name in `int • sum(` and `int <- sum(`, where the type comes first.
    fn return_first(&self, from: usize) -> Option<usize> {
        let line = self.tok(from)?.line;
        for k in from + 1..self.t.len().min(from + 40) {
            let t = &self.t[k];
            if t.line > line || matches!(t.text, "(" | ";" | "{" | "=") {
                return None;
            }
            let name = match t.text {
                "•" | "∙" | "·" => k + 1,
                "<" if self.is(k + 1, "-") => k + 2,
                // `<int> value(`
                ">" if self.is(from, "<") && self.ident(k + 1) => k + 1,
                _ => continue,
            };
            return (self.ident(name) && self.is(name + 1, "(")).then_some(name);
        }
        None
    }

    fn in_brackets(&self, from: usize, at: usize) -> bool {
        let open = self.t[from..at].iter().filter(|t| t.is("(") || t.is("[")).count();
        open > self.t[from..at].iter().filter(|t| t.is(")") || t.is("]")).count()
    }

    fn variable(&self, from: usize, kind: &'static str) -> Option<Decl> {
        let stop = self.statement_end(from, false);
        let mut name = None;
        let mut k = from;
        while k < stop {
            let t = &self.t[k];
            if t.is("=") || t.is(":") {
                break;
            }
            if t.is("[") || t.is("(") || t.is("{") {
                k = self.matching(k);
            } else if t.kind == Kind::Ident {
                name = Some(k);
            }
            k += 1;
        }
        Some(Decl { kind, name: name?, stop, closer: None })
    }

    fn callable(&self, name: usize, kind: &'static str) -> Option<Decl> {
        if !self.ident(name) {
            return None;
        }
        let mut k = name + 1;
        if self.is(k, "=") {
            return Some(Decl { kind, name, stop: self.statement_end(k, false), closer: None });
        }
        while !self.is(k, "(") {
            // Type parameters may sit between the name and the parameters.
            if k > name + 40 || self.is(k, ";") || self.is(k, "{") || k >= self.t.len() {
                return None;
            }
            k += 1;
        }
        k = self.matching(k) + 1;
        let limit = self.t.len().min(k + 200);
        let mut angle = 0usize;
        while k < limit {
            let t = &self.t[k];
            match t.text {
                "<" => angle += 1,
                ">" => angle = angle.saturating_sub(1),
                _ => {}
            }
            if t.is("{") {
                return Some(Decl { kind, name, stop: k, closer: Some("}") });
            }
            if (t.is("::") || t.word("as")) && self.last_on_line(k) || t.word("begin") {
                return Some(Decl { kind, name, stop: k, closer: Some("end") });
            }
            if t.is(";") || t.is("}") || t.word("end") {
                return Some(Decl { kind, name, stop: k, closer: None });
            }
            // `fnc run() => void {` puts the return type after `=>`.
            if t.is("=>") {
                let open = (k + 1..limit.min(k + 12)).find(|j| self.is(*j, "{") || self.is(*j, ";") || self.is(*j, "("));
                if let Some(stop) = open.filter(|j| self.is(*j, "{") && *j > k + 1 && !self.t[k + 1].any(CONTROL)) {
                    return Some(Decl { kind, name, stop, closer: Some("}") });
                }
            }
            // `lt=a` inside a generic argument list is not a body.
            if t.is("=>") || t.is("=") && angle == 0 {
                return Some(Decl { kind, name, stop: self.statement_end(k, false), closer: None });
            }
            k = if t.is("(") || t.is("[") { self.matching(k) + 1 } else { k + 1 };
        }
        Some(Decl { kind, name, stop: k, closer: None })
    }

    /// `extends`, `implements`, `receives` and `sends` clauses, and `impl T for U`.
    fn relations(&mut self, id: usize, kind: &str, name: usize, stop: usize) {
        let mut rel = if kind == "impl" { "extends_type" } else { "" };
        let mut angle = 0i32;
        let mut k = if kind == "impl" { name } else { name + 1 };
        let mut found: Vec<(&'static str, String, i64)> = Vec::new();
        while k < stop {
            let t = self.t[k];
            match t.text {
                "<" => angle += 1,
                ">" => angle -= 1,
                "extends" if angle == 0 => rel = "extends",
                "implements" | "with" if angle == 0 => rel = "implements",
                "receives" if angle == 0 => rel = "receives",
                "sends" if angle == 0 => rel = "sends",
                "for" if angle == 0 && kind == "impl" => {
                    for f in &mut found {
                        f.0 = "implements";
                    }
                    rel = "extends_type";
                }
                "where" if angle == 0 => rel = "",
                _ if t.kind == Kind::Ident && angle == 0 && !rel.is_empty() && !t.word("never") => {
                    // Keep the last segment of `storage.ActorPersistence`.
                    if self.is(k.wrapping_sub(1), ".") {
                        if let Some(f) = found.last_mut() {
                            f.1 = t.text.into();
                        }
                    } else {
                        found.push((rel, t.text.into(), t.line));
                    }
                }
                _ => {}
            }
            k += 1;
        }
        self.out.links.extend(found.into_iter().map(|(rel, target, line)| Link {
            symbol: Some(id),
            rel,
            target,
            names: String::new(),
            line,
        }));
    }

    fn import(&mut self, i: usize) -> usize {
        let mut stop = i + 1;
        while stop < self.t.len() && !self.is(stop, ";") {
            let (prev, t) = (&self.t[stop - 1], &self.t[stop]);
            if t.line > prev.line && !prev.is(",") && !t.word("from") {
                break;
            }
            stop += 1;
        }
        if let Some(from) = (i + 1..stop).rev().find(|k| self.t[*k].word("from")) {
            let names: Vec<&str> = self.t[i + 1..from]
                .iter()
                .enumerate()
                .filter(|(k, t)| {
                    t.kind == Kind::Ident
                        && !t.word("as")
                        && !(*k == 0
                            && from > i + 2
                            && !self.is(i + 2, ",")
                            && !self.t[i + 2].word("as")
                            && t.any(&["module", "class", "fnc", "type", "actor", "namespace", "struct", "enum", "trait", "interface", "const"]))
                })
                .map(|(_, t)| t.text)
                .collect();
            let path = from + 1 + usize::from(self.tok(from + 1).is_some_and(|t| t.word("pkg")));
            let target = self.slice(path, stop);
            self.out.links.push(Link {
                symbol: None,
                rel: "imports",
                target: target.trim_matches(['"', '\'']).trim().into(),
                names: names.join(" "),
                line: self.t[i].line,
            });
        }
        stop + usize::from(self.is(stop, ";"))
    }

    fn slice(&self, from: usize, to: usize) -> &'a str {
        match (self.tok(from), to.checked_sub(1).and_then(|k| self.tok(k))) {
            (Some(a), Some(b)) if from < to => &self.source[a.at..b.end()],
            _ => "",
        }
    }

    /// Header text without comments, one space between tokens as written.
    fn signature(&self, from: usize, to: usize) -> String {
        let mut s = String::new();
        for k in from..to.min(self.t.len()) {
            if k > from && self.t[k].at > self.t[k - 1].end() {
                s.push(' ');
            }
            s.push_str(self.t[k].text);
            if s.len() > MAX_SIGNATURE {
                return clip(&s, MAX_SIGNATURE);
            }
        }
        s
    }

    /// The comment block that ends on the line above `line`.
    fn doc(&self, line: i64) -> String {
        let mut parts = Vec::new();
        let mut at = line - 1;
        while let Some(c) = self.comments.get(&at) {
            // A trailing comment belongs to the code before it.
            let k = self.t.partition_point(|t| t.line < c.line);
            if self.tok(k).is_some_and(|t| t.line <= c.end_line) {
                break;
            }
            parts.push(c);
            at = c.line - 1;
        }
        let text = parts
            .iter()
            .rev()
            .flat_map(|c| c.text.lines())
            .map(|l| l.trim().trim_start_matches(['/', '*', '!']).trim_end_matches("*/").trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        clip(&text, MAX_DOC)
    }

    /// Calls and capitalised names, attributed to the innermost declaration.
    fn uses(&mut self) {
        let mut owners: Vec<usize> = Vec::new();
        let mut next = 0;
        let symbols = &self.out.symbols;
        let mut found: BTreeMap<(Option<usize>, &str, &'static str), (i64, i64)> = BTreeMap::new();
        for (k, t) in self.t.iter().enumerate() {
            while next < symbols.len() && symbols[next].line <= t.line {
                owners.push(next);
                next += 1;
            }
            while owners.last().is_some_and(|o| symbols[*o].end_line < t.line) {
                owners.pop();
            }
            let member = k > 0 && self.is(k - 1, ".");
            if t.kind != Kind::Ident || t.any(CONTROL) && !member {
                continue;
            }
            let owner = owners.iter().rev().copied().find(|o| symbols[*o].end_line >= t.line);
            if owner.is_some_and(|o| symbols[o].name == t.text && symbols[o].line == t.line) {
                continue;
            }
            let kind = if t.text.starts_with(char::is_uppercase) {
                "type"
            } else if self.is(k + 1, "(") || k > 1 && self.is(k - 1, ">") && self.is(k - 2, "|") {
                // `value |> stage` calls `stage`.
                "call"
            } else {
                continue;
            };
            found.entry((owner, t.text, kind)).or_insert((0, t.line)).0 += 1;
        }
        self.out.uses = found
            .into_iter()
            .map(|((symbol, name, kind), (n, line))| Use { symbol, name: name.into(), kind, n, line })
            .collect();
    }
}

pub(crate) fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.into();
    }
    let mut n = max;
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    format!("{}…", &s[..n])
}

/// `parseHTTPHeader_v2` becomes `parse http header v 2`.
pub fn words(name: &str) -> Vec<String> {
    let c: Vec<char> = name.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for (i, ch) in c.iter().enumerate() {
        let boundary = i > 0
            && (ch.is_uppercase() && (c[i - 1].is_lowercase() || c.get(i + 1).is_some_and(|n| n.is_lowercase()))
                || ch.is_ascii_digit() != c[i - 1].is_ascii_digit());
        if (boundary || !ch.is_alphanumeric()) && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        if ch.is_alphanumeric() {
            cur.extend(ch.to_lowercase());
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
import module wal from "../wal/frame";
import class A, B from './x';
import ids from +src/durable/ids;

// Bounded pool.
// Never blocks.
define pub class Pool<T> extends Base implements store.Keyed<Key>, Closeable as
  pub val int capacity;
  let Map<string, int> rows: {};
  pub constructor(int capacity) { self.capacity = capacity; }
  pub fnc take(mut self, int slot): Option<T> {
    if slot > 0 then return wal.read_slot(slot); fi
    match slot over
      0 -> None
    end
    return None;
  }
end

define enum Work as
  Ready = 1
  Run(int, string)
end
define pub actor Worker receives Work sends never as
  state {
    int done_count;
  }
  receive(ActorMail<Work> mail): void { handle(mail.value); }
end
type Port = int where self > 0;
const inc: fnc(int) -> int = add_one;
async fnc boot(Config cfg) -> Result<void, E> ::
  val x = Pool(1);
end
mtd (self: Pool) drain() -> void { }
"#;

    fn symbol<'a>(s: &'a Scan, qname: &str) -> &'a Symbol {
        s.symbols
            .iter()
            .find(|x| x.qname == qname)
            .unwrap_or_else(|| panic!("{qname} missing from {:#?}", s.symbols))
    }

    #[test]
    fn declarations_nest_and_carry_signature_and_doc() {
        let s = scan(SAMPLE);
        assert_eq!(s.problem, None);
        let pool = symbol(&s, "Pool");
        assert_eq!((pool.kind, pool.visibility, pool.doc.as_str()), ("class", "public", "Bounded pool. Never blocks."));
        assert_eq!((pool.line, pool.end_line), (8, 19));
        let take = symbol(&s, "Pool.take");
        assert_eq!((take.kind, take.signature.as_str()), ("method", "pub fnc take(mut self, int slot): Option<T>"));
        for (q, kind) in [
            ("Pool.capacity", "field"),
            ("Pool.rows", "field"),
            ("Pool.constructor", "method"),
            ("Work.Ready", "variant"),
            ("Work.Run", "variant"),
            ("Worker.receive", "method"),
            ("Worker.done_count", "field"),
            ("Port", "type"),
            ("inc", "constant"),
            ("boot", "function"),
            ("drain", "function"),
        ] {
            assert_eq!(symbol(&s, q).kind, kind, "{q}");
        }
        assert_eq!(symbol(&s, "boot").end_line, 35);
        assert_eq!(s.symbols.len(), 15, "{:#?}", s.symbols);
    }

    #[test]
    fn links_cover_imports_and_type_clauses() {
        let s = scan(SAMPLE);
        let l: Vec<(&str, &str, &str)> =
            s.links.iter().map(|l| (l.rel, l.target.as_str(), l.names.as_str())).collect();
        assert_eq!(
            l,
            [
                ("imports", "../wal/frame", "wal"),
                ("imports", "./x", "A B"),
                ("imports", "+src/durable/ids", "ids"),
                ("extends", "Base", ""),
                ("implements", "Keyed", ""),
                ("implements", "Closeable", ""),
                ("receives", "Work", ""),
            ]
        );
    }

    #[test]
    fn uses_belong_to_the_innermost_declaration() {
        let s = scan(SAMPLE);
        let of = |name: &str| {
            let u = s.uses.iter().find(|u| u.name == name).unwrap();
            u.symbol.map(|i| s.symbols[i].qname.as_str())
        };
        assert_eq!(of("read_slot"), Some("Pool.take"));
        assert_eq!(of("handle"), Some("Worker.receive"));
    }

    #[test]
    fn strings_comments_and_damage_do_not_invent_declarations() {
        let s = scan("fnc a() { val s = \"fnc fake() {\"; /* fnc b() { /* x */ } */ }\nfnc c() {}\n");
        assert_eq!(s.symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        let s = scan("define class X as\n fnc a() {\n");
        assert!(s.problem.is_some());
        for cut in 0..SAMPLE.len() {
            scan(&SAMPLE[..cut]);
            scan(&SAMPLE[cut..]);
        }
    }

    #[test]
    fn identifiers_split_into_words() {
        assert_eq!(words("parseHTTPHeader_v2"), ["parse", "http", "header", "v", "2"]);
    }

    #[test]
    fn declaration_forms_found_in_real_projects() {
        let s = scan(
            r#"define durable actor Queue as
  state depth: int = 0;
  fnc enqueue(int n) -> int { return n; }
end
define actor Counter as {
  let total: int = 0;
  pub fnc on_message(int n): int { return total; }
}
define struct Point { int x; } with {
  constructor(int x) { self.x = x; }
  mtd int • sum() { return self.x; }
  mut mtd shift(int n): void { self.x = n; }
}
define dimension Length;
define unit Meter: Length;
define unit Km: Length = Meter * 1000;
fnc same<T, lt a>(Borrow<T, lt=a> x): Borrow<T, lt=a> { return x; }
fnc int <- twice(int value) begin return value * 2; end
pub int • bare() begin return 42; end
#[test]
fnc or(int a): int { return a; }
brandnew fnc later(): int { return 1 |> fnc inner(int v): int { return v; }; }
define serial actor Tidy as
  suspends receive(int n): void { }
end
declare actor Out;
define external mtd (Out w) init(): void { return; }
gpu fnc launch(int n) => void { return; }
define activity Pay as
  charge(int cents) -> int { return cents; }
end
fnc twice2 = |int x|: int -> x * 2;
pub fnc main(): int { return 0; }
"#,
        );
        let got: Vec<_> = s.symbols.iter().map(|s| (s.kind, s.qname.as_str(), s.line, s.end_line)).collect();
        assert_eq!(s.problem, None);
        for want in [
            ("actor", "Queue", 1, 4),
            ("method", "Queue.enqueue", 3, 3),
            ("actor", "Counter", 5, 8),
            ("method", "Counter.on_message", 7, 7),
            ("struct", "Point", 9, 13),
            ("method", "Point.sum", 11, 11),
            ("method", "Point.shift", 12, 12),
            ("dimension", "Length", 14, 14),
            ("unit", "Meter", 15, 15),
            ("unit", "Km", 16, 16),
            ("function", "same", 17, 17),
            ("function", "twice", 18, 18),
            ("function", "bare", 19, 19),
            ("function", "or", 21, 21),
            ("function", "later", 22, 22),
            ("function", "later.inner", 22, 22),
            ("actor", "Tidy", 23, 25),
            ("method", "Tidy.receive", 24, 24),
            ("actor", "Out", 26, 26),
            ("function", "init", 27, 27),
            ("function", "launch", 28, 28),
            ("method", "Pay.charge", 30, 30),
            ("function", "twice2", 32, 32),
            ("function", "main", 33, 33),
        ] {
            assert!(got.contains(&want), "{want:?} not in {got:#?}");
        }
    }
}
