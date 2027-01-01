//! Optimizations on GMIR, for builds that ask for them. They run after monomorphization, when all
//! calls through traits are resolved. Each pass looks at one function, and inlining also at finished
//! callees, so that this can move to the GPU.
use rustc_data_structures::fx::{FxHashMap, FxHashSet};

use crate::{gmir::*, module::*};

/// Functions with more records than this are not inlined.
const SMALL: usize = 40;
/// Functions stop growing at this size.
const LARGE: usize = 4000;
/// Larger copies are not split.
const MAX_SPLIT: u32 = 128;

/// A record and what other tables say about it. Jump targets and slots count from the start of the
/// function.
#[derive(Copy, Clone)]
struct Rec {
    o: Op,
    /// Index into the line table.
    line: u32,
    /// Landing pad, if it is in the table of calls.
    call: Option<(u32, PadAction)>,
    /// The statement it belongs to, as the scope of its slots.
    scope: u32,
}

#[derive(Clone)]
struct Body {
    recs: Vec<Rec>,
    /// While here, `scope` is just a number that slots of a statement have in common.
    slots: Vec<Local>,
    out_area: u32,
    funclet: u32,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum Field { Dst, A, B, C }
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum How {
    Read,
    Write,
    /// Takes the address, or otherwise depends on where the slot is.
    Opaque,
}

/// The slots that a record refers to, and how many bytes of them.
fn refs(o: &Op) -> ([(Field, u32, How); 4], usize) {
    use Field::*;
    use How::*;
    let mut v = [(Dst, 0, Read); 4];
    let mut n = 0;
    let mut add = |f, w, h| { v[n] = (f, w, h); n += 1; };
    let w = o.w as u32;
    let imm = o.f & F_BIMM != 0;
    match o.op {
        op::NOP | op::FUNC | op::RET | op::CALL | op::JMP | op::TRAP | op::FENCE | op::PAUSE | op::SETAL | op::FUNCLET
        | op::FUNCRET | op::THUNK => {}
        op::CONST => add(Dst, w, Write),
        op::COPY => { add(A, o.c, Read); add(Dst, o.c, Write) }
        op::LOAD => { add(A, 8, Read); add(Dst, o.c, Write) }
        op::STORE => { add(A, 8, Read); if !imm { add(B, o.c, Read) } }
        op::LEA => { if o.f & F_STACK == 0 { add(A, 0, Opaque) } add(Dst, 8, Write) }
        op::SYMADDR => { if o.cc == access::SECREL { add(A, 4, Read) } add(Dst, 8, Write) }
        op::BIN | op::CMP | op::OVF => {
            add(A, w, Read);
            if !imm { add(B, w, Read) }
            add(Dst, if o.op == op::CMP { 1 } else { w }, Write);
            if o.op == op::OVF { add(C, 1, Write) }
        }
        op::UN => { add(A, w, Read); add(Dst, if matches!(o.cc, un::CLZ | un::CTZ | un::POPCNT) && w <= 8 { 4 } else { w }, Write) }
        op::EXT => { add(A, w, Read); add(Dst, o.cc as u32, Write) }
        op::SELECT => { add(A, w, Read); add(B, w, Read); add(C, 1, Read); add(Dst, w, Write) }
        op::BRZ | op::BRNZ | op::BREQ => add(A, w, Read),
        op::ARG | op::RETSET => if !imm { add(A, w, Read) },
        op::PARAM | op::RETGET => add(Dst, w, Write),
        op::CALLP => add(A, 8, Read),
        op::TAIL => if o.cc != 0 { add(A, 8, Read) },
        op::FBIN => { add(A, w, Read); add(B, w, Read); add(Dst, w, Write) }
        op::FCMP => { add(A, w, Read); add(B, w, Read); add(Dst, 1, Write) }
        op::FSQRT => { add(A, w, Read); add(Dst, w, Write) }
        op::I2F | op::F2I | op::F2F => { add(A, w, Read); add(Dst, o.cc as u32, Write) }
        op::XCHG | op::XADD | op::RMW => { add(A, 8, Read); add(B, w, Read); add(Dst, w, Write) }
        op::CAS => { add(A, 8, Read); add(B, w, Read); add(C, w, Read); add(Dst, w, Write) }
        op::SAVE => add(Dst, 0, Opaque),
        _ => {
            add(A, 0, Opaque);
            add(B, 0, Opaque);
            add(Dst, 0, Opaque);
            if (o.imm >> vec::HASC | o.imm >> vec::LENS) & 1 != 0 { add(C, 0, Opaque) }
        }
    }
    (v, n)
}

fn get(o: &Op, f: Field) -> S {
    match f { Field::Dst => (o.dst, o.doff), Field::A => (o.a, o.aoff), Field::B => (o.b, o.boff), Field::C => (o.c, 0) }
}
fn set(o: &mut Op, f: Field, s: S) {
    match f {
        Field::Dst => (o.dst, o.doff) = s,
        Field::A => (o.a, o.aoff) = s,
        Field::B => (o.b, o.boff) = s,
        Field::C => { debug_assert_eq!(s.1, 0); o.c = s.0 }
    }
}
type S = (u32, u32);

fn is_branch(o: &Op) -> bool { matches!(o.op, op::JMP | op::BRZ | op::BRNZ | op::BREQ) }
fn ends_block(o: &Op) -> bool { matches!(o.op, op::JMP | op::RET | op::TRAP | op::TAIL | op::FUNCRET | op::THUNK) }
fn scalar(w: u32) -> bool { matches!(w, 1 | 2 | 4 | 8) }
/// Whether a record does nothing but compute a value.
fn pure(o: &Op) -> bool {
    match o.op {
        op::BIN => !matches!(o.cc, bin::DIV | bin::REM),
        op::CONST | op::COPY | op::LEA | op::SYMADDR | op::CMP | op::OVF | op::UN | op::EXT | op::SELECT | op::FBIN | op::FCMP
        | op::FSQRT | op::I2F | op::F2I | op::F2F => true,
        op::LOAD => o.cc == 0,
        _ => false,
    }
}
fn extend(v: i64, w: u32, signed: bool) -> i64 {
    let up = 64 - 8 * w.min(8);
    if signed { v << up >> up } else { ((v as u64) << up >> up) as i64 }
}

pub fn run(m: &mut Module) {
    let mut bodies = take_apart(m);
    let by_sym: FxHashMap<u32, usize> = m.func_syms.iter().enumerate()
        .filter(|&(_, s)| matches!(m.syms[*s as usize].linkage, Linkage::Local | Linkage::Export)).map(|(i, s)| (*s, i)).collect();
    // Callees come before their callers, except in cycles.
    let n = bodies.len();
    let mut state = vec![0u8; n];
    let mut stack = vec![];
    for root in 0..n {
        stack.push(root);
        while let Some(&f) = stack.last() {
            if state[f] == 0 {
                state[f] = 1;
                let callees = bodies[f].recs.iter().filter(|r| r.o.op == op::CALL).filter_map(|r| by_sym.get(&r.o.c));
                stack.extend(callees.filter(|c| state[**c] == 0));
                continue;
            }
            stack.pop();
            if state[f] == 1 {
                let mut b = std::mem::replace(&mut bodies[f], Body { recs: vec![], slots: vec![], out_area: 0, funclet: u32::MAX });
                inline(&mut b, |sym| {
                    let g = *by_sym.get(&sym)?;
                    (state[g] == 2).then(|| &bodies[g])
                });
                optimize(&mut b);
                bodies[f] = b;
                let fits = m.funcs[f].regs > 0 && !m.no_inline[f] && inlinable(&bodies[f]);
                state[f] = if fits { 2 } else { 3 };
            }
        }
    }
    put_together(m, bodies);
}

// --- between the module and separate functions ---

fn take_apart(m: &Module) -> Vec<Body> {
    let mut calls = m.calls.iter().peekable();
    let (mut line, mut scope) = (0, 0);
    let no_lines = vec![];
    let lines = m.debug.as_ref().map_or(&no_lines, |d| &d.lines);
    m.funcs.iter().enumerate().map(|(i, f)| {
        let at = f.op_start;
        let mut current = u32::MAX;
        let mut statement = 0;
        let recs = (at..at + f.op_count).map(|k| {
            let mut o = m.ops[k as usize];
            if is_branch(&o) { o.c -= at }
            if o.op == op::THUNK { o.a -= at; o.c -= at }
            // Instructions with one input have no slot for the other.
            if o.op == op::VEC && o.b < f.local_start { (o.b, o.boff) = (o.a, o.aoff) }
            let (r, n) = refs(&o);
            for &(field, ..) in &r[..n] {
                let (s, off) = get(&o, field);
                set(&mut o, field, (s - f.local_start, off));
            }
            while lines.get(line).is_some_and(|l| l.op <= k) { current = line as u32; line += 1; }
            while m.statements.get(scope).is_some_and(|s| s.0 <= k) { statement = m.statements[scope].1; scope += 1; }
            let call = calls.next_if(|c| c.op == k).map(|c| (if c.pad == u32::MAX { c.pad } else { c.pad - at }, c.action));
            Rec { o, line: current, call, scope: statement }
        }).collect();
        let slots = m.locals[f.local_start as usize..(f.local_start + f.local_count) as usize].to_vec();
        Body { recs, slots, out_area: f.out_area, funclet: if m.funclets[i] == u32::MAX { u32::MAX } else { m.funclets[i] - at } }
    }).collect()
}

fn put_together(m: &mut Module, bodies: Vec<Body>) {
    (m.ops, m.locals, m.calls) = (vec![], vec![], vec![]);
    let old = m.debug.as_mut().map(|d| std::mem::take(&mut d.lines));
    for (i, mut b) in bodies.into_iter().enumerate() {
        let (at, first) = (m.ops.len() as u32, m.locals.len() as u32);
        // Slots that share a scope become neighbours. Only used ones are left.
        let mut used = vec![false; b.slots.len() + 1];
        for r in &b.recs {
            let (r_, n) = refs(&r.o);
            for &(f, ..) in &r_[..n] {
                let s = get(&r.o, f).0 as usize;
                used[s] = true;
                // Slots that are now in use after their statement must not share memory with others.
                if b.slots[s].scope != r.scope { b.slots[s].scope = 0 }
            }
        }
        for s in 0..b.slots.len() {
            if b.slots.get(s + 1).is_some_and(|l| l.glued != 0) {
                if b.slots[s].scope != b.slots[s + 1].scope { (b.slots[s].scope, b.slots[s + 1].scope) = (0, 0) }
                (used[s], used[s + 1]) = (used[s] | used[s + 1], used[s] | used[s + 1])
            }
        }
        let mut order: Vec<usize> = (0..b.slots.len()).filter(|s| used[*s]).collect();
        order.sort_by_key(|s| b.slots[*s].scope);
        let mut map = vec![u32::MAX; b.slots.len()];
        let (mut group, mut start) = (0, 0);
        for s in order {
            let new = m.locals.len() as u32;
            map[s] = new;
            let mut l = b.slots[s];
            if l.scope != 0 && l.scope != group { (group, start) = (l.scope, new + 1) }
            l.scope = if l.scope == 0 { 0 } else { start };
            l.func = i as u32;
            m.locals.push(l);
        }
        for r in &mut b.recs { r.o.f &= !F_TARGET }
        for k in 0..b.recs.len() {
            let r = b.recs[k];
            let targets = match r.o.op {
                op::THUNK => [r.o.a, r.o.c, u32::MAX],
                _ if is_branch(&r.o) => [r.o.c, u32::MAX, u32::MAX],
                _ => [u32::MAX, u32::MAX, r.call.map_or(u32::MAX, |c| c.0)],
            };
            for t in targets {
                if let Some(t) = b.recs.get_mut(t as usize) { t.o.f |= F_TARGET }
            }
        }
        let mut line = u32::MAX;
        for (k, r) in b.recs.iter().enumerate() {
            let k = at + k as u32;
            let mut o = r.o;
            let (fields, n) = refs(&o);
            for &(f, ..) in &fields[..n] {
                let (s, off) = get(&o, f);
                set(&mut o, f, (map[s as usize], off));
            }
            if is_branch(&o) { o.c += at }
            if o.op == op::THUNK { o.a += at; o.c += at }
            if let Some((pad, action)) = r.call {
                m.calls.push(CallSite { op: k, pad: if pad == u32::MAX { pad } else { pad + at }, action });
            }
            if r.line != line && let (Some(old), Some(d)) = (&old, &mut m.debug) {
                line = r.line;
                if let Some(l) = old.get(line as usize) { d.lines.push(crate::debug::Line { op: k, ..*l }) }
            }
            m.ops.push(o);
        }
        let f = &mut m.funcs[i];
        (f.op_start, f.op_count) = (at, b.recs.len() as u32);
        (f.local_start, f.local_count) = (first, m.locals.len() as u32 - first);
        f.out_area = b.out_area;
        if b.funclet != u32::MAX { m.funclets[i] = at + b.funclet }
        // Inlining can make a frame so large that its prologue needs the stack probe of Windows.
        let bytes: u64 = m.locals[first as usize..].iter().map(|l| l.size as u64 + (1 << l.log_align)).sum::<u64>() + f.out_area as u64;
        if !m.linux && bytes >= 4000 {
            let probe = m.syms.iter().position(|s| s.name == "__chkstk").unwrap_or_else(|| {
                m.syms.push(Symbol { name: "__chkstk".into(), linkage: Linkage::Import, tls: false });
                m.syms.len() - 1
            });
            m.ops[at as usize].a = probe as u32;
        }
    }
}

// --- inlining ---

fn inlinable(b: &Body) -> bool {
    let size = b.recs.iter().filter(|r| !matches!(r.o.op, op::FUNC | op::PARAM | op::RET | op::RETSET | op::NOP)).count();
    size <= SMALL && b.funclet == u32::MAX
        && b.recs.iter().any(|r| r.o.op == op::RET)
        && b.recs.iter().all(|r| r.call.is_none_or(|c| c.0 == u32::MAX) && !matches!(r.o.op, op::SAVE | op::TAIL)
            && !(r.o.op == op::LEA && r.o.f & F_STACK != 0))
}

fn has_loop(b: &Body) -> bool {
    b.recs.iter().enumerate().any(|(i, r)| is_branch(&r.o) && r.o.c as usize <= i)
}

fn inline<'a>(b: &mut Body, callee: impl Fn(u32) -> Option<&'a Body>) {
    let old = std::mem::take(&mut b.recs);
    let mut out: Vec<Rec> = Vec::with_capacity(old.len());
    let mut at = vec![0u32; old.len() + 1];
    // Jumps of this function, whose targets are known only at the end.
    let mut pending = vec![];
    let mut k = 0;
    while k < old.len() {
        at[k] = out.len() as u32;
        let r = old[k];
        let site = (r.o.op == op::CALL && k < b.funclet as usize && out.len() < LARGE && !matches!(r.call, Some((_, PadAction::Catch))))
            .then(|| callee(r.o.c)).flatten();
        if let Some(c) = site && let Some((next, start)) = expand(b, &old, k, c, &mut out) {
            // Keep the targets of pads that came along.
            for (j, x) in out.iter().enumerate().skip(start) {
                if x.call.is_some_and(|c| c.0 != u32::MAX) { pending.push(j) }
            }
            while k < next { at[k] = at[k].max(out.len() as u32 * (at[k] == 0) as u32); k += 1 }
            continue;
        }
        if is_branch(&r.o) || r.o.op == op::THUNK || r.call.is_some_and(|c| c.0 != u32::MAX) { pending.push(out.len()) }
        out.push(r);
        k += 1;
    }
    at[old.len()] = out.len() as u32;
    for j in pending {
        let x = &mut out[j];
        if is_branch(&x.o) { x.o.c = at[x.o.c as usize] }
        if x.o.op == op::THUNK { (x.o.a, x.o.c) = (at[x.o.a as usize], at[x.o.c as usize]) }
        if let Some((pad, _)) = &mut x.call && *pad != u32::MAX { *pad = at[*pad as usize] }
    }
    if b.funclet != u32::MAX { b.funclet = at[b.funclet as usize] }
    b.recs = out;
}

