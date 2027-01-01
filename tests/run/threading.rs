// Code whose next branch is already decided by where it comes from: results that are matched at once,
// state machines, and loops whose first round is known to run.
use std::collections::VecDeque;
use std::hint::black_box;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State { Start, Word(u8), Number(i32), Done }

fn digit(c: u8) -> Option<i32> { if c.is_ascii_digit() { Some((c - b'0') as i32) } else { None } }
fn check(x: i32) -> Result<i32, i8> { if x < 0 { Err(-1) } else if x > 100 { Err(1) } else { Ok(x * 2) } }

#[inline(never)]
fn machine(text: &[u8]) -> (u32, i64, State) {
    let (mut state, mut words, mut total) = (State::Start, 0, 0i64);
    for &c in text {
        state = match state {
            State::Start => match digit(c) { Some(d) => State::Number(d), None if c == b'.' => State::Done, None if c == b' ' => State::Start, None => State::Word(c) },
            State::Word(first) => if c == b' ' { words += 1; total += first as i64; State::Start } else { State::Word(first) },
            State::Number(n) => match digit(c) { Some(d) => State::Number(n.wrapping_mul(10).wrapping_add(d)), None => { total += n as i64; if c == b'.' { State::Done } else { State::Start } } },
            State::Done => return (words, total, state),
        };
    }
    (words, total, state)
}
#[inline(never)]
fn chain(x: i32, y: i32) -> Result<i32, i8> {
    let a = check(x)?;
    let b = check(y).or_else(|e| if e > 0 { Ok(7) } else { Err(e) })?;
    check(a - b).map(|c| c + 1)
}
#[inline(never)]
fn flags(a: bool, b: bool, c: u32) -> u32 {
    let mut r = 0;
    let both = a && b;
    let any = a || b || c == 3;
    if both { r += 1 }
    if any { r += 10 }
    if !both && any { r += 100 }
    let mut go = true;
    let mut n = c;
    while go { r += 1000; if n == 0 { go = false } else { n -= 1 } }
    if !go && c == 0 { r += 5 }
    r
}
#[inline(never)]
fn queue(n: u32) -> (u64, usize) {
    let mut q: VecDeque<u32> = (0..10).collect();
    let mut s = 0u64;
    for i in 0..n {
        if let Some(x) = q.pop_front() { s = s * 3 % 1_000_003 + x as u64; if i % 3 != 0 { q.push_back(x ^ i) } } else { s += 1 }
        if let Some(l) = q.back_mut() { *l += 1 }
    }
    (s, q.len())
}
#[inline(never)]
fn first_round(n: u64) -> u64 {
    let (mut i, mut r, mut first) = (0, 1u64, true);
    while i < 5 { if first { r += n; first = false } else { r *= 3 } i += 1 }
    for k in 0..0u32 { r += k as u64 }
    for k in (0..3u64).rev() { r = r * 2 + k }
    r
}
// Only whether the sums fit, only the sums, and both
#[inline(never)]
fn sums(v: &[u8]) -> (bool, u8, (u8, bool), u8) {
    let fits = v.iter().try_fold(0u8, |a, x| a.checked_add(*x)).is_some();
    let sum = v.iter().fold(0u8, |a, x| a.overflowing_add(*x).0);
    let last = v.iter().fold((0u8, false), |a, x| a.0.overflowing_mul(x | 1));
    (fits, sum, last, v.iter().fold(200u8, |a, x| a.saturating_sub(*x)))
}

fn main() {
    for t in ["ab 12 c 7.x", "", "99 ", ".", "..", "1 2 3 four five 6", "word"] { println!("{t:?} {:?}", machine(black_box(t.as_bytes()))) }
    for (x, y) in [(1, 1), (-1, 5), (50, 101), (50, -1), (101, 0), (3, 90), (60, 2)] { println!("{x} {y} {:?}", chain(black_box(x), black_box(y))) }
    for a in [false, true] { for b in [false, true] { for c in 0..4 { print!("{} ", flags(black_box(a), black_box(b), black_box(c))) } } }
    println!("\n{:?} {:?} {}", queue(black_box(5)), queue(black_box(200)), first_round(black_box(4)));
    println!("{:?} {:?} {:?}", sums(black_box(&[1, 2, 3])), sums(black_box(&[200, 50, 9])), sums(black_box(&[])));
}
