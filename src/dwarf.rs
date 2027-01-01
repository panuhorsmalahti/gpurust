//! Debug info for Linux: DWARF 4.
use rustc_data_structures::fx::FxHashMap;
use std::borrow::Cow;

use crate::debug::{Place, Value, Variable, cstr, inlined, name, patch_len, rows, u32le};
use crate::types::{Access, Basic, Kind, Member, Scope, Type};
use crate::{gmir::*, module::*};

#[derive(Copy, Clone)]
pub enum Target {
    /// 64-bit address of code.
    Code(Place),
    /// 64-bit address of a symbol, or offset of a thread-local variable.
    Symbol(u32),
    Offset(u32),
    /// 32-bit offset into the section with this index among the returned ones, and the value.
    Table(usize, u32),
}

pub struct Table {
    pub name: &'static str,
    pub bytes: Vec<u8>,
    pub relocs: Vec<(u32, Target)>,
}

impl Table {
    fn new(name: &'static str) -> Table {
        Table { name, bytes: vec![], relocs: vec![] }
    }
    fn address(&mut self, t: Target) {
        self.relocs.push((self.bytes.len() as u32, t));
        self.bytes.extend_from_slice(&[0; 8]);
    }
    fn reference(&mut self, to: usize, at: u32) {
        self.relocs.push((self.bytes.len() as u32, Target::Table(to, at)));
        self.bytes.extend_from_slice(&[0; 4]);
    }
}

const ABBREV: usize = 0;
const LINE: usize = 2;
const RANGES: usize = 3;
const STR: usize = 4;

fn uleb(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}
fn sleb(out: &mut Vec<u8>, mut v: i64) {
    loop {
        let b = v as u8 & 0x7f;
        v >>= 7;
        if v == 0 && b & 0x40 == 0 || v == -1 && b & 0x40 != 0 {
            return out.push(b);
        }
        out.push(b | 0x80);
    }
}

macro_rules! names {
    ($($name:ident $v:literal),* $(,)?) => { $(const $name: u16 = $v;)* };
}
// Kinds of entries
names!(ARRAY 0x01, ENUMERATION 0x04, PARAMETER 0x05, BLOCK 0x0b, MEMBER 0x0d, POINTER 0x0f, UNIT 0x11, STRUCT 0x13,
    FUNCTION_TYPE 0x15, TYPEDEF 0x16, UNION 0x17, VARIANT 0x19, INLINED 0x1d, SUBRANGE 0x21, BASE_TYPE 0x24, ENUMERATOR 0x28,
    SUBPROGRAM 0x2e, TYPE_PARAMETER 0x2f, VARIANT_PART 0x33, VARIABLE 0x34, NAMESPACE 0x39);
// Attributes
names!(LOCATION 0x02, NAME 0x03, BYTE_SIZE 0x0b, STMT_LIST 0x10, LOW_PC 0x11, HIGH_PC 0x12, LANGUAGE 0x13, DISCR 0x15, DISCR_VALUE 0x16,
    COMP_DIR 0x1b, CONST_VALUE 0x1c, INLINE 0x20, LOWER_BOUND 0x22, PRODUCER 0x25, PROTOTYPED 0x27, ABSTRACT_ORIGIN 0x31, ACCESSIBILITY 0x32,
    ADDRESS_CLASS 0x33, ARTIFICIAL 0x34, COUNT 0x37, MEMBER_LOCATION 0x38, DECL_FILE 0x3a, DECL_LINE 0x3b, DECLARATION 0x3c, ENCODING 0x3e,
    EXTERNAL 0x3f, FRAME_BASE 0x40, SPECIFICATION 0x47, TYPE 0x49, RANGES_ 0x55, CALL_COLUMN 0x57, CALL_FILE 0x58, CALL_LINE 0x59,
    ENUM_CLASS 0x6d, LINKAGE_NAME 0x6e, ALIGNMENT 0x88);

enum Val<'a> {
    Num(u64),
    /// Four bytes regardless of the value.
    Size(u32),
    Int(i64),
    Str(Cow<'a, str>),
    Yes,
    /// The address 0.
    Null,
    /// Another entry.
    Ref(u32),
    Address(Target),
    /// Offset into another table.
    Table(usize, u32),
    /// Offset among the ranges of sites, which follow those of the unit.
    Ranges(u32),
    Expression(Vec<u8>),
    /// An expression that starts with the address of a symbol, or for thread-local ones with the offset.
    Symbol(u32, bool),
    Bytes(Vec<u8>),
}

