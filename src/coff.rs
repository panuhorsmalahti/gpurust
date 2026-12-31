//! Minimal x86-64 COFF object writer.
use std::collections::BTreeMap;

use crate::gmir::*;

const TEXT: u32 = 0x6050_0020; // code, execute, read, align 16
const RDATA: u32 = 0x4000_0040;
const DATA: u32 = 0xC000_0040;
const NRELOC_OVFL: u32 = 0x0100_0000;
const REL32: u16 = 4;
const ADDR64: u16 = 1;
const SECREL: u16 = 11;

struct Section {
    name: String,
    flags: u32,
    align: u32,
    bytes: Vec<u8>,
    relocs: Vec<(u32, u32, u16)>,
}

pub fn write(m: &Module, code: &Code) -> Vec<u8> {
    let mut secs = vec![Section {
        name: ".text".into(),
        flags: TEXT,
        align: 16,
        bytes: code.bytes.clone(),
        relocs: code.relocs.iter().map(|r| (r.off, r.sym, if r.kind == REL_SECREL { SECREL } else { REL32 })).collect(),
    }];
    // Where each defined symbol lives: (1-based section, offset, is function).
    let mut defs: Vec<Option<(i16, u32, bool)>> = vec![None; m.syms.len()];
    for (&s, &o) in m.func_syms.iter().zip(&code.func_offsets) {
        defs[s as usize] = Some((1, o, true));
    }
    let mut by_name: BTreeMap<(String, bool), usize> = BTreeMap::new();
    for d in &m.data {
        let name = d.section.clone().unwrap_or(if m.syms[d.sym as usize].tls { ".tls$" } else if d.writable { ".data" } else { ".rdata" }.into());
        let writable = d.writable || m.syms[d.sym as usize].tls;
        let i = *by_name.entry((name.clone(), writable)).or_insert_with(|| {
            let flags = if writable { DATA } else { RDATA };
            secs.push(Section { name, flags, align: 1, bytes: vec![], relocs: vec![] });
            secs.len() - 1
        });
        let s = &mut secs[i];
        s.align = s.align.max(d.align);
        let at = s.bytes.len().next_multiple_of(d.align.max(1) as usize);
        s.bytes.resize(at, 0);
        s.bytes.extend_from_slice(&d.bytes);
        s.relocs.extend(d.relocs.iter().map(|&(o, t)| (at as u32 + o, t, ADDR64)));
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
    let weak = |s: &Symbol| matches!(s.linkage, Linkage::Weak | Linkage::WeakImport);
    let mut index = vec![];
    let mut count = 0u32;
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
            out.extend_from_slice(&index[sym as usize].to_le_bytes());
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
