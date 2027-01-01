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

/// The comparison that accepts these outcomes, if it is not the same for all of them.
fn accepts(outcomes: u8) -> Option<u8> {
    Some(match outcomes { 1 => cmp::LT, 2 => cmp::EQ, 3 => cmp::LE, 4 => cmp::GT, 5 => cmp::NE, 6 => cmp::GE, _ => return None })
}

/// The numbers that variables can have, no matter when, as signed ones. Only for small numbers that
/// come from comparisons and constants.
struct Ranges { writers: Vec<Few>, known: Vec<bool> }

impl Ranges {
    fn new(b: &Body, c: &[Count]) -> Ranges {
        let mut r = Ranges { writers: vec![smallvec![]; b.slots.len()], known: (0..b.slots.len()).map(|s| c[s].opaque == 0 && !c[s].odd && alone(b, s as u32)).collect() };
        for (i, x) in b.recs.iter().enumerate() {
            let (fields, n) = refs(&x.o);
            for &(f, _, how) in &fields[..n] {
                let s = get(&x.o, f).0 as usize;
                if how == How::Read { continue }
                if f != Field::Dst || !whole_result(b, c, &x.o) { r.known[s] = false }
                r.writers[s].push(i as u32);
            }
        }
        r
    }
    fn of(&self, b: &Body, s: S, w: u32, depth: u32) -> Option<(i64, i64)> {
        if s.1 != 0 || depth > 6 || !self.known[s.0 as usize] || b.slots[s.0 as usize].size != w { return None }
        let list = &self.writers[s.0 as usize];
        if list.is_empty() || list.len() > 4 { return None }
        let mut all: Option<(i64, i64)> = None;
        for &i in list {
            let o = &b.recs[i as usize].o;
            if o.f & F_MEM != 0 { return None }
            let deeper = |s: S, w: u32| self.of(b, s, w, depth + 1);
            let (from, to) = match o.op {
                op::CONST => { let x = extend(o.imm, w, true); (x, x) }
                op::CMP | op::FCMP => (0, 1),
                op::COPY => deeper((o.a, o.aoff), w)?,
                // Not if the sign can be lost
                op::EXT => {
                    let x = deeper((o.a, o.aoff), o.w as u32)?;
                    if x.0 < 0 && o.f & F_SIGNED == 0 || w < o.w as u32 && (x.0 < -128 || x.1 > 127) { return None }
                    x
                }
                op::SELECT => { let (x, y) = (deeper((o.a, o.aoff), w)?, deeper((o.b, o.boff), w)?); (x.0.min(y.0), x.1.max(y.1)) }
                op::BIN if matches!(o.cc, bin::ADD | bin::SUB) => {
                    let x = deeper((o.a, o.aoff), w)?;
                    let y = if o.f & F_BIMM != 0 { let y = extend(o.imm, w, true); (y, y) } else { deeper((o.b, o.boff), w)? };
                    let z = if o.cc == bin::ADD { (x.0.checked_add(y.0)?, x.1.checked_add(y.1)?) } else { (x.0.checked_sub(y.1)?, x.1.checked_sub(y.0)?) };
                    if extend(z.0, w, true) != z.0 || extend(z.1, w, true) != z.1 { return None }
                    z
                }
                op::BIN if o.cc == bin::XOR && o.f & F_BIMM != 0 && o.imm == 1 => deeper((o.a, o.aoff), w).filter(|x| x.0 >= 0 && x.1 <= 1).map(|_| (0, 1))?,
                _ => return None,
            };
            all = Some(all.map_or((from, to), |x| (x.0.min(from), x.1.max(to))));
        }
        all
    }
}

/// What a test of a value against a number comes down to.
#[derive(Copy, Clone, PartialEq, Debug)]
enum Root {
    Known(bool),
    /// The value is equal to the number, or not if `false`.
    Is(S, u32, i64, bool),
    /// Another comparison
    Compare(Op),
}

