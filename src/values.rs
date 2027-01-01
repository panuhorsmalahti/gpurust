//! Values that are computed more often than needed: moves those that stay the same out of loops, and
//! uses earlier results again. What memory can change meanwhile follows from what Rust promises about
//! references in parameters, which are the same promises that LLVM relies on.
use super::*;

/// `imm` of a `PARAM` that is a pointer: bits that say what is known about it, then the number of
/// bytes that are readable for as long as the function runs.
pub const UNIQUE: i64 = 1;
pub const FROZEN: i64 = 2;
pub const SIZE: u32 = 8;
/// `imm` of an `ARG` that is a pointer: `FROZEN` if nothing is ever written through it, or this if the
/// callee forgets it in the end.
pub const LENT: i64 = 4;

/// Jumps between blocks, and which blocks are always passed on the way to another.
struct Graph {
    from: Vec<u32>,
    before: Vec<Few>,
    /// Number in an order where blocks come before those they lead to, or MAX if nothing leads here.
    order: Vec<u32>,
    /// The closest block that is always passed first, or the block itself for the first one.
    above: Vec<u32>,
}

impl Graph {
    fn new(b: &Body) -> Option<Graph> {
        let from = blocks(b, true);
        let count = from.len() - 1;
        let block_of = |i: u32| from.partition_point(|x| *x <= i) as u32 - 1;
        let (mut next, mut before): (Vec<Few>, Vec<Few>) = (vec![smallvec![]; count], vec![smallvec![]; count]);
        for k in 0..count {
            successors(&b.recs[from[k + 1] as usize - 1], from[k + 1], |t| if (t as usize) < b.recs.len() {
                let t = block_of(t);
                next[k].push(t);
                before[t as usize].push(k as u32);
            });
        }
        if count == 0 { return None }
        let mut order = vec![u32::MAX; count];
        let mut list = vec![];
        let mut seen = vec![false; count];
        let mut stack = vec![(0u32, 0usize)];
        seen[0] = true;
        while let Some((k, i)) = stack.last_mut() {
            match next[*k as usize].get(*i) {
                Some(&t) => {
                    *i += 1;
                    if !std::mem::replace(&mut seen[t as usize], true) { stack.push((t, 0)) }
                }
                None => { list.push(*k); stack.pop(); }
            }
        }
        list.reverse();
        for (i, k) in list.iter().enumerate() { order[*k as usize] = i as u32 }
        let mut above = vec![u32::MAX; count];
        above[0] = 0;
        loop {
            let mut changed = false;
            for &k in &list[1..] {
                let mut best = u32::MAX;
                for &p in &before[k as usize] {
                    if above[p as usize] == u32::MAX { continue }
                    if best == u32::MAX { best = p; continue }
                    let (mut x, mut y) = (p, best);
                    while x != y {
                        if order[x as usize] > order[y as usize] { x = above[x as usize] } else { y = above[y as usize] }
                    }
                    best = x;
                }
                if above[k as usize] != best { above[k as usize] = best; changed = true }
            }
            if !changed { break }
        }
        Some(Graph { from, before, order, above })
    }
    fn block_of(&self, i: u32) -> u32 { self.from.partition_point(|x| *x <= i) as u32 - 1 }
    /// Whether every way to block y passes through x.
    fn dominates(&self, x: u32, mut y: u32) -> bool {
        if self.order[x as usize] == u32::MAX || self.order[y as usize] == u32::MAX { return false }
        while self.order[y as usize] > self.order[x as usize] { y = self.above[y as usize] }
        x == y
    }
    /// Same for records, where reading happens before writing.
    fn passed(&self, x: u32, y: u32) -> bool {
        let (p, q) = (self.block_of(x), self.block_of(y));
        if p == q { x < y && self.order[p as usize] != u32::MAX } else { self.dominates(p, q) }
    }
}

/// What may point to what. Objects are the memory behind a unique pointer from a parameter, or a
/// variable that something takes the address of. Every one has a bit.
struct Memory {
    /// Per slot, the objects that its value may be an address in.
    based: Vec<u64>,
    /// Slots with a value that is certainly an address in an object: its bit.
    root: Vec<u64>,
    /// Slots that are objects
    own: Vec<u64>,
    locals: u64,
    /// Objects with memory that does not change
    frozen: u64,
    /// Objects that code elsewhere may know about, per block. A pointer that it gets later is not
    /// known before.
    escaped: Vec<u64>,
    /// Objects that a call may change because it gets their address, per record.
    passed: FxHashMap<u32, u64>,
    /// Slots that hold a parameter and nothing else: what is known about it.
    param: FxHashMap<u32, i64>,
}