/// Replaces the call at `old[k]`, whose arguments are at the end of `out`. Returns where to continue
/// in `old`, and where the new records start.
fn expand(b: &mut Body, old: &[Rec], k: usize, c: &Body, out: &mut Vec<Rec>) -> Option<(usize, usize)> {
    let site = old[k];
    let base = old[k].o.f & F_RSP;
    let first_arg = (0..k).rev().take_while(|&j| matches!(old[j].o.op, op::ARG | op::SETAL) && old[j + 1].o.f & F_TARGET == 0).last().unwrap_or(k);
    if site.o.f & F_TARGET != 0 && first_arg != k { return None }
    let args = &old[first_arg..k];
    let gets_end = (k + 1..old.len()).take_while(|&j| old[j].o.op == op::RETGET && old[j].o.f & F_TARGET == 0).last().map_or(k + 1, |j| j + 1);
    let gets = &old[k + 1..gets_end];
    let place = |o: &Op| if o.f & F_STACK != 0 { (2, o.c) } else { ((o.f & F_FLOAT != 0) as u32, o.cc as u32) };

    let with = |o: Op| Rec { o: Op { f: o.f | base, ..o }, line: site.line, call: None, scope: site.scope };
    let first_slot = b.slots.len() as u32;
    let mut new = vec![];
    for p in c.recs.iter().filter(|r| r.o.op == op::PARAM) {
        let (kind, n) = place(&p.o);
        let key = if kind == 2 { (2, n - 16) } else { (kind, n) };
        let arg = args.iter().rev().find(|a| a.o.op == op::ARG && place(&a.o) == key)?.o;
        let (pw, aw) = (p.o.w as u32, arg.w as u32);
        let o = Op { dst: p.o.dst + first_slot, doff: p.o.doff, a: arg.a, aoff: arg.aoff, ..Default::default() };
        new.push(with(if arg.f & F_BIMM != 0 {
            if !scalar(pw) { return None }
            Op { op: op::CONST, w: p.o.w, a: 0, aoff: 0, imm: extend(arg.imm, pw, false), ..o }
        } else if pw <= aw {
            Op { op: op::COPY, c: pw, ..o }
        } else if scalar(pw) && scalar(aw) && kind != 1 {
            Op { op: op::EXT, w: arg.w, cc: p.o.w, f: arg.f & F_SIGNED, ..o }
        } else {
            return None;
        }));
    }

    // Slots of a function without loops are in use for just this statement.
    let scope = if has_loop(c) { 0 } else { site.scope };
    b.slots.extend(c.slots.iter().map(|l| {
        // Flagged slots live through loops inside of a statement.
        Local { scope: if l.unused != 0 { 0 } else { scope }, unused: 0, width: if l.unused != 0 && scalar(l.size) { l.size as u8 } else { l.width }, ..*l }
    }));
    let mut results: Vec<((u32, u32), u32)> = vec![];
    for g in gets {
        let set = c.recs.iter().filter(|r| r.o.op == op::RETSET && place(&r.o) == place(&g.o)).map(|r| r.o.w as u32).max()?;
        if (set < g.o.w as u32) || c.recs.iter().any(|r| r.o.op == op::RETSET && place(&r.o) == place(&g.o) && r.o.w as u32 != set) { return None }
        b.slots.push(Local { size: set, scope: site.scope, log_align: set.next_power_of_two().trailing_zeros().min(4) as u8, width: if scalar(set) { set as u8 } else { 0 }, ..Default::default() });
        results.push((place(&g.o), b.slots.len() as u32 - 1));
    }

    // The arguments are not loaded into registers anymore.
    out.truncate(out.len() - args.len());
    let start = out.len();
    out.extend(new);
    let mut at = Vec::with_capacity(c.recs.len() + 1);
    let mut jumps = vec![];
    for (i, r) in c.recs.iter().enumerate() {
        at.push(out.len() as u32);
        let mut o = r.o;
        let (fields, n) = refs(&o);
        for &(f, ..) in &fields[..n] {
            let (s, off) = get(&o, f);
            set(&mut o, f, (s + first_slot, off));
        }
        o.f &= !F_TARGET;
        match o.op {
            op::FUNC | op::PARAM => continue,
            op::RETSET => {
                let Some(&(_, s)) = results.iter().find(|x| x.0 == place(&o)) else { continue };
                out.push(with(Op { op: op::COPY, dst: s, a: o.a, aoff: o.aoff, c: o.w as u32, ..Default::default() }));
            }
            op::RET => if i + 1 < c.recs.len() {
                jumps.push(out.len());
                out.push(with(Op { op: op::JMP, c: c.recs.len() as u32, ..Default::default() }));
            },
            _ => {
                if is_branch(&o) { jumps.push(out.len()) }
                let call = r.call.and(site.call);
                out.push(Rec { call, ..with(o) });
            }
        }
    }
    at.push(out.len() as u32);
    for j in jumps { out[j].o.c = at[out[j].o.c as usize] }
    for (g, &(_, s)) in gets.iter().zip(&results) {
        out.push(Rec { o: Op { op: op::COPY, f: base, dst: g.o.dst, doff: g.o.doff, a: s, c: g.o.w as u32, ..Default::default() }, ..*g });
    }
    b.out_area = b.out_area.max(c.out_area);
    Some((gets_end, start))
}

