//! Minimal x86-64 ELF object writer.
use std::collections::BTreeMap;

use crate::{gmir::*, module::*};
use crate::{debug, dwarf, eh};

const PROGBITS: u32 = 1;
const SYMTAB: u32 = 2;
const STRTAB: u32 = 3;
const RELA: u32 = 4;
const W: u64 = 1;
const A: u64 = 2;
const X: u64 = 4;
const INFO_LINK: u64 = 0x40;
const TLS: u64 = 0x400;
const STRINGS: u64 = 0x30;
const LINK_ORDER: u64 = 0x80;
const RETAIN: u64 = 0x20_0000;
/// Marks a relocation target as a section number instead of a symbol.
const SECTION: u32 = 1 << 31;

const R_64: u64 = 1;
const R_PC32: u64 = 2;
const R_PC64: u64 = 24;
const R_PLT32: u64 = 4;
const R_32: u64 = 10;
const R_DTPOFF64: u64 = 17;
const R_GOTTPOFF: u64 = 22;
const R_REX_GOTPCRELX: u64 = 42;

#[derive(Default)]
struct Section {
    name: String,
    ty: u32,
    flags: u64,
    align: u64,
    entsize: u64,
    link: u32,
    info: u32,
    bytes: Vec<u8>,
    /// (offset, symbol, type, addend)
    relocs: Vec<(u64, u32, u64, i64)>,
}

fn section_type(name: &str) -> u32 {
    match name.split('.').nth(1) {
        Some("init_array") => 14,
        Some("fini_array") => 15,
        Some("preinit_array") => 16,
        Some("note") => 7,
        _ => PROGBITS,
    }
}

