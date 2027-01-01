//! Optimizations on GMIR, for builds that ask for them. They run after monomorphization, when all
//! calls through traits are resolved. Each pass looks at one function, and inlining also at finished
//! callees, so that this can move to the GPU.
use rustc_data_structures::fx::{FxHashMap, FxHashSet};
use smallvec::{SmallVec, smallvec};

use crate::{debug::Debug, gmir::*, module::*};

#[path = "values.rs"]
pub mod values;

/// Functions with more records than this are not inlined.
fn limit(how: Inline) -> usize {
    match how { Inline::Never => 0, Inline::Small => 60, Inline::Medium => 200, Inline::Large => 600 }
}
/// How often calls of a function to itself are inlined.
const RECURSION: usize = 2;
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
        // Undefined from now on
        op::DEAD | op::FILL => add(Dst, o.c, Write),
        op::COPY => { add(A, o.c, Read); add(Dst, o.c, Write) }
        op::LOAD => { add(A, 8, Read); if o.cc >= INDEXED { add(B, 8, Read) } add(Dst, o.c, Write) }
        op::STORE => { add(A, 8, Read); if !imm { add(B, o.c, Read) } if o.cc >= INDEXED { add(Dst, 8, Read) } }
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
        op::VEC => {
            let size = |at: u32| 1 << (o.imm >> at & 7);
            add(A, size(vec::AW), Read);
            add(B, if o.imm >> vec::UNARY & 1 != 0 { size(vec::AW) } else { size(vec::BW) }, Read);
            if o.imm >> vec::HASC & 1 != 0 { add(C, 16, Read) } else if o.imm >> vec::LENS & 1 != 0 { add(C, 8, Read) }
            add(Dst, w, Write);
        }
        op::SAVE => add(Dst, 0, Opaque),
        _ => {
            add(A, 0, Opaque);
            add(B, 0, Opaque);
            add(Dst, 0, Opaque);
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
        | op::FSQRT | op::I2F | op::F2I | op::F2F | op::FILL => true,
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
    let mut debug = m.debug.take();
    let by_sym: FxHashMap<u32, usize> = m.func_syms.iter().enumerate()
        .filter(|&(_, s)| matches!(m.syms[*s as usize].linkage, Linkage::Local | Linkage::Export)).map(|(i, s)| (*s, i)).collect();
    let named = |names: &[&str]| m.syms.iter().enumerate().filter(|(_, s)| names.contains(&&*s.name)).map(|(i, _)| i as u32).collect();
    let mut names = Names { copies: named(&["memcpy"]), moves: named(&["memmove"]), fills: named(&["memset"]), resumes: named(&["_Unwind_Resume"]), linux: m.linux, idle: Default::default(), constants: Default::default(), data: vec![], linkage: vec![] };
    names.moves.insert(MOVE);
    names.linkage = m.syms.iter().map(|s| (s.linkage, s.tls)).collect();
    for (i, d) in m.data.iter().enumerate().filter(|(_, d)| !d.writable) {
        for s in d.aliases.iter().chain([&d.sym]) {
            if matches!(names.linkage[*s as usize], (Linkage::Local | Linkage::Export, false)) { names.constants.insert(*s, i); }
        }
    }
    names.data = std::mem::take(&mut m.data);
    // Callees come before their callers, except in cycles.
    let n = bodies.len();
    let mut state = vec![0u8; n];
    let mut visits = vec![0u8; n];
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
                inline(&mut b, &mut debug, |sym| {
                    let g = *by_sym.get(&sym)?;
                    (state[g] == 2).then(|| (g as u32, &bodies[g]))
                });
                let calls = |b: &Body| b.recs.iter().filter(|r| r.o.op == op::CALL).map(|r| r.o.c).collect::<FxHashSet<u32>>();
                let before = calls(&b);
                optimize(&mut b, &names);
                // Calls of a function that only became known now can still be inlined, after that function.
                let mut new: Vec<usize> = calls(&b).difference(&before).filter_map(|s| by_sym.get(s).copied()).filter(|g| matches!(state[*g], 0 | 2)).collect();
                bodies[f] = b;
                visits[f] += 1;
                if !new.is_empty() && visits[f] < 4 {
                    new.sort();
                    stack.push(f);
                    stack.extend(new.into_iter().filter(|g| state[*g] == 0));
                    continue;
                }
                let may = m.funcs[f].regs > 0 && m.inline[f] != Inline::Never;
                // A recursive function does a few levels at once.
                for _ in 0..RECURSION {
                    let own = |r: &Rec| r.o.op == op::CALL && by_sym.get(&r.o.c) == Some(&f);
                    if !may || !bodies[f].recs.iter().any(own) || !inlinable(&bodies[f], limit(Inline::Small)) { break }
                    let level = bodies[f].clone();
                    inline(&mut bodies[f], &mut debug, |sym| (by_sym.get(&sym) == Some(&f)).then_some((f as u32, &level)));
                    optimize(&mut bodies[f], &names);
                }
                if by_sym.contains_key(&m.func_syms[f]) && idle(&bodies[f], &names, 0) { names.idle.insert(m.func_syms[f]); }
                let fits = may && inlinable(&bodies[f], limit(m.inline[f]));
                state[f] = if fits { 2 } else { 3 };
            }
        }
    }
    m.debug = debug;
    m.data = names.data;
    drop_unused(m, &mut bodies);
    put_together(m, bodies);
}

/// The symbol that a record refers to.
fn symbol_of(o: &mut Op) -> Option<&mut u32> {
    match o.op {
        op::CALL | op::SYMADDR => Some(&mut o.c),
        op::TAIL if o.cc == 0 => Some(&mut o.c),
        op::FUNC if o.a != u32::MAX => Some(&mut o.a),
        _ => None,
    }
}

/// Removes private functions and constants that nothing refers to any more, mostly because all calls
/// were inlined.
fn drop_unused(m: &mut Module, bodies: &mut Vec<Body>) {
    // Assembly and debug info refer to functions in other ways.
    if m.debug.is_some() || !m.asm.is_empty() || !m.shims.is_empty() { return }
    let n = m.syms.len();
    #[derive(Copy, Clone)]
    enum Item { Func(usize), Data(usize) }
    let mut items = vec![None; n];
    for (i, s) in m.func_syms.iter().enumerate() { items[*s as usize] = Some(Item::Func(i)) }
    for (i, d) in m.data.iter().enumerate() {
        for s in d.aliases.iter().chain([&d.sym]) { items[*s as usize] = Some(Item::Data(i)) }
    }
    let mut used = vec![false; n];
    let mut work: Vec<u32> = (0..n as u32).filter(|s| !matches!(m.syms[*s as usize].linkage, Linkage::Local | Linkage::Import)).collect();
    work.extend(m.aliases.iter().flat_map(|a| [a.0, a.1]).chain(m.personality));
    if let Some((a, b)) = m.filters { work.extend([a, b]) }
    work.extend(m.data.iter().filter(|d| d.retain || d.section.is_some()).map(|d| d.sym));
    let (mut funcs, mut data) = (vec![false; bodies.len()], vec![false; m.data.len()]);
    while let Some(s) = work.pop() {
        let Some(u) = used.get_mut(s as usize) else { continue };
        if std::mem::replace(u, true) { continue }
        match items[s as usize] {
            Some(Item::Func(i)) if !std::mem::replace(&mut funcs[i], true) =>
                work.extend(bodies[i].recs.iter_mut().filter_map(|r| symbol_of(&mut r.o).map(|s| *s))),
            Some(Item::Data(i)) if !std::mem::replace(&mut data[i], true) => {
                let d = &m.data[i];
                work.extend(d.aliases.iter().chain([&d.sym]).copied().chain(d.relocs.iter().chain(&d.relative).map(|r| r.1)));
            }
            _ => {}
        }
    }
    // What is left gets new numbers.
    fn keep<T>(v: &mut Vec<T>, which: &[bool]) { let mut i = 0; v.retain(|_| { i += 1; which[i - 1] }) }
    let number = |which: &[bool]| { let mut k = 0; which.iter().map(|u| { k += *u as u32; k.wrapping_sub(1) }).collect::<Vec<u32>>() };
    let (sym, func) = (number(&used), number(&funcs));
    let new = |s: &mut u32| if let Some(x) = sym.get(*s as usize) { *s = *x };
    keep(&mut m.syms, &used);
    keep(bodies, &funcs);
    keep(&mut m.funcs, &funcs);
    keep(&mut m.func_syms, &funcs);
    keep(&mut m.func_align, &funcs);
    keep(&mut m.func_section, &funcs);
    keep(&mut m.inline, &funcs);
    keep(&mut m.funclets, &funcs);
    keep(&mut m.data, &data);
    for r in bodies.iter_mut().flat_map(|b| &mut b.recs) {
        if let Some(s) = symbol_of(&mut r.o) { new(s) }
        match r.o.op {
            op::FUNC | op::RET | op::FUNCLET | op::FUNCRET => r.o.c = func[r.o.c as usize],
            op::TAIL => r.o.b = func[r.o.b as usize],
            op::LEA if r.o.f & F_STACK != 0 && r.o.cc == 2 => r.o.b = func[r.o.b as usize],
            _ => {}
        }
    }
    m.func_syms.iter_mut().for_each(new);
    m.aliases.iter_mut().for_each(|a| { new(&mut a.0); new(&mut a.1) });
    m.personality.iter_mut().for_each(new);
    if let Some((a, b)) = &mut m.filters { new(a); new(b) }
    for d in &mut m.data {
        new(&mut d.sym);
        d.aliases.iter_mut().for_each(new);
        d.relocs.iter_mut().chain(&mut d.relative).for_each(|r| new(&mut r.1));
    }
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
        let f_regs = m.funcs[i].regs;
        share_memory(&mut b);
        drop_markers(&mut b, true);
        call_memcpy(&mut b, m);
        compact(&mut b);
        if f_regs > 0 { index_addresses(&mut b) }
        if f_regs > 0 && let Some(used) = assign_registers(&mut b, m.funcs[i].win != 0) { m.funcs[i].regs = used | REGS_CHOSEN }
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
            if f_regs == 0 { l.reg = 0 }
            m.locals.push(l);
        }
        // Without variables that need a large alignment, all are relative to rbp.
        let aligned = m.locals[first as usize..].iter().any(|l| l.log_align > 4);
        for r in &mut b.recs { r.o.f &= if aligned { !F_TARGET } else { !(F_TARGET | F_RSP | F_RBX) } }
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
            if o.op == op::CALL && o.c == MOVE { o.c = m.symbol("memmove") }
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
        m.funclets[i] = if b.funclet == u32::MAX { u32::MAX } else { at + b.funclet };
        // Inlining can make a frame so large that its prologue needs the stack probe of Windows.
        let bytes: u64 = m.locals[first as usize..].iter().map(|l| l.size as u64 + (1 << l.log_align)).sum::<u64>() + f.out_area as u64;
        if !m.linux && bytes >= 4000 {
            m.ops[at as usize].a = m.symbol("__chkstk");
        }
    }
}

// --- inlining ---

fn inlinable(b: &Body, limit: usize) -> bool {
    let size = b.recs.iter().filter(|r| !matches!(r.o.op, op::FUNC | op::PARAM | op::RET | op::RETSET | op::NOP | op::DEAD)).count();
    size <= limit && b.funclet == u32::MAX
        && b.recs.iter().any(|r| r.o.op == op::RET)
        && b.recs.iter().all(|r| r.call.is_none_or(|c| c.0 == u32::MAX || c.1 == PadAction::Terminate) && !matches!(r.o.op, op::SAVE | op::TAIL)
            && !(r.o.op == op::LEA && r.o.f & F_STACK != 0))
}