// --- within a function ---

fn optimize(b: &mut Body) {
    for s in 0..b.slots.len() {
        // Variables of a statement with loops: from here on, they count as variables of the function.
        if b.slots[s].unused != 0 {
            let l = &mut b.slots[s];
            (l.scope, l.unused) = (0, 0);
            if scalar(l.size) { l.width = l.size as u8 }
        }
    }
    join_pairs(b);
    for round in 0..4 {
        let mut changed = known_values(b);
        changed |= remove_dead(b);
        changed |= split_slots(b);
        changed |= forward_copies(b);
        changed |= remove_dead(b);
        compact(b);
        if !changed || round > 0 && b.recs.len() > LARGE { break }
    }
}

/// Makes one slot of pairs: `split_slots` takes them apart better. Where a record needs the second
/// part to be a slot of its own, they stay.
fn join_pairs(b: &mut Body) {
    let mut keep = vec![false; b.slots.len()];
    for r in &b.recs {
        let (fields, n) = refs(&r.o);
        for &(f, ..) in &fields[..n] { if f == Field::C { keep[r.o.c as usize] = true } }
    }
    let joined: Vec<bool> = (0..b.slots.len()).map(|s| b.slots[s].glued != 0 && !keep[s] && !keep[s - 1]).collect();
    for s in 1..b.slots.len() {
        if joined[s] {
            b.slots[s - 1].size += b.slots[s].size;
            b.slots[s - 1].width = 0;
            b.slots[s].glued = 0;
        }
    }
    for r in &mut b.recs {
        let (fields, n) = refs(&r.o);
        for &(f, ..) in &fields[..n] {
            let (s, off) = get(&r.o, f);
            if joined[s as usize] { let at = b.slots[s as usize - 1].size - b.slots[s as usize].size; set(&mut r.o, f, (s - 1, at + off)) }
        }
    }
}

