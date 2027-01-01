//! Debug info for Windows, in the CodeView format. Linkers collect it in a PDB file.
use rustc_data_structures::fx::FxHashMap;
use rustc_span::SourceFileHashAlgorithm;

use crate::debug::{Debug, Line, PRODUCER, Piece, Subject, Value, Variable, cstr, inlined, name, patch_len, rows, u16le, u32le};
use crate::types::{Access, Basic, Kind, Member, Scope};
use crate::{gmir::*, module::*};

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

/// A number in a type or a constant.
fn number(out: &mut Vec<u8>, v: i128) {
    match v {
        0..0x8000 => u16le(out, v as u16),
        0..0x1_0000_0000 => {
            u16le(out, 0x8004);
            u32le(out, v as u32);
        }
        0.. => {
            u16le(out, 0x800A);
            out.extend_from_slice(&(v as u64).to_le_bytes());
        }
        _ => {
            u16le(out, 0x8009);
            out.extend_from_slice(&(v as i64).to_le_bytes());
        }
    }
}

const NO_ARGUMENTS: u32 = 0x1000;
/// The type of a function without arguments and result.
const PLAIN: u32 = 0x1001;
const VOID: u32 = 3;
const POINTER_TO: u32 = 0x600;

/// The type section. Records only refer to earlier ones. Structs and enums are therefore declared
/// first and defined later, which debuggers match by name.
struct Writer<'a> {
    d: &'a Debug,
    out: Vec<u8>,
    count: u32,
    /// Where each type was declared, or where it is if that is not needed.
    declared: FxHashMap<u32, u32>,
    defined: FxHashMap<u32, u32>,
    constant: FxHashMap<u32, u32>,
    names: FxHashMap<Scope, String>,
}