struct Entry {
    tag: u16,
    first_attr: u32,
    attrs: u32,
    first: u32,
    last: u32,
    next: u32,
    at: u32,
}

/// The entries of `.debug_info`. Number 0 is the unit.
#[derive(Default)]
struct Tree<'a> {
    entries: Vec<Entry>,
    attrs: Vec<(u16, Val<'a>)>,
}

impl<'a> Tree<'a> {
    /// An entry that `fill` and `attach` complete.
    fn reserve(&mut self, tag: u16) -> u32 {
        self.entries.push(Entry { tag, first_attr: 0, attrs: 0, first: 0, last: 0, next: 0, at: 0 });
        self.entries.len() as u32 - 1
    }
    fn fill(&mut self, e: u32, tag: u16, attrs: impl IntoIterator<Item = (u16, Val<'a>)>) {
        let from = self.attrs.len();
        self.attrs.extend(attrs);
        let n = (self.attrs.len() - from) as u32;
        let e = &mut self.entries[e as usize];
        (e.tag, e.first_attr, e.attrs) = (tag, from as u32, n);
    }
    fn attach(&mut self, parent: u32, e: u32) {
        let p = &mut self.entries[parent as usize];
        let last = std::mem::replace(&mut p.last, e);
        if last == 0 { p.first = e } else { self.entries[last as usize].next = e }
    }
    fn add(&mut self, parent: u32, tag: u16, attrs: impl IntoIterator<Item = (u16, Val<'a>)>) -> u32 {
        let e = self.reserve(tag);
        self.fill(e, tag, attrs);
        self.attach(parent, e);
        e
    }

    fn write(mut self, info: &mut Table, abbrev: &mut Table, strings: &mut Table, ranges: u32) {
        let mut kinds: FxHashMap<Vec<u8>, u32> = FxHashMap::default();
        let mut texts: FxHashMap<Cow<'a, str>, u32> = FxHashMap::default();
        let mut refs = vec![];
        let mut shape = vec![];
        let mut values = Table::new("");
        let mut attrs: Vec<Option<(u16, Val<'a>)>> = std::mem::take(&mut self.attrs).into_iter().map(Some).collect();
        let mut open = vec![];
        let mut e = 0u32;
        loop {
            let Entry { tag, first_attr, attrs: count, first, next, .. } = self.entries[e as usize];
            self.entries[e as usize].at = info.bytes.len() as u32;
            shape.clear();
            uleb(&mut shape, tag as u64);
            shape.push((first != 0) as u8);
            values.bytes.clear();
            values.relocs.clear();
            let mut later = vec![];
            for a in &mut attrs[first_attr as usize..(first_attr + count) as usize] {
                let (name, v) = a.take().unwrap();
                let b = &mut values.bytes;
                let form = match v {
                    Val::Num(v) => match v {
                        0..0x100 => { b.push(v as u8); 0x0b }
                        0x100..0x1_0000 => { b.extend_from_slice(&(v as u16).to_le_bytes()); 0x05 }
                        0x1_0000..0x1_0000_0000 => { u32le(b, v as u32); 0x06 }
                        _ => { b.extend_from_slice(&v.to_le_bytes()); 0x07 }
                    },
                    Val::Size(v) => { u32le(b, v); 0x06 }
                    Val::Int(v) => { sleb(b, v); 0x0d }
                    // A reference to a string takes more space in object files than a short string.
                    Val::Str(s) if s.len() < 16 => { cstr(b, &s); 0x08 }
                    Val::Str(s) => {
                        let at = *texts.entry(s).or_insert_with_key(|s| {
                            let at = strings.bytes.len() as u32;
                            cstr(&mut strings.bytes, s);
                            at
                        });
                        values.reference(STR, at);
                        0x0e
                    }
                    Val::Yes => 0x19,
                    Val::Null => { b.extend_from_slice(&[0; 8]); 0x01 }
                    Val::Ref(to) => { later.push((b.len() as u32, to)); u32le(b, 0); 0x13 }
                    Val::Address(t) => { values.address(t); 0x01 }
                    Val::Table(t, at) => { values.reference(t, at); 0x17 }
                    Val::Ranges(at) => { values.reference(RANGES, ranges + at); 0x17 }
                    Val::Expression(x) => { uleb(b, x.len() as u64); b.extend(x); 0x18 }
                    Val::Symbol(s, false) => { b.extend_from_slice(&[9, 0x03]); values.address(Target::Symbol(s)); 0x18 }
                    Val::Symbol(s, true) => {
                        b.extend_from_slice(&[10, 0x0e]);
                        values.address(Target::Offset(s));
                        values.bytes.push(0xe0); // DW_OP_GNU_push_tls_address
                        0x18
                    }
                    Val::Bytes(x) => { b.push(x.len() as u8); b.extend(x); 0x0a }
                };
                uleb(&mut shape, name as u64);
                shape.push(form);
            }
            let code = match kinds.get(&shape) {
                Some(&c) => c,
                None => {
                    let c = kinds.len() as u32 + 1;
                    uleb(&mut abbrev.bytes, c as u64);
                    abbrev.bytes.extend_from_slice(&shape);
                    abbrev.bytes.extend_from_slice(&[0, 0]);
                    kinds.insert(shape.clone(), c);
                    c
                }
            };
            uleb(&mut info.bytes, code as u64);
            let base = info.bytes.len() as u32;
            info.bytes.extend_from_slice(&values.bytes);
            info.relocs.extend(values.relocs.iter().map(|&(at, t)| (at + base, t)));
            refs.extend(later.into_iter().map(|(at, to)| (at + base, to)));

            if first != 0 {
                open.push(next);
                e = first;
                continue;
            }
            let mut next = next;
            while next == 0 {
                let Some(n) = open.pop() else {
                    for (at, to) in refs {
                        let to = self.entries[to as usize].at;
                        info.bytes[at as usize..at as usize + 4].copy_from_slice(&to.to_le_bytes());
                    }
                    abbrev.bytes.push(0);
                    return;
                };
                info.bytes.push(0);
                next = n;
            }
            e = next;
        }
    }
}

fn text(s: &str) -> Val<'_> {
    Val::Str(Cow::Borrowed(s))
}

/// A number of a type with `size` bytes.
fn number<'a>(v: u128, size: u64, signed: bool) -> Val<'a> {
    match size {
        16 => Val::Bytes(v.to_le_bytes().to_vec()),
        _ if signed => {
            let by = 128 - 8 * size as u32;
            Val::Int(((v << by) as i128 >> by) as i64)
        }
        _ => Val::Num(v as u64),
    }
}

fn access<'a>(a: Access) -> Option<(u16, Val<'a>)> {
    (a != Access::Unknown).then_some((ACCESSIBILITY, Val::Num(a as u64)))
}

struct Writer<'a> {
    m: &'a Module,
    t: Tree<'a>,
    /// The entry of each namespace and type.
    namespaces: Vec<u32>,
    types: Vec<u32>,
    /// The type of array indices.
    index: u32,
}

