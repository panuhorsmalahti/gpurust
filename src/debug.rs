//! Line tables for debuggers and backtraces: where each piece of code comes from. DWARF 4 on Linux,
//! CodeView on Windows. Types and variables are not described.
use rustc_codegen_ssa::debuginfo::type_names;
use rustc_data_structures::fx::FxHashMap;
use rustc_middle::ty::{Instance, TyCtxt};
use rustc_span::{FileName, Pos, RemapPathScopeComponents, SourceFileAndLine, SourceFileHashAlgorithm, Span, StableSourceFileId};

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
}

#[derive(Default)]
pub struct Debug {
    pub directory: String,
    pub files: Vec<File>,
    /// In record order. Each applies until the next one or the end of the function.
    pub lines: Vec<Line>,
    /// Readable names of functions, by index.
    pub names: FxHashMap<u32, String>,
    ids: FxHashMap<StableSourceFileId, u32>,
}

impl Debug {
    pub fn new(tcx: TyCtxt<'_>) -> Self {
        let directory = tcx.sess.source_map().working_dir().path(RemapPathScopeComponents::DEBUGINFO);
        Debug { directory: directory.to_string_lossy().into_owned(), ..Default::default() }
    }

    /// Says that the code from record `op` on comes from `span`.
    pub fn mark(&mut self, tcx: TyCtxt<'_>, op: u32, span: Span) {
        if span.is_dummy() {
            return;
        }
        let Ok(SourceFileAndLine { sf, line }) = tcx.sess.source_map().lookup_line(span.lo()) else { return };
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
        let new = Line { op, file, line: line as u32 + 1, column };
        match self.lines.last_mut() {
            Some(l) if l.op == op => *l = new,
            Some(l) if Line { op, ..*l } == new => {}
            _ => self.lines.push(new),
        }
    }
}

/// The name that debuggers show. On Windows it includes the path, like in C++ there.
pub fn function_name<'tcx>(tcx: TyCtxt<'tcx>, i: Instance<'tcx>) -> String {
    let mut name = String::new();
    type_names::push_item_name(tcx, i.def_id(), type_names::cpp_like_debuginfo(tcx), &mut name);
    // Closures also list internal types, which are not part of the name.
    let generics = tcx.generics_of(tcx.typeck_root_def_id(i.def_id()));
    let args = i.args.truncate_to(tcx, generics);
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
fn rows<'a>(m: &'a Module, d: &'a Debug, code: &'a Code) -> impl Iterator<Item = (usize, u32, Vec<(u32, Line)>)> + 'a {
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

fn name(m: &Module, d: &Debug, func: usize) -> String {
    d.names.get(&(func as u32)).cloned().unwrap_or_else(|| m.syms[m.func_syms[func] as usize].name.clone())
}

