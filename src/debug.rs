//! What debuggers and backtraces need to know: where each piece of code comes from, and in
//! unoptimized builds where variables are. Written as DWARF on Linux (see `dwarf`) and as CodeView on
//! Windows. Variables and types are not described there yet.
use rustc_codegen_ssa::debuginfo::type_names;
use rustc_data_structures::fx::FxHashMap;
use rustc_middle::ty::{self, Instance, TyCtxt};
use rustc_session::config::DebugInfo;
use rustc_span::{FileName, Pos, RemapPathScopeComponents, SourceFileAndLine, SourceFileHashAlgorithm, Span, StableSourceFileId};

use crate::types::{Scope, Types};
use crate::{gmir::*, module::*};

pub struct File {
    /// Absolute, unless the compiler was told to shorten paths.
    pub path: String,
    hash: SourceFileHashAlgorithm,
    hash_bytes: Vec<u8>,
}

#[derive(Copy, Clone, PartialEq)]
pub struct Line {
    /// First record that the position applies to.
    pub op: u32,
    pub file: u32,
    pub line: u32,
    pub column: u32,
    /// The inlined call or block that the code belongs to, an index into `sites`.
    pub site: u32,
}

/// An inlined call, or a block with variables. Entry 0 of the list stands for the function itself.
#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub struct Site {
    /// Index of the inlined function in `subjects`.
    pub callee: u32,
    /// Where the call or block is.
    pub file: u32,
    pub line: u32,
    pub column: u32,
    /// The site that contains this one.
    pub parent: u32,
    /// Tells blocks apart; 0 for calls.
    pub block: u32,
}

/// A function as debuggers describe it.
pub struct Subject {
    pub linkage: String,
    pub name: String,
    pub file: u32,
    pub line: u32,
    pub scope: Scope,
    /// Whether other crates can refer to it.
    pub external: bool,
    /// Names and types of what it was made with, if it is generic.
    pub params: Vec<(String, u32)>,
    /// What it returns.
    pub ret: Option<u32>,
}

pub struct Variable {
    /// Which function it is in, and which part of it.
    pub func: u32,
    pub site: u32,
    pub name: String,
    pub ty: u32,
    /// Its position among the arguments, if it is one.
    pub argument: Option<u32>,
    pub file: u32,
    pub line: u32,
    pub pieces: Vec<Piece>,
}

/// Where a part of a variable is, from byte `at` on.
pub struct Piece {
    pub at: u32,
    /// None for an entire variable.
    pub size: Option<u32>,
    pub value: Value,
}

pub enum Value {
    /// In memory: at the first offset from the start of a slot. Each further offset is from the
    /// address that is found there.
    Slot(u32, Vec<i64>),
    Bytes(Vec<u8>),
}

pub struct Static {
    pub sym: u32,
    pub name: String,
    pub linkage: Option<String>,
    pub scope: Scope,
    pub ty: u32,
    pub file: u32,
    pub line: u32,
}

#[derive(Default)]
pub struct Debug {
    pub directory: String,
    pub files: Vec<File>,
    /// In record order. Each applies until the next one or the end of the function.
    pub lines: Vec<Line>,
    /// The next position is at the start of a block.
    pub new_block: bool,
    /// Which of the subjects a function is.
    pub names: FxHashMap<u32, u32>,
    pub subjects: Vec<Subject>,
    /// Whether to describe types and variables too.
    pub full: bool,
    /// Whether to say which module or type a function is in.
    pub scopes: bool,
    pub types: Types,
    /// In the order of the functions.
    pub variables: Vec<Variable>,
    pub statics: Vec<Static>,
    pub sites: Vec<Site>,
    site_ids: FxHashMap<Site, u32>,
    subject_ids: FxHashMap<String, u32>,
    ids: FxHashMap<StableSourceFileId, u32>,
}

impl Debug {
    pub fn new(tcx: TyCtxt<'_>) -> Self {
        let directory = tcx.sess.source_map().working_dir().path(RemapPathScopeComponents::DEBUGINFO);
        let none = Site { callee: 0, file: 0, line: 0, column: 0, parent: 0, block: 0 };
        Debug { directory: directory.to_string_lossy().into_owned(), sites: vec![none], full: tcx.sess.opts.debuginfo == DebugInfo::Full, scopes: matches!(tcx.sess.opts.debuginfo, DebugInfo::Limited | DebugInfo::Full), ..Default::default() }
    }

