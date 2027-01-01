//! Builds the tables that let the unwinder walk through generated code on Linux: `.eh_frame`,
//! which says how to undo each frame, and the exception tables listing landing pads.
use crate::{gmir::*, module::*};

#[derive(Copy, Clone)]
pub enum Target {
    Func(usize),
    /// Offset into the exception tables.
    Lsda(u32),
    /// Pointer to the personality routine.
    Personality,
}

pub struct Tables {
    pub frame: Vec<u8>,
    /// 32-bit PC-relative fields in `frame`.
    pub frame_relocs: Vec<(u32, Target)>,
    pub lsda: Vec<u8>,
}

pub fn uleb(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// Finishes the CIE or FDE starting at `at`: pads it and fills in its length.
fn close(out: &mut Vec<u8>, at: usize) {
    out.resize(at + (out.len() - at).next_multiple_of(8), 0); // DW_CFA_nop
    let n = (out.len() - at - 4) as u32;
    out[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

const PCREL_SDATA4: u8 = 0x1b;
const INDIRECT: u8 = 0x80;

fn cie(t: &mut Tables, personality: bool) -> usize {
    let (at, f) = (t.frame.len(), &mut t.frame);
    f.extend_from_slice(&[0; 8]); // length, id
    f.push(1); // version
    f.extend_from_slice(if personality { b"zPLR\0" } else { b"zR\0" });
    f.extend_from_slice(&[1, 0x78, 16]); // code alignment 1, data alignment -8, return address
    if personality {
        f.extend_from_slice(&[7, INDIRECT | PCREL_SDATA4]);
        t.frame_relocs.push((f.len() as u32, Target::Personality));
        f.extend_from_slice(&[0, 0, 0, 0, PCREL_SDATA4, PCREL_SDATA4]);
    } else {
        f.extend_from_slice(&[1, PCREL_SDATA4]);
    }
    f.extend_from_slice(&[0x0c, 7, 8, 0x90, 1]); // CFA = rsp + 8, return address at CFA - 8
    close(f, at);
    at
}

pub fn tables(m: &Module, code: &Code) -> Tables {
    let mut t = Tables { frame: vec![], frame_relocs: vec![], lsda: vec![] };
    let mut cies = [None; 2];
    let mut calls = m.calls.iter().peekable();
    let offset = |op: u32| code.op_offsets.get(op as usize).copied().unwrap_or(code.bytes.len() as u32);
    for (i, func) in m.funcs.iter().enumerate() {
        let start = offset(func.op_start);
        let end = offset(func.op_start + func.op_count);
        let mut sites = vec![];
        while let Some(c) = calls.next_if(|c| c.op < func.op_start + func.op_count) {
            sites.push(c);
        }

        // Without a table the unwinder passes straight through. With one, every call that may
        // unwind needs an entry: Rust's personality routine aborts at calls it cannot find.
        let lsda = sites.iter().any(|c| c.pad != u32::MAX).then(|| {
            let mut table = vec![];
            for c in &sites {
                let at = offset(c.op);
                uleb(&mut table, at - start);
                uleb(&mut table, offset(c.op + 1) - at);
                uleb(&mut table, if c.pad == u32::MAX { 0 } else { offset(c.pad) - start });
                // One plus the offset of the action below.
                uleb(&mut table, match c.action {
                    PadAction::Cleanup => 0,
                    PadAction::Catch => 1,
                    PadAction::Terminate => 3,
                });
            }
            t.lsda.resize(t.lsda.len().next_multiple_of(4), 0);
            let at = t.lsda.len() as u32;
            t.lsda.extend_from_slice(&[0xff, 0xff, 1]); // pads relative to the function, no types, uleb128
            uleb(&mut t.lsda, table.len() as u32);
            t.lsda.extend(table);
            t.lsda.extend_from_slice(&[1, 0, 0x7f, 0]); // actions: catch (type 1), filter (type -1)
            at
        });

        let kind = lsda.is_some() as usize;
        let cie = match cies[kind] {
            Some(c) => c,
            None => *cies[kind].insert(cie(&mut t, lsda.is_some())),
        };
        let (at, f) = (t.frame.len(), &mut t.frame);
        f.extend_from_slice(&[0; 4]);
        f.extend_from_slice(&((at + 4 - cie) as u32).to_le_bytes());
        t.frame_relocs.push((f.len() as u32, Target::Func(i)));
        f.extend_from_slice(&[0; 4]);
        f.extend_from_slice(&(end - start).to_le_bytes());
        if let Some(l) = lsda {
            f.push(4);
            t.frame_relocs.push((f.len() as u32, Target::Lsda(l)));
            f.extend_from_slice(&[0; 4]);
        } else {
            f.push(0);
        }
        // Every function starts with `push rbp` (1 byte) and `mov rbp, rsp` (3 bytes).
        f.extend_from_slice(&[0x41, 0x0e, 16, 0x86, 2, 0x43, 0x0d, 6]);
        // Then it saves the registers that it uses, right below rbp.
        for i in 0..code.funcs[i].regs as u8 {
            f.extend_from_slice(&[0x80 | [3, 12, 13, 14, 15][i as usize], 3 + i]);
        }
        close(f, at);
    }
    t
}