/// Where a record reads memory: a slot with the address or, if `direct`, the slot to read from. Then
/// an offset and a size.
#[derive(Copy, Clone)]
struct Place { direct: bool, at: S, off: i64, size: u32 }

impl Place {
    /// What a load reads, or a copy from a variable that pointers may refer to.
    fn of(o: &Op) -> Place {
        if o.op == op::COPY { Place { direct: true, at: (o.a, 0), off: o.aoff as i64, size: o.c } }
        else { Place { direct: false, at: (o.a, o.aoff), off: o.imm, size: o.c } }
    }
}

impl Memory {
    fn new(b: &Body, c: &[Count], g: &Graph) -> Memory {
        let n = b.slots.len();
        let count = g.before.len();
        let mut m = Memory {
            based: vec![0; n], root: vec![0; n], own: vec![0; n], locals: 0, frozen: 0, escaped: vec![0; count],
            passed: Default::default(), param: Default::default(),
        };
        let single = |s: u32| { let u = c[s as usize]; u.writes == 1 && u.opaque == 0 && !u.odd };
        let mut bit = 1u64;
        for r in &b.recs {
            if r.o.op != op::PARAM || r.o.imm & UNIQUE == 0 || bit == 0 { continue }
            if r.o.doff == 0 && single(r.o.dst) { m.param.insert(r.o.dst, r.o.imm); m.root[r.o.dst as usize] = bit }
            if c[r.o.dst as usize].opaque > 0 { m.escaped[0] |= bit }
            m.based[r.o.dst as usize] |= bit;
            if r.o.imm & FROZEN != 0 { m.frozen |= bit }
            bit <<= 1;
        }
        // The most used variables, if there are too many
        let mut list: Vec<u32> = (0..n as u32).filter(|s| c[*s as usize].opaque > 0 && alone(b, *s)).collect();
        if list.len() > 48 { list.sort_by_key(|s| std::cmp::Reverse(c[*s as usize].reads)) }
        for s in list {
            if bit == 0 { break }
            m.own[s as usize] = bit;
            m.locals |= bit;
            bit <<= 1;
        }
        if bit == 1 { return m }
        // Every address in an object that a record reads
        let read = |m: &Memory, o: &Op| {
            let (fields, n) = refs(o);
            let mut from = 0;
            for &(f, w, how) in &fields[..n] {
                let s = get(o, f);
                if how == How::Opaque { from |= m.own[s.0 as usize] }
                if how != How::Read || f == Field::A && matches!(o.op, op::LOAD | op::STORE) { continue }
                for s in s.0..=s.0 + reaches_rest(&b.slots, s, w) as u32 { from |= m.based[s as usize] }
            }
            from
        };
        let silent = |o: &Op| matches!(o.op, op::CMP | op::FCMP | op::BRZ | op::BRNZ | op::BREQ | op::RETSET | op::LOAD);
        loop {
            let mut changed = false;
            for r in &b.recs {
                let o = &r.o;
                if silent(o) || !pure(o) && o.op != op::VEC { continue }
                let from = read(&m, o);
                if from == 0 { continue }
                let (fields, n) = refs(o);
                for &(f, w, how) in &fields[..n] {
                    if how != How::Write { continue }
                    let s = get(o, f);
                    for s in s.0..=s.0 + reaches_rest(&b.slots, s, w) as u32 {
                        changed |= from & !m.based[s as usize] != 0;
                        m.based[s as usize] |= from;
                    }
                }
            }
            if !changed { break }
        }
        // Sums with other numbers. Code is mostly in order, so that one look at it finds nearly all.
        for r in &b.recs {
            let o = &r.o;
            if o.op == op::LEA && o.f & F_STACK == 0 && o.doff == 0 && single(o.dst) { m.root[o.dst as usize] = m.own[o.a as usize]; continue }
            let sum = o.op == op::BIN && o.w == 8 && matches!(o.cc, bin::ADD | bin::SUB);
            if !sum && !(o.op == op::COPY && o.c == 8) || o.aoff != 0 || o.doff != 0 || !single(o.dst) || c[o.a as usize].opaque > 0 { continue }
            let (x, y) = (o.a as usize, o.b as usize);
            m.root[o.dst as usize] = if o.op == op::COPY || o.f & F_BIMM != 0 || o.boff == 0 && c[y].opaque == 0 && m.based[y] == 0 { m.root[x] }
                else if o.cc == bin::ADD && o.boff == 0 && m.based[x] == 0 { m.root[y] }
                else { 0 };
        }
        // Where addresses get known to others
        let mut pending = 0;
        for k in 0..count {
            for i in g.from[k]..g.from[k + 1] {
                let o = &b.recs[i as usize].o;
                if matches!(o.op, op::CALL | op::CALLP | op::TAIL) {
                    if pending != 0 { m.passed.insert(i, pending); }
                    pending = 0;
                }
                if silent(o) { continue }
                let from = read(&m, o);
                if from == 0 { continue }
                if o.op == op::ARG {
                    if o.imm & FROZEN != 0 { continue }
                    pending |= from;
                    if o.imm & LENT == 0 { m.escaped[k] |= from }
                } else if !pure(o) || writes_memory(o, c) { m.escaped[k] |= from }
            }
        }
        loop {
            let mut changed = false;
            for k in 0..count {
                let new = g.before[k].iter().fold(m.escaped[k], |x, p| x | m.escaped[*p as usize]);
                changed |= new != m.escaped[k];
                m.escaped[k] = new;
            }
            if !changed { break }
        }
        m
    }
    /// Whether record i, in block k, may change what is in some place in memory.
    fn changes(&self, o: &Op, i: u32, k: u32, p: Place, c: &[Count]) -> bool {
        let s = p.at.0 as usize;
        let (root, based) = if p.direct { (self.own[s], self.own[s]) }
            else if p.at.1 == 0 { (self.root[s], self.based[s]) } else { (0, self.based[s]) };
        if root & self.frozen != 0 { return false }
        let hidden = !self.escaped[k as usize];
        // Whether pointers can lead to the place that are, for certain or maybe, addresses in some objects
        let meets = |other: u64, maybe: u64| {
            if root != 0 && other != 0 && root != other && (root | other) & self.locals != 0 { return false }
            !(root & hidden != 0 && maybe & root == 0 || other & hidden != 0 && based & other == 0)
        };
        let apart = |off: i64, size: u32| off + size as i64 <= p.off || p.off + p.size as i64 <= off;
        let direct = || writes_memory(o, c) && {
            let (fields, n) = refs(o);
            fields[..n].iter().any(|&(f, w, how)| how == How::Write && {
                let (x, off) = get(o, f);
                if p.direct { x as usize == s && !apart(off as i64, w) }
                else if self.own[x as usize] != 0 { meets(self.own[x as usize], self.own[x as usize]) }
                else { c[x as usize].opaque > 0 && root == 0 || c.get(x as usize + 1).is_some_and(|c| c.opaque > 0) && root == 0 }
            })
        };
        match o.op {
            op::STORE => {
                if !p.direct && (o.a, o.aoff) == p.at && apart(o.imm, o.c) { return false }
                meets(if o.aoff == 0 { self.root[o.a as usize] } else { 0 }, self.based[o.a as usize])
            }
            op::NOP | op::LOAD | op::JMP | op::BRZ | op::BRNZ | op::BREQ | op::ARG | op::PARAM | op::RETSET | op::TRAP | op::RET | op::PAUSE
            | op::SETAL | op::RETGET | op::DEAD | op::VEC => direct(),
            _ if pure(o) => direct(),
            _ => direct() || root & hidden == 0 || self.passed.get(&i).is_some_and(|x| x & based != 0),
        }
    }
}

