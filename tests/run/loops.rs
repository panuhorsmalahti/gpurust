// Values that stay the same in loops, next to ones that only seem to.
use std::hint::black_box;

struct Table { rows: Vec<u64>, width: usize, hits: u32, name: [u8; 4] }

#[inline(never)]
fn total(t: &Table, n: usize) -> u64 {
    let mut sum = 0;
    for i in 0..n { for j in 0..t.width { sum += t.rows[i * t.width + j] * (t.hits as u64 + 1) } }
    sum
}

/// Fields that change in the loop that reads them.
#[inline(never)]
fn shrink(t: &mut Table) -> (u64, usize) {
    let (mut sum, mut steps) = (0, 0);
    while t.width > 0 {
        sum += t.rows[t.width - 1] + t.hits as u64;
        if sum % 3 == 0 { t.hits += 1 }
        t.rows[t.width / 2] += 5;
        t.width -= 1;
        steps += t.width;
    }
    (sum, steps)
}

/// The vector moves while its parts are in use.
#[inline(never)]
fn grow(v: &mut Vec<u32>, n: usize) -> u32 {
    let mut sum = 0u32;
    for i in 0..n {
        sum = sum.wrapping_mul(3).wrapping_add(v[i % v.len()]);
        if i % 4 == 1 { v.push(sum) }
        v[i / 2] ^= 1;
    }
    sum
}

/// Two parameters from one struct, and one that reaches the other through memory.
#[inline(never)]
fn parts(a: &mut u32, b: &mut u32, n: u32) -> u32 {
    let mut r = 0;
    for i in 0..n { *a += *b; r ^= *a; *b += i; r += *b }
    r
}

#[inline(never)]
fn raw(a: *mut u32, b: *const u32, n: u32) -> u32 {
    let mut r = 0;
    for _ in 0..n { unsafe { r += *b; *a += 1; r += *b } }
    r
}

#[inline(never)]
fn either(a: &mut u32, b: &mut u32, n: u32) -> (u32, u32) {
    let mut seen = 0;
    for i in 0..n {
        let p = if i % 3 == 0 { &mut *a } else { &mut *b };
        *p += i;
        seen += *a;
    }
    (seen, *b)
}

/// The reference is stored, then used by other code.
struct Hold<'a>(&'a mut u32);
#[inline(never)]
fn bump(h: &mut Hold) { *h.0 += 1 }
#[inline(never)]
fn held(x: &mut u32, n: u32) -> u32 {
    let mut r = 0;
    for _ in 0..n {
        r += *x;
        let mut h = Hold(&mut *x);
        bump(&mut h);
        r += *x;
    }
    r
}

/// Changes behind a shared reference are allowed here.
#[inline(never)]
fn cell(c: &std::cell::Cell<u32>, f: &dyn Fn(), n: u32) -> u32 {
    let mut r = 0;
    for _ in 0..n { r += c.get(); f(); r += c.get() }
    r
}

/// The payload from an earlier round stays when the inner loop sets nothing.
#[inline(never)]
fn payload(v: &[(u32, u32)], n: u32) -> u32 {
    let mut last = None;
    let mut r = 0u32;
    for i in 0..n {
        let (k, by) = v[i as usize % v.len()];
        for j in 0..4 { if j == k { last = Some(by * i) } }
        r = r.wrapping_mul(31).wrapping_add(last.unwrap_or(1));
    }
    r
}

/// Loops that never run, with what they would read.
#[inline(never)]
fn never(v: &[u64], t: Option<&Table>, n: usize) -> u64 {
    let mut r = 1;
    for i in 0..n { r += v[i] * t.map_or(2, |t| t.width as u64) }
    r
}

#[inline(never)]
fn nested(v: &mut [i64], a: i64, b: i64, n: usize) -> i64 {
    let mut r = 0i64;
    let mut c = a;
    for i in 0..n {
        for j in 0..n {
            for k in 0..n {
                v[(i + j + k) % 7] = a * b + c * b;
                r = r.wrapping_add(v[(i * j) % 7] * (i as i64 * b));
            }
            if j == 2 { continue }
            c += 1;
        }
    }
    r
}