fn inline<'a>(b: &mut Body, debug: &mut Option<Debug>, callee: impl Fn(u32) -> Option<(u32, &'a Body)>) {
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
        if let Some((f, c)) = site && let Some((next, start)) = expand(b, &old, k, c, &mut out) {
            if let Some(d) = debug { nest_lines(d, &mut out[start..], r.line, f) }
            // Keep the targets of pads that came along.
            for (j, x) in out.iter_mut().enumerate().skip(start) {
                match &mut x.call {
                    Some((pad, _)) if *pad == u32::MAX => {}
                    Some((pad, _)) if *pad & OWN_PAD != 0 => *pad &= !OWN_PAD,
                    Some(_) => pending.push(j),
                    None => {}
                }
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

/// Marks landing pads that come from the inlined function, and are at their place already.
const OWN_PAD: u32 = 1 << 31;

/// Marks the lines of records that come from the inlined function.
const INNER: u32 = 1 << 31;

/// Lines of the inlined function `f` become lines in a call at `call`.
fn nest_lines(d: &mut Debug, recs: &mut [Rec], call: u32, f: u32) {
    let mut done: FxHashMap<u32, u32> = FxHashMap::default();
    for r in recs {
        if r.line & INNER == 0 || r.line == u32::MAX && call == u32::MAX { continue }
        r.line = *done.entry(r.line).or_insert_with(|| {
            let at = |k: u32| d.lines.get(k as usize).copied();
            let (Some(from), Some(c)) = (at(r.line & !INNER), at(call)) else { return call };
            let Some(new) = d.nest(from, c, f) else { return call };
            d.lines.push(new);
            d.lines.len() as u32 - 1
        });
    }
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

    b.slots.extend(c.slots.iter().map(|l| {
        Local { scope: site.scope, ..*l }
    }));
    let mut results: Vec<((u32, u32), u32)> = vec![];
    for g in gets {
        let set = c.recs.iter().filter(|r| r.o.op == op::RETSET && place(&r.o) == place(&g.o)).map(|r| r.o.w as u32).max()?;
        if set == 10 || (set < g.o.w as u32) || c.recs.iter().any(|r| r.o.op == op::RETSET && place(&r.o) == place(&g.o) && r.o.w as u32 != set) { return None }
        b.slots.push(Local { size: set, scope: site.scope, log_align: set.next_power_of_two().trailing_zeros().min(4) as u8, width: if scalar(set) { set as u8 } else { 0 }, ..Default::default() });
        results.push((place(&g.o), b.slots.len() as u32 - 1));
    }

    // The arguments are not loaded into registers anymore.
    out.truncate(out.len() - args.len());
    let start = out.len();
    out.extend(new);
    let mut at = Vec::with_capacity(c.recs.len() + 1);
    let (mut jumps, mut pads) = (vec![], vec![]);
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
                let own = r.call.filter(|c| c.0 != u32::MAX);
                if own.is_some() { pads.push(out.len()) }
                let call = own.or(r.call.and(site.call));
                out.push(Rec { call, line: r.line | INNER, ..with(o) });
            }
        }
    }
    at.push(out.len() as u32);
    for j in jumps { out[j].o.c = at[out[j].o.c as usize] }
    for j in pads {
        if let Some((pad, _)) = &mut out[j].call { *pad = at[*pad as usize] | OWN_PAD }
    }
    for (g, &(_, s)) in gets.iter().zip(&results) {
        out.push(Rec { o: Op { op: op::COPY, f: base, dst: g.o.dst, doff: g.o.doff, a: s, c: g.o.w as u32, ..Default::default() }, ..*g });
    }
    b.out_area = b.out_area.max(c.out_area);
    Some((gets_end, start))
}

// --- within a function ---

fn optimize(b: &mut Body, names: &Names) {
    join_pairs(b);
    // Whether lifetimes can be tracked
    let mut small = false;
    for round in 0..10 {
        drop_markers(b, false);
        drop_slots(b);
        let mut changed = known_values(b, names);
        changed |= name_copies(b, names);
        changed |= open_copies(b, names);
        changed |= follow_fills(b, names);
        changed |= remove_dead(b);
        changed |= split_slots(b);
        changed |= forward_copies(b);
        changed |= remove_dead(b);
        changed |= drop_pads(b, names);
        changed |= values::simplify_tests(b);
        changed |= thread_jumps(b);
        shorten_jumps(b);
        // Once the code is simpler
        if round > 0 {
            changed |= values::hoist(b);
            changed |= values::reuse(b);
            changed |= values::implied_tests(b);
        }
        changed |= select_values(b);
        let mut life = lifetimes(b);
        if let Some(l) = &life {
            let removed = remove_unread(b, l);
            changed |= removed;
            if split_values(b, l) || removed { life = lifetimes(b) }
        }
        small = life.is_some();
        if let Some(life) = life { changed |= merge_copies(b, life) }
        if !changed || round > 0 && b.recs.len() > LARGE { break }
    }
    if small {
        arrange(b);
        // Repeated conditions get variables of their own.
        if let Some(life) = lifetimes(b) { split_values(b, &life); }
    }
    values::sink_tests(b);
    mark_vectors(b);
}

/// Removes slots that nothing refers to, as the time of many passes depends on their number.
fn drop_slots(b: &mut Body) {
    let n = b.slots.len();
    let mut used = vec![false; n];
    for r in &b.recs {
        let (fields, k) = refs(&r.o);
        for &(f, ..) in &fields[..k] { used[get(&r.o, f).0 as usize] = true }
    }
    for s in 1..n { if b.slots[s].glued != 0 { (used[s - 1], used[s]) = (used[s - 1] | used[s], used[s - 1] | used[s]) } }
    let mut at = vec![0u32; n];
    let mut count = 0;
    for s in 0..n { at[s] = count; count += used[s] as u32 }
    if count as usize == n { return }
    let mut s = 0;
    b.slots.retain(|_| { s += 1; used[s - 1] });
    for r in &mut b.recs {
        let (fields, k) = refs(&r.o);
        for &(f, ..) in &fields[..k] {
            let (s, off) = get(&r.o, f);
            set(&mut r.o, f, (at[s as usize], off));
        }
    }
}

/// Whether code only computes things for variables of the function, which are gone when it ends.
fn idle(b: &Body, names: &Names, from: usize) -> bool {
    // Loops, which may run forever, take too many steps.
    let (mut todo, mut steps) = (vec![from], 0);
    while let Some(mut i) = todo.pop() {
        loop {
            steps += 1;
            let Some(r) = b.recs.get(i).filter(|_| steps < 200) else { return false };
            match r.o.op {
                op::FUNCRET | op::RET => break,
                op::CALL if names.resumes.contains(&r.o.c) => break,
                op::CALL if names.idle.contains(&r.o.c) => {}
                op::THUNK => { i = r.o.a as usize; continue }
                op::JMP => { i = r.o.c as usize; continue }
                op::BRZ | op::BRNZ | op::BREQ => todo.push(r.o.c as usize),
                op::NOP | op::RETGET | op::ARG | op::DEAD | op::FUNC | op::PARAM | op::RETSET => {}
                op::LOAD if r.o.cc == 0 => {}
                _ if pure(&r.o) => {}
                _ => return false,
            }
            i += 1;
        }
    }
    true
}

/// Calls need no landing pad if the cleanup there has nothing left to do.
fn drop_pads(b: &mut Body, names: &Names) -> bool {
    if b.funclet == u32::MAX && !b.recs.iter().any(|r| matches!(r.call, Some((pad, PadAction::Cleanup)) if pad != u32::MAX)) { return false }
    let nothing = |pad: u32| idle(b, names, pad as usize);
    let mut known: FxHashMap<u32, bool> = Default::default();
    let mut gone = vec![];
    for (i, r) in b.recs.iter().enumerate() {
        if let Some((pad, PadAction::Cleanup)) = r.call && pad != u32::MAX && *known.entry(pad).or_insert_with(|| nothing(pad)) { gone.push(i) }
    }
    for i in &gone { b.recs[*i].call = Some((u32::MAX, PadAction::Cleanup)) }
    // The separate function for cleanup on Windows may not be needed any more.
    let mut changed = !gone.is_empty();
    if b.funclet != u32::MAX {
        let first = std::mem::replace(&mut b.funclet, u32::MAX) as usize;
        let mut seen = vec![false; b.recs.len()];
        let mut todo = vec![0];
        while let Some(mut i) = todo.pop() {
            while i < seen.len() && !std::mem::replace(&mut seen[i], true) {
                successors(&b.recs[i], i as u32 + 1, |t| todo.push(t as usize));
                if ends_block(&b.recs[i].o) { break }
                i += 1;
            }
        }
        if seen[first] { b.funclet = first as u32 } else { changed = true }
    }
    changed
}

/// Removes marks where variables end, from all or from those whose uses are known without.
fn drop_markers(b: &mut Body, all: bool) {
    let c = count(b);
    for r in &mut b.recs {
        if r.o.op == op::DEAD && (all || c[r.o.dst as usize].opaque == 0) { r.o = Op { f: r.o.f & F_TARGET, ..Default::default() } }
    }
}