/// Whether a record writes to a variable that pointers may refer to.
fn writes_memory(o: &Op, c: &[Count]) -> bool {
    let (fields, n) = refs(o);
    fields[..n].iter().any(|&(f, _, how)| how == How::Write && {
        let s = get(o, f).0 as usize;
        // Or to the second part of a pair
        c[s].opaque > 0 || c.get(s + 1).is_some_and(|c| c.opaque > 0)
    })
}

fn alone(b: &Body, s: u32) -> bool {
    b.slots[s as usize].glued == 0 && b.slots.get(s as usize + 1).is_none_or(|l| l.glued == 0)
}

/// Whether the result of a record is all of a variable that can be in a register.
fn whole_result(b: &Body, c: &[Count], o: &Op) -> bool {
    let (fields, n) = refs(o);
    let mut writes = fields[..n].iter().filter(|f| f.2 == How::Write);
    let Some(&(Field::Dst, w, _)) = writes.next() else { return false };
    writes.next().is_none() && o.doff == 0 && scalar(w) && b.slots[o.dst as usize].size == w && c[o.dst as usize].opaque == 0 && alone(b, o.dst)
}

/// A loop: its first block, the next larger loop, and its blocks.
struct Loop { head: u32, outer: u32, inside: Vec<bool>, size: usize }