fn cstr(out: &mut Vec<u8>, s: &str) {
    out.extend(s.bytes().filter(|&b| b != 0));
    out.push(0);
}
fn u16le(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn u32le(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn patch_len(out: &mut [u8], at: usize) {
    let n = (out.len() - at - 4) as u32;
    out[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

// ---------------------------------------------------------------------------------------------
// DWARF

#[derive(Copy, Clone)]
pub enum Target {
    /// 64-bit address of code.
    Code(Place),
    /// 32-bit offset into the section with this index among the returned ones.
    Table(usize),
}

pub struct Table {
    pub name: &'static str,
    pub bytes: Vec<u8>,
    pub relocs: Vec<(u32, Target)>,
}

fn uleb(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}
fn sleb(out: &mut Vec<u8>, mut v: i32) {
    loop {
        let b = v as u8 & 0x7f;
        v >>= 7;
        if v == 0 && b & 0x40 == 0 || v == -1 && b & 0x40 != 0 {
            return out.push(b);
        }
        out.push(b | 0x80);
    }
}

const PRODUCER: &str = concat!("gpurust ", env!("CARGO_PKG_VERSION"));

/// `places` has the location of each function.
pub fn dwarf(m: &Module, code: &Code, places: &[Place]) -> Vec<Table> {
    let d = m.debug.as_ref().unwrap();
    const LINE: usize = 2;
    const RANGES: usize = 3;
    let table = |name| Table { name, bytes: vec![], relocs: vec![] };
    let (mut abbrev, mut info, mut line, mut ranges) = (table(".debug_abbrev"), table(".debug_info"), table(".debug_line"), table(".debug_ranges"));
    let address = |t: &mut Table, p: Place| {
        t.relocs.push((t.bytes.len() as u32, Target::Code(p)));
        t.bytes.extend_from_slice(&[0; 8]);
    };
    let reference = |t: &mut Table, to: usize| {
        t.relocs.push((t.bytes.len() as u32, Target::Table(to)));
        t.bytes.extend_from_slice(&[0; 4]);
    };

    // (attribute, form) pairs of a compile unit and of a function
    abbrev.bytes.extend_from_slice(&[1, 0x11, 1, 0x25, 8, 0x13, 5, 0x03, 8, 0x10, 0x17, 0x1b, 8, 0x11, 1, 0x55, 0x17, 0, 0]);
    abbrev.bytes.extend_from_slice(&[2, 0x2e, 0, 0x6e, 8, 0x03, 8, 0x11, 1, 0x12, 6, 0x3a, 0x0f, 0x3b, 0x0f, 0x40, 0x18, 0, 0]);
    abbrev.bytes.push(0);

    info.bytes.extend_from_slice(&[0, 0, 0, 0, 4, 0]); // length, version
    reference(&mut info, 0);
    info.bytes.extend_from_slice(&[8, 1]); // address size; the unit
    cstr(&mut info.bytes, PRODUCER);
    u16le(&mut info.bytes, 0x1c); // Rust
    cstr(&mut info.bytes, &m.unit);
    reference(&mut info, LINE);
    cstr(&mut info.bytes, &d.directory);
    info.bytes.extend_from_slice(&[0; 8]);
    reference(&mut info, RANGES);

    line.bytes.extend_from_slice(&[0, 0, 0, 0, 4, 0, 0, 0, 0, 0]); // length, version, header length
    line.bytes.extend_from_slice(&[1, 1, 1, -5i8 as u8, 14, 13, 0, 1, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1]);
    let split = |p: &str| p.rsplit_once('/').map_or((String::new(), p.to_owned()), |(d, f)| (d.to_owned(), f.to_owned()));
    let mut dirs: Vec<String> = vec![];
    let mut names = vec![];
    for f in &d.files {
        let (dir, file) = split(&f.path);
        let at = if dir.is_empty() { 0 } else { dirs.iter().position(|x| *x == dir).unwrap_or_else(|| { dirs.push(dir); dirs.len() - 1 }) + 1 };
        cstr(&mut names, &file);
        uleb(&mut names, at as u32);
        names.extend_from_slice(&[0, 0]); // time, size
    }
    for d in &dirs {
        cstr(&mut line.bytes, d);
    }
    line.bytes.push(0);
    line.bytes.extend(names);
    line.bytes.push(0);
    let header = (line.bytes.len() - 10) as u32;
    line.bytes[6..10].copy_from_slice(&header.to_le_bytes());

    for (i, size, rows) in rows(m, d, code) {
        let Some(first) = rows.first().map(|r| r.1) else { continue };
        let place = places[i];
        let end = Place { offset: place.offset + size, ..place };

        info.bytes.push(2);
        cstr(&mut info.bytes, &m.syms[m.func_syms[i] as usize].name);
        cstr(&mut info.bytes, &name(m, d, i));
        address(&mut info, place);
        u32le(&mut info.bytes, size);
        uleb(&mut info.bytes, first.file + 1);
        uleb(&mut info.bytes, first.line);
        info.bytes.extend_from_slice(&[1, 0x56]); // the frame is relative to rbp
        address(&mut ranges, place);
        address(&mut ranges, end);

        line.bytes.extend_from_slice(&[0, 9, 2]);
        address(&mut line, place);
        let (mut at, mut file, mut column, mut number) = (0, 1, 0, 1i32);
        for (offset, r) in rows {
            let b = &mut line.bytes;
            if r.file + 1 != file {
                file = r.file + 1;
                b.push(4);
                uleb(b, file);
            }
            if r.column != column {
                column = r.column;
                b.push(5);
                uleb(b, column);
            }
            let (by, skip) = (r.line as i32 - number, offset - at);
            let special = (by + 5) as i64 + 14 * skip as i64 + 13;
            if (-5..9).contains(&by) && special <= 255 {
                b.push(special as u8);
            } else {
                b.push(3);
                sleb(b, by);
                b.push(2);
                uleb(b, skip);
                b.push(1);
            }
            (at, number) = (offset, r.line as i32);
        }
        line.bytes.push(2);
        uleb(&mut line.bytes, size - at);
        line.bytes.extend_from_slice(&[0, 1, 1]);
    }
    info.bytes.push(0);
    ranges.bytes.extend_from_slice(&[0; 16]);
    patch_len(&mut info.bytes, 0);
    patch_len(&mut line.bytes, 0);
    vec![abbrev, info, line, ranges]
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

/// Names longer than this do not fit into a record.
const MAX_NAME: usize = 4000;

fn name_field(out: &mut Vec<u8>, s: &str) {
    let mut end = s.len().min(MAX_NAME);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    cstr(out, &s[..end]);
}

/// The part that all functions share, and for each function its index, contents, and the places that
/// need a section offset (4 bytes) followed by a section number (2 bytes).
pub fn codeview(m: &Module, code: &Code) -> (Vec<u8>, Vec<(usize, Vec<u8>, Vec<u32>)>) {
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

    let functions = rows(m, d, code).filter(|(_, _, rows)| !rows.is_empty()).map(|(i, size, rows)| {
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
    (shared, functions)
}