impl<'a> Writer<'a> {
    fn scope(&self, s: Scope) -> u32 {
        match s {
            Scope::None => 0,
            Scope::Namespace(n) => self.namespaces[n as usize],
            Scope::Type(t) => self.types[t as usize],
        }
    }

    fn member(&mut self, parent: u32, m: &'a Member, artificial: bool) -> u32 {
        let list = &self.m.debug.as_ref().unwrap().types.list;
        let attrs = [
            (!m.name.is_empty()).then(|| (NAME, text(&m.name))),
            Some((TYPE, Val::Ref(self.types[m.ty as usize]))),
            Some((ALIGNMENT, Val::Num(list[m.ty as usize].align.max(1)))),
            Some((MEMBER_LOCATION, Val::Num(m.offset))),
            access(m.access),
            artificial.then_some((ARTIFICIAL, Val::Yes)),
        ];
        self.t.add(parent, MEMBER, attrs.into_iter().flatten())
    }

    fn params(&mut self, parent: u32, params: &'a [(String, u32)]) {
        for (name, ty) in params {
            self.t.add(parent, TYPE_PARAMETER, [(TYPE, Val::Ref(self.types[*ty as usize])), (NAME, text(name))]);
        }
    }

    fn signed(&self, ty: u32) -> bool {
        match self.m.debug.as_ref().unwrap().types.list[ty as usize].kind {
            Kind::Basic(Basic::Signed | Basic::SignedByte) => true,
            Kind::Alias(t) => self.signed(t),
            _ => false,
        }
    }

