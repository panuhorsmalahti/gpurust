//! Minimal x86-64 COFF object writer.
use std::collections::BTreeMap;

use crate::{codeview, gmir::*, module::*};

const TEXT: u32 = 0x6050_0020; // code, execute, read, align 16
const RDATA: u32 = 0x4000_0040;
const DATA: u32 = 0xC000_0040;
const COMDAT: u32 = 0x1000;
const NRELOC_OVFL: u32 = 0x0100_0000;
const REL32: u16 = 4;
const ADDR64: u16 = 1;
const ADDR32NB: u16 = 3; // relative to the start of the program in memory
const SECREL: u16 = 11;
const SECTION: u16 = 10;
const DEBUG: u32 = 0x4200_0040;

#[derive(Copy, Clone)]
enum Target {
    Symbol(u32),
    /// The start of a section, by index.
    Start(usize),
}
use Target::*;

#[derive(Default)]
struct Section {
    name: String,
    flags: u32,
    /// The section that this one is kept or left out with.
    owner: Option<usize>,
    align: u32,
    bytes: Vec<u8>,
    relocs: Vec<(u32, Target, u16)>,
    /// Another object may have the same section.
    any: bool,
}

pub fn write(m: &Module, code: &Code) -> Vec<u8> {
    let mut secs: Vec<Section> = vec![];
    // Where each defined symbol lives: (1-based section, offset, is function).
    let mut defs: Vec<Option<(i16, u32, bool)>> = vec![None; m.syms.len()];
    // The linker can only leave out whole COMDAT sections, so every item gets its own. Units with
    // too many for the format share sections instead.
    let split = m.funcs.len() + m.data.len() < 20_000;
    let comdat = if split { COMDAT } else { 0 };
    let starts = code.func_offsets();
    let ends = starts.iter().skip(1).copied().chain([code.bytes.len() as u32]);
    let mut relocs = code.relocs.iter().peekable();
    let (mut text, mut shared) = (vec![], None);
    for (i, (&start, end)) in starts.iter().zip(ends).enumerate() {
        let custom = m.func_section[i].clone();
        let index = match shared {
            Some(s) if custom.is_none() => s,
            _ => {
                if !split && custom.is_none() {
                    shared = Some(secs.len());
                }
                secs.push(Section { name: custom.unwrap_or(".text".into()), flags: TEXT | comdat, align: 16, ..Default::default() });
                secs.len() - 1
            }
        };
        let s = &mut secs[index];
        let align = m.func_align[i].max(16);
        s.align = s.align.max(align);
        let at = s.bytes.len().next_multiple_of(align as usize);
        s.bytes.resize(at, 0xCC);
        s.bytes.extend_from_slice(&code.bytes[start as usize..end as usize]);
        defs[m.func_syms[i] as usize] = Some((index as i16 + 1, at as u32, true));
        text.push((index, at as u32));
        // Relocations are ordered by offset, like the functions.
        while let Some(r) = relocs.next_if(|r| r.off < end) {
            s.relocs.push((at as u32 + r.off - start, Symbol(r.sym), if r.kind == REL_SECREL { SECREL } else { REL32 }));
        }
    }
    debug_assert!(relocs.next().is_none());
    unwind_tables(m, code, &text, split, &mut secs);
    if m.debug.as_ref().is_some_and(|d| !d.lines.is_empty()) {
        let codeview::CodeView { shared, symbols, functions, types } = codeview::codeview(m, code);
        if !types.is_empty() {
            secs.push(Section { name: ".debug$T".into(), flags: DEBUG, align: 1, bytes: types, ..Default::default() });
        }
        let mut last = secs.len();
        secs.push(Section { name: ".debug$S".into(), flags: DEBUG, align: 1, bytes: shared, relocs: symbols.iter().flat_map(|&(p, s)| [(p, Symbol(s), SECREL), (p + 4, Symbol(s), SECTION)]).collect(), ..Default::default() });
        for (i, bytes, places) in functions {
            let (sec, at) = text[i];
            if split {
                last = secs.len();
                secs.push(Section { name: ".debug$S".into(), flags: DEBUG | COMDAT, owner: Some(sec), align: 1, bytes: vec![4, 0, 0, 0], ..Default::default() });
            }
            let s = &mut secs[last];
            let start = s.bytes.len() as u32;
            s.bytes.extend(bytes);
            for p in places {
                let (p, at) = (start + p.at, at + p.by);
                s.bytes[p as usize..p as usize + 4].copy_from_slice(&at.to_le_bytes());
                s.relocs.extend([(p, Start(sec), SECREL), (p + 4, Start(sec), SECTION)]);
            }
        }
    }
    let mut by_name: BTreeMap<(String, bool, Option<u32>), usize> = BTreeMap::new();
    for d in &m.data {
        let name = d.section.clone().unwrap_or(if m.syms[d.sym as usize].tls { ".tls$" } else if d.writable { ".data" } else { ".rdata" }.into());
        let writable = d.writable || m.syms[d.sym as usize].tls;
        let linkage = m.syms[d.sym as usize].linkage;
        let own = (split || linkage == Linkage::Shared) && d.section.is_none() && !d.retain && (!d.relocs.is_empty() || linkage != Linkage::Local);
        let i = *by_name.entry((name.clone(), writable, own.then_some(d.sym))).or_insert_with(|| {
            let flags = if writable { DATA } else { RDATA } | if own { COMDAT } else { 0 };
            secs.push(Section { name, flags, any: linkage == Linkage::Shared, align: 1, ..Default::default() });
            secs.len() - 1
        });
        let s = &mut secs[i];
        s.align = s.align.max(d.align);
        let at = s.bytes.len().next_multiple_of(d.align.max(1) as usize);
        s.bytes.resize(at, 0);
        s.bytes.extend_from_slice(&d.bytes);
        s.relocs.extend(d.relocs.iter().map(|&(o, t)| (at as u32 + o, Symbol(t), ADDR64)));
        for &(o, t) in &d.relative {
            // Only the lower half, relative to its own end. The upper half stays zero, as with LLVM.
            s.bytes[at + o as usize..][..4].copy_from_slice(&(o + 4).to_le_bytes());
            s.relocs.push((at as u32 + o, Symbol(t), REL32));
        }
        for &s in d.aliases.iter().chain([&d.sym]) {
            defs[s as usize] = Some((i as i16 + 1, at as u32, false));
        }
    }

    for &(a, s) in &m.aliases {
        defs[a as usize] = defs[s as usize];
    }

    let mut strtab: Vec<u8> = vec![0; 4];
    let mut intern = |n: &str| {
        let o = strtab.len() as u32;
        strtab.extend_from_slice(n.as_bytes());
        strtab.push(0);
        o
    };

    // A weak symbol takes three entries: its default, the symbol itself, and a record linking the two.
    let weak = |s: &crate::module::Symbol| matches!(s.linkage, Linkage::Weak | Linkage::WeakImport);
    let mut index = vec![];
    // Each section has a symbol with a record that describes it. They come first.
    let mut count = 2 * secs.len() as u32;
    for s in &m.syms {
        index.push(count + weak(s) as u32);
        count += if weak(s) { 3 } else { 1 };
    }

    let mut out = vec![];
    let hdr_len = 20 + 40 * secs.len();
    let mut pos = hdr_len;
    let mut headers = vec![];
    for s in &secs {
        let nrel = s.relocs.len() + (s.relocs.len() > 0xfffe) as usize;
        let mut h = [0u8; 40];
        if s.name.len() <= 8 {
            h[..s.name.len()].copy_from_slice(s.name.as_bytes());
        } else {
            let t = format!("/{}", intern(&s.name));
            h[..t.len()].copy_from_slice(t.as_bytes());
        }
        let raw = pos;
        let rel = raw + s.bytes.len();
        pos = rel + 10 * nrel;
        let ovfl = s.relocs.len() > 0xfffe;
        // Object files can request at most 8192-byte alignment.
        let align = ((s.align.min(8192).trailing_zeros() + 1) << 20) | if ovfl { NRELOC_OVFL } else { 0 };
        h[16..20].copy_from_slice(&(s.bytes.len() as u32).to_le_bytes());
        h[20..24].copy_from_slice(&(if s.bytes.is_empty() { 0 } else { raw as u32 }).to_le_bytes());
        h[24..28].copy_from_slice(&(if nrel == 0 { 0 } else { rel as u32 }).to_le_bytes());
        h[32..34].copy_from_slice(&(if ovfl { 0xffff } else { nrel as u16 }).to_le_bytes());
        h[36..40].copy_from_slice(&((s.flags & !0x00F0_0000) | align).to_le_bytes());
        headers.push(h);
    }

    out.extend_from_slice(&0x8664u16.to_le_bytes());
    out.extend_from_slice(&(secs.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // timestamp: zero for reproducible output
    out.extend_from_slice(&(pos as u32).to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for h in &headers {
        out.extend_from_slice(h);
    }
    for s in &secs {
        out.extend_from_slice(&s.bytes);
        if s.relocs.len() > 0xfffe {
            out.extend_from_slice(&(s.relocs.len() as u32 + 1).to_le_bytes());
            out.extend_from_slice(&[0; 6]);
        }
        for &(o, sym, ty) in &s.relocs {
            out.extend_from_slice(&o.to_le_bytes());
            let at = match sym {
                Symbol(s) => index[s as usize],
                Start(i) => 2 * i as u32,
            };
            out.extend_from_slice(&at.to_le_bytes());
            out.extend_from_slice(&ty.to_le_bytes());
        }
    }
    let mut entry = |out: &mut Vec<u8>, name: &str, (sec, off, func): (i16, u32, bool), class: u8, aux: u8| {
        if name.len() <= 8 {
            let mut n = [0u8; 8];
            n[..name.len()].copy_from_slice(name.as_bytes());
            out.extend_from_slice(&n);
        } else {
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&intern(name).to_le_bytes());
        }
        out.extend_from_slice(&off.to_le_bytes());
        out.extend_from_slice(&sec.to_le_bytes());
        out.extend_from_slice(&(if func { 0x20u16 } else { 0 }).to_le_bytes());
        out.extend_from_slice(&[class, aux]);
    };
    for (i, s) in secs.iter().enumerate() {
        entry(&mut out, &s.name, (i as i16 + 1, 0, false), 3, 1);
        out.extend_from_slice(&(s.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(s.relocs.len().min(0xffff) as u16).to_le_bytes());
        out.extend_from_slice(&[0; 6]); // line numbers, checksum
        out.extend_from_slice(&(s.owner.map_or(0, |o| o + 1) as u16).to_le_bytes());
        // Associative, any one of them, no duplicates
        let selection = if s.owner.is_some() { 5 } else if s.any { 2 } else { (s.flags & COMDAT != 0) as u8 };
        out.extend_from_slice(&[selection, 0, 0, 0]);
    }
    for ((s, d), &i) in m.syms.iter().zip(&defs).zip(&index) {
        if weak(s) {
            // Without a definition the default is the absolute address zero.
            entry(&mut out, &format!(".weak.{}.default.{}", s.name, m.unit), d.unwrap_or((-1, 0, false)), 2, 0);
            entry(&mut out, &s.name, (0, 0, false), 105, 1);
            out.extend_from_slice(&(i - 1).to_le_bytes());
            out.extend_from_slice(&3u32.to_le_bytes()); // search for the symbol, then use the default
            out.extend_from_slice(&[0; 10]);
        } else {
            entry(&mut out, &s.name, d.unwrap_or((0, 0, false)), if d.is_some() && s.linkage == Linkage::Local { 3 } else { 2 }, 0);
        }
    }
    let n = strtab.len() as u32;
    strtab[..4].copy_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&strtab);
    out
}

/// Adds the tables that let Windows walk through the code. `text` has the section and the offset of
/// each function.
fn unwind_tables(m: &Module, code: &Code, text: &[(usize, u32)], split: bool, secs: &mut Vec<Section>) {
    let table = |name: &str, owner| {
        Section { name: name.into(), flags: RDATA | if split { COMDAT } else { 0 }, owner: split.then_some(owner), align: 4, ..Default::default() }
    };
    // All functions start with `push rbp; mov rbp, rsp`, which is enough to undo the frame, except for
    // the registers saved right below rbp. Offsets to those count from 64 bytes further down.
    let describe = |regs: u32| {
        if regs == 0 {
            return vec![1, 4, 2, 5, 4, 0x03, 1, 0x50];
        }
        let mut b = vec![1, 4, 2 * regs as u8 + 3, 0x45];
        for i in 0..regs as u8 {
            b.extend_from_slice(&[4, [3, 6, 7, 12, 13, 14, 15][i as usize] << 4 | 4, 7 - i, 0]);
        }
        b.extend_from_slice(&[4, 0x03, 4, 0x72, 1, 0x50, 0, 0]);
        b
    };
    // Functions without landing pads share a description for each number of registers.
    let plain = secs.len();
    let (mut bytes, mut plain_at) = (vec![], vec![]);
    for regs in 0..=7 {
        plain_at.push(bytes.len() as u32);
        bytes.extend(describe(regs));
    }
    secs.push(Section { name: ".xdata".into(), flags: RDATA, align: 4, bytes, ..Default::default() });
    let (mut pdata, mut xdata) = (usize::MAX, usize::MAX);
    let mut calls = m.calls.iter().peekable();
    let offset = |op: u32| code.op_offsets.get(op as usize).copied().unwrap_or(code.bytes.len() as u32);
    for (i, f) in m.funcs.iter().enumerate() {
        let (sec, at) = text[i];
        let (first, last) = (f.op_start, f.op_start + f.op_count);
        let split_at = m.funclets[i].min(last);
        let local = |o: u32| at + o - offset(first);
        if split || i == 0 {
            pdata = secs.len();
            secs.push(table(".pdata", sec));
            xdata = usize::MAX;
        }
        for (from, to) in [(first, split_at), (split_at, last)] {
            if from == to {
                continue;
            }
            let funclet = from == m.funclets[i];
            let mut scopes: Vec<(u32, u32, CallSite)> = vec![];
            let mut previous = None;
            while let Some(c) = calls.next_if(|c| c.op < to) {
                let key = (c.pad != u32::MAX).then_some(c.pad);
                // A call is identified by its return address, which is past its first byte and at
                // most at the start of the next record.
                let (begin, end) = (local(offset(c.op)) + 1, local(offset(c.op + 1)) + 1);
                match scopes.last_mut() {
                    Some(s) if key.is_some() && previous == key => s.1 = end,
                    _ if key.is_some() => scopes.push((begin, end, *c)),
                    _ => {}
                }
                previous = key;
            }
            let (info, info_at) = if !funclet && scopes.is_empty() {
                (plain, plain_at[code.funcs[i].regs as usize])
            } else {
                if xdata == usize::MAX {
                    xdata = secs.len();
                    secs.push(table(".xdata", sec));
                }
                let x = &mut secs[xdata];
                let at = x.bytes.len() as u32;
                let flags = if scopes.is_empty() { 0 } else { 3 << 3 }; // has an exception and a termination handler
                if funclet {
                    // push rbp; push rbx; sub rsp, area
                    x.bytes.extend_from_slice(&[1 | flags, 9, 5, 0, 9, 0x11]);
                    x.bytes.extend_from_slice(&f.funclet_area().to_le_bytes());
                    x.bytes.extend_from_slice(&[2, 0x30, 1, 0x50, 0, 0]);
                } else {
                    x.bytes.extend(describe(code.funcs[i].regs));
                    x.bytes[at as usize] |= flags;
                }
                let address = |x: &mut Section, t: Target, v: u32| {
                    x.relocs.push((x.bytes.len() as u32, t, ADDR32NB));
                    x.bytes.extend_from_slice(&v.to_le_bytes());
                };
                if !scopes.is_empty() {
                    address(x, Symbol(m.personality.unwrap()), 0);
                    x.bytes.extend_from_slice(&(scopes.len() as u32).to_le_bytes());
                }
                for (begin, end, c) in scopes {
                    address(x, Start(sec), begin);
                    address(x, Start(sec), end);
                    let pad = local(offset(c.pad));
                    let (catch, terminate) = m.filters.unwrap();
                    match c.action {
                        PadAction::Cleanup => {
                            address(x, Start(sec), pad);
                            x.bytes.extend_from_slice(&[0; 4]);
                        }
                        PadAction::Catch | PadAction::Terminate => {
                            address(x, Symbol(if c.action == PadAction::Catch { catch } else { terminate }), 0);
                            address(x, Start(sec), pad);
                        }
                    }
                }
                (xdata, at)
            };
            let p = &mut secs[pdata];
            for (t, v) in [(Start(sec), local(offset(from))), (Start(sec), local(offset(to))), (Start(info), info_at)] {
                p.relocs.push((p.bytes.len() as u32, t, ADDR32NB));
                p.bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
}