fn loops(g: &Graph) -> Vec<Loop> {
    let count = g.before.len();
    let mut list: Vec<Loop> = vec![];
    for h in 0..count as u32 {
        let mut todo: Vec<u32> = g.before[h as usize].iter().copied().filter(|p| g.dominates(h, *p)).collect();
        if todo.is_empty() { continue }
        let mut inside = vec![false; count];
        inside[h as usize] = true;
        let mut size = 1;
        while let Some(k) = todo.pop() {
            if std::mem::replace(&mut inside[k as usize], true) { continue }
            size += 1;
            todo.extend(g.before[k as usize].iter().filter(|p| g.order[**p as usize] != u32::MAX));
        }
        list.push(Loop { head: h, outer: u32::MAX, inside, size });
    }
    list.sort_by_key(|l| std::cmp::Reverse(l.size));
    for i in 0..list.len() {
        let outer = (0..i).rev().find(|&k| list[k].inside[list[i].head as usize]);
        list[i].outer = outer.map_or(u32::MAX, |x| x as u32);
    }
    list
}

/// More variables that live in all of a loop would only move to memory.
const MAX_HOISTED: u32 = 8;

/// Moves loads and arithmetic out of loops that do not change their operands.
pub(super) fn hoist(b: &mut Body) -> bool {
    if !b.recs.iter().enumerate().any(|(i, r)| is_branch(&r.o) && r.o.c as usize <= i) { return false }
    let Some(g) = Graph::new(b) else { return false };
    let loops = loops(&g);
    if loops.is_empty() || loops.len() * g.before.len() > 1 << 20 { return false }
    let c = count(b);
    let memory = Memory::new(b, &c, &g);
    let within = |mut l: u32, outer: u32| loop {
        if l == outer { return true }
        if l == u32::MAX { return false }
        l = loops[l as usize].outer;
    };
    // The innermost loop of every block. The list has the larger ones first.
    let mut inner = vec![u32::MAX; g.before.len()];
    for (i, l) in loops.iter().enumerate() { for (k, x) in l.inside.iter().enumerate() { if *x { inner[k] = i as u32 } } }
    let mut writers: Vec<Few> = vec![smallvec![]; b.slots.len()];
    let mut readers: Vec<Few> = vec![smallvec![]; b.slots.len()];
    for k in 0..g.before.len() as u32 {
        for i in g.from[k as usize]..g.from[k as usize + 1] {
            let (fields, n) = refs(&b.recs[i as usize].o);
            for &(f, w, how) in &fields[..n] {
                let s = get(&b.recs[i as usize].o, f);
                for s in s.0..=s.0 + reaches_rest(&b.slots, s, w) as u32 {
                    if how == How::Write { writers[s as usize].push(inner[k as usize]) } else { readers[s as usize].push(i) }
                }
            }
        }
    }
    // Entered only by ordinary jumps
    let mut plain: Vec<bool> = loops.iter().map(|l| l.head != 0).collect();
    for r in &b.recs {
        if r.o.op == op::THUNK { for (l, x) in loops.iter().zip(&mut plain) { *x &= ![r.o.a, r.o.c].contains(&g.from[l.head as usize]) } }
        if let Some((pad, _)) = r.call && pad != u32::MAX && let Some(l) = loops.iter().position(|l| l.head == g.block_of(pad)) { plain[l] = false }
    }
    let mut moved: Vec<Vec<u32>> = vec![vec![]; loops.len()];
    let mut left = vec![MAX_HOISTED; loops.len()];
    for k in 0..g.before.len() {
        if inner[k] == u32::MAX || g.order[k] == u32::MAX { continue }
        for i in g.from[k]..g.from[k + 1] {
            let o = b.recs[i as usize].o;
            let direct = o.op == op::COPY && c[o.a as usize].opaque > 0 && alone(b, o.a);
            let worth = match o.op {
                op::COPY => direct,
                op::BIN => o.w <= 8 && (o.f & F_BIMM == 0 || o.cc == bin::MUL) && !matches!(o.cc, bin::DIV | bin::REM),
                op::LOAD => o.cc == 0 && o.aoff == 0 && o.imm >= 0
                    && memory.param.get(&o.a).is_some_and(|known| o.imm + o.c as i64 <= known >> SIZE),
                _ => false,
            };
            if !worth || o.f & F_MEM != 0 || b.recs[i as usize].call.is_some() || !whole_result(b, &c, &o) || c[o.dst as usize].writes != 1 { continue }
            if !readers[o.dst as usize].iter().all(|r| g.passed(i, *r)) { continue }
            let (fields, n) = refs(&o);
            let place = Place::of(&o);
            let same_in = |l: u32| fields[..n].iter().all(|&(f, _, how)| how == How::Write || {
                let s = get(&o, f).0 as usize;
                direct || c[s].opaque == 0 && !writers[s].iter().any(|w| within(*w, l))
            }) && (!direct && o.op != op::LOAD || !(0..g.before.len()).filter(|k| loops[l as usize].inside[*k]).any(|k| {
                (g.from[k]..g.from[k + 1]).any(|i| memory.changes(&b.recs[i as usize].o, i, k as u32, place, &c))
            }));
            let (mut l, mut best) = (inner[k], u32::MAX);
            while l != u32::MAX && same_in(l) {
                if plain[l as usize] && left[l as usize] > 0 { best = l }
                l = loops[l as usize].outer;
            }
            if best == u32::MAX { continue }
            left[best as usize] -= 1;
            moved[best as usize].push(i);
            writers[o.dst as usize] = smallvec![loops[best as usize].outer];
        }
    }
    if moved.iter().all(|m| m.is_empty()) { return false }

    // Every loop gets a place in front of it, which only jumps from outside go to.
    let mut front: FxHashMap<u32, usize> = Default::default();
    for (l, m) in moved.iter().enumerate() { if !m.is_empty() { front.insert(g.from[loops[l].head as usize], l); } }
    let gone: FxHashSet<u32> = moved.iter().flatten().copied().collect();
    let old = std::mem::take(&mut b.recs);
    let (mut outside, mut at) = (Vec::with_capacity(old.len() + 1), Vec::with_capacity(old.len() + 1));
    let mut origin = vec![];
    for (i, r) in old.iter().enumerate() {
        let i = i as u32;
        if let Some(&l) = front.get(&i) {
            // The loop may also continue here from the record before.
            if i > 0 && loops[l].inside[g.block_of(i - 1) as usize] && !ends_block(&old[i as usize - 1].o) {
                let base = old[i as usize - 1].o.f & (F_RSP | F_RBX);
                origin.push(i - 1);
                b.recs.push(Rec { o: Op { op: op::JMP, f: base, c: i, ..Default::default() }, call: None, ..old[i as usize - 1] });
            }
            outside.push(b.recs.len() as u32);
            for &k in &moved[l] {
                let r = old[k as usize];
                b.slots[r.o.dst as usize].scope = 0;
                origin.push(u32::MAX);
                b.recs.push(Rec { o: Op { f: r.o.f & !F_TARGET, ..r.o }, scope: 0, ..r });
            }
        } else { outside.push(b.recs.len() as u32) }
        at.push(b.recs.len() as u32);
        origin.push(i);
        b.recs.push(if gone.contains(&i) { Rec { o: Op { f: r.o.f, ..Default::default() }, ..*r } } else { *r });
    }
    outside.push(b.recs.len() as u32);
    at.push(b.recs.len() as u32);
    for (r, from) in b.recs.iter_mut().zip(origin) {
        if is_branch(&r.o) {
            let t = r.o.c;
            let continues = front.get(&t).is_some_and(|l| loops[*l].inside[g.block_of(from) as usize]);
            r.o.c = if continues { at[t as usize] } else { outside[t as usize] };
        }
        if r.o.op == op::THUNK { (r.o.a, r.o.c) = (at[r.o.a as usize], at[r.o.c as usize]) }
        if let Some((pad, _)) = &mut r.call && *pad != u32::MAX { *pad = at[*pad as usize] }
    }
    if b.funclet != u32::MAX { b.funclet = at[b.funclet as usize] }
    true
}