/// Lets variables in memory that are never needed at the same time have the same place.
fn share_memory(b: &mut Body) {
    // Variables end right after the last record that may use them.
    let target = targets(b);
    for i in 1..b.recs.len() {
        let mut k = i;
        while k > 0 && b.recs[k].o.op == op::DEAD && !target[k] && !target[k - 1] {
            let p = b.recs[k - 1];
            let (fields, n) = refs(&p.o);
            let (size, s) = (b.slots[b.recs[k].o.dst as usize].size, b.recs[k].o.dst);
            if !(pure(&p.o) && p.o.op != op::LOAD || p.o.op == op::NOP || p.o.op == op::DEAD) || size < 16
                || fields[..n].iter().any(|f| get(&p.o, f.0).0 == s) { break }
            b.recs.swap(k - 1, k);
            k -= 1;
        }
    }
    let c = count(b);
    let n = b.slots.len();
    let pair = |s: usize| b.slots[s].glued != 0 || b.slots.get(s + 1).is_some_and(|l| l.glued != 0);
    let list: Vec<usize> = (0..n).filter(|&s| {
        b.slots[s].size >= 16 && b.slots[s].reg == 0 && b.slots[s].scope == 0 && !pair(s) && c[s].opaque + c[s].reads + c[s].writes > 0
    }).collect();
    let from = blocks(b, true);
    let blocks = from.len() - 1;
    let words = list.len().div_ceil(64);
    if list.len() < 2 || words * blocks > 1 << 20 { return }
    let mut number = vec![u32::MAX; n];
    for (i, s) in list.iter().enumerate() { number[*s] = i as u32 }
    let block_of = |i: u32| from.partition_point(|x| *x <= i) - 1;
    // Visits references to the variables in the list: number, whether this is where it ends, whether
    // it is overwritten as a whole, whether it is read.
    let visit = |r: &Rec, each: &mut dyn FnMut(usize, bool, bool, bool)| {
        let (fields, k) = refs(&r.o);
        for &(f, w, how) in &fields[..k] {
            let s = get(&r.o, f);
            let x = number[s.0 as usize];
            if x == u32::MAX { continue }
            let whole = how == How::Write && s.1 == 0 && w == b.slots[s.0 as usize].size;
            each(x as usize, r.o.op == op::DEAD, whole, how == How::Read);
        }
    };
    let bit = |x: usize| (x / 64, 1u64 << (x % 64));
    // Forwards: what may have been used before and has not ended. Backwards: what may be read later.
    // Nothing is known about later uses of variables whose address was taken.
    let mut opaque = vec![0u64; words];
    for (i, s) in list.iter().enumerate() { if c[*s].opaque > 0 { opaque[bit(i).0] |= bit(i).1 } }
    let mut next: Vec<Vec<usize>> = vec![vec![]; blocks];
    for k in 0..blocks {
        let last = from[k + 1];
        successors(&b.recs[last as usize - 1], last, |t| if (t as usize) < b.recs.len() { next[k].push(block_of(t)) });
    }
    let mut used = vec![0u64; words * blocks];
    let mut wanted = vec![0u64; words * blocks];
    let forwards = |now: &mut [u64], k: usize| for r in &b.recs[from[k] as usize..from[k + 1] as usize] {
        visit(r, &mut |x, end, _, _| { let (w, m) = bit(x); if end { now[w] &= !m } else { now[w] |= m } });
    };
    let back = |now: &mut [u64], r: &Rec| {
        visit(r, &mut |x, _, whole, _| { let (w, m) = bit(x); if whole { now[w] &= !m } });
        visit(r, &mut |x, _, _, read| { let (w, m) = bit(x); if read { now[w] |= m } });
    };
    let mut before: Vec<Vec<usize>> = vec![vec![]; blocks];
    for (k, to) in next.iter().enumerate() { for &t in to { before[t].push(k) } }
    let mut todo: Vec<usize> = (0..blocks).rev().collect();
    let mut queued = vec![true; blocks];
    while let Some(k) = todo.pop() {
        queued[k] = false;
        let mut now = used[k * words..(k + 1) * words].to_vec();
        forwards(&mut now, k);
        for &t in &next[k] {
            let mut more = false;
            for w in 0..words { let x = &mut used[t * words + w]; more |= now[w] & !*x != 0; *x |= now[w] }
            if more && !std::mem::replace(&mut queued[t], true) { todo.push(t) }
        }
    }
    // `wanted` is at the end of a block.
    todo = (0..blocks).collect();
    queued = vec![true; blocks];
    while let Some(k) = todo.pop() {
        queued[k] = false;
        let mut now = wanted[k * words..(k + 1) * words].to_vec();
        for r in b.recs[from[k] as usize..from[k + 1] as usize].iter().rev() { back(&mut now, r) }
        for &t in &before[k] {
            let mut more = false;
            for w in 0..words { let x = &mut wanted[t * words + w]; more |= now[w] & !*x != 0; *x |= now[w] }
            if more && !std::mem::replace(&mut queued[t], true) { todo.push(t) }
        }
    }
    // The records during which each variable is needed, as inclusive ranges.
    let mut spans: Vec<Vec<(u32, u32)>> = vec![vec![]; list.len()];
    #[derive(Copy, Clone)]
    struct Event { at: u32, end: bool, whole: bool, read: bool }
    for k in 0..blocks {
        let (start, last) = (from[k], from[k + 1] - 1);
        let mut events: FxHashMap<usize, Vec<Event>> = Default::default();
        for i in start..=last {
            visit(&b.recs[i as usize], &mut |x, end, whole, read| {
                let list = events.entry(x).or_default();
                match list.last_mut() {
                    Some(e) if e.at == i => { e.whole |= whole; e.read |= read }
                    _ => list.push(Event { at: i, end, whole, read }),
                }
            });
        }
        for (x, spans) in spans.iter_mut().enumerate() {
            let (w, m) = bit(x);
            let (mut have, want) = (used[k * words + w] & m != 0, wanted[k * words + w] & m != 0);
            let always = opaque[w] & m != 0;
            let mut add = |a: u32, b: u32| match spans.last_mut() {
                Some(s) if a <= s.1 => s.1 = s.1.max(b),
                _ => spans.push((a, b)),
            };
            let Some(events) = events.get(&x) else {
                if have && (always || want) { add(start, last) }
                continue;
            };
            // Whether it is needed after each event
            let mut needed = vec![want; events.len() + 1];
            for (i, e) in events.iter().enumerate().rev() { needed[i] = e.read || !e.whole && needed[i + 1] }
            let mut at = start;
            for (i, e) in events.iter().enumerate() {
                let to = if e.end { e.at.wrapping_sub(1) } else { e.at };
                if have && (always || needed[i]) && (e.at > at || !e.end) { add(at, to) }
                have = !e.end;
                if have { add(e.at, e.at) }
                at = e.at;
            }
            if have && (always || want) { add(at, last) }
        }
    }
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by_key(|x| std::cmp::Reverse(b.slots[list[*x]].size));
    let mut places: Vec<(usize, Vec<(u32, u32)>)> = vec![];
    // Copies of whole variables
    let copies: FxHashMap<u32, (u32, u32)> = b.recs.iter().enumerate().filter(|(_, r)| {
        let (x, y) = (r.o.dst as usize, r.o.a as usize);
        r.o.op == op::COPY && x != y && number[x] != u32::MAX && number[y] != u32::MAX && r.o.doff == 0 && r.o.aoff == 0
            && b.slots[x].size == r.o.c && b.slots[y].size == r.o.c
    }).map(|(i, r)| (i as u32, (r.o.dst, r.o.a))).collect();
    let mut partners: FxHashMap<u32, Vec<u32>> = Default::default();
    for &(x, y) in copies.values() { partners.entry(x).or_default().push(y); partners.entry(y).or_default().push(x) }
    let mut into: Vec<u32> = (0..n as u32).collect();
    for x in order {
        let mine = &spans[x];
        // The source of a copy may end where the destination starts, at the same place.
        let meets = |a: (u32, u32), b: (u32, u32), home: usize| {
            let (at, mine_first) = if a.1 == b.0 { (a.1, true) } else if b.1 == a.0 { (b.1, false) } else { return false };
            copies.get(&at).is_some_and(|&(to, from)| {
                let (me, it) = if mine_first { (from, to) } else { (to, from) };
                me as usize == list[x] && into[it as usize] as usize == home
            })
        };
        let clash = |home: usize, other: &[(u32, u32)]| {
            let (mut i, mut j) = (0, 0);
            while i < mine.len() && j < other.len() {
                if mine[i].1 < other[j].0 { i += 1 } else if other[j].1 < mine[i].0 { j += 1 }
                else if !meets(mine[i], other[j], home) { return true }
                else if mine[i].1 <= other[j].1 { i += 1 } else { j += 1 }
            }
            false
        };
        let wanted: Vec<u32> = partners.get(&(list[x] as u32)).into_iter().flatten().map(|p| into[*p as usize]).collect();
        let found = places.iter().position(|p| wanted.contains(&(p.0 as u32)) && !clash(p.0, &p.1))
            .or_else(|| places.iter().take(200).position(|p| !clash(p.0, &p.1)));
        if let Some((home, taken)) = found.map(|k| &mut places[k]) {
            into[list[x]] = *home as u32;
            b.slots[*home].log_align = b.slots[*home].log_align.max(b.slots[list[x]].log_align);
            b.slots[*home].width = 0;
            taken.extend(mine);
            taken.sort_unstable();
        } else {
            places.push((list[x], mine.clone()));
        }
    }
    for r in &mut b.recs {
        let (fields, k) = refs(&r.o);
        for &(f, ..) in &fields[..k] {
            let (s, off) = get(&r.o, f);
            set(&mut r.o, f, (into[s as usize], off));
        }
    }
}