pub fn write(m: &Module, code: &Code) -> Vec<u8> {
    let mut secs = vec![
        Section::default(),
        // Without this section the linker would make the stack executable.
        Section { name: ".note.GNU-stack".into(), ty: PROGBITS, align: 1, ..Default::default() },
        Section { name: ".comment".into(), ty: PROGBITS, flags: STRINGS, entsize: 1, align: 1, bytes: format!("\0{}\0", m.producer).into(), ..Default::default() },
    ];
    // Where each defined symbol lives: (section, offset, size, type).
    let mut defs: Vec<Option<(u16, u64, u64, u8)>> = vec![None; m.syms.len()];
    // One section per function lets the linker drop unused ones and align the rest. Section
    // numbers are 16 bits, so very large units share a single section instead.
    let split = m.funcs.len() + m.data.len() < 20_000;
    let (mut text, mut shared) = (vec![], None);
    let starts = code.func_offsets();
    let ends = starts.iter().skip(1).copied().chain([code.bytes.len() as u32]);
    let mut relocs = code.relocs.iter().peekable();
    for (i, (&start, end)) in starts.iter().zip(ends).enumerate() {
        let (sym, align) = (m.func_syms[i], m.func_align[i].max(16) as u64);
        let own = m.func_section[i].clone().or_else(|| (split && m.function_sections).then(|| format!(".text.{}", m.syms[sym as usize].name)));
        let index = match shared {
            Some(s) if own.is_none() => s,
            _ => {
                if own.is_none() {
                    shared = Some(secs.len());
                }
                secs.push(Section { name: own.unwrap_or(".text".into()), ty: PROGBITS, flags: A | X, ..Default::default() });
                secs.len() - 1
            }
        };
        let s = &mut secs[index];
        s.align = s.align.max(align);
        let at = s.bytes.len().next_multiple_of(align as usize);
        s.bytes.resize(at, 0xCC);
        s.bytes.extend_from_slice(&code.bytes[start as usize..end as usize]);
        defs[sym as usize] = Some((index as u16, at as u64, (end - start) as u64, 2));
        text.push((index as u32, at as u32, end - start));
        // Relocations are ordered by offset, like the functions.
        while let Some(r) = relocs.next_if(|r| r.off < end) {
            let off = r.off as usize;
            let (ty, addend) = match r.kind {
                REL_PC => (R_PC32, i32::from_le_bytes(code.bytes[off..off + 4].try_into().unwrap()) as i64),
                REL_CALL => (R_PLT32, 0),
                REL_GOT => (R_REX_GOTPCRELX, 0),
                REL_TPOFF => (R_GOTTPOFF, 0),
                k => unreachable!("relocation kind {k}"),
            };
            // ELF measures from the start of the 4-byte field, the CPU from its end.
            s.relocs.push((at as u64 + (r.off - start) as u64, r.sym, ty, addend - 4));
        }
    }
    debug_assert!(relocs.next().is_none());

    if m.stack_sizes {
        for (&(section, at, _), f) in text.iter().zip(&code.funcs) {
            let mut bytes = vec![0; 8];
            eh::uleb(&mut bytes, f.frame_size + 8); // and the saved rbp
            let relocs = vec![(0, SECTION | section, R_64, at as i64)];
            secs.push(Section { name: ".stack_sizes".into(), ty: PROGBITS, flags: LINK_ORDER, link: section, align: 1, bytes, relocs, ..Default::default() });
        }
    }
    if m.unwind_tables {
        let t = eh::tables(m, code);
        let n = secs.len() as u32;
        let (except, personality) = (n + 1, n + 2);
        let relocs = t.frame_relocs.iter().map(|&(off, target)| {
            let (sec, addend) = match target {
                eh::Target::Func(i) => (text[i].0, text[i].1),
                eh::Target::Lsda(at) => (except, at),
                eh::Target::Personality => (personality, 0),
            };
            (off as u64, SECTION | sec, R_PC32, addend as i64)
        });
        secs.push(Section { name: ".eh_frame".into(), ty: 0x7000_0001, flags: A, align: 8, relocs: relocs.collect(), bytes: t.frame, ..Default::default() });
        if let Some(p) = m.personality {
            secs.push(Section { name: ".gcc_except_table".into(), ty: PROGBITS, flags: A, align: 4, bytes: t.lsda, ..Default::default() });
            // Reached through a pointer, because the function may live in a shared library.
            secs.push(Section { name: ".data.rel.ro".into(), ty: PROGBITS, flags: A | W, align: 8, bytes: vec![0; 8], relocs: vec![(0, p, R_64, 0)], ..Default::default() });
        }
    }
    let mut by_name: BTreeMap<(String, u64), usize> = BTreeMap::new();
    for d in &m.data {
        let tls = m.syms[d.sym as usize].tls;
        // Pointers are filled in at load time, so constants containing them must start writable.
        let relro = !d.writable && !d.relocs.is_empty();
        let default = if tls { ".tdata" } else if d.writable { ".data" } else if relro { ".data.rel.ro" } else { ".rodata" };
        let name = d.section.clone().unwrap_or(default.into());
        let ty = section_type(&name);
        // Only tools read the coverage mapping, not the program.
        let flags = if name.starts_with("__llvm_cov") { 0 } else { A } | if d.writable || relro || tls || (14..=16).contains(&ty) { W } else { 0 } | if tls { TLS } else { 0 } | if d.retain { RETAIN } else { 0 };
        // The linker can only leave out whole sections, and what they refer to.
        let own = split && d.section.is_none() && (d.retain || !d.relocs.is_empty() || m.syms[d.sym as usize].linkage != Linkage::Local);
        let name = if own { format!("{name}.{}", m.syms[d.sym as usize].name) } else { name };
        let i = *by_name.entry((name.clone(), flags)).or_insert_with(|| {
            secs.push(Section { name, ty, flags, align: 1, ..Default::default() });
            secs.len() - 1
        });
        let s = &mut secs[i];
        s.align = s.align.max(d.align as u64);
        let at = s.bytes.len().next_multiple_of(d.align.max(1) as usize);
        s.bytes.resize(at, 0);
        s.bytes.extend_from_slice(&d.bytes);
        for &(o, t) in &d.relocs {
            let addend = i64::from_le_bytes(d.bytes[o as usize..o as usize + 8].try_into().unwrap());
            s.relocs.push(((at + o as usize) as u64, t, R_64, addend));
        }
        s.relocs.extend(d.relative.iter().map(|&(o, t)| ((at + o as usize) as u64, t, R_PC64, o as i64)));
        for &s in d.aliases.iter().chain([&d.sym]) {
            defs[s as usize] = Some((i as u16, at as u64, d.bytes.len() as u64, if tls { 6 } else { 1 }));
        }
    }

    for &(a, s) in &m.aliases {
        defs[a as usize] = defs[s as usize];
    }

    if m.debug.as_ref().is_some_and(|d| !d.lines.is_empty()) {
        let places: Vec<_> = text.iter().map(|t| debug::Place { section: t.0, offset: t.1 }).collect();
        let first = secs.len() as u32;
        for t in dwarf::dwarf(m, code, &places) {
            let relocs = t.relocs.iter().map(|&(at, to)| match to {
                dwarf::Target::Code(p) => (at as u64, SECTION | p.section, R_64, p.offset as i64),
                dwarf::Target::Symbol(s) => (at as u64, s, R_64, 0),
                dwarf::Target::Offset(s) => (at as u64, s, R_DTPOFF64, 0),
                dwarf::Target::Table(i, v) => (at as u64, SECTION | (first + i as u32), R_32, v as i64),
            });
            let (flags, entsize) = if t.name == ".debug_str" { (STRINGS, 1) } else { (0, 0) };
            secs.push(Section { name: t.name.into(), ty: PROGBITS, flags, entsize, align: 1, relocs: relocs.collect(), bytes: t.bytes, ..Default::default() });
        }
    }

    if !m.gdb_scripts.is_empty() {
        secs.push(Section { name: ".debug_gdb_scripts".into(), ty: PROGBITS, flags: STRINGS, entsize: 1, align: 1, bytes: m.gdb_scripts.clone(), ..Default::default() });
    }

    // Local symbols must come first in the table.
    let mut strtab = vec![0u8];
    let mut symtab = vec![0u8; 24];
    let mut index = vec![0u64; m.syms.len()];
    let content = secs.len();
    for i in 1..content {
        symtab.extend_from_slice(&[0, 0, 0, 0, 3, 0]);
        symtab.extend_from_slice(&(i as u16).to_le_bytes());
        symtab.extend_from_slice(&[0; 16]);
    }
    let is_local = |i: usize| m.syms[i].linkage == Linkage::Local;
    let mut order: Vec<usize> = (0..m.syms.len()).collect();
    order.sort_by_key(|&i| !is_local(i));
    let first_global = content as u32 + order.iter().filter(|&&i| is_local(i)).count() as u32;
    for (n, &i) in order.iter().enumerate() {
        index[i] = (content + n) as u64;
        let (sec, off, size, ty) = defs[i].unwrap_or((0, 0, 0, if m.syms[i].tls { 6 } else { 0 }));
        symtab.extend_from_slice(&(strtab.len() as u32).to_le_bytes());
        symtab.push(match m.syms[i].linkage {
            Linkage::Local => 0,
            Linkage::Import | Linkage::Export => 0x10,
            Linkage::Weak | Linkage::Shared | Linkage::WeakImport => 0x20,
        } | ty);
        symtab.push(0);
        symtab.extend_from_slice(&sec.to_le_bytes());
        symtab.extend_from_slice(&off.to_le_bytes());
        symtab.extend_from_slice(&size.to_le_bytes());
        strtab.extend_from_slice(m.syms[i].name.as_bytes());
        strtab.push(0);
    }

    let symtab_at = (content + secs.iter().filter(|s| !s.relocs.is_empty()).count()) as u32;
    for i in 0..content {
        if secs[i].relocs.is_empty() {
            continue;
        }
        let mut bytes = vec![];
        for &(off, sym, ty, addend) in &secs[i].relocs {
            bytes.extend_from_slice(&off.to_le_bytes());
            let s = if sym & SECTION != 0 { (sym & !SECTION) as u64 } else { index[sym as usize] };
            bytes.extend_from_slice(&(s << 32 | ty).to_le_bytes());
            bytes.extend_from_slice(&addend.to_le_bytes());
        }
        let name = format!(".rela{}", secs[i].name);
        secs.push(Section { name, ty: RELA, flags: INFO_LINK, align: 8, entsize: 24, link: symtab_at, info: i as u32, bytes, ..Default::default() });
    }
    secs.push(Section { name: ".symtab".into(), ty: SYMTAB, align: 8, entsize: 24, link: symtab_at + 1, info: first_global, bytes: symtab, ..Default::default() });
    secs.push(Section { name: ".strtab".into(), ty: STRTAB, align: 1, bytes: strtab, ..Default::default() });
    let mut names = vec![0u8];
    let mut name_at: Vec<u32> = vec![];
    secs.push(Section { name: ".shstrtab".into(), ty: STRTAB, align: 1, ..Default::default() });
    for s in &secs {
        name_at.push(if s.name.is_empty() { 0 } else { names.len() as u32 });
        names.extend_from_slice(s.name.as_bytes());
        names.push(0);
    }
    secs.last_mut().unwrap().bytes = names;

    let mut out = vec![0u8; 64];
    let mut offsets = vec![];
    for s in &secs {
        out.resize(out.len().next_multiple_of(s.align.max(1) as usize), 0);
        offsets.push(out.len() as u64);
        out.extend_from_slice(&s.bytes);
    }
    out.resize(out.len().next_multiple_of(8), 0);
    let shoff = out.len() as u64;
    for ((s, &off), &name) in secs.iter().zip(&offsets).zip(&name_at) {
        out.extend_from_slice(&name.to_le_bytes());
        out.extend_from_slice(&s.ty.to_le_bytes());
        for v in [s.flags, 0, if s.ty == 0 { 0 } else { off }, s.bytes.len() as u64] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&s.link.to_le_bytes());
        out.extend_from_slice(&s.info.to_le_bytes());
        out.extend_from_slice(&s.align.to_le_bytes());
        out.extend_from_slice(&s.entsize.to_le_bytes());
    }
    out[..20].copy_from_slice(&[0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 62, 0]);
    if m.data.iter().any(|d| d.retain) {
        out[7] = 3; // uses a GNU extension
    }
    out[20] = 1;
    out[40..48].copy_from_slice(&shoff.to_le_bytes());
    out[52..54].copy_from_slice(&64u16.to_le_bytes());
    out[58..60].copy_from_slice(&64u16.to_le_bytes());
    out[60..62].copy_from_slice(&(secs.len() as u16).to_le_bytes());
    out[62..64].copy_from_slice(&(secs.len() as u16 - 1).to_le_bytes());
    out
}