/// What a record computes, apart from where the result goes.
type Key = (u8, u8, u8, u8, S, S, u32, i64);

/// Copies earlier results of the same computation.
pub(super) fn reuse(b: &mut Body) -> bool {
    let Some(g) = Graph::new(b) else { return false };
    let c = count(b);
    let memory = Memory::new(b, &c, &g);
    // Results that stay valid wherever they have been computed, and who did that. Others count until a
    // record changes an operand, memory or the result.
    let mut lasting: FxHashMap<Key, (u32, u32)> = Default::default();
    let mut recent: Vec<(Key, u32)> = vec![];
    // Memory that no record of the function changes
    let mut constant: FxHashMap<(S, i64, u32), bool> = Default::default();
    let once = |s: u32| c[s as usize].writes == 1 && c[s as usize].opaque == 0;
    let mut changed = false;
    // What counts at the end of each block. Blocks start with what all blocks before them agree on.
    let mut ends: Vec<Option<Vec<(Key, u32)>>> = vec![None; g.before.len()];
    for k in 0..g.before.len() {
        recent.clear();
        if g.order[k] == u32::MAX { continue }
        if k > 0 && let Some((first, others)) = g.before[k].split_first() && g.before[k].iter().all(|p| ends[*p as usize].is_some()) {
            let has = |p: u32, x: &(Key, u32)| ends[p as usize].as_ref().unwrap().contains(x);
            recent.extend(ends[*first as usize].as_ref().unwrap().iter().filter(|x| others.iter().all(|p| has(*p, x))));
        }
        for i in g.from[k]..g.from[k + 1] {
            let o = b.recs[i as usize].o;
            let (fields, n) = refs(&o);
            let direct = o.op == op::COPY && c[o.a as usize].opaque > 0 && alone(b, o.a);
            let usable = o.f & F_MEM == 0 && whole_result(b, &c, &o) && match o.op {
                op::BIN | op::UN | op::EXT => o.w <= 8,
                op::LOAD => o.cc == 0,
                op::COPY => direct,
                _ => false,
            } && fields[..n].iter().all(|&(f, w, how)| how == How::Write || {
                let s = get(&o, f);
                direct || c[s.0 as usize].opaque == 0 && !reaches_rest(&b.slots, s, w)
            });
            let key = (o.op, o.w, o.cc, o.f & (F_BIMM | F_SIGNED), (o.a, o.aoff), (o.b, o.boff), o.c, o.imm);
            let mut found = None;
            if usable {
                found = recent.iter().find(|x| x.0 == key).map(|x| x.1)
                    .or_else(|| lasting.get(&key).filter(|x| g.passed(x.1, i)).map(|x| x.0));
                if let Some(from) = found && from != o.dst {
                    let (_, w, _) = fields[..n].iter().find(|f| f.2 == How::Write).unwrap();
                    b.recs[i as usize].o = Op { op: op::COPY, f: o.f & !(F_BIMM | F_SIGNED), dst: o.dst, a: from, c: *w, ..Default::default() };
                    changed = true;
                }
            }
            // What is not valid any more
            if !recent.is_empty() {
                recent.retain(|(key, _)| !matches!(key.0, op::LOAD | op::COPY) || {
                    let (direct, at, off) = if key.0 == op::COPY { (true, (key.4.0, 0), key.4.1 as i64) } else { (false, key.4, key.7) };
                    !memory.changes(&o, i, k as u32, Place { direct, at, off, size: key.6 }, &c)
                });
                for &(f, w, how) in &fields[..n] {
                    if how != How::Write { continue }
                    let s = get(&o, f);
                    let last = s.0 + reaches_rest(&b.slots, s, w) as u32;
                    let hit = |x: u32| s.0 <= x && x <= last;
                    recent.retain(|(key, holder)| !hit(*holder) && !(key.0 != op::COPY && hit(key.4.0)) && !((key.0 == op::BIN && key.3 & F_BIMM == 0) && hit(key.5.0)));
                }
            }
            if usable && found.is_none_or(|from| from == o.dst) {
                let own = fields[..n].iter().any(|&(f, _, how)| how == How::Read && get(&o, f).0 == o.dst);
                if own { continue }
                recent.push((key, o.dst));
                if recent.len() > 64 { recent.remove(0); }
                let fixed = once(o.dst) && fields[..n].iter().all(|&(f, _, how)| how == How::Write || {
                    let s = get(&o, f).0;
                    once(s) && g.passed(c[s as usize].writer, i)
                }) && !direct && (o.op != op::LOAD || *constant.entry(((o.a, o.aoff), o.imm, o.c)).or_insert_with(|| {
                    !(0..g.before.len()).any(|k| (g.from[k]..g.from[k + 1]).any(|i| memory.changes(&b.recs[i as usize].o, i, k as u32, Place::of(&o), &c)))
                }));
                if fixed { lasting.entry(key).or_insert((o.dst, i)); }
            }
            // What was stored can be loaded.
            let fits = |s: S, w: u32| s.1 == 0 && scalar(w) && b.slots[s.0 as usize].size == w && c[s.0 as usize].opaque == 0 && alone(b, s.0);
            if o.op == op::COPY && o.f & F_MEM == 0 && c[o.dst as usize].opaque > 0 && alone(b, o.dst) && fits((o.a, o.aoff), o.c) {
                recent.push(((op::COPY, 0, 0, 0, (o.dst, o.doff), (0, 0), o.c, 0), o.a));
            }
            if o.op == op::STORE && o.cc == 0 && o.f & (F_BIMM | F_MEM) == 0 && fits((o.b, o.boff), o.c)
                && c[o.a as usize].opaque == 0
            {
                recent.push(((op::LOAD, 0, 0, 0, (o.a, o.aoff), (0, 0), o.c, o.imm), o.b));
            }
        }
        ends[k] = Some(recent.clone());
    }
    changed
}