/// Lets copies of values that vector instructions write or read use vector registers too, and values
/// of that size that only get copied.
fn mark_vectors(b: &mut Body) {
    let mut vector: Vec<bool> = b.slots.iter().map(|l| l.size == 16 && l.glued == 0).collect();
    for r in &b.recs {
        let (fields, n) = refs(&r.o);
        for &(f, w, _) in &fields[..n] {
            let (s, off) = get(&r.o, f);
            vector[s as usize] &= w == 16 && off == 0 && matches!(r.o.op, op::COPY | op::LOAD | op::STORE);
        }
    }
    for r in b.recs.iter().filter(|r| r.o.op == op::VEC) {
        for s in [r.o.dst, r.o.a, r.o.b] { vector[s as usize] |= b.slots[s as usize].size == 16 }
    }
    for r in &mut b.recs {
        let o = &mut r.o;
        let s = match o.op { op::COPY => [o.dst, o.a], op::LOAD => [o.dst; 2], op::STORE if o.f & F_BIMM == 0 => [o.b; 2], _ => continue };
        if o.c == 16 && s.iter().any(|s| vector[*s as usize]) { o.w = 16 }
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

/// Functions of the C library that the passes know.
struct Names {
    copies: FxHashSet<u32>,
    moves: FxHashSet<u32>,
    fills: FxHashSet<u32>,
    /// Data that does not change, as an index into the next.
    constants: FxHashMap<u32, usize>,
    data: Vec<Data>,
    /// Linkage of every symbol, and whether it is thread-local.
    linkage: Vec<(Linkage, bool)>,
    /// Functions that have no effect.
    idle: FxHashSet<u32>,
    /// Continues unwinding after the cleanup.
    resumes: FxHashSet<u32>,
    linux: bool,
}

/// Stands for the symbol of memmove until the end, as few modules need it.
const MOVE: u32 = u32::MAX;

/// The argument registers of memcpy.
const COPY_ARGS: [(u8, u8, u8); 2] = [(1, 2, 8), (7, 6, 2)];

/// Calls of memcpy and memmove from or to variables become copies, loads and stores, which
/// `call_memcpy` turns into calls again if they are large. The same for memset.
fn name_copies(b: &mut Body, names: &Names) -> bool {
    let c = count(b);
    let mut address: FxHashMap<u32, S> = Default::default();
    for r in &b.recs {
        if r.o.op == op::LEA && r.o.f & F_STACK == 0 && r.o.doff == 0 && c[r.o.dst as usize].writes == 1 && c[r.o.dst as usize].opaque == 0 {
            address.insert(r.o.dst, (r.o.a, r.o.aoff));
        }
    }
    let mut changed = false;
    for k in 3..b.recs.len() {
        let Some((to, from, n)) = memcpy_args(b, k, names) else { continue };
        let fits = |s: &&S| b.slots[s.0 as usize].glued == 0 && s.1 as u64 + n as u64 <= b.slots[s.0 as usize].size as u64;
        let (x, y) = (address.get(&to.a).filter(|_| to.aoff == 0), address.get(&from.a).filter(|_| from.aoff == 0));
        // Loads, stores and copies work in steps, so that both sides must not overlap. Those of memmove may.
        if (x.is_none() || y.is_none()) && names.moves.contains(&b.recs[k].o.c) { continue }
        if let (Some(x), Some(y)) = (x, y) && x.0 == y.0 { continue }
        if n == 0 || x.or(y).is_none() || ![x, y].iter().flatten().all(|s| fits(s)) { continue }
        let nop = Op { f: b.recs[k].o.f & (F_RSP | F_RBX | F_MEM), ..Default::default() };
        for i in k - 2..k { b.recs[i].o = nop }
        b.recs[k - 3].o = Op { f: nop.f | to.f & F_TARGET, ..nop };
        b.recs[k].o = match (x, y) {
            (Some(x), Some(y)) => Op { op: op::COPY, dst: x.0, doff: x.1, a: y.0, aoff: y.1, c: n, ..nop },
            (Some(x), None) => Op { op: op::LOAD, dst: x.0, doff: x.1, a: from.a, aoff: from.aoff, c: n, ..nop },
            (None, Some(y)) => Op { op: op::STORE, b: y.0, boff: y.1, a: to.a, aoff: to.aoff, c: n, ..nop },
            _ => unreachable!(),
        };
        b.recs[k].call = None;
        changed = true;
    }
    for k in 3..b.recs.len() {
        // The second argument is the value here.
        let o = b.recs[k].o;
        if o.op != op::CALL || !names.fills.contains(&o.c) || o.f & F_TARGET != 0 { continue }
        if b.recs.get(k + 1).is_some_and(|n| n.o.op == op::RETGET) { continue }
        let [to, value, len] = [b.recs[k - 3].o, b.recs[k - 2].o, b.recs[k - 1].o];
        if [to, value, len].iter().any(|a| a.op != op::ARG || a.f & (F_STACK | F_FLOAT) != 0) || (value.f | len.f) & F_TARGET != 0
            || !COPY_ARGS.contains(&(to.cc, value.cc, len.cc)) || to.f & F_BIMM != 0 || value.f & len.f & F_BIMM == 0 { continue }
        let Some(&x) = address.get(&to.a).filter(|_| to.aoff == 0) else { continue };
        let l = b.slots[x.0 as usize];
        if l.glued != 0 || len.imm <= 0 || len.imm as u64 + x.1 as u64 > l.size as u64 { continue }
        let nop = Op { f: o.f & (F_RSP | F_RBX | F_MEM), ..Default::default() };
        for i in k - 2..k { b.recs[i].o = nop }
        b.recs[k - 3].o = Op { f: nop.f | to.f & F_TARGET, ..nop };
        b.recs[k].o = Op { op: op::FILL, dst: x.0, doff: x.1, c: len.imm as u32, imm: value.imm & 0xFF, ..nop };
        b.recs[k].call = None;
        changed = true;
    }
    changed
}

/// Destination, source and size of the call at `k` if it is a copy of a fixed size.
fn memcpy_args(b: &Body, k: usize, names: &Names) -> Option<(Op, Op, u32)> {
    let o = b.recs[k].o;
    if o.op != op::CALL || !names.copies.contains(&o.c) && !names.moves.contains(&o.c) || o.f & F_TARGET != 0 { return None }
    if b.recs.get(k + 1).is_some_and(|n| n.o.op == op::RETGET) { return None }
    let [to, from, len] = [b.recs[k - 3].o, b.recs[k - 2].o, b.recs[k - 1].o];
    if [to, from, len].iter().any(|a| a.op != op::ARG || a.w != 8 || a.f & (F_STACK | F_FLOAT) != 0) { return None }
    if (from.f | len.f) & F_TARGET != 0 || (to.f | from.f) & F_BIMM != 0 || len.f & F_BIMM == 0 { return None }
    // In the order of the parameters, with either convention.
    COPY_ARGS.contains(&(to.cc, from.cc, len.cc)).then_some(())?;
    Some((to, from, u32::try_from(len.imm).ok()?))
}

/// The records of a call with three arguments, which cannot unwind: memcpy, memmove or memset.
fn call_records(r: &Rec, linux: bool, callee: u32, args: [Op; 3]) -> [Rec; 4] {
    let (x, y, z) = COPY_ARGS[linux as usize];
    let base = Op { f: r.o.f & (F_RSP | F_RBX | F_MEM), ..Default::default() };
    let arg = |cc, a: Op| Rec { o: Op { op: op::ARG, w: 8, cc, f: base.f | a.f & F_BIMM, a: a.a, aoff: a.aoff, imm: a.imm, ..base }, call: None, ..*r };
    [arg(x, args[0]), arg(y, args[1]), arg(z, args[2]), Rec { o: Op { op: op::CALL, c: callee, ..base }, call: None, ..*r }]
}

/// Copies of variables that are filled with one value become fills too, and a large value that is
/// loaded just to be stored is copied directly. Variables that this leaves without a use go away.
fn follow_fills(b: &mut Body, names: &Names) -> bool {
    if !b.recs.iter().any(|r| r.o.op == op::FILL || r.o.op == op::STORE && r.o.c > 64) { return false }
    let c = count(b);
    let target = targets(b);
    let number = |imm: i64| Op { f: F_BIMM, imm, ..Default::default() };
    let mut with = vec![];
    let mut changed = false;
    for i in 0..b.recs.len() {
        let r = b.recs[i];
        let o = r.o;
        if o.op == op::FILL && o.c <= 64 {
            // In parts, which other passes know more about.
            let (mut at, mut recs) = (0, vec![]);
            while at < o.c {
                let w = [8, 4, 2, 1].into_iter().find(|w| at + w <= o.c).unwrap();
                let imm = extend(0x0101_0101_0101_0101u64.wrapping_mul(o.imm as u64) as i64, w, true);
                recs.push(Rec { o: Op { op: op::CONST, w: w as u8, dst: o.dst, doff: o.doff + at, imm, f: if at == 0 { o.f } else { o.f & !F_TARGET }, ..Default::default() }, ..r });
                at += w;
            }
            with.push((i, recs));
            continue;
        }
        let s = match o.op { op::COPY => (o.a, o.aoff), op::STORE if o.f & F_BIMM == 0 && o.cc == 0 && o.c > 64 => (o.b, o.boff), _ => continue };
        let used = c[s.0 as usize];
        if used.opaque > 0 || used.writes != 1 { continue }
        let w = used.writer as usize;
        let p = b.recs[w].o;
        if p.op == op::FILL && p.doff <= s.1 && s.1 + o.c <= p.doff + p.c {
            if o.op == op::COPY {
                b.recs[i].o = Op { op: op::FILL, dst: o.dst, doff: o.doff, c: o.c, imm: p.imm, f: o.f, ..Default::default() };
                changed = true;
            } else if let Some(&fill) = names.fills.iter().next() && o.imm == 0 {
                with.push((i, call_records(&r, names.linux, fill, [o, number(p.imm), number(o.c as i64)]).to_vec()));
            }
        } else if p.op == op::LOAD && p.cc == 0 && o.op == op::STORE && used.reads == 1 && (p.dst, p.doff, p.c) == (s.0, s.1, o.c)
            && (o.imm, p.imm) == (0, 0) && w < i && i - w < 16 && !target[w + 1..=i].iter().any(|t| *t)
            // Nothing in between may write memory, or the pointer.
            && b.recs[w + 1..i].iter().all(|r| matches!(r.o.op, op::NOP | op::DEAD) || pure(&r.o) && {
                let (fields, n) = refs(&r.o);
                fields[..n].iter().all(|f| f.2 == How::Read || f.2 == How::Write && get(&r.o, f.0).0 != p.a && c[get(&r.o, f.0).0 as usize].opaque == 0)
            })
        {
            b.recs[w].o = Op { f: p.f & F_TARGET, ..Default::default() };
            with.push((i, call_records(&r, names.linux, MOVE, [o, p, number(o.c as i64)]).to_vec()));
        }
    }
    if with.is_empty() { return changed }
    for (i, recs) in &mut with { recs[0].o.f |= b.recs[*i].o.f & F_TARGET }
    if !names.linux { b.out_area = b.out_area.max(32) }
    replace(b, with);
    true
}

/// Large copies become calls.
fn call_memcpy(b: &mut Body, m: &mut Module) {
    let mut with = vec![];
    for (i, r) in b.recs.iter().enumerate() {
        let o = r.o;
        if !matches!(o.op, op::COPY | op::LOAD | op::STORE | op::FILL) || o.op != op::FILL && (o.c <= 64 || o.f & F_BIMM != 0 || o.op != op::COPY && o.cc != 0) { continue }
        if o.op == op::COPY && (o.a, o.aoff) == (o.dst, o.doff) { with.push((i, vec![Rec { o: Op { f: o.f, ..Default::default() }, ..*r }])); continue }
        let base = Op { f: o.f & !F_TARGET, ..Default::default() };
        let mut recs = vec![];
        let mut pointer = |o: Op| {
            b.slots.push(Local { size: 8, log_align: 3, width: 8, scope: r.scope, ..Default::default() });
            let dst = b.slots.len() as u32 - 1;
            recs.push(Rec { o: Op { dst, ..o }, ..*r });
            Op { a: dst, ..Default::default() }
        };
        let lea = |s: S| Op { op: op::LEA, a: s.0, aoff: s.1, ..base };
        // What loads and stores use as an address
        let plus = Op { op: op::BIN, cc: bin::ADD, w: 8, f: base.f | F_BIMM, a: o.a, aoff: o.aoff, imm: o.imm, ..base };
        let number = |imm: i64| Op { f: F_BIMM, imm, ..Default::default() };
        let (name, x, y) = match o.op {
            op::COPY => ("memcpy", pointer(lea((o.dst, o.doff))), pointer(lea((o.a, o.aoff)))),
            op::LOAD => ("memcpy", pointer(lea((o.dst, o.doff))), pointer(plus)),
            op::STORE => ("memcpy", pointer(plus), pointer(lea((o.b, o.boff)))),
            _ => ("memset", pointer(lea((o.dst, o.doff))), number(o.imm)),
        };
        recs.extend(call_records(r, m.linux, m.symbol(name), [x, y, number(o.c as i64)]));
        recs[0].o.f |= o.f & F_TARGET;
        b.out_area = b.out_area.max(if m.linux { 0 } else { 32 });
        with.push((i, recs));
    }
    if !with.is_empty() { replace(b, with) }
}

/// Calls of memcpy and memmove for a few bytes: loads all of them, then stores them.
fn open_copies(b: &mut Body, names: &Names) -> bool {
    let mut changed = false;
    for k in 3..b.recs.len() {
        let r = b.recs[k];
        let Some((to, from, n)) = memcpy_args(b, k, names) else { continue };
        if n > 64 { continue }
        let base = r.o.f & (F_RSP | F_RBX | F_MEM);
        let nop = Op { f: base, ..Default::default() };
        for i in k - 2..=k { b.recs[i].o = nop }
        b.recs[k - 3].o = Op { f: nop.f | to.f & F_TARGET, ..nop };
        if n > 0 {
            b.slots.push(Local { size: n, scope: r.scope, log_align: n.next_power_of_two().trailing_zeros().min(4) as u8, width: if scalar(n) { n as u8 } else { 0 }, ..Default::default() });
            let s = b.slots.len() as u32 - 1;
            b.recs[k - 1].o = Op { op: op::LOAD, a: from.a, aoff: from.aoff, c: n, dst: s, ..nop };
            b.recs[k].o = Op { op: op::STORE, a: to.a, aoff: to.aoff, c: n, b: s, ..nop };
        }
        b.recs[k].call = None;
        changed = true;
    }
    changed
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
        if o.op == op::OVF && c[o.c as usize].reads == 0 && c[o.c as usize].opaque == 0 {
            // Only the result matters, not whether it overflowed.
            c[o.c as usize].writes -= 1;
            b.recs[i].o = Op { op: op::BIN, c: 0, ..o };
            changed = true;
            continue;
        }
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
enum Known { No, Const(i64), Address(u32, u32), Symbol(u32, i64) }

/// Follows constants and addresses of slots through variables that are written once.
fn known_values(b: &mut Body, names: &Names) -> bool {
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
                } else if let Known::Symbol(s, off) = at(o.a, o.aoff) {
                    match names.constant(s, off.wrapping_add(o.imm), o.c) {
                        Known::Const(v) => new = constant((o.dst, o.doff), o.c, v),
                        Known::Symbol(s, off) => new = names.address(s, off, (o.dst, o.doff), keep),
                        _ => {}
                    }
                },
                op::CALLP => if let Known::Symbol(s, 0) = at(o.a, o.aoff) {
                    new = Op { op: op::CALL, a: 0, aoff: 0, c: s, ..o };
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
                    Known::Symbol(s, off) if o.c == 8 => new = names.address(s, off, (o.dst, o.doff), keep),
                    _ => {}
                },
                op::EXT if scalar(w) && scalar(o.cc as u32) && o.cc <= o.w => {
                    new = Op { op: op::COPY, w: 0, f: keep, cc: 0, c: o.cc as u32, ..o };
                }
                op::EXT if w <= 8 && o.cc <= 8 => if let Known::Const(v) = at(o.a, o.aoff) {
                    new = constant((o.dst, o.doff), o.cc as u32, extend(v, w, sg));
                },
                op::UN if scalar(w) => if let Known::Const(v) = at(o.a, o.aoff) {
                    let (v, bits) = (extend(v, w, false) as u64, 64 - 8 * w);
                    let r = match o.cc {
                        un::NEG => Some((w, (v as i64).wrapping_neg())),
                        un::NOT => Some((w, !v as i64)),
                        un::BSWAP => Some((w, (v.swap_bytes() >> bits) as i64)),
                        un::CLZ => Some((4, (v.leading_zeros() - bits) as i64)),
                        un::CTZ => Some((4, v.trailing_zeros().min(8 * w) as i64)),
                        un::POPCNT => Some((4, v.count_ones() as i64)),
                        _ => None,
                    };
                    if let Some((w, v)) = r { new = constant((o.dst, o.doff), w, v) }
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
                        } else if o.op == op::BIN && o.cc == bin::ADD && w == 8 && let Known::Symbol(s, off) = at(o.a, o.aoff)
                            && let Some(off) = off.checked_add(y).filter(|x| *x == *x as i32 as i64)
                        {
                            new = names.address(s, off, (o.dst, o.doff), keep);
                        } else if let Known::Address(s, off) = at(o.a, o.aoff) && w == 8
                            && let Some(v) = match (o.op, o.cc) {
                                // How well variables are aligned is known, and that they have an address.
                                (op::BIN, bin::AND) if y >= 0 && y < 1 << b.slots[s as usize].log_align => Some(off as i64 & y),
                                (op::CMP, cmp::EQ | cmp::NE) if y == 0 => Some((o.cc == cmp::NE) as i64),
                                _ => None,
                            }
                        {
                            new = constant((o.dst, o.doff), if o.op == op::CMP { 1 } else { w }, v);
                        } else if o.op == op::BIN && !sg && w <= 8 && (y as u64).is_power_of_two() && y > 1 && matches!(o.cc, bin::DIV | bin::REM)
                            || o.op == op::BIN && o.cc == bin::MUL && y > 1 && (y as u64).is_power_of_two()
                        {
                            let (cc, imm) = match o.cc {
                                bin::DIV => (bin::SHR, y.trailing_zeros() as i64),
                                bin::REM => (bin::AND, y - 1),
                                _ => (bin::SHL, y.trailing_zeros() as i64),
                            };
                            new = Op { cc, b: 0, boff: 0, f: o.f | F_BIMM, imm, ..o };
                        } else if o.op == op::BIN && y == 0 && matches!(o.cc, bin::ADD | bin::SUB | bin::OR | bin::XOR | bin::SHL | bin::SHR)
                            || o.op == op::BIN && y == 1 && matches!(o.cc, bin::MUL | bin::DIV)
                        {
                            new = Op { op: op::COPY, w: 0, cc: 0, f: keep, c: w, dst: o.dst, doff: o.doff, a: o.a, aoff: o.aoff, ..Default::default() };
                        }
                    }
                }
                op::SELECT => if let Known::Const(v) = known[o.c as usize] {
                    let (a, aoff) = if v & 0xff != 0 { (o.a, o.aoff) } else { (o.b, o.boff) };
                    new = Op { op: op::COPY, w: 0, f: o.f, c: w, dst: o.dst, doff: o.doff, a, aoff, ..Default::default() };
                },
                op::BRZ | op::BRNZ | op::BREQ if scalar(w) && matches!(at(o.a, o.aoff), Known::Const(_)) => if let Known::Const(v) = at(o.a, o.aoff) {
                    let v = extend(v, w, false);
                    let taken = match o.op { op::BRZ => v == 0, op::BRNZ => v != 0, _ => v == o.imm };
                    new = Op { op: if taken { op::JMP } else { op::NOP }, f: o.f, c: if taken { o.c } else { 0 }, ..Default::default() };
                },
                op::BREQ if o.imm == 0 && scalar(w) => new = Op { op: op::BRZ, ..o },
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
            if !matches!(new.op, op::CONST | op::LEA | op::SYMADDR) { continue }
            let u = c[new.dst as usize];
            if new.doff == 0 && u.writes == 1 && u.opaque == 0 && !u.odd && u.writer == i as u32 {
                known[new.dst as usize] = match new.op {
                    op::CONST if new.w <= 8 => Known::Const(new.imm),
                    op::LEA if new.f & F_STACK == 0 => Known::Address(new.a, new.aoff),
                    op::SYMADDR if matches!(new.cc, access::DIRECT | access::GOT) => Known::Symbol(new.c, new.imm),
                    _ => Known::No,
                };
            }
        }
    }
    changed
}