/// Removes records that do nothing, and those that cannot be reached.
fn compact(b: &mut Body) {
    let n = b.recs.len();
    let mut reached = vec![false; n + 1];
    let mut todo = vec![0];
    if b.funclet != u32::MAX { todo.push(b.funclet as usize) }
    while let Some(mut i) = todo.pop() {
        while i < n && !reached[i] {
            reached[i] = true;
            let r = &b.recs[i];
            if let Some((pad, _)) = r.call && pad != u32::MAX { todo.push(pad as usize) }
            if is_branch(&r.o) { todo.push(r.o.c as usize) }
            if r.o.op == op::THUNK { todo.extend([r.o.a as usize, r.o.c as usize]) }
            if ends_block(&r.o) { break }
            i += 1;
        }
    }
    // Something must follow the last call, for the unwinder.
    let keep: Vec<bool> = (0..n).map(|i| reached[i] && b.recs[i].o.op != op::NOP || Some(i as u32) == Some(b.funclet)).collect();
    let mut at = vec![0u32; n + 1];
    let mut count = 0;
    for i in 0..n { at[i] = count; count += keep[i] as u32 }
    at[n] = count;
    let mut i = 0;
    b.recs.retain(|_| { i += 1; keep[i - 1] });
    for r in &mut b.recs {
        if is_branch(&r.o) { r.o.c = at[r.o.c as usize] }
        if r.o.op == op::THUNK { (r.o.a, r.o.c) = (at[r.o.a as usize], at[r.o.c as usize]) }
        if let Some((pad, _)) = &mut r.call && *pad != u32::MAX { *pad = at[*pad as usize] }
    }
    if b.funclet != u32::MAX { b.funclet = at[b.funclet as usize] }
}