    /// File, line and column.
    pub fn locate(&mut self, tcx: TyCtxt<'_>, span: Span) -> Option<(u32, u32, u32)> {
        if span.is_dummy() {
            return None;
        }
        let SourceFileAndLine { sf, line } = tcx.sess.source_map().lookup_line(span.lo()).ok()?;
        let column = (sf.relative_position(span.lo()) - sf.lines()[line]).to_u32() + 1;
        let directory = &self.directory;
        let files = &mut self.files;
        let file = *self.ids.entry(sf.stable_id).or_insert_with(|| {
            let path = match &sf.name {
                FileName::Real(p) => std::path::Path::new(directory).join(p.path(RemapPathScopeComponents::DEBUGINFO)).to_string_lossy().into_owned(),
                n => n.prefer_remapped_unconditionally().to_string(),
            };
            let path = if tcx.sess.target.is_like_windows { path.replace('/', "\\") } else { path };
            // Crates count their files separately, but linkers reject duplicates.
            if let Some(same) = files.iter().position(|f| f.path == path) {
                return same as u32;
            }
            files.push(File { path, hash: sf.src_hash.kind, hash_bytes: sf.src_hash.hash_bytes().to_vec() });
            files.len() as u32 - 1
        });
        Some((file, line as u32 + 1, column))
    }

    /// Says that the code from record `op` on comes from `span`, in an inlined call or not.
    pub fn mark(&mut self, tcx: TyCtxt<'_>, op: u32, span: Span, site: u32) {
        let Some((file, line, column)) = self.locate(tcx, span) else { return };
        let new = Line { op, file, line, column, site };
        match self.lines.last_mut() {
            Some(l) if l.op == op => *l = new,
            // Debuggers only stop at a jump's target if a position starts there.
            Some(l) if Line { op, ..*l } == new && !self.new_block => {}
            _ => self.lines.push(new),
        }
        self.new_block = false;
    }

    /// The number of a function, and whether it is new.
    pub fn subject<'tcx>(&mut self, tcx: TyCtxt<'tcx>, i: Instance<'tcx>) -> (u32, bool) {
        let linkage = tcx.symbol_name(i).name;
        if let Some(&s) = self.subject_ids.get(linkage) {
            return (s, false);
        }
        let (file, line, _) = self.locate(tcx, tcx.def_span(i.def_id())).unwrap_or((u32::MAX, 0, 0));
        self.subjects.push(Subject { linkage: linkage.into(), name: function_name(tcx, i), file, line, scope: Scope::None, external: tcx.is_reachable_non_generic(i.def_id()), params: vec![], ret: None });
        let s = self.subjects.len() as u32 - 1;
        self.subject_ids.insert(linkage.into(), s);
        (s, true)
    }

    fn add_site(&mut self, s: Site) -> u32 {
        let sites = &mut self.sites;
        *self.site_ids.entry(s).or_insert_with(|| {
            sites.push(s);
            sites.len() as u32 - 1
        })
    }

    /// A call to `callee` at `span`, which is itself in the inlined call `parent` or not.
    pub fn inlined(&mut self, tcx: TyCtxt<'_>, callee: u32, span: Span, parent: u32) -> u32 {
        match self.locate(tcx, span) {
            Some((file, line, column)) => self.add_site(Site { callee, file, line, column, parent, block: 0 }),
            None => parent,
        }
    }

    /// A new block, with a part of the variables.
    pub fn block(&mut self, tcx: TyCtxt<'_>, span: Span, parent: u32) -> u32 {
        let (file, line, column) = self.locate(tcx, span).unwrap_or((u32::MAX, 0, 0));
        self.sites.push(Site { callee: 0, file, line, column, parent, block: self.sites.len() as u32 });
        self.sites.len() as u32 - 1
    }

    /// The position `l` of a function after a call to it at `call` was inlined. None if the function
    /// has no name to show.
    pub fn nest(&mut self, l: Line, call: Line, callee: u32) -> Option<Line> {
        let callee = *self.names.get(&callee)?;
        let mut site = self.add_site(Site { callee, file: call.file, line: call.line, column: call.column, parent: call.site, block: 0 });
        let chain: Vec<_> = self.chain(l.site).collect();
        for &s in chain.iter().rev() {
            site = self.add_site(Site { parent: site, ..self.sites[s as usize] });
        }
        Some(Line { site, ..l })
    }

    /// The site and those around it, innermost first.
    pub fn chain(&self, site: u32) -> impl Iterator<Item = u32> + '_ {
        std::iter::successors(Some(site), |s| Some(self.sites[*s as usize].parent)).take_while(|s| *s != 0)
    }
}