/// Follows a value that is tested for being `k` to where it came from. `def` finds the record that made a value, if
/// that still has the same operands.
fn root(b: &Body, ranges: &Ranges, def: &dyn Fn(S) -> Option<Op>, mut s: S, mut w: u32, mut k: i64, mut is: bool, depth: u32) -> Root {
    let same = |x: &Op, y: &Op| (x.w, x.a, x.aoff, x.f & (F_BIMM | F_SIGNED)) == (y.w, y.a, y.aoff, y.f & (F_BIMM | F_SIGNED))
        && if x.f & F_BIMM != 0 { x.imm == y.imm } else { (x.b, x.boff) == (y.b, y.boff) };
    for _ in 0..8 {
        k = extend(k, w, true);
        if let Some((from, to)) = ranges.of(b, s, w, 0) {
            if k < from || k > to { return Root::Known(!is) }
            // Other passes know tests for 0 best.
            if (from, to, k) == (0, 1, 1) { (k, is) = (0, !is) }
        }
        let Some(d) = def(s) else { break };
        let from = d.w as u32;
        match d.op {
            op::CONST => return Root::Known((extend(d.imm, w, true) == k) == is),
            op::COPY if d.c >= w => s = (d.a, d.aoff),
            op::EXT if from <= 8 && w as u8 == d.cc => {
                if from < w && extend(extend(k, from, d.f & F_SIGNED != 0), w, true) != k { return Root::Known(!is) }
                (s, w) = ((d.a, d.aoff), from.min(w));
            }
            op::BIN if from == w && d.f & F_BIMM != 0 && matches!(d.cc, bin::ADD | bin::SUB | bin::XOR) => {
                k = match d.cc { bin::ADD => k.wrapping_sub(d.imm), bin::SUB => k.wrapping_add(d.imm), _ => k ^ d.imm };
                s = (d.a, d.aoff);
            }
            op::BIN if from == w && d.cc == bin::SUB => {
                if let Some(t) = three_way(def, &d) {
                    return match k { -1 => Root::Compare(t(if is { 1 } else { 6 })), 0 => Root::Compare(t(if is { 2 } else { 5 })), 1 => Root::Compare(t(if is { 4 } else { 3 })), _ => Root::Known(!is) };
                }
                break;
            }
            op::SELECT if from == w && depth < 3 => {
                let cond = root(b, ranges, def, (d.c, 0), 1, 0, false, depth + 1);
                let x = root(b, ranges, def, (d.a, d.aoff), w, k, is, depth + 1);
                let y = root(b, ranges, def, (d.b, d.boff), w, k, is, depth + 1);
                let not = |r: Root| match r {
                    Root::Known(x) => Root::Known(!x),
                    Root::Is(s, w, k, is) => Root::Is(s, w, k, !is),
                    Root::Compare(o) => Root::Compare(Op { cc: opposite(o.cc), ..o }),
                };
                let equal = |x: Root, y: Root| match (x, y) { (Root::Compare(x), Root::Compare(y)) => x.cc == y.cc && same(&x, &y), _ => x == y };
                // `if c { true } else { c }` and the like
                return match (x, y) {
                    _ if equal(x, y) => x,
                    (Root::Known(true), Root::Known(false)) => cond,
                    (Root::Known(false), Root::Known(true)) => not(cond),
                    (Root::Known(v), t) if equal(t, if v { cond } else { not(cond) }) => t,
                    (t, Root::Known(v)) if equal(t, if v { not(cond) } else { cond }) => t,
                    _ => Root::Is(s, w, k, is),
                };
            }
            op::CMP if w == 1 && from <= 8 && matches!(k, 0 | 1) => return Root::Compare(if (k == 1) == is { d } else { Op { cc: opposite(d.cc), ..d } }),
            _ => break,
        }
    }
    Root::Is(s, w, extend(k, w, true), is)
}