#[derive(Copy, Clone, Default)]
struct Count { reads: u32, writes: u32, opaque: u32, writer: u32, odd: bool }

/// Whether a reference to a slot reaches into the second part of a pair.
fn reaches_rest(slots: &[Local], s: S, w: u32) -> bool {
    slots.get(s.0 as usize + 1).is_some_and(|l| l.glued != 0) && s.1 + w > slots[s.0 as usize].size
}

/// How each slot is used. `odd`: some reference is not to the start of it.
fn count(b: &Body) -> Vec<Count> {
    let mut v = vec![Count::default(); b.slots.len()];
    for (i, r) in b.recs.iter().enumerate() {
        let (fields, n) = refs(&r.o);
        for &(f, w, how) in &fields[..n] {
            let (s, off) = get(&r.o, f);
            for s in s..=s + reaches_rest(&b.slots, (s, off), w) as u32 {
                let c = &mut v[s as usize];
                c.odd |= off != 0;
                match how {
                    How::Read => c.reads += 1,
                    How::Write => { c.writes += 1; c.writer = i as u32 }
                    How::Opaque => c.opaque += 1,
                }
            }
        }
    }
    // An address reaches both parts of a pair.
    for s in 1..v.len() {
        if b.slots[s].glued != 0 && v[s - 1].opaque > 0 { v[s].opaque += 1 }
    }
    v
}

fn remove_dead(b: &mut Body) -> bool {
    let mut c = count(b);
    let mut changed = false;
    // Backwards, as that removes whole chains at once.
    for i in (0..b.recs.len()).rev() {
        let o = b.recs[i].o;
        if !pure(&o) { continue }
        let (fields, n) = refs(&o);
        let dead = fields[..n].iter().all(|&(f, w, how)| how != How::Write || {
            let s = get(&o, f);
            (s.0..=s.0 + reaches_rest(&b.slots, s, w) as u32).all(|s| c[s as usize].reads == 0 && c[s as usize].opaque == 0)
        }) || o.op == op::COPY && (o.a, o.aoff) == (o.dst, o.doff);
        if !dead { continue }
        for &(f, w, how) in &fields[..n] {
            let s = get(&o, f);
            let rest = reaches_rest(&b.slots, s, w) as usize;
            let s = s.0 as usize;
            match how {
                How::Read => (s..=s + rest).for_each(|s| c[s].reads -= 1),
                How::Write => (s..=s + rest).for_each(|s| c[s].writes -= 1),
                How::Opaque => {
                    (s..=s + rest).for_each(|s| c[s].opaque -= 1);
                    if c[s].opaque == 0 && b.slots.get(s + 1).is_some_and(|l| l.glued != 0) { c[s + 1].opaque -= 1 }
                }
            }
        }
        b.recs[i].o = Op { f: o.f & F_TARGET, ..Default::default() };
        changed = true;
    }
    changed
}

#[derive(Copy, Clone, PartialEq, Debug)]
enum Known { No, Const(i64), Address(u32, u32) }