/// Inlined calls and blocks in a function.
#[derive(Default)]
pub struct Inlined {
    /// What is in each site, or in the function itself (0).
    pub calls: FxHashMap<u32, Vec<u32>>,
    /// The code of each site: start, end, file, line. Ranges do not overlap and are in order.
    pub code: FxHashMap<u32, Vec<[u32; 4]>>,
}

pub fn inlined(d: &Debug, size: u32, rows: &[(u32, Line)]) -> Inlined {
    let mut all = Inlined::default();
    for (k, &(start, l)) in rows.iter().enumerate() {
        let end = rows.get(k + 1).map_or(size, |r| r.0);
        if start == end { continue }
        let (mut file, mut line) = (l.file, l.line);
        for s in d.chain(l.site) {
            let site = d.sites[s as usize];
            let code = all.code.entry(s).or_insert_with(|| {
                all.calls.entry(site.parent).or_default().push(s);
                vec![]
            });
            match code.last_mut() {
                Some(c) if c[1..] == [start, file, line] => c[1] = end,
                _ => code.push([start, end, file, line]),
            }
            if site.block == 0 { (file, line) = (site.file, site.line) }
        }
    }
    all
}

/// Whether debuggers show a function as a member of a type.
pub fn is_method<'tcx>(tcx: TyCtxt<'tcx>, i: Instance<'tcx>) -> bool {
    !tcx.sess.target.is_like_windows
        && tcx.inherent_impl_of_assoc(i.def_id()).is_some_and(|x| matches!(tcx.type_of(x).skip_binder().kind(), ty::Adt(d, _) if !d.is_box()))
}

/// The name that debuggers show. On Windows it includes the path, like in C++ there.
pub fn function_name<'tcx>(tcx: TyCtxt<'tcx>, i: Instance<'tcx>) -> String {
    let mut name = String::new();
    type_names::push_item_name(tcx, i.def_id(), type_names::cpp_like_debuginfo(tcx), &mut name);
    // Closures also list internal types, which are not part of the name.
    let generics = tcx.generics_of(tcx.typeck_root_def_id(i.def_id()));
    let args = i.args.truncate_to(tcx, generics);
    // Those of a method's type are part of the type's name.
    let args = if is_method(tcx, i) { tcx.mk_args(&args.as_slice()[generics.parent_count..]) } else { args };
    type_names::push_generic_args(tcx, args, &mut name);
    name
}

/// Where the code of a function went.
#[derive(Copy, Clone)]
pub struct Place {
    /// Section number, as the object writer counts them.
    pub section: u32,
    pub offset: u32,
}

/// The lines of each function: (code offset from the start of the function, position).
pub fn rows<'a>(m: &'a Module, d: &'a Debug, code: &'a Code) -> impl Iterator<Item = (usize, u32, Vec<(u32, Line)>)> + 'a {
    let mut lines = d.lines.iter().peekable();
    m.funcs.iter().enumerate().map(move |(i, f)| {
        let offset = |op: u32| code.op_offsets.get(op as usize).copied().unwrap_or(code.bytes.len() as u32);
        let start = offset(f.op_start);
        let mut out = vec![];
        while let Some(l) = lines.next_if(|l| l.op < f.op_start + f.op_count) {
            out.push((offset(l.op) - start, *l));
        }
        (i, offset(f.op_start + f.op_count) - start, out)
    })
}

pub fn name(m: &Module, d: &Debug, func: usize) -> String {
    d.names.get(&(func as u32)).map(|s| d.subjects[*s as usize].name.clone()).unwrap_or_else(|| m.syms[m.func_syms[func] as usize].name.clone())
}

