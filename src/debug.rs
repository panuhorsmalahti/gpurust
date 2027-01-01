//! What debuggers and backtraces need to know: where each piece of code comes from, and in
//! unoptimized builds where variables are. Written as DWARF on Linux (see `dwarf`) and as CodeView on
//! Windows (see `codeview`).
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
    pub hash: SourceFileHashAlgorithm,
    pub hash_bytes: Vec<u8>,
    /// The text, if it goes into the debug info too.
    pub source: Option<String>,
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
    /// Whether debuggers show it as a member of a type. Its name then leaves out the type.
    pub method: bool,
    /// Whether other crates can refer to it.
    pub external: bool,
    /// Names and types of what it was made with, if it is generic.
    pub params: Vec<(String, u32)>,
    /// What it returns.
    pub ret: Option<u32>,
    /// Types of its arguments. Only on Windows.
    pub args: Vec<u32>,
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
    /// Whether to write line tables of DWARF 5.
    pub version5: bool,
    embed_source: bool,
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
        Debug { directory: directory.to_string_lossy().into_owned(), sites: vec![none], version5: tcx.sess.dwarf_version() >= 5, embed_source: tcx.sess.opts.unstable_opts.embed_source, full: tcx.sess.opts.debuginfo == DebugInfo::Full, scopes: matches!(tcx.sess.opts.debuginfo, DebugInfo::Limited | DebugInfo::Full), ..Default::default() }
    }

    /// File, line and column.
    pub fn locate(&mut self, tcx: TyCtxt<'_>, span: Span) -> Option<(u32, u32, u32)> {
        if span.is_dummy() {
            return None;
        }
        let SourceFileAndLine { sf, line } = tcx.sess.source_map().lookup_line(span.lo()).ok()?;
        // Debuggers on Windows would step through each part of a line.
        let column = if tcx.sess.target.is_like_windows { 0 } else { (sf.relative_position(span.lo()) - sf.lines()[line]).to_u32() + 1 };
        let (directory, embed) = (&self.directory, self.embed_source);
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
            let source = embed.then(|| {
                if let Some(s) = &sf.src { return Some(s.to_string()) }
                tcx.sess.source_map().ensure_source_file_source_present(&sf);
                sf.external_src.read().get_source().map(|s| s.to_string())
            }).flatten();
            files.push(File { path, hash: sf.src_hash.kind, hash_bytes: sf.src_hash.hash_bytes().to_vec(), source });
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
        self.subjects.push(Subject { linkage: linkage.into(), name: function_name(tcx, i, self.scopes), file, line, scope: Scope::None, method: is_method(tcx, i, self.scopes), external: tcx.is_reachable_non_generic(i.def_id()), params: vec![], ret: None, args: vec![] });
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
fn is_method<'tcx>(tcx: TyCtxt<'tcx>, i: Instance<'tcx>, scopes: bool) -> bool {
    (scopes || !tcx.sess.target.is_like_windows)
        && tcx.inherent_impl_of_assoc(i.def_id()).is_some_and(|x| matches!(tcx.type_of(x).skip_binder().kind(), ty::Adt(d, _) if !d.is_box()))
}

/// The name that debuggers show. On Windows it includes the path, like in C++ there, except for methods.
fn function_name<'tcx>(tcx: TyCtxt<'tcx>, i: Instance<'tcx>, scopes: bool) -> String {
    let method = is_method(tcx, i, scopes);
    let mut name = String::new();
    type_names::push_item_name(tcx, i.def_id(), type_names::cpp_like_debuginfo(tcx) && !method, &mut name);
    // Closures also list internal types, which are not part of the name.
    let generics = tcx.generics_of(tcx.typeck_root_def_id(i.def_id()));
    let args = i.args.truncate_to(tcx, generics);
    // Those of a method's type are part of the type's name.
    let args = if method { tcx.mk_args(&args.as_slice()[generics.parent_count..]) } else { args };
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

pub const PRODUCER: &str = concat!("gpurust ", env!("CARGO_PKG_VERSION"));