/// Follows constants and addresses of slots through variables that are written once.
fn known_values(b: &mut Body) -> bool {
    let c = count(b);
    let size = |s: u32| b.slots[s as usize].size + b.slots.get(s as usize + 1).filter(|l| l.glued != 0).map_or(0, |l| l.size);
    let mut known = vec![Known::No; b.slots.len()];
    let mut changed = false;
    // A second round sees values whose definition comes later in the list.
    for _ in 0..2 {
        for i in 0..b.recs.len() {
            let o = b.recs[i].o;
            let w = o.w as u32;
            let at = |s: u32, off: u32| if off == 0 { known[s as usize] } else { Known::No };
            let imm = o.f & F_BIMM != 0;
            let sg = o.f & F_SIGNED != 0;
            let keep = o.f & !(F_BIMM | F_SIGNED);
            let constant = |dst: S, w: u32, v: i64| Op { op: op::CONST, w: w as u8, f: keep, dst: dst.0, doff: dst.1, imm: extend(v, w, false), ..Default::default() };
            let mut new = o;
            match o.op {
                op::LOAD if o.cc == 0 => if let Known::Address(s, off) = at(o.a, o.aoff)
                    && let Some(off) = inside(off, o.imm, o.c, size(s))
                {
                    if s != o.dst { new = Op { op: op::COPY, a: s, aoff: off, imm: 0, ..o } }
                },
                op::STORE if o.cc == 0 => if let Known::Address(s, off) = at(o.a, o.aoff)
                    && let Some(off) = inside(off, o.imm, o.c, size(s))
                {
                    if imm {
                        new = constant((s, off), o.c, o.b as i32 as i64);
                    } else if s != o.b {
                        new = Op { op: op::COPY, dst: s, doff: off, a: o.b, aoff: o.boff, b: 0, boff: 0, imm: 0, ..o };
                    }
                },
                op::COPY if scalar(o.c) => match at(o.a, o.aoff) {
                    Known::Const(v) => new = constant((o.dst, o.doff), o.c, v),
                    Known::Address(s, off) if o.c == 8 => new = Op { op: op::LEA, a: s, aoff: off, c: 0, ..o },
                    _ => {}
                },
                op::EXT if w <= 8 && o.cc <= 8 => if let Known::Const(v) = at(o.a, o.aoff) {
                    new = constant((o.dst, o.doff), o.cc as u32, extend(v, w, sg));
                },
                op::ARG if !imm && o.f & F_FLOAT == 0 && scalar(w) => if let Known::Const(v) = at(o.a, o.aoff) {
                    new = Op { a: 0, aoff: 0, f: o.f | F_BIMM, imm: extend(v, w, sg), ..o };
                },
                op::BIN | op::CMP | op::OVF if scalar(w) => {
                    let y = if imm { Some(o.imm) } else if let Known::Const(v) = at(o.b, o.boff) { Some(extend(v, w, sg)) } else { None };
                    if let Some(y) = y {
                        if !imm { new = Op { b: 0, boff: 0, f: o.f | F_BIMM, imm: y, ..o } }
                        if let Known::Const(x) = at(o.a, o.aoff) && let Some(v) = fold(&o, extend(x, w, sg), y) {
                            new = constant((o.dst, o.doff), if o.op == op::CMP { 1 } else { w }, v);
                        } else if o.op == op::BIN && o.cc == bin::ADD && w == 8 && let Known::Address(s, off) = at(o.a, o.aoff)
                            && let Some(off) = inside(off, y, 0, size(s))
                        {
                            new = Op { op: op::LEA, f: keep, dst: o.dst, doff: o.doff, a: s, aoff: off, ..Default::default() };
                        } else if o.op == op::BIN && y == 0 && matches!(o.cc, bin::ADD | bin::SUB | bin::OR | bin::XOR | bin::SHL | bin::SHR)
                            || o.op == op::BIN && y == 1 && o.cc == bin::MUL
                        {
                            new = Op { op: op::COPY, w: 0, cc: 0, f: keep, c: w, dst: o.dst, doff: o.doff, a: o.a, aoff: o.aoff, ..Default::default() };
                        }
                    }
                }
                op::SELECT => if let Known::Const(v) = known[o.c as usize] {
                    let (a, aoff) = if v & 0xff != 0 { (o.a, o.aoff) } else { (o.b, o.boff) };
                    new = Op { op: op::COPY, w: 0, f: o.f, c: w, dst: o.dst, doff: o.doff, a, aoff, ..Default::default() };
                },
                op::BRZ | op::BRNZ | op::BREQ if scalar(w) => if let Known::Const(v) = at(o.a, o.aoff) {
                    let v = extend(v, w, false);
                    let taken = match o.op { op::BRZ => v == 0, op::BRNZ => v != 0, _ => v == o.imm };
                    new = Op { op: if taken { op::JMP } else { op::NOP }, f: o.f, c: if taken { o.c } else { 0 }, ..Default::default() };
                },
                _ => {}
            }
            if new != o {
                // Parts of pairs are referred to by their own slot.
                for f in [Field::Dst, Field::A] {
                    let (s, off) = get(&new, f);
                    if off > 0 && reaches_rest(&b.slots, (s, off), 1) { let at = b.slots[s as usize].size; set(&mut new, f, (s + 1, off - at)) }
                }
                b.recs[i].o = new;
                changed = true;
            }
            // What this record leaves in a slot that nothing else writes.
            if !matches!(new.op, op::CONST | op::LEA) { continue }
            let u = c[new.dst as usize];
            if new.doff == 0 && u.writes == 1 && u.opaque == 0 && !u.odd && u.writer == i as u32 {
                known[new.dst as usize] = match new.op {
                    op::CONST if new.w <= 8 => Known::Const(new.imm),
                    op::LEA if new.f & F_STACK == 0 => Known::Address(new.a, new.aoff),
                    _ => Known::No,
                };
            }
        }
    }
    changed
}

fn inside(off: u32, add: i64, len: u32, size: u32) -> Option<u32> {
    let o = off as i64 + add;
    (o >= 0 && o + len as i64 <= size as i64).then_some(o as u32)
}

fn fold(o: &Op, x: i64, y: i64) -> Option<i64> {
    let sg = o.f & F_SIGNED != 0;
    let bits = 8 * o.w as u32;
    Some(match (o.op, o.cc) {
        (op::BIN, bin::ADD) => x.wrapping_add(y),
        (op::BIN, bin::SUB) => x.wrapping_sub(y),
        (op::BIN, bin::MUL) => x.wrapping_mul(y),
        (op::BIN, bin::AND) => x & y,
        (op::BIN, bin::OR) => x | y,
        (op::BIN, bin::XOR) => x ^ y,
        (op::BIN, bin::SHL) => x << (y as u32 & (bits - 1)),
        (op::BIN, bin::SHR) if sg => x >> (y as u32 & (bits - 1)),
        (op::BIN, bin::SHR) => ((x as u64) >> (y as u32 & (bits - 1))) as i64,
        (op::CMP, k) => {
            let order = if sg { x.cmp(&y) } else { (x as u64).cmp(&(y as u64)) };
            (match k {
                cmp::EQ => order.is_eq(),
                cmp::NE => order.is_ne(),
                cmp::LT => order.is_lt(),
                cmp::LE => order.is_le(),
                cmp::GT => order.is_gt(),
                _ => order.is_ge(),
            }) as i64
        }
        _ => return None,
    })
}