impl Names {
    /// What is in memory that never changes.
    fn constant(&self, s: u32, off: i64, w: u32) -> Known {
        let Some(d) = self.constants.get(&s).map(|i| &self.data[*i]) else { return Known::No };
        if off < 0 || off as u64 + w as u64 > d.bytes.len() as u64 || !scalar(w) { return Known::No }
        let off = off as usize;
        if d.relative.iter().any(|r| (r.0 as usize) < off + w as usize && off < r.0 as usize + 8) { return Known::No }
        let mut bytes = [0; 8];
        bytes[..w as usize].copy_from_slice(&d.bytes[off..off + w as usize]);
        let v = i64::from_le_bytes(bytes);
        match d.relocs.iter().find(|r| (r.0 as usize) < off + w as usize && off < r.0 as usize + 8) {
            None => Known::Const(v),
            Some(&(at, to)) if at as usize == off && w == 8 && v == v as i32 as i64
                && matches!(self.linkage[to as usize], (Linkage::Import | Linkage::Export | Linkage::Local, false)) => Known::Symbol(to, v),
            _ => Known::No,
        }
    }
    fn address(&self, s: u32, off: i64, dst: S, f: u8) -> Op {
        let cc = if self.linux && self.linkage[s as usize].0 != Linkage::Local { access::GOT } else { access::DIRECT };
        Op { op: op::SYMADDR, cc, c: s, imm: off, f, dst: dst.0, doff: dst.1, ..Default::default() }
    }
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

/// Small sets of numbers, in order
fn insert(set: &mut Few, x: u32) -> bool {
    set.binary_search(&x).map_err(|at| set.insert(at, x)).is_err()
}
fn has(set: &Few, x: u32) -> bool { set.binary_search(&x).is_ok() }

/// Gives the parts of structs slots of their own, where no record needs them together.
fn split_slots(b: &mut Body) -> bool {
    let c = count(b);
    let n = b.slots.len();
    let glued = |s: usize| b.slots[s].glued != 0 || b.slots.get(s + 1).is_some_and(|l| l.glued != 0);
    let free: Vec<bool> = (0..n).map(|s| c[s].opaque == 0 && b.slots[s].size > 1 && b.slots[s].size <= 4096 && !glued(s)).collect();
    // Often there is nothing to do.
    if !b.recs.iter().any(|r| {
        let (fields, k) = refs(&r.o);
        fields[..k].iter().any(|&(f, w, _)| { let s = get(&r.o, f); free[s.0 as usize] && (s.1 > 0 || w < b.slots[s.0 as usize].size) })
    }) { return false }
    // Places where a slot may be cut, and ranges that must stay whole.
    let mut cuts: Vec<Few> = vec![smallvec![]; n];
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
            insert(&mut cuts[s.0 as usize], s.1);
            insert(&mut cuts[s.0 as usize], s.1 + w);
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
                for a in add { more |= insert(&mut cuts[y.0 as usize], a) }
            }
        }
        if !more { break }
    }
    let mut bad: Vec<Few> = (0..n).map(|s| cuts[s].iter().copied().filter(|c| whole[s].iter().any(|r| r.0 < *c && *c < r.1)).collect()).collect();
    loop {
        let mut more = false;
        for &(d, s, len) in &soft {
            for (x, y) in [(d, s), (s, d)] {
                if !free_at(x.0) || !free_at(y.0) { continue }
                // Also where the limit above left the sides different.
                let add: Vec<u32> = cuts[y.0 as usize].iter().copied().filter(|c| *c > y.1 && *c < y.1 + len).filter(|c| {
                    let other = c - y.1 + x.1;
                    !has(&cuts[x.0 as usize], other) || has(&bad[x.0 as usize], other)
                }).collect();
                for a in add { more |= insert(&mut bad[y.0 as usize], a) }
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
        let mut at: Vec<u32> = cuts[s].iter().copied().filter(|c| !has(&bad[s], *c) && *c < l.size).collect();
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
    // Sums of a variable and a constant.
    let mut sum_of: FxHashMap<u32, (u32, i64)> = Default::default();
    for i in 0..b.recs.len() {
        if target[i] { copy_of.clear(); sum_of.clear() }
        let mut o = b.recs[i].o;
        let (fields, n) = refs(&o);
        for &(f, _, how) in &fields[..n] {
            let s = get(&o, f);
            if how == How::Read && s.1 == 0 && let Some(&from) = copy_of.get(&s.0) {
                set(&mut o, f, (from, 0));
                changed = true;
            }
        }
        if let Some(&(from, by)) = sum_of.get(&o.a) && o.aoff == 0 {
            let sum = o.op == op::BIN && o.cc == bin::ADD && o.w == 8 && o.f & F_BIMM != 0;
            let total = o.imm.wrapping_add(by);
            if (sum || matches!(o.op, op::LOAD | op::STORE)) && total == total as i32 as i64 {
                (o.a, o.imm) = (from, total);
                changed = true;
            }
        }
        for &(f, w, how) in &fields[..n] {
            if how == How::Write {
                let s = get(&o, f);
                for s in s.0..=s.0 + reaches_rest(&b.slots, s, w) as u32 {
                    copy_of.remove(&s);
                    copy_of.retain(|_, from| *from != s);
                    sum_of.remove(&s);
                    sum_of.retain(|_, from| from.0 != s);
                }
            }
        }
        if o.op == op::COPY && o.a != o.dst && simple((o.dst, o.doff), o.c) && simple((o.a, o.aoff), o.c) {
            copy_of.insert(o.dst, o.a);
        }
        if o.op == op::BIN && o.cc == bin::ADD && o.w == 8 && o.f & F_BIMM != 0 && o.a != o.dst
            && simple((o.dst, o.doff), 8) && simple((o.a, o.aoff), 8) { sum_of.insert(o.dst, (o.a, o.imm)); }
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

// --- branches ---

/// Replaces records with others, at ascending places.
fn replace(b: &mut Body, with: Vec<(usize, Vec<Rec>)>) {
    let old = std::mem::take(&mut b.recs);
    let mut at = Vec::with_capacity(old.len() + 1);
    let mut with = with.into_iter().peekable();
    for (i, r) in old.into_iter().enumerate() {
        at.push(b.recs.len() as u32);
        match with.next_if(|w| w.0 == i) { Some(w) => b.recs.extend(w.1), None => b.recs.push(r) }
    }
    at.push(b.recs.len() as u32);
    // New jumps already name their old target, like the others.
    for r in &mut b.recs {
        if is_branch(&r.o) { r.o.c = at[r.o.c as usize] }
        if r.o.op == op::THUNK { (r.o.a, r.o.c) = (at[r.o.a as usize], at[r.o.c as usize]) }
        if let Some((pad, _)) = &mut r.call && *pad != u32::MAX { *pad = at[*pad as usize] }
    }
    if b.funclet != u32::MAX { b.funclet = at[b.funclet as usize] }
}

/// `if c { x = a } else { x = b }` becomes a conditional move, as such branches are often hard to
/// predict.
fn select_values(b: &mut Body) -> bool {
    let mut jumps = vec![0u32; b.recs.len() + 1];
    for r in &b.recs { successors(r, 0, |t| jumps[t as usize] += (t != 0) as u32) }
    // At most one simple assignment, and where control goes after it.
    let arm = |at: u32| -> Option<(Option<Rec>, u32)> {
        let r = b.recs.get(at as usize)?;
        let simple = r.o.f & F_MEM == 0 && match r.o.op { op::COPY => scalar(r.o.c), op::CONST => scalar(r.o.w as u32), _ => false };
        if r.o.op == op::JMP { return Some((None, r.o.c)) }
        if !simple { return None }
        let n = b.recs.get(at as usize + 1)?;
        Some((Some(*r), if n.o.op == op::JMP && jumps[at as usize + 1] == 0 { n.o.c } else { at + 1 }))
    };
    let size = |o: &Op| if o.op == op::COPY { o.c } else { o.w as u32 };
    let (mut with, mut slots) = (vec![], vec![]);
    let mut i = 0;
    while i + 1 < b.recs.len() {
        let r = b.recs[i];
        let o = r.o;
        i += 1;
        if !matches!(o.op, op::BRZ | op::BRNZ) || o.w != 1 || o.f & F_MEM != 0 || o.c as usize <= i || jumps[i] != 0 { continue }
        let Some((first, join)) = arm(i as u32) else { continue };
        let second = if join == o.c { None } else {
            match arm(o.c) { Some((s, j)) if j == join && jumps[o.c as usize] == 1 => s, _ => continue }
        };
        let (Some(x), other) = (match first { Some(_) => (first, second), None => (second, first) }) else { continue };
        let to = (x.o.dst, x.o.doff);
        let w = size(&x.o);
        if other.is_some_and(|y| (y.o.dst, y.o.doff) != to || size(&y.o) != w) { continue }
        let base = Op { f: o.f & F_RSP, ..Default::default() };
        let mut recs = vec![];
        let mut value = |side: Option<Rec>| match side {
            None => to,
            Some(y) if y.o.op == op::COPY => (y.o.a, y.o.aoff),
            Some(y) => {
                slots.push(Local { size: w, scope: r.scope, log_align: w.trailing_zeros() as u8, width: w as u8, ..Default::default() });
                let s = ((b.slots.len() + slots.len()) as u32 - 1, 0);
                recs.push(Rec { o: Op { dst: s.0, doff: 0, f: base.f, ..y.o }, call: None, ..r });
                s
            }
        };
        let (mut no, mut yes) = (value(first), value(second));
        // The first way is the one without a jump.
        if o.op == op::BRZ { (no, yes) = (yes, no) }
        recs.push(Rec { o: Op { op: op::SELECT, w: w as u8, dst: to.0, doff: to.1, a: yes.0, aoff: yes.1, b: no.0, boff: no.1, c: o.a, ..base }, call: None, ..r });
        recs.push(Rec { o: Op { op: op::JMP, c: join, ..base }, call: None, ..r });
        recs[0].o.f |= o.f & F_TARGET;
        if o.aoff != 0 { continue }
        with.push((i - 1, recs));
        i = join.max(i as u32) as usize;
    }
    if with.is_empty() { return false }
    b.slots.extend(slots);
    replace(b, with);
    compact(b);
    true
}

// --- lifetimes ---

/// Jumps and what follows them. `from[i]` is the first record of block `i`; one more entry ends the
/// list. With `calls`, a call with a landing pad ends its block.
fn blocks(b: &Body, calls: bool) -> Vec<u32> {
    let t = targets(b);
    let starts = |i: usize| i == 0 || t[i] || {
        let r = &b.recs[i - 1];
        is_branch(&r.o) || ends_block(&r.o) || calls && r.call.is_some_and(|c| c.0 != u32::MAX)
    };
    (0..b.recs.len()).filter(|&i| starts(i)).chain([b.recs.len()]).map(|i| i as u32).collect()
}

fn successors(r: &Rec, next: u32, mut each: impl FnMut(u32)) {
    if is_branch(&r.o) { each(r.o.c) }
    if r.o.op == op::THUNK { each(r.o.a); each(r.o.c) }
    if let Some((pad, _)) = r.call && pad != u32::MAX { each(pad) }
    if !ends_block(&r.o) { each(next) }
}

/// When each variable holds a value that is still needed. Record `i` reads at time 2i and writes at
/// 2i + 1.
struct Life {
    /// Whether the rest is known for a slot: it is always written as a whole.
    tracked: Vec<bool>,
    /// Inclusive stretches of time, in order.
    spans: Vec<Spans>,
    defs: Vec<Few>,
    /// Times and slots of writes that nothing reads.
    unread: Vec<(u32, u32)>,
}

type Spans = SmallVec<[(u32, u32); 2]>;
type Few = SmallVec<[u32; 4]>;

/// None if the function is too large.
fn lifetimes(b: &Body) -> Option<Life> {
    let n = b.slots.len();
    let c = count(b);
    let mut tracked: Vec<bool> = (0..n).map(|s| {
        let pair = b.slots[s].glued != 0 || b.slots.get(s + 1).is_some_and(|l| l.glued != 0);
        c[s].opaque == 0 && !pair && c[s].writes > 0
    }).collect();
    for r in &b.recs {
        let (fields, k) = refs(&r.o);
        for &(f, w, how) in &fields[..k] {
            let s = get(&r.o, f).0 as usize;
            if how == How::Write && w != b.slots[s].size { tracked[s] = false }
        }
    }
    let from = blocks(b, true);
    let count = from.len() - 1;
    let block_of = |i: u32| from.partition_point(|x| *x <= i) - 1;

    // Only variables that some block reads before writing them can live across blocks.
    let mut number = vec![u32::MAX; n];
    let mut crossing = vec![];
    let mut written = vec![u32::MAX; n];
    for k in 0..count {
        for r in &b.recs[from[k] as usize..from[k + 1] as usize] {
            let (fields, m) = refs(&r.o);
            for &(f, _, how) in &fields[..m] {
                let s = get(&r.o, f).0 as usize;
                if how == How::Read && tracked[s] && written[s] != k as u32 && number[s] == u32::MAX {
                    number[s] = crossing.len() as u32;
                    crossing.push(s);
                }
            }
            for &(f, _, how) in &fields[..m] { if how == How::Write { written[get(&r.o, f).0 as usize] = k as u32 } }
        }
    }
    let words = crossing.len().div_ceil(64);
    if words * count > 1 << 20 { return None }
    let (mut reads, mut kills) = (vec![0u64; words * count], vec![0u64; words * count]);
    for k in 0..count {
        for r in &b.recs[from[k] as usize..from[k + 1] as usize] {
            let (fields, m) = refs(&r.o);
            for want in [How::Read, How::Write] {
                for &(f, _, how) in &fields[..m] {
                    let x = number[get(&r.o, f).0 as usize];
                    if how != want || x == u32::MAX { continue }
                    let (at, bit) = (k * words + x as usize / 64, 1u64 << (x % 64));
                    if how == How::Write { kills[at] |= bit } else if kills[at] & bit == 0 { reads[at] |= bit }
                }
            }
        }
    }
    let mut next: Vec<Few> = vec![smallvec![]; count];
    let mut before: Vec<Few> = vec![smallvec![]; count];
    for k in 0..count {
        successors(&b.recs[from[k + 1] as usize - 1], from[k + 1], |t| if (t as usize) < b.recs.len() {
            let t = block_of(t) as u32;
            next[k].push(t);
            before[t as usize].push(k as u32);
        });
    }
    let (mut live_in, mut live_out) = (reads.clone(), vec![0u64; words * count]);
    let mut todo: Vec<u32> = (0..count as u32).collect();
    let mut queued = vec![true; count];
    while let Some(k) = todo.pop() {
        let k = k as usize;
        queued[k] = false;
        let mut more = false;
        for w in 0..words {
            let out = next[k].iter().fold(0, |a, t| a | live_in[*t as usize * words + w]);
            live_out[k * words + w] = out;
            let new = reads[k * words + w] | out & !kills[k * words + w];
            more |= new != live_in[k * words + w];
            live_in[k * words + w] = new;
        }
        if more {
            for &p in &before[k] { if !std::mem::replace(&mut queued[p as usize], true) { todo.push(p) } }
        }
    }

    // Walking backwards gives the spans in reverse.
    let mut spans: Vec<Spans> = vec![smallvec![]; n];
    let mut defs: Vec<Few> = vec![smallvec![]; n];
    let mut until = vec![u32::MAX; n];
    let mut open = vec![];
    let mut unread = vec![];
    for k in (0..count).rev() {
        let (start, end) = (2 * from[k], 2 * from[k + 1] - 1);
        for (w, bits) in live_out[k * words..(k + 1) * words].iter().enumerate() {
            let mut bits = *bits;
            while bits != 0 {
                let s = crossing[w * 64 + bits.trailing_zeros() as usize];
                until[s] = end;
                open.push(s);
                bits &= bits - 1;
            }
        }
        for i in (from[k]..from[k + 1]).rev() {
            let r = &b.recs[i as usize];
            let (fields, m) = refs(&r.o);
            for &(f, _, how) in &fields[..m] {
                let s = get(&r.o, f).0 as usize;
                if how == How::Write && tracked[s] {
                    let to = std::mem::replace(&mut until[s], u32::MAX);
                    if to == u32::MAX { unread.push((2 * i + 1, s as u32)); }
                    spans[s].push((2 * i + 1, if to == u32::MAX { 2 * i + 1 } else { to }));
                    defs[s].push(2 * i + 1);
                }
            }
            for &(f, _, how) in &fields[..m] {
                let s = get(&r.o, f).0 as usize;
                if how == How::Read && tracked[s] && until[s] == u32::MAX { until[s] = 2 * i; open.push(s) }
            }
        }
        for s in open.drain(..) {
            let to = std::mem::replace(&mut until[s], u32::MAX);
            if to != u32::MAX { spans[s].push((start, to)) }
        }
    }
    for s in 0..n { spans[s].reverse(); defs[s].reverse() }
    unread.sort_unstable();
    Some(Life { tracked, spans, defs, unread })
}

impl Life {
    fn live(&self, s: u32, time: u32) -> bool {
        let v = &self.spans[s as usize];
        let i = v.partition_point(|x| x.0 <= time);
        i > 0 && time <= v[i - 1].1
    }
}

/// Removes results that are never read.
fn remove_unread(b: &mut Body, life: &Life) -> bool {
    let mut changed = false;
    for i in 0..b.recs.len() {
        let o = b.recs[i].o;
        if !pure(&o) { continue }
        let (fields, n) = refs(&o);
        let dead = fields[..n].iter().all(|&(f, _, how)| {
            let s = get(&o, f).0;
            how != How::Write || life.unread.binary_search(&(2 * i as u32 + 1, s)).is_ok()
        });
        if dead {
            b.recs[i].o = Op { f: o.f & F_TARGET, ..Default::default() };
            changed = true;
        }
    }
    changed
}

/// Gives values that live within one block variables of their own.
fn split_values(b: &mut Body, life: &Life) -> bool {
    let before = b.slots.len();
    let from = blocks(b, true);
    let mut left: Vec<u32> = life.defs.iter().map(|d| d.len() as u32).collect();
    let mut now: FxHashMap<u32, u32> = Default::default();
    for k in 0..from.len() - 1 {
        now.clear();
        for i in from[k]..from[k + 1] {
            let mut o = b.recs[i as usize].o;
            let (fields, n) = refs(&o);
            for &(f, _, how) in &fields[..n] {
                let s = get(&o, f);
                if how == How::Read && let Some(new) = now.get(&s.0) { set(&mut o, f, (*new, s.1)) }
            }
            for &(f, _, how) in &fields[..n] {
                let s = get(&b.recs[i as usize].o, f).0;
                if how != How::Write || !life.tracked[s as usize] { continue }
                now.remove(&s);
                let v = &life.spans[s as usize];
                let to = v[v.partition_point(|x| x.0 <= 2 * i + 1) - 1].1;
                if left[s as usize] > 1 && to < 2 * from[k + 1] - 1 {
                    left[s as usize] -= 1;
                    b.slots.push(b.slots[s as usize]);
                    let new = b.slots.len() as u32 - 1;
                    now.insert(s, new);
                    set(&mut o, f, (new, 0));
                }
            }
            b.recs[i as usize].o = o;
        }
    }
    b.slots.len() != before
}

/// Makes one variable of the two sides of a copy, unless one is written while the other is needed.
fn merge_copies(b: &mut Body, mut life: Life) -> bool {
    let mut into: Vec<u32> = (0..b.slots.len() as u32).collect();
    fn find(into: &mut [u32], mut s: u32) -> u32 {
        while into[s as usize] != s { into[s as usize] = into[into[s as usize] as usize]; s = into[s as usize] }
        s
    }
    // Copies between the two sides do not count as writes.
    let mut copies: FxHashMap<u32, (u32, u32)> = Default::default();
    for (i, r) in b.recs.iter().enumerate() {
        if r.o.op == op::COPY && life.tracked[r.o.a as usize] && life.tracked[r.o.dst as usize] {
            copies.insert(2 * i as u32 + 1, (r.o.dst, r.o.a));
        }
    }
    let mut changed = false;
    for i in 0..b.recs.len() {
        let o = b.recs[i].o;
        if o.op != op::COPY { continue }
        let (x, y) = (find(&mut into, o.dst), find(&mut into, o.a));
        let (l, m) = (b.slots[x as usize], b.slots[y as usize]);
        if x == y || !life.tracked[x as usize] || !life.tracked[y as usize] || l.size != m.size || o.c != l.size
            || life.defs[x as usize].len() + life.defs[y as usize].len() > 200 { continue }
        let clash = [(x, y), (y, x)].iter().any(|&(d, other)| life.defs[d as usize].iter().any(|t| {
            life.live(other, *t) && !copies.get(t).is_some_and(|&(p, q)| {
                let (p, q) = (find(&mut into, p), find(&mut into, q));
                p == d && q == other
            })
        }));
        if clash { continue }
        let (sx, sy) = (std::mem::take(&mut life.spans[x as usize]), std::mem::take(&mut life.spans[y as usize]));
        let mut all = sx;
        all.extend(sy);
        all.sort_unstable();
        let mut merged = Spans::new();
        for s in all {
            match merged.last_mut() {
                Some(p) if s.0 <= p.1 => p.1 = p.1.max(s.1),
                _ => merged.push(s),
            }
        }
        life.spans[y as usize] = merged;
        let d = std::mem::take(&mut life.defs[x as usize]);
        life.defs[y as usize].extend(d);
        life.defs[y as usize].sort_unstable();
        life.defs[y as usize].dedup();
        into[x as usize] = y;
        let s = &mut b.slots[y as usize];
        if l.scope != s.scope { s.scope = 0 }
        s.log_align = s.log_align.max(l.log_align);
        s.width = if scalar(s.size) { s.size as u8 } else { 0 };
        changed = true;
    }
    if changed {
        for r in &mut b.recs {
            let (fields, n) = refs(&r.o);
            for &(f, ..) in &fields[..n] {
                let s = get(&r.o, f);
                let to = find(&mut into, s.0);
                set(&mut r.o, f, (to, s.1));
            }
        }
    }
    changed
}

// --- registers ---

/// Registers that the encoder does not use itself, as far as `spoils` allows, and that functions
/// preserve for their callers. In the order of `saved_reg` in kernels/codegen.h.
const WIN_SAVED: [u8; 7] = [3, 6, 7, 12, 13, 14, 15];
const SYSV_SAVED: [u8; 5] = [3, 12, 13, 14, 15];
const WIN_FREE: [u8; 4] = [8, 9, 10, 11];
const SYSV_FREE: [u8; 6] = [6, 7, 8, 9, 10, 11];
/// Vector registers count from 16. Windows functions preserve most of them, which would cost too much.
const WIN_FLOAT: [u8; 4] = [19, 20, 17, 18];
const SYSV_FLOAT: [u8; 12] = [19, 20, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31];

/// Which of the other registers, as a bit mask, a record changes.
fn spoils(o: &Op) -> u32 {
    match o.op {
        op::NOP | op::CONST | op::COPY | op::LOAD | op::STORE | op::LEA | op::SYMADDR | op::CMP | op::UN | op::EXT | op::SELECT
        | op::JMP | op::BRZ | op::BRNZ | op::BREQ | op::RETGET | op::RETSET | op::RET | op::TRAP | op::FENCE | op::PAUSE
        | op::SETAL | op::FBIN | op::FCMP | op::FSQRT | op::I2F | op::F2F => 0,
        op::BIN | op::OVF if o.w <= 8 => 0,
        // Those of parameters are in use from the start of the function.
        op::ARG | op::PARAM => if o.f & F_STACK != 0 { 0 } else { 1 << waits_in(o) },
        op::VEC if o.w > 16 => !0,
        op::VEC | op::F2I => 7 << 16,
        _ => !0,
    }
}

/// Whether a reference to all of a slot can be to a register instead. The same as `plain` and `fits`
/// in kernels/codegen.h.
fn fits(o: &Op, f: Field) -> bool {
    if o.f & F_MEM != 0 { return false }
    let w = o.w as u32;
    match o.op {
        op::COPY => scalar(o.c),
        op::LOAD | op::STORE => scalar(o.c) || f == Field::A,
        op::EXT => w <= 8 && o.cc <= 8,
        op::CONST | op::BIN | op::CMP | op::OVF | op::UN | op::SELECT | op::BRZ | op::BRNZ | op::BREQ => scalar(w),
        op::SYMADDR | op::CALLP | op::TAIL => true,
        op::LEA => f == Field::Dst,
        op::ARG | op::RETSET | op::PARAM | op::RETGET => o.f & F_FLOAT == 0 && scalar(w),
        op::FCMP | op::F2I => f == Field::Dst,
        op::I2F => f == Field::A,
        // Vector registers get their value from there.
        op::VEC => match f {
            Field::A => o.imm >> vec::AGPR & 1 != 0 || matches!(o.imm >> vec::AW & 7, 2 | 3),
            Field::B => o.imm >> vec::UNARY & 1 != 0 && o.imm >> vec::AGPR & 1 != 0 || o.imm >> vec::BGPR & 1 != 0
                || matches!(o.imm >> if o.imm >> vec::UNARY & 1 != 0 { vec::AW } else { vec::BW } & 7, 2 | 3),
            Field::Dst => matches!(o.w, 4 | 8) || o.w < 4 && matches!((o.imm >> vec::RES & 7) as u8, vec::GPR | vec::FLAGS | vec::ECX),
            Field::C => false,
        },
        _ => false,
    }
}

/// Register of an argument or parameter.
fn waits_in(o: &Op) -> u8 { o.cc + 16 * (o.f & F_FLOAT != 0) as u8 }

/// Same as `fits` for vector registers, and whether the record does arithmetic there.
fn fits_float(o: &Op, f: Field) -> (bool, bool) {
    if o.f & F_MEM != 0 { return (false, false) }
    let size = o.w == 4 || o.w == 8;
    match o.op {
        op::CONST => (size, false),
        op::COPY => (matches!(o.c, 4 | 8 | 16), false),
        op::LOAD | op::STORE => (f == if o.op == op::LOAD { Field::Dst } else { Field::B } && matches!(o.c, 4 | 8 | 16), false),
        op::VEC => (match f {
            Field::A => o.imm >> vec::AGPR & 1 == 0 && matches!(o.imm >> vec::AW & 7, 3 | 4),
            Field::B if o.imm >> vec::UNARY & 1 != 0 => o.imm >> vec::AGPR & 1 == 0 && matches!(o.imm >> vec::AW & 7, 3 | 4),
            Field::B => o.imm >> vec::BGPR & 1 == 0 && matches!(o.imm >> vec::BW & 7, 3 | 4),
            Field::C => o.imm >> vec::HASC & 1 != 0,
            Field::Dst => matches!(o.w, 4 | 8 | 16) && matches!((o.imm >> vec::RES & 7) as u8, vec::A | vec::XMM0),
        }, true),
        op::FBIN | op::FSQRT | op::F2F => (size, true),
        op::FCMP | op::F2I => (size && f != Field::Dst, true),
        op::I2F => (f == Field::Dst, true),
        op::ARG | op::RETSET | op::PARAM | op::RETGET => (size && o.f & F_FLOAT != 0 && o.f & F_STACK == 0, false),
        _ => (false, false),
    }
}

/// Loads and stores add two registers by themselves, and shift one of them by up to 3.
fn index_addresses(b: &mut Body) {
    let sum = |o: &Op| o.op == op::BIN && o.cc == bin::ADD && o.w == 8 && o.f & (F_BIMM | F_MEM) == 0 && o.a != o.b;
    let access = |o: &Op| matches!(o.op, op::LOAD | op::STORE) && o.cc == 0 && scalar(o.c) && o.f & F_MEM == 0;
    if !b.recs.windows(2).any(|r| sum(&r[0].o) && access(&r[1].o)) { return }
    let Some(life) = lifetimes(b) else { return };
    let from = blocks(b, true);
    // The last record that reads what record i writes, if all that do are in its block.
    let last = |b: &Body, i: usize, end: usize| {
        let d = b.recs[i].o.dst as usize;
        if !life.tracked[d] { return None }
        let x = life.spans[d].iter().find(|x| x.0 == 2 * i as u32 + 1)?;
        (x.1 % 2 == 0 && x.1 < 2 * end as u32).then_some(x.1 as usize / 2)
    };
    let writes = |b: &Body, s: u32, range: std::ops::Range<usize>| b.recs[range].iter().any(|r| {
        let (fields, n) = refs(&r.o);
        fields[..n].iter().any(|&(f, _, how)| how != How::Read && get(&r.o, f).0 == s)
    });
    for k in 0..from.len() - 1 {
        let (start, end) = (from[k] as usize, from[k + 1] as usize);
        for i in start..end {
            let o = b.recs[i].o;
            if !sum(&o) || !life.tracked[o.a as usize] || !life.tracked[o.b as usize] || o.dst == o.a || o.dst == o.b { continue }
            let Some(e) = last(b, i, end) else { continue };
            let users = b.recs[i + 1..=e].iter().all(|r| {
                let (fields, n) = refs(&r.o);
                fields[..n].iter().all(|&(f, _, how)| get(&r.o, f).0 != o.dst || f == Field::A && access(&r.o) || r.o.op == op::LOAD && how == How::Write)
            });
            if !users || writes(b, o.a, i..e) || writes(b, o.b, i..e) { continue }
            let (mut base, mut index, mut shift, mut shifted) = (o.a, o.b, 0, None);
            for (x, y) in [(o.b, o.a), (o.a, o.b)] {
                let Some(h) = (start..i).rev().find(|h| writes(b, x, *h..h + 1)) else { continue };
                let s = b.recs[h].o;
                if s.op != op::BIN || s.cc != bin::SHL || s.w != 8 || s.f & (F_BIMM | F_MEM) != F_BIMM || !(0..4).contains(&s.imm) { continue }
                if !life.tracked[s.a as usize] || last(b, h, end) != Some(i) || writes(b, s.a, h..e) { continue }
                // Loads that were changed above may read it later than before.
                let used = |r: &Rec, want| { let (v, n) = refs(&r.o); v[..n].iter().any(|&(f, _, how)| (how == How::Read) == want && get(&r.o, f).0 == x) };
                let only = !b.recs[h + 1..i].iter().any(|r| used(r, true))
                    && b.recs[i + 1..end].iter().find(|r| used(r, true) || used(r, false)).is_none_or(|r| !used(r, true));
                if !only { continue }
                (base, index, shift, shifted) = (y, s.a, s.imm as u8, Some(h));
                break;
            }
            for r in &mut b.recs[i + 1..=e] {
                if access(&r.o) && r.o.a == o.dst {
                    r.o.a = base;
                    r.o.cc = INDEXED + shift;
                    if r.o.op == op::LOAD { r.o.b = index } else { r.o.dst = index }
                }
            }
            for h in std::iter::once(i).chain(shifted) { b.recs[h].o = Op { f: b.recs[h].o.f & !(F_BIMM | F_SIGNED), ..Default::default() } }
        }
    }
    compact(b);
}

/// Gives registers to the most used variables. Returns what goes into `Func::regs`, or None if the
/// function is too large to know lifetimes. The frame pass then decides.
fn assign_registers(b: &mut Body, win: bool) -> Option<u32> {
    let Some(life) = lifetimes(b) else {
        // That pass assumes that variables of a statement do not live around loops.
        b.slots.iter_mut().for_each(|l| l.scope = 0);
        return None;
    };
    let n = b.recs.len();
    let mut depth = vec![0i32; n + 1];
    for (i, r) in b.recs.iter().enumerate() {
        if is_branch(&r.o) && r.o.c as usize <= i { depth[r.o.c as usize] += 1; depth[i + 1] -= 1 }
    }
    let mut ok: Vec<bool> = (0..b.slots.len()).map(|s| life.tracked[s] && scalar(b.slots[s].size)).collect();
    let mut float: Vec<bool> = (0..b.slots.len()).map(|s| life.tracked[s] && (scalar(b.slots[s].size) || b.slots[s].size == 16)).collect();
    let mut arithmetic = vec![false; b.slots.len()];
    let mut weight = vec![0u32; b.slots.len()];
    // First and last reference, and how many.
    let mut seen = vec![(u32::MAX, 0u32, 0u32); b.slots.len()];
    // Used where it cannot come straight from the record before, like the second part of an address.
    let mut index = vec![false; b.slots.len()];
    // Operands of instructions that first move others to xmm0 to xmm2.
    let mut vector = vec![false; b.slots.len()];
    let mut level = 0;
    for (i, r) in b.recs.iter().enumerate() {
        level += depth[i];
        let (fields, m) = refs(&r.o);
        for &(f, ..) in &fields[..m] {
            let (s, off) = get(&r.o, f);
            let s = s as usize;
            ok[s] &= fits(&r.o, f) && off == 0;
            let (can, does) = fits_float(&r.o, f);
            float[s] &= can && off == 0;
            arithmetic[s] |= does || b.slots[s].size == 16;
            vector[s] |= r.o.op == op::VEC;
            index[s] |= r.o.op == op::VEC || r.o.op == op::STORE && r.o.cc >= INDEXED && f == Field::Dst;
            weight[s] = weight[s].saturating_add(1 << (3 * level.min(5)));
            seen[s] = (seen[s].0.min(i as u32), i as u32, seen[s].2 + 1);
        }
    }
    // How many records up to each one spoil a register.
    let whole = if win { WIN_FREE.len() } else { SYSV_FREE.len() };
    let free: Vec<u8> = if win { [&WIN_FREE[..], &WIN_FLOAT].concat() } else { [&SYSV_FREE[..], &SYSV_FLOAT].concat() };
    let saved: &[u8] = if win { &WIN_SAVED } else { &SYSV_SAVED };
    let spoiled: Vec<Vec<u32>> = free.iter().map(|r| {
        let mut k = 0;
        std::iter::once(0).chain(b.recs.iter().map(|x| { k += spoils(&x.o) >> r & 1; k })).collect()
    }).collect();

    let mut list: Vec<usize> = (0..b.slots.len()).filter(|&s| {
        b.slots[s].width = if ok[s] { b.slots[s].size as u8 } else { 0 };
        b.slots[s].reg = 0;
        // What one record passes to the next needs no place at all.
        float[s] &= arithmetic[s];
        float[s] || ok[s] && seen[s].2 >= 2 && !(seen[s].2 == 2 && !index[s] && seen[s].1 - seen[s].0 == 1)
    }).collect();
    list.sort_by_key(|&s| (std::cmp::Reverse(weight[s]), s));
    let mut taken: Vec<Vec<(u32, u32)>> = vec![vec![]; free.len() + saved.len()];
    // Parameters arrive in registers, and arguments wait in them for the call.
    for (i, r) in b.recs.iter().enumerate() {
        let span = match r.o.op {
            op::PARAM => (0, 2 * i as u32),
            op::ARG => {
                let call = b.recs[i..].iter().position(|x| matches!(x.o.op, op::CALL | op::CALLP | op::TAIL)).unwrap_or(n - i);
                (2 * i as u32 + 1, 2 * (i + call) as u32)
            }
            _ => continue,
        };
        if r.o.f & F_STACK == 0 && let Some(k) = free.iter().position(|x| *x == waits_in(&r.o)) { taken[k].push(span) }
    }
    let mut used = 0;
    for s in list {
        let spans = &life.spans[s];
        let fits = |taken: &[(u32, u32)]| spans.iter().all(|x| {
            let i = taken.partition_point(|t| t.1 < x.0);
            i == taken.len() || taken[i].0 > x.1
        });
        // Records that read or write at the ends of a span may still spoil the register.
        let kept = |r: usize| spans.iter().all(|x| {
            let (from, to) = (x.0.div_ceil(2), (x.1 + 1) / 2);
            from >= to || spoiled[r][from as usize] == spoiled[r][to as usize]
        });
        let range = if float[s] { whole..free.len() } else { 0..whole };
        let choice = range.into_iter().find(|&r| !(vector[s] && matches!(free[r], 16..19)) && kept(r) && fits(&taken[r])).or_else(|| (0..saved.len()).filter(|_| !float[s]).find(|&r| {
            // Another register must pay for saving and restoring it.
            (r < used || weight[s] >= 4) && fits(&taken[free.len() + r])
        }).map(|r| { used = used.max(r + 1); free.len() + r }));
        let Some(r) = choice else { continue };
        b.slots[s].reg = if r < free.len() { free[r] } else { saved[r - free.len()] };
        for x in spans {
            let i = taken[r].partition_point(|t| t.0 < x.0);
            taken[r].insert(i, *x);
        }
    }
    Some(used as u32)
}

// --- order of the code ---

/// Jumps to jumps go straight to the end.
fn shorten_jumps(b: &mut Body) {
    for i in 0..b.recs.len() {
        if !is_branch(&b.recs[i].o) || b.recs[i].o.f & F_MEM != 0 { continue }
        for _ in 0..8 {
            match b.recs.get(b.recs[i].o.c as usize) {
                Some(r) if r.o.op == op::JMP && r.o.f & F_MEM == 0 => b.recs[i].o.c = r.o.c,
                _ => break,
            }
        }
    }
    compact(b);
}

/// Where the values that a block leaves decide the tests that follow it, goes to the outcome directly.
/// Like from the end of a function that returned `Some`, to the code for that.
fn thread_jumps(b: &mut Body) -> bool {
    /// Numbers that slots hold: slot, offset, width, value.
    #[derive(Clone, Default)]
    struct Env(Vec<(u32, u32, u32, i64)>);
    impl Env {
        fn get(&self, s: S, w: u32) -> Option<i64> {
            self.0.iter().find(|x| (x.0, x.1) == s && x.2 >= w).map(|x| extend(x.3, w, false))
        }
        /// Takes note of what a record writes. Returns whether that is a number.
        fn step(&mut self, o: &Op, c: &[Count], slots: &[Local]) -> bool {
            let w = o.w as u32;
            let sg = o.f & F_SIGNED != 0;
            let value = if o.f & F_MEM != 0 { None } else { match o.op {
                op::CONST if scalar(w) => Some((w, o.imm)),
                op::COPY if scalar(o.c) => self.get((o.a, o.aoff), o.c).map(|v| (o.c, v)),
                op::EXT if scalar(w) && scalar(o.cc as u32) => self.get((o.a, o.aoff), w).map(|v| (o.cc as u32, extend(v, w, sg))),
                op::BIN | op::CMP if scalar(w) => {
                    let y = if o.f & F_BIMM != 0 { Some(o.imm) } else { self.get((o.b, o.boff), w) };
                    self.get((o.a, o.aoff), w).zip(y).and_then(|(x, y)| fold(o, extend(x, w, sg), extend(y, w, sg)))
                        .map(|v| (if o.op == op::CMP { 1 } else { w }, v))
                }
                _ => None,
            } };
            let (fields, n) = refs(o);
            for &(f, w, how) in &fields[..n] {
                if how == How::Read { continue }
                let s = get(o, f);
                let last = s.0 + reaches_rest(slots, s, w) as u32;
                self.0.retain(|x| x.0 < s.0 || x.0 > last || (last == s.0 && (x.1 + x.2 <= s.1 || s.1 + w <= x.1)));
            }
            let Some((w, v)) = value else { return false };
            if c[o.dst as usize].opaque == 0 && !reaches_rest(slots, (o.dst, o.doff), w) { self.0.push((o.dst, o.doff, w, extend(v, w, false))) }
            true
        }
        /// Whether a branch is taken.
        fn decides(&self, o: &Op) -> Option<bool> {
            if o.f & F_MEM != 0 || !scalar(o.w as u32) { return None }
            let v = self.get((o.a, o.aoff), o.w as u32)?;
            Some(match o.op { op::BRZ => v == 0, op::BRNZ => v != 0, _ => v == extend(o.imm, o.w as u32, false) })
        }
    }
    if b.recs.len() > LARGE { return false }
    let c = count(b);
    let end = b.funclet.min(b.recs.len() as u32);
    let from = blocks(b, false);
    // Follows control from record t: what to do on the way, and where it gets to.
    let follow = |b: &Body, mut env: Env, t: u32| {
        let (mut t, mut way, mut decided) = (t, vec![], None);
        for _ in 0..16 {
            if t >= end { break }
            let r = &b.recs[t as usize];
            match r.o.op {
                op::NOP => t += 1,
                op::JMP if r.o.f & F_MEM == 0 => t = r.o.c,
                op::BRZ | op::BRNZ | op::BREQ => {
                    let Some(taken) = env.decides(&r.o) else { break };
                    t = if taken { r.o.c } else { t + 1 };
                    decided = Some((t, way.len()));
                }
                _ => {
                    if way.len() == 4 || !env.step(&r.o, &c, &b.slots) { break }
                    way.push(*r);
                    t += 1;
                }
            }
        }
        decided.filter(|d| d.0 < end).map(|(t, n)| { way.truncate(n); (t, way) })
    };
    let mut with = vec![];
    let mut changed = false;
    for k in 0..from.len() - 1 {
        if from[k + 1] > end { break }
        let mut env = Env::default();
        let i = from[k + 1] as usize - 1;
        for r in &b.recs[from[k] as usize..=i] { if !is_branch(&r.o) { env.step(&r.o, &c, &b.slots); } }
        let r = b.recs[i];
        if r.o.f & F_MEM != 0 || ends_block(&r.o) && r.o.op != op::JMP { continue }
        let jump = |t: u32| Rec { o: Op { op: op::JMP, f: r.o.f & F_RSP, c: t, ..Default::default() }, call: None, ..r };
        if r.o.op == op::JMP {
            if let Some((t, mut way)) = follow(b, env, r.o.c) { way.push(jump(t)); with.push((i, way)) }
            continue;
        }
        let mut first = r;
        let mut after = env.clone();
        if is_branch(&r.o) && scalar(r.o.w as u32) && c[r.o.a as usize].opaque == 0 {
            // The test itself tells something, too.
            let zero = |v: i64| (r.o.a, r.o.aoff, r.o.w as u32, v);
            match r.o.op {
                op::BRZ => env.0.insert(0, zero(0)),
                op::BREQ => env.0.insert(0, zero(extend(r.o.imm, r.o.w as u32, false))),
                _ => after.0.insert(0, zero(0)),
            }
        }
        if is_branch(&r.o) && let Some((t, way)) = follow(b, env, r.o.c) && way.is_empty() && t != r.o.c {
            first.o.c = t;
            b.recs[i].o.c = t;
            changed = true;
        }
        if let Some((t, mut way)) = follow(b, after, i as u32 + 1) {
            way.insert(0, first);
            way.push(jump(t));
            with.push((i, way));
        }
    }
    changed |= !with.is_empty();
    if !with.is_empty() { replace(b, with) }
    changed
}

/// Puts blocks where control gets to them without jumps, and code that ends in a panic last.
fn arrange(b: &mut Body) {
    shorten_jumps(b);
    let end = b.funclet.min(b.recs.len() as u32);
    let from = blocks(b, false);
    let count = from.partition_point(|x| *x < end);
    if from[count] != end { return }
    let block_of = |t: u32| from.partition_point(|x| *x <= t) - 1;
    let last = |k: usize| &b.recs[from[k + 1] as usize - 1];
    let cold: Vec<bool> = (0..count).map(|k| last(k).o.op == op::TRAP).collect();
    let mut placed = vec![false; count];
    let mut order: Vec<usize> = vec![];
    let (mut todo, mut later) = (vec![0], vec![]);
    // Code that only a funclet returns to.
    for r in &b.recs[end as usize..] {
        successors(r, end, |t| if t < end { later.push(block_of(t)) });
    }
    while let Some(k) = todo.pop().or_else(|| later.pop()) {
        let mut k: usize = k;
        while !std::mem::replace(&mut placed[k], true) {
            order.push(k);
            for r in &b.recs[from[k] as usize..from[k + 1] as usize] {
                if let Some((pad, _)) = r.call && pad < end { later.push(block_of(pad)) }
                if is_branch(&r.o) && r.o.op != op::JMP && r.o.c < end {
                    let t = block_of(r.o.c);
                    if cold[t] { later.push(t) } else { todo.push(t) }
                }
            }
            let r = last(k);
            let next = if r.o.op == op::JMP { r.o.c } else if ends_block(&r.o) { break } else { from[k + 1] };
            if next >= end { break }
            let way = block_of(next);
            k = if cold[way] && matches!(r.o.op, op::BRZ | op::BRNZ) && r.o.c < end { later.push(way); block_of(r.o.c) } else { way };
        }
    }
    let mut at = vec![u32::MAX; b.recs.len() + 1];
    let mut out: Vec<Rec> = Vec::with_capacity(b.recs.len());
    for (i, &k) in order.iter().enumerate() {
        let follows = order.get(i + 1).map(|k| from[*k]);
        let recs = &b.recs[from[k] as usize..from[k + 1] as usize];
        at[from[k] as usize] = out.len() as u32;
        out.extend(recs);
        let r = recs[recs.len() - 1];
        let next = if r.o.op == op::JMP { out.pop(); r.o.c } else if ends_block(&r.o) { continue } else { from[k + 1] };
        if follows == Some(next) {
            continue;
        }
        let jump = Rec { o: Op { op: op::JMP, f: r.o.f & F_RSP, c: next, ..Default::default() }, call: None, ..r };
        // Loops test their condition at the end: repeats what is at the start of a short block.
        let head = (next < end && placed_before(&at, next)).then(|| block_of(next)).filter(|h| {
            let h = &b.recs[from[*h] as usize..from[*h + 1] as usize];
            h.len() <= 6 && is_branch(&h[h.len() - 1].o) && h[h.len() - 1].o.op != op::JMP && h[..h.len() - 1].iter().all(|r| pure(&r.o))
        });
        if let Some(h) = head {
            out.extend(&b.recs[from[h] as usize..from[h + 1] as usize]);
            out.push(Rec { o: Op { c: from[h + 1], ..jump.o }, ..jump });
        } else {
            out.push(jump);
        }
    }
    for i in end..b.recs.len() as u32 {
        at[i as usize] = out.len() as u32;
        out.push(b.recs[i as usize]);
    }
    at[b.recs.len()] = out.len() as u32;
    for r in &mut out {
        if is_branch(&r.o) { r.o.c = at[r.o.c as usize] }
        if r.o.op == op::THUNK { (r.o.a, r.o.c) = (at[r.o.a as usize], at[r.o.c as usize]) }
        if let Some((pad, _)) = &mut r.call && *pad != u32::MAX { *pad = at[*pad as usize] }
    }
    if b.funclet != u32::MAX { b.funclet = at[b.funclet as usize] }
    b.recs = out;
    // Two-way branches whose first way is not next: turn them around.
    flip_branches(b);
    compact(b);
}

fn placed_before(at: &[u32], t: u32) -> bool { at[t as usize] != u32::MAX }

/// `if c goto next; goto x; next:` becomes `if !c goto x; next:`.
fn flip_branches(b: &mut Body) {
    let t = targets(b);
    for i in 0..b.recs.len().saturating_sub(2) {
        let (o, j) = (b.recs[i].o, b.recs[i + 1].o);
        if matches!(o.op, op::BRZ | op::BRNZ) && j.op == op::JMP && o.c == i as u32 + 2 && !t[i + 1] {
            b.recs[i].o = Op { op: if o.op == op::BRZ { op::BRNZ } else { op::BRZ }, c: j.c, ..o };
            b.recs[i + 1].o = Op { f: j.f & F_RSP, ..Default::default() };
        }
    }
}