    fn describe(&mut self, i: usize, d: &'a Type) {
        let e = self.types[i];
        let list = &self.m.debug.as_ref().unwrap().types.list;
        let name = || (!d.name.is_empty()).then(|| (NAME, text(&d.name)));
        let size = || [(BYTE_SIZE, Val::Num(d.size)), (ALIGNMENT, Val::Num(d.align))];
        let refer = |w: &Self, t: u32| (TYPE, Val::Ref(w.types[t as usize]));
        match &d.kind {
            Kind::Unknown => unreachable!(),
            Kind::Basic(b) => {
                let encoding = match b {
                    Basic::Bool => 2,
                    Basic::Char => 0x10,
                    Basic::SignedByte => 6,
                    Basic::Signed => 5,
                    Basic::Unsigned => 7,
                    Basic::Float => 4,
                };
                self.t.fill(e, BASE_TYPE, [(NAME, text(&d.name)), (ENCODING, Val::Num(encoding)), (BYTE_SIZE, Val::Num(d.size))]);
            }
            Kind::Alias(to) => {
                let to = refer(self, *to);
                self.t.fill(e, TYPEDEF, [to, (NAME, text(&d.name))]);
            }
            Kind::Pointer(to) => {
                let to = to.map(|t| refer(self, t));
                self.t.fill(e, POINTER, to.into_iter().chain(name()).chain([(ADDRESS_CLASS, Val::Size(0))]));
            }
            Kind::Array(of, n) => {
                let of = refer(self, *of);
                self.t.fill(e, ARRAY, [of]);
                let count = n.map(|n| (COUNT, Val::Num(n)));
                self.t.add(e, SUBRANGE, [(TYPE, Val::Ref(self.index)), (LOWER_BOUND, Val::Num(0))].into_iter().chain(count));
            }
            Kind::Function(ret, args) => {
                let ret = ret.map(|t| refer(self, t));
                self.t.fill(e, FUNCTION_TYPE, ret.into_iter().chain([(PROTOTYPED, Val::Yes)]));
                for a in args {
                    let a = refer(self, *a);
                    self.t.add(e, PARAMETER, [a]);
                }
            }
            Kind::Struct(members) | Kind::Union(members) => {
                let tag = if matches!(d.kind, Kind::Union(_)) { UNION } else { STRUCT };
                self.t.fill(e, tag, name().into_iter().chain(size()).chain(access(d.access)));
                for m in members {
                    self.member(e, m, false);
                }
                self.params(e, &d.params);
            }
            Kind::Enum(of, values) => {
                let (bytes, signed) = (list[*of as usize].size, self.signed(*of));
                let of = refer(self, *of);
                self.t.fill(e, ENUMERATION, [of, (ENUM_CLASS, Val::Yes)].into_iter().chain(name()).chain(size()));
                for (name, v) in values {
                    self.t.add(e, ENUMERATOR, [(NAME, text(name)), (CONST_VALUE, number(*v, bytes, signed))]);
                }
            }
            Kind::Variants(tag, variants) => {
                self.t.fill(e, STRUCT, name().into_iter().chain(size()).chain(access(d.access)));
                let part = self.t.reserve(VARIANT_PART);
                self.t.attach(e, part);
                let discr = tag.as_ref().map(|m| self.member(part, m, true));
                self.t.fill(part, VARIANT_PART, discr.map(|d| (DISCR, Val::Ref(d))));
                for v in variants {
                    let value = v.tag.zip(tag.as_ref()).map(|(v, m)| (DISCR_VALUE, number(v, list[m.ty as usize].size, self.signed(m.ty))));
                    let x = self.t.add(part, VARIANT, value);
                    let ty = refer(self, v.ty);
                    self.t.add(x, MEMBER, [(NAME, text(&v.name)), ty, (ALIGNMENT, Val::Num(d.align)), (MEMBER_LOCATION, Val::Num(0))]);
                }
                self.params(e, &d.params);
            }
        }
        // Members come first, then types in this one.
        let parent = self.scope(d.scope);
        self.t.attach(parent, e);
    }

