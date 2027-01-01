// Programs to compare the speed of generated code with LLVM's. Most optimizations were
// written before these programs.
// Run them with scripts/programs.sh.
use std::{collections::{BTreeMap, VecDeque, BinaryHeap}, fmt::Write, hint::black_box as bb, time::Instant};
fn t(n: &str, f: impl Fn() -> u64) { let mut best = f64::MAX; let mut r = 0; for _ in 0..7 { let s = Instant::now(); r = f(); best = best.min(s.elapsed().as_secs_f64() * 1e3); } println!("{n} {best:.2} {r}"); }
#[derive(Clone, Copy)] struct Body { p: [f64; 3], v: [f64; 3], m: f64 }
fn nbody(steps: usize) -> u64 {
    let mut b: Vec<Body> = (0..5).map(|i| { let f = i as f64; Body { p: [f * 1.7, f * f * 0.3, 4.0 - f], v: [0.1 * f, 0.02, -0.03 * f], m: 1.0 + f } }).collect();
    for _ in 0..steps {
        for i in 0..b.len() { for j in i + 1..b.len() {
            let d: [f64; 3] = std::array::from_fn(|k| b[i].p[k] - b[j].p[k]);
            let q = d.iter().map(|x| x * x).sum::<f64>() + 0.01; let mag = 0.001 / (q * q.sqrt());
            for k in 0..3 { let (mi, mj) = (b[i].m, b[j].m); b[i].v[k] -= d[k] * mj * mag; b[j].v[k] += d[k] * mi * mag; }
        } }
        for x in &mut b { for k in 0..3 { x.p[k] += 0.001 * x.v[k]; } }
    }
    b.iter().map(|x| x.p[0]).sum::<f64>().to_bits()
}
fn words(s: &str) -> u64 { let mut m: BTreeMap<&str, u32> = BTreeMap::new(); for w in s.split_whitespace() { *m.entry(w).or_default() += 1 } m.iter().fold(0u64, |h, (k, v)| h.wrapping_mul(31).wrapping_add(k.len() as u64 * *v as u64)) }
#[derive(Debug)] enum E { Num(i64), Bin(char, Box<E>, Box<E>) }
struct P<'a> { s: &'a [u8], i: usize }
impl P<'_> {
    fn atom(&mut self) -> Result<E, String> { if self.s.get(self.i) == Some(&b'(') { self.i += 1; let e = self.sum()?; if self.s.get(self.i) != Some(&b')') { return Err("paren".into()) } self.i += 1; return Ok(e) }
        let a = self.i; while self.i < self.s.len() && self.s[self.i].is_ascii_digit() { self.i += 1 } std::str::from_utf8(&self.s[a..self.i]).unwrap().parse().map(E::Num).map_err(|e| e.to_string()) }
    fn product(&mut self) -> Result<E, String> { let mut l = self.atom()?; while self.s.get(self.i) == Some(&b'*') { self.i += 1; l = E::Bin('*', Box::new(l), Box::new(self.atom()?)) } Ok(l) }
    fn sum(&mut self) -> Result<E, String> { let mut l = self.product()?; while let Some(c @ (b'+' | b'-')) = self.s.get(self.i).copied() { self.i += 1; l = E::Bin(c as char, Box::new(l), Box::new(self.product()?)) } Ok(l) }
}
fn eval(e: &E) -> i64 { match e { E::Num(n) => *n, E::Bin(c, a, b) => { let (a, b) = (eval(a), eval(b)); match c { '+' => a.wrapping_add(b), '-' => a.wrapping_sub(b), _ => a.wrapping_mul(b) } } } }
fn crc(d: &[u8]) -> u32 { let t: [u32; 256] = std::array::from_fn(|i| (0..8).fold(i as u32, |c, _| if c & 1 != 0 { 0xEDB88320 ^ c >> 1 } else { c >> 1 })); !d.iter().fold(!0u32, |c, b| t[((c ^ *b as u32) & 255) as usize] ^ c >> 8) }
fn grid(n: usize) -> u64 { let mut dist = vec![u32::MAX; n * n]; let mut h = BinaryHeap::new(); h.push((std::cmp::Reverse(0u32), 0usize)); dist[0] = 0;
    while let Some((std::cmp::Reverse(d), at)) = h.pop() { if d > dist[at] { continue } let (x, y) = (at % n, at / n); for (dx, dy) in [(0i32, 1i32), (1, 0), (0, -1), (-1, 0)] { let (a, b) = (x as i32 + dx, y as i32 + dy); if a < 0 || b < 0 || a >= n as i32 || b >= n as i32 { continue } let k = b as usize * n + a as usize; let c = d + 1 + (k as u32).wrapping_mul(2654435761) % 9; if c < dist[k] { dist[k] = c; h.push((std::cmp::Reverse(c), k)) } } } dist[n * n - 1] as u64 }
fn main() {
    let text: String = (0..60_000u64).map(|i| format!("w{} ", i.wrapping_mul(0x9E3779B97F4A7C15) >> 53)).collect();
    let expr = (0..1_000).fold(String::from("1"), |mut s, i| { write!(s, "{}({}*{}-{})", if i % 3 == 0 { '-' } else { '+' }, i, i % 7, i % 11).unwrap(); s });
    let bytes: Vec<u8> = (0..2_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
    t("nbody", || nbody(bb(40_000)));
    t("btree", || words(bb(&text)));
    t("parser", || { (0..20).map(|_| { let mut p = P { s: bb(expr.as_bytes()), i: 0 }; eval(&p.sum().unwrap()) as u64 }).fold(0, u64::wrapping_add) });
    t("format", || { let mut s = String::new(); for i in 0..60_000u32 { write!(s, "{i}:{:?},{:.2};", Some(i % 7), i as f64 / 3.0).unwrap(); } s.len() as u64 });
    t("crc", || crc(bb(&bytes)) as u64);
    t("dijkstra", || grid(bb(250)));
    t("strings", || { let mut v: Vec<String> = text.split(' ').map(str::to_owned).collect(); v.sort(); v.dedup(); v.len() as u64 });
    t("deque", || { let mut q: VecDeque<u32> = (0..1000).collect(); let mut s = 0u64; for i in 0..1_000_000 { let x = q.pop_front().unwrap(); s += x as u64; q.push_back(x ^ i); } s });
    t("iter", || bb(&bytes).iter().zip(bytes.iter().skip(1)).filter(|(a, b)| a > b).map(|(a, b)| (*a as u64) * (*b as u64)).sum());
}