impl Writer<'_> {
    fn add(&mut self, kind: u16, body: impl FnOnce(&mut Vec<u8>)) -> u32 {
        record(&mut self.out, kind, |b| {
            let at = b.len();
            body(b);
            while (b.len() - at) % 4 != 0 {
                b.push(0xF0 | (4 - (b.len() - at) % 4) as u8);
            }
        });
        self.count += 1;
        0x1000 + self.count - 1
    }

    fn path(&mut self, s: Scope) -> String {
        if let Some(p) = self.names.get(&s) {
            return p.clone();
        }
        let (parent, name) = match s {
            Scope::None => return String::new(),
            Scope::Namespace(n) => {
                let (parent, name) = &self.d.types.namespaces[n as usize];
                (parent.map_or(Scope::None, Scope::Namespace), name)
            }
            Scope::Type(t) => (self.d.types.list[t as usize].scope, &self.d.types.list[t as usize].name),
        };
        let p = self.path(parent);
        let p = if p.is_empty() { name.clone() } else { format!("{p}::{name}") };
        self.names.insert(s, p.clone());
        p
    }

    /// The name of a function with its path.
    fn function(&mut self, s: &Subject) -> String {
        if s.method { format!("{}::{}", self.path(s.scope), s.name) } else { s.name.clone() }
    }

    fn signature(&mut self, ret: Option<u32>, args: &[u32]) -> u32 {
        let ret = ret.map_or(VOID, |t| self.declare(t));
        let args: Vec<_> = args.iter().map(|a| self.declare(*a)).collect();
        let list = self.add(0x1201, |b| {
            u32le(b, args.len() as u32);
            args.iter().for_each(|a| u32le(b, *a));
        });
        self.add(0x1008, |b| {
            u32le(b, ret);
            u16le(b, 0);
            u16le(b, args.len() as u16);
            u32le(b, list);
        })
    }

    /// The number that other records use for a type.
    fn declare(&mut self, t: u32) -> u32 {
        if let Some(&n) = self.declared.get(&t) {
            return n;
        }
        // The type of a function can contain itself: `fn f() -> impl Copy { f }`
        self.declared.insert(t, VOID);
        let d = &self.d.types.list[t as usize];
        let n = match &d.kind {
            Kind::Unknown => 0,
            Kind::Basic(k) => match (k, d.size) {
                (Basic::Bool, _) => 0x30,
                (Basic::Char, _) => 0x7B,
                (Basic::Float, 4) => 0x40,
                (Basic::Float, _) => 0x41,
                (Basic::Unsigned, 1) => 0x20,
                (Basic::Unsigned, 2) => 0x21,
                (Basic::Unsigned, 4) => 0x75,
                (Basic::Unsigned, 8) => 0x23,
                (Basic::Unsigned, 16) => 0x24,
                (Basic::Unsigned, _) => 0,
                (_, 1) => 0x10,
                (_, 2) => 0x11,
                (_, 4) => 0x74,
                (_, 8) => 0x13,
                (_, _) => 0x14,
            },
            Kind::Alias(to) => self.declare(*to),
            Kind::Pointer(to) => {
                let to = to.map_or(VOID, |t| self.declare(t));
                if to < 0x100 {
                    to | POINTER_TO
                } else {
                    self.add(0x1002, |b| {
                        u32le(b, to);
                        u32le(b, 0x1000C); // 8 bytes, 64 bits
                    })
                }
            }
            Kind::Array(e, n) => {
                let size = n.map_or(0, |_| d.size);
                let e = self.declare(*e);
                self.add(0x1503, |b| {
                    u32le(b, e);
                    u32le(b, 0x23); // type of an index
                    number(b, size as i128);
                    b.push(0);
                })
            }
            Kind::Function(ret, args) => self.signature(*ret, args),
            _ => self.compound(t, 0x80, 0, 0, 0),
        };
        self.declared.insert(t, n);
        n
    }

    /// Declares or defines a struct, union or enum.
    fn compound(&mut self, t: u32, flags: u16, count: usize, fields: u32, size: u64) -> u32 {
        let d = &self.d.types.list[t as usize];
        let path = self.path(Scope::Type(t));
        let base = match &d.kind {
            Kind::Enum(base, _) => Some(self.declare(*base)),
            _ => None,
        };
        let kind = match &d.kind {
            Kind::Enum(..) => 0x1507,
            Kind::Union(_) => 0x1506,
            _ => 0x1505,
        };
        self.add(kind, |b| {
            u16le(b, count.min(0xFFFF) as u16);
            u16le(b, flags | if matches!(d.scope, Scope::Type(_)) { 0x208 } else { 0x200 });
            if let Some(base) = base { u32le(b, base) }
            u32le(b, fields);
            if kind == 0x1505 { b.extend_from_slice(&[0; 8]) }
            if base.is_none() { number(b, size as i128) }
            name_field(b, &path);
            name_field(b, &d.unique);
        })
    }

    /// The number that variables use for a type.
    fn define(&mut self, t: u32) -> u32 {
        if let Some(&n) = self.defined.get(&t) {
            return n;
        }
        let d = &self.d.types.list[t as usize];
        let n = match &d.kind {
            Kind::Struct(m) | Kind::Union(m) => {
                let mut fields = vec![];
                for m in m {
                    let ty = if m.constant.is_some() { self.constant(m.ty) } else { self.declare(m.ty) };
                    let access = match m.access {
                        Access::Private => 1,
                        Access::Protected => 2,
                        _ => 3,
                    };
                    let mut b = vec![];
                    u16le(&mut b, if m.constant.is_some() { 0x150E } else { 0x150D });
                    u16le(&mut b, access);
                    u32le(&mut b, ty);
                    if m.constant.is_none() { number(&mut b, m.offset as i128) }
                    name_field(&mut b, &m.name);
                    fields.push(b);
                }
                let list = self.fields(&fields);
                self.compound(t, 0, m.len(), list, d.size)
            }
            Kind::Enum(base, values) => {
                let base = &self.d.types.list[*base as usize];
                let signed = match &base.kind {
                    Kind::Alias(to) => &self.d.types.list[*to as usize],
                    _ => base,
                };
                let shift = if matches!(signed.kind, Kind::Basic(Basic::Signed | Basic::SignedByte)) { 128 - 8 * base.size as u32 } else { 0 };
                let fields: Vec<_> = values.iter().map(|(name, v)| {
                    let mut b = vec![];
                    u16le(&mut b, 0x1502);
                    u16le(&mut b, 3);
                    number(&mut b, (*v << shift) as i128 >> shift);
                    name_field(&mut b, name);
                    b
                }).collect();
                let list = self.fields(&fields);
                self.compound(t, 0, values.len(), list, 0)
            }
            _ => self.declare(t),
        };
        self.defined.insert(t, n);
        n
    }

    fn constant(&mut self, t: u32) -> u32 {
        if let Some(&n) = self.constant.get(&t) {
            return n;
        }
        let to = self.declare(t);
        let n = self.add(0x1001, |b| {
            u32le(b, to);
            u16le(b, 1);
        });
        self.constant.insert(t, n);
        n
    }

    /// Lists that do not fit into one record continue in an earlier one.
    fn fields(&mut self, fields: &[Vec<u8>]) -> u32 {
        let mut parts = vec![vec![]];
        for f in fields {
            if parts.last().unwrap().len() + f.len() > 0xF000 {
                parts.push(vec![]);
            }
            let p = parts.last_mut().unwrap();
            p.extend_from_slice(f);
            while p.len() % 4 != 0 {
                p.push(0xF0 | (4 - p.len() % 4) as u8);
            }
        }
        let mut next = None;
        for p in parts.iter().rev() {
            next = Some(self.add(0x1203, |b| {
                b.extend_from_slice(p);
                if let Some(next) = next {
                    u16le(b, 0x1404);
                    u16le(b, 0);
                    u32le(b, next);
                }
            }));
        }
        next.unwrap()
    }
}