fn opposite(cc: u8) -> u8 {
    match cc { cmp::EQ => cmp::NE, cmp::NE => cmp::EQ, cmp::LT => cmp::GE, cmp::GE => cmp::LT, cmp::LE => cmp::GT, _ => cmp::LE }
}

/// Simpler tests of bools, and of numbers that were made from them. All within stretches of code
/// without jumps.
pub(super) fn simplify_tests(b: &mut Body) -> bool {
    let c = count(b);
    let target = targets(b);
    let mut changed = false;
    // Where each slot was written last
    let mut last: FxHashMap<u32, usize> = Default::default();
    for i in 0..b.recs.len() {
        if target[i] { last.clear() }
        let o = b.recs[i].o;
        // The record that made a value, if its operands are still the same.
        let def = |b: &Body, s: S| -> Option<(usize, Op)> {
            if s.1 != 0 || c[s.0 as usize].opaque > 0 || !alone(b, s.0) { return None }
            let d = *last.get(&s.0)?;
            let o = b.recs[d].o;
            let (fields, n) = refs(&o);
            (o.dst == s.0 && o.f & F_MEM == 0 && whole_result(b, &c, &o) && fields[..n].iter().all(|&(f, _, how)| how == How::Write || {
                let x = get(&o, f).0;
                c[x as usize].opaque == 0 && last.get(&x).is_none_or(|w| *w < d)
            })).then_some((d, o))
        };
        let test = |b: &Body, s: S| def(b, s).filter(|d| d.1.op == op::CMP && d.1.w <= 8);
        // A number that is 0 or 1, as a bool
        let flag = |b: &Body, s: S| def(b, s).filter(|(_, d)| d.op == op::EXT && d.w == 1 && d.f & F_SIGNED == 0
            && d.aoff == 0 && def(b, (d.a, 0)).is_some_and(|x| matches!(x.1.op, op::CMP | op::FCMP))).map(|d| d.1.a);
        let keep = o.f & !(F_BIMM | F_SIGNED);
        let imm = o.f & F_BIMM != 0;
        let mut new = o;
        match o.op {
            _ if o.f & F_MEM != 0 => {}
            op::CMP if imm && o.w <= 8 => {
                if o.f & F_SIGNED == 0 {
                    match (o.cc, o.imm) {
                        (cmp::LE, 0) | (cmp::LT, 1) => (new.cc, new.imm) = (cmp::EQ, 0),
                        (cmp::GT, 0) | (cmp::GE, 1) => (new.cc, new.imm) = (cmp::NE, 0),
                        _ => {}
                    }
                }
                if matches!(new.cc, cmp::EQ | cmp::NE) && matches!(new.imm, 0 | 1) {
                    let same = (new.cc == cmp::EQ) == (new.imm == 1);
                    let (w, s) = match flag(b, (o.a, o.aoff)) { Some(s) => (1, (s, 0)), None => (o.w, (o.a, o.aoff)) };
                    if w == 1 && let Some((_, d)) = test(b, s) && d.a != o.dst {
                        new = Op { f: d.f & (F_BIMM | F_SIGNED) | keep, cc: if same { d.cc } else { opposite(d.cc) }, dst: o.dst, doff: o.doff, ..d };
                    } else if w != o.w {
                        new = Op { w, a: s.0, aoff: 0, ..new };
                    }
                }
            }
            op::SELECT if scalar(o.w as u32) => {
                let cond = test(b, (o.c, 0));
                let known = |s: S, when: u8| match cond {
                    Some((d, t)) if t.cc == when && t.f & F_BIMM != 0 && t.w == o.w && (t.a, t.aoff) == s && last.get(&s.0).is_none_or(|x| *x < d) => Some(extend(t.imm, o.w as u32, false)),
                    _ => def(b, s).filter(|d| d.1.op == op::CONST).map(|d| extend(d.1.imm, o.w as u32, false)),
                };
                let (x, y) = (known((o.a, o.aoff), cmp::EQ), known((o.b, o.boff), cmp::NE));
                let number = Op { f: keep, dst: o.dst, doff: o.doff, ..Default::default() };
                if x.is_some() && x == y {
                    new = Op { op: op::CONST, w: o.w, imm: x.unwrap(), ..number };
                } else if let (Some(0 | 1), Some(0 | 1), Some((d, t))) = (x, y, cond) && (x == Some(1) || c[o.c as usize].reads == 1) {
                    if x == Some(0) { b.recs[d].o.cc = opposite(t.cc) }
                    new = if o.w == 1 { Op { op: op::COPY, c: 1, a: o.c, ..number } } else { Op { op: op::EXT, w: 1, cc: o.w, a: o.c, ..number } };
                }
            }
            op::BRZ | op::BRNZ | op::BREQ => if let Some(s) = flag(b, (o.a, o.aoff)) {
                new = match (o.op, o.imm) {
                    (op::BREQ, 1) => Op { op: op::BRNZ, w: 1, a: s, aoff: 0, imm: 0, ..o },
                    (op::BREQ, x) if x != 0 => Op { f: o.f, ..Default::default() },
                    (op::BRNZ, _) => Op { w: 1, a: s, aoff: 0, ..o },
                    _ => Op { op: op::BRZ, w: 1, a: s, aoff: 0, imm: 0, ..o },
                };
            },
            _ => {}
        }
        if new != o { b.recs[i].o = new; changed = true }
        let (fields, n) = refs(&b.recs[i].o);
        for &(f, w, how) in &fields[..n] {
            if how == How::Read { continue }
            let s = get(&b.recs[i].o, f);
            for s in s.0..=s.0 + reaches_rest(&b.slots, s, w) as u32 { last.insert(s, i); }
        }
    }
    changed
}