pub fn cstr(out: &mut Vec<u8>, s: &str) {
    out.extend(s.bytes().filter(|&b| b != 0));
    out.push(0);
}
pub fn u16le(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub fn u32le(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub fn patch_len(out: &mut [u8], at: usize) {
    let n = (out.len() - at - 4) as u32;
    out[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

// ---------------------------------------------------------------------------------------------
// CodeView

fn subsection(out: &mut Vec<u8>, kind: u32, body: impl FnOnce(&mut Vec<u8>)) {
    u32le(out, kind);
    let at = out.len();
    u32le(out, 0);
    body(out);
    patch_len(out, at);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn record(out: &mut Vec<u8>, kind: u16, body: impl FnOnce(&mut Vec<u8>)) {
    let at = out.len();
    u16le(out, 0);
    u16le(out, kind);
    body(out);
    out.resize(at + (out.len() - at).next_multiple_of(4), 0);
    let n = (out.len() - at - 2) as u16;
    out[at..at + 2].copy_from_slice(&n.to_le_bytes());
}

pub const PRODUCER: &str = concat!("gpurust ", env!("CARGO_PKG_VERSION"));

/// Names longer than this do not fit into a record.
const MAX_NAME: usize = 4000;

fn name_field(out: &mut Vec<u8>, s: &str) {
    let mut end = s.len().min(MAX_NAME);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    cstr(out, &s[..end]);
}

/// Numbers in the description of an inlined call.
fn compressed(out: &mut Vec<u8>, v: u32) {
    match v {
        0..0x80 => out.push(v as u8),
        0x80..0x4000 => out.extend_from_slice(&(v as u16 | 0x8000).to_be_bytes()),
        _ => out.extend_from_slice(&(v & 0x1FFF_FFFF | 0xC000_0000).to_be_bytes()),
    }
}

/// Code and lines of an inlined call whose function starts at `file` and `line`.
fn annotations(out: &mut Vec<u8>, code: &[[u32; 4]], mut file: u32, mut line: u32, checksums: &[u32]) {
    let mut at = 0;
    for (k, &[start, end, f, l]) in code.iter().enumerate() {
        // Longer records do not exist.
        if out.len() > 50_000 { return }
        if f != file {
            out.push(5);
            compressed(out, checksums[f as usize]);
        }
        let by = l as i32 - line as i32;
        if by != 0 {
            out.push(6);
            compressed(out, by.unsigned_abs() << 1 | (by < 0) as u32);
        }
        out.push(3);
        compressed(out, start - at);
        (at, file, line) = (start, f, l);
        if code.get(k + 1).is_none_or(|n| n[0] != end) {
            out.push(4);
            compressed(out, end - start);
            at = end;
        }
    }
}

pub struct CodeView {
    /// The part that all functions share.
    pub shared: Vec<u8>,
    /// For each function its index, contents, and the places that need a section offset (4 bytes)
    /// followed by a section number (2 bytes).
    pub functions: Vec<(usize, Vec<u8>, Vec<u32>)>,
    /// The type section, which names the inlined functions.
    pub types: Vec<u8>,
}

pub fn codeview(m: &Module, code: &Code) -> CodeView {
    let d = m.debug.as_ref().unwrap();
    let mut shared = vec![];
    u32le(&mut shared, 4);
    subsection(&mut shared, 0xF1, |b| {
        record(b, 0x1101, |b| {
            u32le(b, 0);
            name_field(b, &m.unit);
        });
        record(b, 0x113C, |b| {
            u32le(b, 0x15); // Rust
            u16le(b, 0xD0); // x86-64
            for v in [1, 0, 0, 0, 1, 0, 0, 0] {
                u16le(b, v); // version of the frontend and the backend
            }
            cstr(b, PRODUCER);
        });
    });
    let mut strings = vec![0u8];
    let mut checksums = vec![];
    subsection(&mut shared, 0xF4, |b| {
        let start = b.len();
        for f in &d.files {
            checksums.push((b.len() - start) as u32);
            u32le(b, strings.len() as u32);
            cstr(&mut strings, &f.path);
            let kind = match f.hash {
                SourceFileHashAlgorithm::Md5 => 1,
                SourceFileHashAlgorithm::Sha1 => 2,
                SourceFileHashAlgorithm::Sha256 => 3,
                _ => 0,
            };
            let hash: &[u8] = if kind == 0 { &[] } else { &f.hash_bytes };
            b.extend_from_slice(&[hash.len() as u8, kind]);
            b.extend_from_slice(hash);
            b.resize(start + (b.len() - start).next_multiple_of(4), 0);
        }
    });
    subsection(&mut shared, 0xF3, |b| b.extend_from_slice(&strings));

    const FIRST: u32 = 0x1002;
    let mut ids: FxHashMap<u32, u32> = FxHashMap::default();
    let mut callees = vec![];

    let functions = rows(m, d, code).filter(|(_, _, rows)| !rows.is_empty()).map(|(i, size, mut rows)| {
        let inner = inlined(d, size, &rows);
        // These lines are those of the function itself. Inlined code counts as the call.
        for (_, l) in &mut rows {
            if let Some(s) = d.chain(l.site).last() {
                let s = d.sites[s as usize];
                *l = Line { file: s.file, line: s.line, column: s.column, site: 0, op: l.op };
            }
        }
        rows.dedup_by(|b, a| (b.1.file, b.1.line, b.1.column) == (a.1.file, a.1.line, a.1.column));
        let (mut out, mut places) = (vec![], vec![]);
        let mut place = |b: &mut Vec<u8>| {
            places.push(b.len() as u32);
            b.extend_from_slice(&[0; 6]);
        };
        subsection(&mut out, 0xF1, |b| {
            let exported = m.syms[m.func_syms[i] as usize].linkage != Linkage::Local;
            record(b, if exported { 0x1110 } else { 0x110F }, |b| {
                b.extend_from_slice(&[0; 12]);
                for v in [size, 0, size, 0] {
                    u32le(b, v); // size, range for breakpoints, type
                }
                place(b);
                b.push(0);
                name_field(b, &name(m, d, i));
            });
            let mut todo: Vec<Option<u32>> = inner.calls.get(&0).into_iter().flatten().rev().map(|s| Some(*s)).collect();
            while let Some(next) = todo.pop() {
                let Some(s) = next else { record(b, 0x114E, |_| {}); continue };
                let callee = d.sites[s as usize].callee;
                let id = *ids.entry(callee).or_insert_with(|| {
                    callees.push(callee);
                    FIRST + callees.len() as u32 - 1
                });
                record(b, 0x114D, |b| {
                    b.extend_from_slice(&[0; 8]); // parent and end, for the linker
                    u32le(b, id);
                    let x = &d.subjects[callee as usize];
                    let mut text = vec![];
                    annotations(&mut text, &inner.code[&s], if x.file == u32::MAX { 0 } else { x.file }, x.line, &checksums);
                    b.extend(text);
                });
                todo.push(None);
                todo.extend(inner.calls.get(&s).into_iter().flatten().rev().map(|s| Some(*s)));
            }
            record(b, 0x0006, |_| {});
        });
        subsection(&mut out, 0xF2, |b| {
            place(b);
            u16le(b, 1); // has columns
            u32le(b, size);
            for run in rows.chunk_by(|a, b| a.1.file == b.1.file) {
                u32le(b, checksums[run[0].1.file as usize]);
                u32le(b, run.len() as u32);
                u32le(b, 12 + 12 * run.len() as u32);
                for (offset, l) in run {
                    u32le(b, *offset);
                    u32le(b, l.line.min(0xFF_FFFF) | 1 << 31);
                }
                for (_, l) in run {
                    u16le(b, l.column.min(0xFFFF) as u16);
                    u16le(b, 0);
                }
            }
        });
        (i, out, places)
    });
    let functions = functions.collect();
    let mut types = vec![];
    if !callees.is_empty() {
        subsection(&mut shared, 0xF6, |b| {
            u32le(b, 0);
            for (k, c) in callees.iter().enumerate() {
                let x = &d.subjects[*c as usize];
                u32le(b, FIRST + k as u32);
                u32le(b, checksums[if x.file == u32::MAX { 0 } else { x.file as usize }]);
                u32le(b, x.line);
            }
        });
        u32le(&mut types, 4);
        record(&mut types, 0x1201, |b| u32le(b, 0)); // no arguments
        record(&mut types, 0x1008, |b| { // returns nothing
            u32le(b, 3);
            u32le(b, 0);
            u32le(b, 0x1000);
        });
        for c in callees {
            record(&mut types, 0x1601, |b| {
                u32le(b, 0);
                u32le(b, 0x1001);
                name_field(b, &d.subjects[c as usize].name);
            });
        }
    }
    CodeView { shared, functions, types }
}