    fn variable(&mut self, parent: u32, v: &'a Variable, code: &Code) {
        let mut x = vec![];
        let mut at = 0;
        for p in &v.pieces {
            if p.size.is_some() && p.at > at {
                x.push(0x93); // a part that is not known
                uleb(&mut x, (p.at - at) as u64);
            }
            match &p.value {
                Value::Slot(s, offsets) => {
                    x.push(0x91); // from the frame base
                    sleb(&mut x, code.slots[*s as usize] as i32 as i64 + offsets[0]);
                    for &o in &offsets[1..] {
                        x.push(0x06); // what is there
                        if o != 0 {
                            x.push(0x23);
                            uleb(&mut x, o as u64);
                        }
                    }
                }
                Value::Bytes(b) => {
                    x.push(0x9e);
                    uleb(&mut x, b.len() as u64);
                    x.extend_from_slice(b);
                }
            }
            if let Some(size) = p.size {
                x.push(0x93);
                uleb(&mut x, size as u64);
                at = p.at + size;
            }
        }
        let ty = Val::Ref(self.types[v.ty as usize]);
        let attrs = [(LOCATION, Val::Expression(x)), (DECL_FILE, Val::Num(v.file as u64 + 1)), (DECL_LINE, Val::Num(v.line as u64)), (TYPE, ty)].into_iter()
            .chain((!v.name.is_empty()).then(|| (NAME, text(&v.name))));
        self.t.add(parent, if v.argument.is_some() { PARAMETER } else { VARIABLE }, attrs);
    }
}