/// Enters a loop in the middle of others, leaves from inside, and panics out of them.
#[inline(never)]
fn jumps(v: &mut Vec<u32>, n: u32) -> u32 {
    let mut i = 0;
    let mut r = 0;
    'outer: loop {
        loop {
            i += 1;
            if i % 5 == 0 { continue 'outer }
            if i > n { break 'outer }
            r += v[1] * n;
            v[1] += 1;
            if v.len() as u32 == i { break }
        }
        r ^= v[0] * n;
    }
    r
}

/// Parameters by reference that the caller gave up
#[inline(never)]
fn by_value(mut t: Table, n: usize) -> usize {
    let mut r = 0;
    for i in 0..n { r += t.width + t.name[i % 4] as usize; if i == 3 { t.width = 100; t.name = [9; 4] } }
    r
}

struct Local { a: u64, b: u64, c: [u64; 4] }
#[inline(never)]
fn make(x: u64) -> Local { Local { a: x, b: x + 1, c: [x; 4] } }
#[inline(never)]
fn look(l: &Local) -> u64 { l.a + l.c[2] }
#[inline(never)]
fn change(l: &mut Local) { l.a += 1; l.c[2] ^= l.b }
#[inline(never)]
fn keep<'a>(l: &'a mut Local) -> &'a mut u64 { &mut l.b }
#[inline(never)]
fn eat(l: Local) -> u64 { let mut l = l; l.a *= 2; change(&mut l); l.a + l.c[2] }
#[inline(never)]
fn both(a: &u64, b: *mut u64) -> u64 { unsafe { *b += 1 } *a }

/// Variables that others have pointers to: some look, some change them, some remember them.
#[inline(never)]
fn locals(n: u64) -> Vec<u64> {
    let mut out = vec![];
    let mut l = make(n);
    let mut r = 0;
    for i in 0..n { r += l.a * l.b + look(&l) + i }
    out.push(r);
    for i in 0..n { r += l.a; if i % 2 == 0 { change(&mut l) } r += l.a + l.c[2] }
    out.push(r);
    for i in 0..n { l = make(l.b + i); r += l.a + l.b }
    out.push(r);
    let b = keep(&mut l);
    for i in 0..n { *b += i; r ^= *b; }
    out.push(r + l.b);
    for i in 0..n { let p = &raw mut l.c[i as usize % 4]; unsafe { *p += 3 } r += l.c[1] + l.c[3] }
    out.push(r);
    let p = &raw mut l.a;
    for _ in 0..n { r += l.a; r += unsafe { both(&*p.cast_const().wrapping_add(1), p) }; r += l.a }
    out.push(r);
    for _ in 0..n { let t = Local { ..l }; r += eat(t) + l.a }
    out.push(r);
    let mut v = vec![1u64; 5];
    for i in 0..n { let k = v.len(); v[i as usize % k] += r & 7; if i % 5 == 4 { v.push(i) } r += v[k - 1] + v.capacity().min(5) as u64 }
    out.extend(v);
    out.push(r);
    let mut s = [1u8; 64];
    for i in 0..n { let x = s[3]; s.copy_within(0..32, 20); s[i as usize % 20] += x; s[3..9].fill(i as u8); r += s[3] as u64 + s[40] as u64 }
    out.push(r);
    out
}

/// What was set before a panic is there after it.
#[inline(never)]
fn caught(n: u32) -> (u32, u32) {
    let (mut x, mut y) = (0u32, 1u32);
    for i in 0..n {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| { x += 1; if i % 3 == 1 { std::panic::resume_unwind(Box::new(1)) } y += x; }));
        y ^= x + r.is_err() as u32;
    }
    (x, y)
}

fn main() {
    println!("{:?}", locals(black_box(11)));
    println!("{:?}", caught(10));
    let table = || Table { rows: (0..30).collect(), width: 5, hits: 2, name: *b"abcd" };
    println!("{}", total(&table(), 6));
    println!("{}", total(&Table { rows: vec![], ..table() }, 0));
    let mut t = table();
    t.width = 30;
    println!("{:?} {:?} {}", shrink(&mut t), t.rows, t.hits);
    let mut v = vec![1, 2, 3, 4, 5, 6, 7, 8];
    println!("{} {:?}", grow(&mut v, 40), v);
    let (mut a, mut b) = (1, 2);
    println!("{} {a} {b}", parts(&mut a, &mut b, 9));
    let p = &raw mut a;
    println!("{} {a}", raw(p, p, 9));
    println!("{:?} {a}", either(&mut a, &mut b, 10));
    println!("{} {a}", held(&mut a, 6));
    let c = std::cell::Cell::new(5);
    println!("{}", cell(&c, &|| c.set(c.get() * 2), 5));
    println!("{}", payload(&[(1, 10), (7, 20), (2, 30), (9, 1)], 23));
    println!("{} {}", never(&[], None, black_box(0)), never(&[3, 4], Some(&t), 2));
    println!("{}", nested(&mut [1; 7], 3, 5, 6));
    println!("{}", jumps(&mut vec![1, 2, 3], 17));
    println!("{}", by_value(table(), 9));
    println!("{:?}", std::panic::catch_unwind(|| total(&Table { width: 7, ..table() }, 6)).is_err());
}