/// Gives the parts of structs slots of their own, where no record needs them together.
fn split_slots(b: &mut Body) -> bool {
    let c = count(b);
    let n = b.slots.len();
    let glued = |s: usize| b.slots[s].glued != 0 || b.slots.get(s + 1).is_some_and(|l| l.glued != 0);
    let free: Vec<bool> = (0..n).map(|s| c[s].opaque == 0 && b.slots[s].size > 1 && b.slots[s].size <= 4096 && !glued(s)).collect();
    // Places where a slot may be cut, and ranges that must stay whole.
    let mut cuts: Vec<FxHashSet<u32>> = vec![Default::default(); n];
    let mut whole: Vec<Vec<(u32, u32)>> = vec![vec![]; n];
    // Copies that can be done in parts: destination or none, source or none, size.
    let mut soft: Vec<(S, S, u32)> = vec![];
    const NONE: u32 = u32::MAX;
    for r in &b.recs {
        let o = &r.o;
        let (fields, k) = refs(o);
        let (dst, src) = match o.op {
            op::COPY if o.a != o.dst => ((o.dst, o.doff), (o.a, o.aoff)),
            op::LOAD if o.a != o.dst && o.cc == 0 => ((o.dst, o.doff), (NONE, 0)),
            op::STORE if o.a != o.b && o.f & F_BIMM == 0 && o.cc == 0 => ((NONE, 0), (o.b, o.boff)),
            _ => ((NONE, 0), (NONE, 0)),
        };
        let is_soft = (dst.0 != NONE || src.0 != NONE) && o.c <= MAX_SPLIT && !scalar(o.c);
        if is_soft { soft.push((dst, src, o.c)) }
        for &(f, w, how) in &fields[..k] {
            let s = get(o, f);
            if how == How::Opaque || !free[s.0 as usize] { continue }
            cuts[s.0 as usize].extend([s.1, s.1 + w]);
            if !(is_soft && (s == dst || s == src)) { whole[s.0 as usize].push((s.1, s.1 + w)) }
        }
    }
    let free_at = |s: u32| s != NONE && free[s as usize];
    // Cuts on one side of a copy are wanted on the other side too.
    for _ in 0..4 {
        let mut more = false;
        for &(d, s, len) in &soft {
            for (x, y) in [(d, s), (s, d)] {
                if !free_at(x.0) || !free_at(y.0) { continue }
                let add: Vec<u32> = cuts[x.0 as usize].iter().filter(|c| **c > x.1 && **c < x.1 + len).map(|c| c - x.1 + y.1).collect();
                for a in add { more |= cuts[y.0 as usize].insert(a) }
            }
        }
        if !more { break }
    }
    let mut bad: Vec<FxHashSet<u32>> = (0..n).map(|s| cuts[s].iter().copied().filter(|c| whole[s].iter().any(|r| r.0 < *c && *c < r.1)).collect()).collect();
    loop {
        let mut more = false;
        for &(d, s, len) in &soft {
            for (x, y) in [(d, s), (s, d)] {
                if !free_at(x.0) || !free_at(y.0) { continue }
                // Also where the limit above left the sides different.
                let add: Vec<u32> = cuts[y.0 as usize].iter().copied().filter(|c| *c > y.1 && *c < y.1 + len).filter(|c| {
                    let other = c - y.1 + x.1;
                    !cuts[x.0 as usize].contains(&other) || bad[x.0 as usize].contains(&other)
                }).collect();
                for a in add { more |= bad[y.0 as usize].insert(a) }
            }
        }
        if !more { break }
    }
    // New slots: (start, slot) in order.
    let mut parts: Vec<Vec<(u32, u32)>> = vec![vec![]; n];
    let mut changed = false;
    for s in 0..n {
        if !free[s] || c[s].reads + c[s].writes == 0 { continue }
        let l = b.slots[s];
        let mut at: Vec<u32> = cuts[s].iter().copied().filter(|c| !bad[s].contains(c) && *c < l.size).collect();
        at.push(0);
        at.sort_unstable();
        at.dedup();
        if at.len() == 1 { continue }
        changed = true;
        for (i, &start) in at.iter().enumerate() {
            let size = at.get(i + 1).copied().unwrap_or(l.size) - start;
            let log_align = (l.log_align as u32).min(if start == 0 { 31 } else { start.trailing_zeros() }) as u8;
            b.slots.push(Local { size, log_align, width: if scalar(size) { size as u8 } else { 0 }, ..l });
            parts[s].push((start, b.slots.len() as u32 - 1));
        }
    }
    if !changed { return false }
    let find = |s: S| {
        let p = if s.0 == NONE { return s } else { &parts[s.0 as usize] };
        match p.partition_point(|x| x.0 <= s.1) { 0 => s, i => (p[i - 1].1, s.1 - p[i - 1].0) }
    };
    let old = std::mem::take(&mut b.recs);
    let mut at = Vec::with_capacity(old.len() + 1);
    for r in old {
        at.push(b.recs.len() as u32);
        let mut o = r.o;
        let (dst, src) = match o.op {
            op::COPY if o.a != o.dst => ((o.dst, o.doff), (o.a, o.aoff)),
            op::LOAD if o.a != o.dst && o.cc == 0 => ((o.dst, o.doff), (NONE, 0)),
            op::STORE if o.a != o.b && o.f & F_BIMM == 0 && o.cc == 0 => ((NONE, 0), (o.b, o.boff)),
            _ => ((NONE, 0), (NONE, 0)),
        };
        if (dst.0 != NONE || src.0 != NONE) && o.c <= MAX_SPLIT && !scalar(o.c) {
            let mut at: Vec<u32> = vec![0, o.c];
            for x in [dst, src] {
                if x.0 != NONE {
                    at.extend(parts[x.0 as usize].iter().map(|p| p.0).filter(|p| *p > x.1 && *p < x.1 + o.c).map(|p| p - x.1));
                }
            }
            at.sort_unstable();
            at.dedup();
            if at.len() > 2 {
                for (i, w) in at.windows(2).enumerate() {
                    let (d, s) = (find((dst.0, dst.1 + w[0])), find((src.0, src.1 + w[0])));
                    let mut p = Op { c: w[1] - w[0], ..o };
                    if i > 0 { p.f &= !F_TARGET }
                    match o.op {
                        op::COPY => { set(&mut p, Field::Dst, d); set(&mut p, Field::A, s) }
                        op::LOAD => { set(&mut p, Field::A, find((o.a, o.aoff))); set(&mut p, Field::Dst, d); p.imm += w[0] as i64 }
                        _ => { set(&mut p, Field::A, find((o.a, o.aoff))); set(&mut p, Field::B, s); p.imm += w[0] as i64 }
                    }
                    b.recs.push(Rec { o: p, ..r });
                }
                continue;
            }
        }
        let (fields, k) = refs(&o);
        for &(f, ..) in &fields[..k] {
            let s = find(get(&o, f));
            set(&mut o, f, s);
        }
        b.recs.push(Rec { o, ..r });
    }
    at.push(b.recs.len() as u32);
    for r in &mut b.recs {
        if is_branch(&r.o) { r.o.c = at[r.o.c as usize] }
        if r.o.op == op::THUNK { (r.o.a, r.o.c) = (at[r.o.a as usize], at[r.o.c as usize]) }
        if let Some((pad, _)) = &mut r.call && *pad != u32::MAX { *pad = at[*pad as usize] }
    }
    if b.funclet != u32::MAX { b.funclet = at[b.funclet as usize] }
    true
}