/// `places` has the location of each function.
pub fn dwarf(m: &Module, code: &Code, places: &[Place]) -> Vec<Table> {
    let d = m.debug.as_ref().unwrap();
    let (mut abbrev, mut info, mut line, mut ranges) =
        (Table::new(".debug_abbrev"), Table::new(".debug_info"), Table::new(".debug_line"), Table::new(".debug_ranges"));
    let mut strings = Table::new(".debug_str");

    let mut w = Writer { m, t: Tree::default(), namespaces: vec![], types: vec![], index: 0 };
    w.t.reserve(UNIT);
    // GDB looks for the end of a function's prologue in the line table only if the name starts like this.
    let producer = format!("clang LLVM ({}, {})", m.producer, crate::debug::PRODUCER);
    w.t.fill(0, UNIT, [(PRODUCER, Val::Str(producer.into())), (LANGUAGE, Val::Num(0x1c)), (NAME, text(&m.unit)), (STMT_LIST, Val::Table(LINE, 0)),
        (COMP_DIR, text(&d.directory)), (LOW_PC, Val::Null), (RANGES_, Val::Table(RANGES, 0))]);
    for (parent, name) in &d.types.namespaces {
        let parent = parent.map_or(0, |p| w.namespaces[p as usize]);
        let e = w.t.add(parent, NAMESPACE, [(NAME, text(name))]);
        w.namespaces.push(e);
    }
    if d.types.list.iter().any(|t| matches!(t.kind, Kind::Array(..))) {
        w.index = w.t.add(0, BASE_TYPE, [(NAME, text("__ARRAY_SIZE_TYPE__")), (BYTE_SIZE, Val::Num(8)), (ENCODING, Val::Num(7))]);
    }
    w.types = d.types.list.iter().map(|_| w.t.reserve(0)).collect();
    for (i, t) in d.types.list.iter().enumerate() {
        w.describe(i, t);
    }
    let position = |file: u32, line: u32| [(DECL_FILE, Val::Num(file.wrapping_add(1) as u64)), (DECL_LINE, Val::Num(line as u64))];
    for s in &d.statics {
        let parent = w.scope(s.scope);
        let sym = &m.syms[s.sym as usize];
        let attrs = [(NAME, text(&s.name)), (TYPE, Val::Ref(w.types[s.ty as usize])), (LOCATION, Val::Symbol(s.sym, sym.tls))].into_iter()
            .chain(position(s.file, s.line)).chain(s.linkage.as_ref().map(|l| (LINKAGE_NAME, text(l))))
            .chain((sym.linkage != Linkage::Local).then_some((EXTERNAL, Val::Yes)));
        w.t.add(parent, VARIABLE, attrs);
    }

    // Length, version, header length. Version 5 has the sizes of addresses in between.
    line.bytes.extend_from_slice(if d.version5 { &[0, 0, 0, 0, 5, 0, 8, 0, 0, 0, 0, 0] } else { &[0, 0, 0, 0, 4, 0, 0, 0, 0, 0] });
    let start = line.bytes.len();
    line.bytes.extend_from_slice(&[1, 1, 1, -5i8 as u8, 14, 13, 0, 1, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1]);
    let split = |p: &str| p.rsplit_once('/').map_or((String::new(), p.to_owned()), |(d, f)| (d.to_owned(), f.to_owned()));
    let sources = d.files.iter().any(|f| f.source.is_some());
    let mut dirs: Vec<String> = vec![];
    let mut names = vec![];
    for f in &d.files {
        let (dir, file) = split(&f.path);
        let at = if dir.is_empty() { 0 } else { dirs.iter().position(|x| *x == dir).unwrap_or_else(|| { dirs.push(dir); dirs.len() - 1 }) + 1 };
        let first = names.len();
        cstr(&mut names, &file);
        uleb(&mut names, at as u64);
        if !d.version5 {
            names.extend_from_slice(&[0, 0]); // time, size
        } else if sources {
            cstr(&mut names, f.source.as_deref().unwrap_or(""));
        }
        // Version 5 counts from 0, where it repeats the main file.
        if d.version5 && first == 0 {
            names.extend_from_within(..);
        }
    }
    if d.version5 {
        // What is known about directories and files: name (1), directory (2), source (0x2001).
        line.bytes.extend_from_slice(&[1, 1, 8]);
        uleb(&mut line.bytes, dirs.len() as u64 + 1);
        cstr(&mut line.bytes, &d.directory);
    }
    for d in &dirs {
        cstr(&mut line.bytes, d);
    }
    if d.version5 {
        line.bytes.extend_from_slice(if sources { &[3, 1, 8, 2, 15, 0x81, 0x40, 8] } else { &[2, 1, 8, 2, 15] });
        uleb(&mut line.bytes, d.files.len() as u64 + !d.files.is_empty() as u64);
        line.bytes.extend(names);
    } else {
        line.bytes.push(0);
        line.bytes.extend(names);
        line.bytes.push(0);
    }
    let header = (line.bytes.len() - start) as u32;
    line.bytes[start - 4..start].copy_from_slice(&header.to_le_bytes());

    // The list of ranges of the unit ends at the first pair of zeros, so others go to the end.
    let mut more_ranges = Table::new("");
    let mut origins: FxHashMap<u32, u32> = FxHashMap::default();
    let mut variables = d.variables.iter().peekable();
    for (i, size, rows) in rows(m, d, code) {
        let mut local: FxHashMap<u32, Vec<&Variable>> = FxHashMap::default();
        while let Some(v) = variables.next_if(|v| v.func <= i as u32) {
            local.entry(v.site).or_default().push(v);
        }
        let Some(first) = rows.first().map(|r| r.1) else { continue };
        let inner = inlined(d, size, &rows);
        for s in inner.code.keys() {
            let site = d.sites[*s as usize];
            if site.block != 0 { continue }
            origins.entry(site.callee).or_insert_with(|| {
                let x = &d.subjects[site.callee as usize];
                let scope = match x.scope {
                    Scope::Type(t) => d.types.list[t as usize].scope,
                    s => s,
                };
                let attrs = [(LINKAGE_NAME, text(&x.linkage)), (NAME, text(&x.name))].into_iter().chain(position(x.file, x.line)).chain([(INLINE, Val::Num(1))]);
                let parent = w.scope(scope);
                w.t.add(parent, SUBPROGRAM, attrs)
            });
        }
        let place = places[i];
        let end = Place { offset: place.offset + size, ..place };

        let sym = &m.syms[m.func_syms[i] as usize];
        let subject = d.names.get(&(i as u32)).map(|s| &d.subjects[*s as usize]);
        let scope = subject.map_or(Scope::None, |s| s.scope);
        let (decl_file, decl_line) = subject.filter(|s| s.file != u32::MAX).map_or((first.file, first.line), |s| (s.file, s.line));
        let about = [(LINKAGE_NAME, text(&sym.name)), (NAME, Val::Str(name(m, d, i).into()))].into_iter().chain(position(decl_file, decl_line))
            .chain(subject.and_then(|s| s.ret).map(|t| (TYPE, Val::Ref(w.types[t as usize]))))
            .chain(subject.map_or(sym.linkage != Linkage::Local, |s| s.external).then_some((EXTERNAL, Val::Yes)));
        // Slots are relative to rbp, or to rsp if that is aligned.
        let base = if code.funcs[i].max_align > 16 { 0x57 } else { 0x56 };
        let code_of = [(LOW_PC, Val::Address(Target::Code(place))), (HIGH_PC, Val::Size(size)), (FRAME_BASE, Val::Expression(vec![base]))];
        let function = if let Scope::Type(_) = scope {
            let parent = w.scope(scope);
            let method = w.t.add(parent, SUBPROGRAM, about.chain([(DECLARATION, Val::Yes)]));
            if let Some(s) = subject { w.params(method, &s.params) }
            w.t.add(0, SUBPROGRAM, code_of.into_iter().chain([(SPECIFICATION, Val::Ref(method))]))
        } else {
            let parent = w.scope(scope);
            w.t.add(parent, SUBPROGRAM, code_of.into_iter().chain(about))
        };
        ranges.address(Target::Code(place));
        ranges.address(Target::Code(end));
        let mut todo = vec![(0, function)];
        while let Some((s, e)) = todo.pop() {
            let mut here = local.remove(&s).unwrap_or_default();
            here.sort_by_key(|v| v.argument.unwrap_or(u32::MAX));
            for v in here {
                w.variable(e, v, code);
            }
            for &s in inner.calls.get(&s).into_iter().flatten() {
                let site = d.sites[s as usize];
                let code = &inner.code[&s];
                let (from, to) = (code[0][0], code.last().unwrap()[1]);
                let mut attrs = vec![];
                if code.windows(2).all(|c| c[0][1] == c[1][0]) {
                    attrs.extend([(LOW_PC, Val::Address(Target::Code(Place { offset: place.offset + from, ..place }))), (HIGH_PC, Val::Size(to - from))]);
                } else {
                    attrs.push((RANGES_, Val::Ranges(more_ranges.bytes.len() as u32)));
                    // Ranges are relative to the start of the function.
                    more_ranges.bytes.extend_from_slice(&[0xFF; 8]);
                    more_ranges.address(Target::Code(place));
                    for part in code.chunk_by(|a, b| a[1] == b[0]) {
                        more_ranges.bytes.extend_from_slice(&(part[0][0] as u64).to_le_bytes());
                        more_ranges.bytes.extend_from_slice(&(part.last().unwrap()[1] as u64).to_le_bytes());
                    }
                    more_ranges.bytes.extend_from_slice(&[0; 16]);
                }
                let tag = if site.block != 0 { BLOCK } else {
                    attrs.extend([(ABSTRACT_ORIGIN, Val::Ref(origins[&site.callee])), (CALL_FILE, Val::Num(site.file as u64 + 1)),
                        (CALL_LINE, Val::Num(site.line as u64)), (CALL_COLUMN, Val::Num(site.column as u64))]);
                    INLINED
                };
                todo.push((s, w.t.add(e, tag, attrs)));
            }
        }
        if !matches!(scope, Scope::Type(_)) && let Some(s) = subject {
            w.params(function, &s.params);
        }

        line.bytes.extend_from_slice(&[0, 9, 2]);
        line.address(Target::Code(place));
        let (mut at, mut file, mut column, mut number, mut prologue) = (0, 1, 0, 1i32, true);
        for (offset, r) in &rows {
            let b = &mut line.bytes;
            if r.file + 1 != file {
                file = r.file + 1;
                b.push(4);
                uleb(b, file as u64);
            }
            if r.column != column {
                column = r.column;
                b.push(5);
                uleb(b, column as u64);
            }
            if prologue && *offset > 0 {
                prologue = false;
                b.push(10); // where breakpoints for the function go
            }
            let (by, skip) = (r.line as i32 - number, offset - at);
            let special = (by + 5) as i64 + 14 * skip as i64 + 13;
            if (-5..9).contains(&by) && special <= 255 {
                b.push(special as u8);
            } else {
                b.push(3);
                sleb(b, by as i64);
                b.push(2);
                uleb(b, skip as u64);
                b.push(1);
            }
            (at, number) = (*offset, r.line as i32);
        }
        line.bytes.push(2);
        uleb(&mut line.bytes, (size - at) as u64);
        line.bytes.extend_from_slice(&[0, 1, 1]);
    }
    ranges.bytes.extend_from_slice(&[0; 16]);
    let base = ranges.bytes.len() as u32;
    ranges.bytes.extend(more_ranges.bytes);
    ranges.relocs.extend(more_ranges.relocs.into_iter().map(|(at, to)| (at + base, to)));

    info.bytes.extend_from_slice(&[0, 0, 0, 0, 4, 0]); // length, version
    info.reference(ABBREV, 0);
    info.bytes.push(8); // address size
    w.t.write(&mut info, &mut abbrev, &mut strings, base);
    patch_len(&mut info.bytes, 0);
    patch_len(&mut line.bytes, 0);
    vec![abbrev, info, line, ranges, strings]
}