/// A part of the section that the linker fills in: an offset in a section (4 bytes), and the number
/// of the section (2 bytes).
pub struct Fill {
    pub at: u32,
    /// Added to the offset.
    pub by: u32,
}

pub struct CodeView {
    /// The part that all functions share.
    pub shared: Vec<u8>,
    /// Places in it that need the position of a symbol.
    pub symbols: Vec<(u32, u32)>,
    /// For each function its index, contents, and the places that need its position.
    pub functions: Vec<(usize, Vec<u8>, Vec<Fill>)>,
    /// The type section, which also names the inlined functions.
    pub types: Vec<u8>,
}

/// Where a variable of `bytes` bytes is.
fn variable(b: &mut Vec<u8>, v: &Variable, ty: u32, bytes: u64, code: &Code, rsp: bool, size: u32, fill: &mut Vec<Fill>) {
    if let [p] = &v.pieces[..] && let Value::Bytes(x) = &p.value {
        if x.len() <= 8 {
            let mut all = [0; 16];
            all[..x.len()].copy_from_slice(x);
            record(b, 0x1107, |b| {
                u32le(b, ty);
                number(b, i128::from_le_bytes(all));
                name_field(b, &v.name);
            });
        }
        return;
    }
    // Debuggers assume that larger arguments are pointers to the value.
    let pointer = matches!(&v.pieces[..], [Piece { value: Value::Slot(_, o), .. }] if o.len() > 1);
    let argument = v.argument.is_some() && (pointer || matches!(bytes, 1 | 2 | 4 | 8));
    record(b, 0x113E, |b| {
        u32le(b, ty);
        u16le(b, argument as u16);
        name_field(b, &v.name);
    });
    for p in &v.pieces {
        let Value::Slot(s, offsets) = &p.value else { continue };
        let at = (code.slots[*s as usize] as i32).wrapping_add(offsets[0] as i32);
        if offsets.len() == 1 && p.size.is_none() {
            record(b, 0x1144, |b| u32le(b, at as u32)); // in the entire function
            continue;
        }
        let part = if p.size.is_some() { 1 | (p.at as u16) << 4 } else { 0 };
        for start in (0..size).step_by(0xF000) {
            record(b, if offsets.len() == 1 { 0x1145 } else { 0x1177 }, |b| {
                u16le(b, if rsp { 0x14F } else { 0x14E });
                u16le(b, part);
                u32le(b, at as u32);
                if let Some(o) = offsets.get(1) { u32le(b, *o as u32) }
                fill.push(Fill { at: b.len() as u32, by: start });
                b.extend_from_slice(&[0; 6]);
                u16le(b, (size - start).min(0xF000) as u16);
            });
        }
    }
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

    let mut w = Writer { d, out: vec![], count: 0, declared: Default::default(), defined: Default::default(), constant: Default::default(), names: Default::default() };
    u32le(&mut w.out, 4);
    w.signature(None, &[]);
    debug_assert!(w.count == PLAIN - NO_ARGUMENTS + 1);
    for t in 0..d.types.list.len() as u32 {
        w.define(t);
    }
    let mut ids: FxHashMap<u32, u32> = FxHashMap::default();
    let mut variables = d.variables.iter().peekable();

    let functions = rows(m, d, code).filter_map(|(i, size, mut rows)| {
        let mut of_site: FxHashMap<u32, Vec<&Variable>> = FxHashMap::default();
        while let Some(v) = variables.next_if(|v| v.func <= i as u32) {
            of_site.entry(v.site).or_default().push(v);
        }
        if rows.is_empty() { return None }
        let inner = inlined(d, size, &rows);
        // These lines are those of the function itself. Inlined code counts as the call.
        for (_, l) in &mut rows {
            if let Some(s) = d.chain(l.site).filter(|s| d.sites[*s as usize].block == 0).last() {
                let s = d.sites[s as usize];
                *l = Line { file: s.file, line: s.line, column: s.column, site: 0, op: l.op };
            }
        }
        rows.dedup_by(|b, a| (b.1.file, b.1.line) == (a.1.file, a.1.line));
        let (mut out, mut places) = (vec![], vec![]);
        let place = |b: &mut Vec<u8>, places: &mut Vec<Fill>, by| {
            places.push(Fill { at: b.len() as u32, by });
            b.extend_from_slice(&[0; 6]);
        };
        let subject = d.names.get(&(i as u32)).map(|s| &d.subjects[*s as usize]);
        let ty = subject.filter(|_| d.full).map_or(0, |s| w.signature(s.ret, &s.args));
        let rsp = code.funcs[i].max_align > 16;
        subsection(&mut out, 0xF1, |b| {
            let exported = m.syms[m.func_syms[i] as usize].linkage != Linkage::Local;
            record(b, if exported { 0x1110 } else { 0x110F }, |b| {
                b.extend_from_slice(&[0; 12]);
                for v in [size, 0, size, ty] {
                    u32le(b, v); // size, range for breakpoints, type
                }
                place(b, &mut places, 0);
                b.push(0);
                name_field(b, &subject.map_or_else(|| name(m, d, i), |s| w.function(s)));
            });
            if !of_site.is_empty() {
                record(b, 0x1012, |b| {
                    b.extend_from_slice(&[0; 22]);
                    u32le(b, if rsp { 0x14000 } else { 0x28000 }); // the base register
                });
            }
            enum Step { Open(u32), Variables(u32), Close(u16) }
            let mut todo = vec![Step::Close(6), Step::Variables(0)];
            while let Some(next) = todo.pop() {
                let s = match next {
                    Step::Close(kind) => { record(b, kind, |_| {}); continue }
                    Step::Open(s) => s,
                    Step::Variables(s) => {
                        let mut all = of_site.remove(&s).unwrap_or_default();
                        all.sort_by_key(|v| v.argument.unwrap_or(u32::MAX));
                        for v in all {
                            variable(b, v, w.define(v.ty), d.types.list[v.ty as usize].size, code, rsp, size, &mut places);
                        }
                        todo.extend(inner.calls.get(&s).into_iter().flatten().rev().map(|s| Step::Open(*s)));
                        continue;
                    }
                };
                let site = d.sites[s as usize];
                let parts = &inner.code[&s];
                if site.block != 0 {
                    // Blocks are a single piece of code. Others become a part of what they are in.
                    if of_site.contains_key(&s) && parts.windows(2).all(|p| p[0][1] == p[1][0]) {
                        let start = parts[0][0];
                        record(b, 0x1103, |b| {
                            b.extend_from_slice(&[0; 8]);
                            u32le(b, parts.last().unwrap()[1] - start);
                            place(b, &mut places, start);
                            b.push(0);
                        });
                        todo.push(Step::Close(6));
                    }
                    todo.push(Step::Variables(s));
                    continue;
                }
                let x = &d.subjects[site.callee as usize];
                let id = *ids.entry(site.callee).or_insert_with(|| {
                    let name = w.function(x);
                    w.add(0x1601, |b| {
                        u32le(b, 0);
                        u32le(b, PLAIN);
                        name_field(b, &name);
                    })
                });
                record(b, 0x114D, |b| {
                    b.extend_from_slice(&[0; 8]); // parent and end, for the linker
                    u32le(b, id);
                    let mut text = vec![];
                    annotations(&mut text, parts, if x.file == u32::MAX { 0 } else { x.file }, x.line, &checksums);
                    b.extend(text);
                });
                todo.extend([Step::Close(0x114E), Step::Variables(s)]);
            }
        });
        subsection(&mut out, 0xF2, |b| {
            place(b, &mut places, 0);
            u16le(b, 0); // no columns
            u32le(b, size);
            for run in rows.chunk_by(|a, b| a.1.file == b.1.file) {
                u32le(b, checksums[run[0].1.file as usize]);
                u32le(b, run.len() as u32);
                u32le(b, 12 + 8 * run.len() as u32);
                for (offset, l) in run {
                    u32le(b, *offset);
                    u32le(b, l.line.min(0xFF_FFFF) | 1 << 31);
                }
            }
        });
        Some((i, out, places))
    });
    let functions = functions.collect();
    if !ids.is_empty() {
        let mut ids: Vec<_> = ids.into_iter().map(|(callee, id)| (id, callee)).collect();
        ids.sort();
        subsection(&mut shared, 0xF6, |b| {
            u32le(b, 0);
            for (id, callee) in ids {
                let x = &d.subjects[callee as usize];
                u32le(b, id);
                u32le(b, checksums[if x.file == u32::MAX { 0 } else { x.file as usize }]);
                u32le(b, x.line);
            }
        });
    }
    let mut symbols = vec![];
    if d.full {
        subsection(&mut shared, 0xF1, |b| {
            for s in &d.statics {
                let sym = &m.syms[s.sym as usize];
                let path = w.path(s.scope);
                let kind = if sym.tls { 0x1112 } else { 0x110C } + (sym.linkage != Linkage::Local) as u16;
                record(b, kind, |b| {
                    u32le(b, w.define(s.ty));
                    symbols.push((b.len() as u32, s.sym));
                    b.extend_from_slice(&[0; 6]);
                    name_field(b, &if path.is_empty() { s.name.clone() } else { format!("{path}::{}", s.name) });
                });
            }
            for (t, ty) in d.types.list.iter().enumerate() {
                if matches!(ty.kind, Kind::Basic(Basic::Signed | Basic::SignedByte | Basic::Unsigned | Basic::Float) | Kind::Alias(_)) && ty.size > 0 {
                    record(b, 0x1108, |b| {
                        u32le(b, w.define(t as u32));
                        name_field(b, &ty.name);
                    });
                }
                if matches!(ty.kind, Kind::Struct(_) | Kind::Union(_) | Kind::Enum(..)) {
                    let path = w.path(Scope::Type(t as u32));
                    record(b, 0x1108, |b| {
                        u32le(b, w.define(t as u32));
                        name_field(b, &path);
                    });
                }
                let (Kind::Struct(m) | Kind::Union(m)) = &ty.kind else { continue };
                for (m, v) in m.iter().filter_map(|m: &Member| Some((m, m.constant?))) {
                    let path = w.path(Scope::Type(t as u32));
                    record(b, 0x1107, |b| {
                        u32le(b, w.constant(m.ty));
                        number(b, v as i128);
                        name_field(b, &format!("{path}::{}", m.name));
                    });
                }
            }
        });
    }
    CodeView { shared, symbols, functions, types: w.out }
}