/// Moves comparisons to the branch or selection that uses them, which then gets the result without a
/// register.
pub(super) fn sink_tests(b: &mut Body) {
    let c = count(b);
    let target = targets(b);
    for i in 2..b.recs.len() {
        let o = b.recs[i].o;
        let s = match o.op {
            op::BRZ | op::BRNZ | op::BREQ if o.w == 1 && o.aoff == 0 => o.a,
            op::SELECT if o.w <= 8 => o.c,
            _ => continue,
        };
        let u = c[s as usize];
        if u.writes != 1 || u.opaque > 0 || target[i] { continue }
        // Others that moved before changed the numbers of records.
        let Some(j) = (i.saturating_sub(12)..i).rev().find(|j| b.recs[*j].o.op == op::CMP && b.recs[*j].o.dst == s) else { continue };
        if j + 1 >= i || b.recs[j].o.w > 8 || b.recs[j].o.f != o.f & !(F_BIMM | F_SIGNED) | b.recs[j].o.f & (F_BIMM | F_SIGNED) { continue }
        let t = b.recs[j].o;
        let fine = (j + 1..i).all(|k| !target[k] && {
            let r = &b.recs[k];
            let (fields, n) = refs(&r.o);
            !is_branch(&r.o) && !ends_block(&r.o) && r.call.is_none() && fields[..n].iter().all(|&(f, w, how)| if how == How::Read { get(&r.o, f).0 != s } else {
                let x = get(&r.o, f);
                let hit = |y: u32| x.0 <= y && y <= x.0 + reaches_rest(&b.slots, x, w) as u32;
                !hit(t.a) && (t.f & F_BIMM != 0 || !hit(t.b))
            })
        }) && c[t.a as usize].opaque == 0 && (t.f & F_BIMM != 0 || c[t.b as usize].opaque == 0);
        // Jumps to the first of the records still go there.
        if fine { b.recs[j..i].rotate_left(1); if target[j] { b.recs[j].o.f |= F_TARGET } }
    }
}