/// Records that control may reach other than from the one before.
fn targets(b: &Body) -> Vec<bool> {
    let mut t = vec![false; b.recs.len() + 1];
    for r in &b.recs {
        if is_branch(&r.o) { t[r.o.c as usize] = true }
        if r.o.op == op::THUNK { t[r.o.a as usize] = true; t[r.o.c as usize] = true }
        if let Some((pad, _)) = r.call && pad != u32::MAX { t[pad as usize] = true }
    }
    if b.funclet != u32::MAX { t[b.funclet as usize] = true }
    t
}

/// Within stretches of code without jumps: reads the source of a copy instead of the copy, and
/// computes results where they are going to be copied to.
fn forward_copies(b: &mut Body) -> bool {
    let c = count(b);
    let target = targets(b);
    let mut changed = false;
    let size = |s: u32| b.slots[s as usize].size;
    let simple = |s: S, w: u32| s.1 == 0 && scalar(w) && size(s.0) == w && c[s.0 as usize].opaque == 0;
    let mut copy_of: FxHashMap<u32, u32> = Default::default();
    for i in 0..b.recs.len() {
        if target[i] { copy_of.clear() }
        let mut o = b.recs[i].o;
        let (fields, n) = refs(&o);
        for &(f, _, how) in &fields[..n] {
            let s = get(&o, f);
            if how == How::Read && s.1 == 0 && let Some(&from) = copy_of.get(&s.0) {
                set(&mut o, f, (from, 0));
                changed = true;
            }
        }
        for &(f, w, how) in &fields[..n] {
            if how == How::Write {
                let s = get(&o, f);
                for s in s.0..=s.0 + reaches_rest(&b.slots, s, w) as u32 {
                    copy_of.remove(&s);
                    copy_of.retain(|_, from| *from != s);
                }
            }
        }
        if o.op == op::COPY && o.a != o.dst && simple((o.dst, o.doff), o.c) && simple((o.a, o.aoff), o.c) {
            copy_of.insert(o.dst, o.a);
        }
        b.recs[i].o = o;
    }

    // x = a + b; y = x  becomes  y = a + b, if nothing else reads x.
    let c = count(b);
    for i in 1..b.recs.len() {
        let o = b.recs[i].o;
        if o.op != op::COPY || !scalar(o.c) || o.aoff != 0 || target[i] || o.a == o.dst { continue }
        let x = c[o.a as usize];
        if x.opaque > 0 || x.reads != 1 || x.writes != 1 || c[o.dst as usize].opaque > 0 { continue }
        let w = x.writer as usize;
        if w >= i || i - w > 16 || target[w + 1..i].iter().any(|t| *t) { continue }
        let p = b.recs[w].o;
        let (fields, n) = refs(&p);
        let Some(&(field, width, _)) = fields[..n].iter().find(|f| f.2 == How::Write && get(&p, f.0) == (o.a, 0)) else { continue };
        if width != o.c || field != Field::Dst || p.op == op::EXT && p.cc == 16 { continue }
        // The other slot must not be in use in between, nor be a half of something that this record writes.
        let busy = b.recs[w..i].iter().enumerate().any(|(k, r)| {
            let (fields, n) = refs(&r.o);
            ends_block(&r.o) || is_branch(&r.o) || r.call.is_some() && k > 0
                || fields[..n].iter().any(|&(f, w, how)| {
                    let s = get(&r.o, f);
                    (s.0 == o.dst || s.0 + 1 == o.dst && reaches_rest(&b.slots, s, w)) && (k > 0 || how != How::Read)
                })
        });
        if busy { continue }
        set(&mut b.recs[w].o, Field::Dst, (o.dst, o.doff));
        b.recs[i].o = Op { f: o.f & F_TARGET, ..Default::default() };
        changed = true;
    }
    changed
}