/// `(x > y) - (x < y)`, as a function from outcomes to the comparison that accepts them
fn three_way(def: &dyn Fn(S) -> Option<Op>, d: &Op) -> Option<impl Fn(u8) -> Op + use<>> {
    if d.f & (F_BIMM | F_MEM) != 0 { return None }
    let side = |s: S| {
        let mut x = def(s)?;
        if x.op == op::EXT && x.w == 1 && x.f & F_SIGNED == 0 { x = def((x.a, x.aoff))? }
        (x.op == op::CMP && x.w <= 8).then_some(x)
    };
    let (x, y) = (side((d.a, d.aoff))?, side((d.b, d.boff))?);
    let plain = |o: &Op| Op { cc: 0, dst: 0, doff: 0, f: o.f & (F_BIMM | F_SIGNED), ..*o };
    (x.cc == cmp::GT && y.cc == cmp::LT && plain(&x) == plain(&y)).then_some(move |can: u8| Op { cc: accepts(can).unwrap(), ..x })
}

/// Simpler tests of bools, and of numbers that were made from them. All within stretches of code
/// without jumps.
pub(super) fn simplify_tests(b: &mut Body) -> bool {
    let c = count(b);
    let target = targets(b);
    let ranges = Ranges::new(b, &c);
    let mut changed = false;
    // Branches that need a comparison of their own
    let (mut with, mut slots) = (vec![], vec![]);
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
        let find = |s: S| def(b, s).map(|d| d.1);
        let w = o.w as u32;
        let tested = match o.op {
            _ if o.f & F_MEM != 0 || !scalar(w) => None,
            op::CMP if imm && matches!(o.cc, cmp::EQ | cmp::NE) => Some((o.imm, o.cc == cmp::EQ)),
            op::BRZ => Some((0, true)),
            op::BRNZ => Some((0, false)),
            op::BREQ => Some((o.imm, true)),
            _ => None,
        };
        let simpler = if let Some((k, is)) = tested {
            let r = root(b, &ranges, &find, (o.a, o.aoff), w, k, is, 0);
            (r != Root::Is((o.a, o.aoff), w, extend(k, w, true), is)).then_some(r)
        } else if o.op == op::CMP && imm && scalar(w) && o.f & F_MEM == 0 && let Some(d) = find((o.a, o.aoff)) {
            let signed = o.f & F_SIGNED != 0;
            let low = d.w as u32;
            if d.op == op::EXT && o.w == d.cc && low < w && (d.f & F_SIGNED != 0) == signed && extend(extend(o.imm, low, signed), w, signed) == extend(o.imm, w, signed) {
                Some(Root::Compare(Op { w: d.w, a: d.a, aoff: d.aoff, ..o }))
            } else if d.op == op::BIN && d.cc == bin::SUB && d.w == o.w && signed && let Some(t) = three_way(&find, &d) {
                let can = [-1, 0, 1].into_iter().enumerate().filter(|x| fold(&o, x.1, extend(o.imm, w, true)) == Some(1)).fold(0, |s, x| s | 1 << x.0);
                Some(if matches!(can, 0 | 7) { Root::Known(can == 7) } else { Root::Compare(t(can)) })
            } else { None }
        } else { None };
        // The result is not one of the operands.
        let simpler = simpler.filter(|r| match r { Root::Compare(d) => o.op != op::CMP || d.a != o.dst && (d.f & F_BIMM != 0 || d.b != o.dst), _ => true });
        match o.op {
            _ if o.f & F_MEM != 0 => {}
            op::CMP if let Some(r) = simpler => new = match r {
                Root::Known(x) => Op { op: op::CONST, w: 1, f: keep, dst: o.dst, doff: o.doff, imm: x as i64, ..Default::default() },
                Root::Is(s, w, k, is) => Op { w: w as u8, a: s.0, aoff: s.1, f: keep | F_BIMM, imm: extend(k, w, false), cc: if is { cmp::EQ } else { cmp::NE }, ..o },
                Root::Compare(d) => Op { f: d.f & (F_BIMM | F_SIGNED) | keep, dst: o.dst, doff: o.doff, ..d },
            },
            op::BRZ | op::BRNZ | op::BREQ if let Some(r) = simpler => match r {
                Root::Known(true) => new = Op { op: op::JMP, f: o.f, c: o.c, ..Default::default() },
                Root::Known(false) => new = Op { f: o.f, ..Default::default() },
                Root::Is(s, w, 0, is) => new = Op { op: if is { op::BRZ } else { op::BRNZ }, w: w as u8, a: s.0, aoff: s.1, imm: 0, ..o },
                Root::Is(s, w, k, true) => new = Op { op: op::BREQ, w: w as u8, a: s.0, aoff: s.1, imm: extend(k, w, false), ..o },
                // A bool from a comparison is fine as it is.
                Root::Compare(d) if w == 1 && def(b, (o.a, o.aoff)).is_some_and(|x| x.1.op == op::CMP) => { let _ = d; }
                Root::Compare(_) | Root::Is(..) => {
                    let d = match r { Root::Compare(d) => d, Root::Is(s, w, k, _) => Op { w: w as u8, a: s.0, aoff: s.1, f: F_BIMM, imm: extend(k, w, false), cc: cmp::NE, ..Default::default() }, _ => unreachable!() };
                    let s = (b.slots.len() + slots.len()) as u32;
                    slots.push(Local { size: 1, scope: b.recs[i].scope, width: 1, ..Default::default() });
                    let base = o.f & !(F_BIMM | F_SIGNED);
                    let test = Op { op: op::CMP, dst: s, doff: 0, f: d.f & (F_BIMM | F_SIGNED) | base, ..d };
                    let jump = Op { op: op::BRNZ, w: 1, a: s, aoff: 0, imm: 0, f: base & !F_TARGET, ..o };
                    with.push((i, vec![Rec { o: test, call: None, ..b.recs[i] }, Rec { o: jump, ..b.recs[i] }]));
                }
            },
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
    if !with.is_empty() {
        b.slots.extend(slots);
        replace(b, with);
        changed = true;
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

/// Which outcomes of an order a comparison accepts: 1 less, 2 equal, 4 greater.
fn outcomes(cc: u8) -> u8 {
    match cc { cmp::EQ => 2, cmp::NE => 5, cmp::LT => 1, cmp::LE => 3, cmp::GT => 4, _ => 6 }
}

/// A comparison, as `a cc b`. Without `b` with a number.
#[derive(Copy, Clone)]
struct Test { a: S, b: Option<S>, imm: i64, w: u32, signed: bool, cc: u8 }

impl Test {
    /// What a record compares.
    fn of(o: &Op) -> Option<Test> {
        let w = o.w as u32;
        if o.f & F_MEM != 0 || !scalar(w) { return None }
        let signed = o.f & F_SIGNED != 0;
        let zero = Test { a: (o.a, o.aoff), b: None, imm: 0, w, signed: false, cc: cmp::EQ };
        Some(match o.op {
            op::CMP if o.f & F_BIMM != 0 => Test { imm: extend(o.imm, w, signed), signed, cc: o.cc, ..zero },
            op::CMP => Test { b: Some((o.b, o.boff)), signed, cc: o.cc, ..zero },
            op::BRZ => zero,
            op::BRNZ => Test { cc: cmp::NE, ..zero },
            op::BREQ => Test { imm: extend(o.imm, w, false), ..zero },
            _ => return None,
        })
    }
    /// With the sides changed.
    fn turned(self) -> Option<Test> {
        let cc = match self.cc { cmp::LT => cmp::GT, cmp::GT => cmp::LT, cmp::LE => cmp::GE, cmp::GE => cmp::LE, x => x };
        Some(Test { a: self.b?, b: Some(self.a), cc, ..self })
    }
    /// The result of another comparison of the same values if this one holds.
    fn decides(&self, other: &Test) -> Option<bool> {
        let low = |t: &Test| if t.signed { -1i128 << (8 * t.w - 1) } else { 0 };
        let high = |t: &Test| if t.signed { (1i128 << (8 * t.w - 1)) - 1 } else { (1i128 << (8 * t.w)) - 1 };
        let same = self.b.is_some() || extend(self.imm, self.w, false) == extend(other.imm, other.w, false);
        if same {
            let mut can = outcomes(self.cc);
            // Different numbers are so in both orders, but which one is larger may change.
            if self.signed != other.signed && can != 2 { can = if can & 2 == 0 { 5 } else { 7 } }
            let wants = outcomes(other.cc);
            if can & !wants == 0 { return Some(true) }
            if can & wants == 0 { return Some(false) }
        }
        if self.b.is_some() || self.signed != other.signed && self.cc != cmp::EQ { return None }
        // The numbers that are left, as a range
        let number = |t: &Test, signed: bool| { let v = extend(t.imm, t.w, signed); if signed { v as i128 } else { v as u64 as i128 } };
        let (x, y) = (number(self, other.signed), number(other, other.signed));
        let (min, max) = (low(other), high(other));
        let (from, to) = match self.cc {
            cmp::EQ => (x, x),
            cmp::LT => (min, x - 1),
            cmp::LE => (min, x),
            cmp::GT => (x + 1, max),
            cmp::GE => (x, max),
            _ if x == min => (min + 1, max),
            _ if x == max => (min, max - 1),
            _ => return None,
        };
        if from > to { return None }
        let (all, none) = match other.cc {
            cmp::EQ => (from == y && to == y, y < from || to < y),
            cmp::NE => (y < from || to < y, from == y && to == y),
            cmp::LT => (to < y, from >= y),
            cmp::LE => (to <= y, from > y),
            cmp::GT => (from > y, to <= y),
            _ => (from >= y, to < y),
        };
        if all { Some(true) } else if none { Some(false) } else { None }
    }
}

/// Variables with the same value as one that is read at some record, and where it was copied from them.
fn copies(b: &Body, g: &Graph, c: &[Count], s: S, at: u32, w: u32) -> Vec<(S, u32)> {
    let mut list = vec![(s, at)];
    while list.len() < 4 {
        let (s, at) = *list.last().unwrap();
        let u = c[s.0 as usize];
        if s.1 != 0 || u.writes != 1 || u.opaque > 0 || u.odd || !alone(b, s.0) { break }
        let o = &b.recs[u.writer as usize].o;
        if o.op != op::COPY || o.f & F_MEM != 0 || o.doff != 0 || o.c < w || !g.passed(u.writer, at) { break }
        list.push(((o.a, o.aoff), u.writer));
    }
    list
}

/// Removes comparisons whose result follows from a branch that was taken to get there, like the bounds
/// check of `v[i]` in a loop that runs while `i < v.len()`.
pub(super) fn implied_tests(b: &mut Body) -> bool {
    /// More blocks than this between the branch and the comparison are not searched.
    const FAR: usize = 100;
    let Some(g) = Graph::new(b) else { return false };
    let c = count(b);
    // What holds at the start of blocks that only one branch leads to, and the record that compared it
    let mut facts: Vec<Option<(Test, u32)>> = vec![None; g.before.len()];
    for k in 0..g.before.len() {
        let &[p] = &g.before[k][..] else { continue };
        if g.order[k] == u32::MAX { continue }
        let last = g.from[p as usize + 1] - 1;
        let r = &b.recs[last as usize];
        if !is_branch(&r.o) || r.o.op == op::JMP || r.o.f & F_MEM != 0 || r.o.c == last + 1 || r.call.is_some() { continue }
        let taken = r.o.c == g.from[k];
        let Some(mut t) = Test::of(&r.o) else { continue };
        let mut at = last;
        // A bool from a comparison in the same block
        let flag = (r.o.op != op::BREQ || matches!(r.o.imm, 0 | 1)) && t.w == 1 && t.a.1 == 0 && c[t.a.0 as usize].opaque == 0 && alone(b, t.a.0);
        if flag && let Some(d) = (g.from[p as usize]..last).rev().find(|i| {
            let o = &b.recs[*i as usize].o;
            let (fields, n) = refs(o);
            fields[..n].iter().any(|&(f, _, how)| how == How::Write && get(o, f).0 == t.a.0)
        }) && b.recs[d as usize].o.op == op::CMP && let Some(made) = Test::of(&b.recs[d as usize].o) {
            let holds = (t.cc == cmp::NE) == (t.imm == 0);
            t = if holds { made } else { Test { cc: opposite(made.cc), ..made } };
            at = d;
        }
        if !taken { t.cc = opposite(t.cc) }
        facts[k] = Some((t, at));
    }
    if facts.iter().all(|f| f.is_none()) { return false }
    let mut writers: Vec<Vec<u32>> = vec![vec![]; b.slots.len()];
    for (i, r) in b.recs.iter().enumerate() {
        let (fields, n) = refs(&r.o);
        for &(f, w, how) in &fields[..n] {
            let s = get(&r.o, f);
            if how == How::Write { for s in s.0..=s.0 + reaches_rest(&b.slots, s, w) as u32 { writers[s as usize].push(i as u32) } }
        }
    }
    // Whether a variable still has the value from record i at record j, which i always comes before.
    let unchanged = |s: u32, i: u32, j: u32| {
        if c[s as usize].opaque > 0 { return false }
        let w = &writers[s as usize];
        if w.len() <= 1 && w.iter().all(|w| *w < i && g.passed(*w, i)) { return true }
        let written = |from: u32, to: u32| w.iter().any(|w| from <= *w && *w < to);
        let (x, y) = (g.block_of(i), g.block_of(j));
        // The record itself may write, after it has read.
        if x == y && i < j { return !written(i, j) }
        if written(i, g.from[x as usize + 1]) || written(g.from[y as usize], j) { return false }
        let mut seen: Few = smallvec![];
        let mut todo: Vec<u32> = g.before[y as usize].to_vec();
        while let Some(k) = todo.pop() {
            if k == x || g.order[k as usize] == u32::MAX || !insert(&mut seen, k) { continue }
            if seen.len() > FAR || written(g.from[k as usize], g.from[k as usize + 1]) { return false }
            todo.extend(&g.before[k as usize]);
        }
        true
    };
    let mut new = vec![];
    for k in 0..g.before.len() as u32 {
        if g.order[k as usize] == u32::MAX { continue }
        for i in g.from[k as usize]..g.from[k as usize + 1] {
            let Some(t) = Test::of(&b.recs[i as usize].o) else { continue };
            let a = copies(b, &g, &c, t.a, i, t.w);
            let other = t.b.map(|s| copies(b, &g, &c, s, i, t.w));
            let (mut x, mut steps) = (k, 0);
            let result = loop {
                if let Some((fact, at)) = facts[x as usize] && fact.w == t.w && fact.b.is_some() == t.b.is_some() {
                    let same = |fact: &Test| {
                        // Where the value was copied must be after the branch, too.
                        let holds = |list: &[(S, u32)], s: S| list.iter().any(|(y, j)| *y == s && g.dominates(x, g.block_of(*j)) && unchanged(s.0, at, *j));
                        holds(&a, fact.a) && fact.b.is_none_or(|s| holds(other.as_ref().unwrap(), s))
                    };
                    let found = [Some(fact), fact.turned()].into_iter().flatten()
                        .find_map(|f| f.decides(&Test { a: f.a, b: f.b, ..t }).filter(|_| same(&f)));
                    if found.is_some() { break found }
                }
                let up = g.above[x as usize];
                steps += 1;
                if up == x || up == u32::MAX || steps > FAR { break None }
                x = up;
            };
            if let Some(v) = result { new.push((i, v)) }
        }
    }
    for &(i, v) in &new {
        let o = &mut b.recs[i as usize].o;
        let f = o.f & !(F_BIMM | F_SIGNED);
        *o = match o.op {
            op::CMP => Op { op: op::CONST, w: 1, f, dst: o.dst, doff: o.doff, imm: v as i64, ..Default::default() },
            _ if v => Op { op: op::JMP, f, c: o.c, ..Default::default() },
            _ => Op { f, ..Default::default() },
        };
    }
    !new.is_empty()
}
