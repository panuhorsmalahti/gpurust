use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::hint::black_box as bb;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, AtomicU8, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, mpsc};

#[derive(Debug, Clone, PartialEq, PartialOrd)]
enum Shape { Circle(f64), Rect { w: f64, h: f64 }, Named(String, Box<Shape>), Empty }

trait Area { fn area(&self) -> f64; fn name(&self) -> String { "default".into() } }
impl Area for Shape {
    fn area(&self) -> f64 {
        match self {
            Shape::Circle(r) => 3.0 * r * r,
            Shape::Rect { w, h } => w * h,
            Shape::Named(_, s) => s.area(),
            Shape::Empty => 0.0,
        }
    }
}
struct Unit;
impl Area for Unit { fn area(&self) -> f64 { 1.0 } fn name(&self) -> String { "unit".into() } }

struct Loud(&'static str, Rc<RefCell<Vec<String>>>);
impl Drop for Loud { fn drop(&mut self) { self.1.borrow_mut().push(format!("drop {}", self.0)); } }

#[repr(align(64))]
#[derive(Debug)]
struct Aligned(u8);

struct Matrix<const N: usize>([[i64; N]; N]);
impl<const N: usize> Matrix<N> {
    fn mul(&self, o: &Self) -> Self {
        let mut r = [[0; N]; N];
        for i in 0..N { for j in 0..N { for k in 0..N { r[i][j] += self.0[i][k] * o.0[k][j]; } } }
        Matrix(r)
    }
}
impl<const N: usize> fmt::Display for Matrix<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for r in &self.0 { writeln!(f, "{r:>4?}")?; }
        Ok(())
    }
}

fn many(a: u8, b: i16, c: f32, d: u64, e: f64, f: [u32; 5], g: &str, h: (u8, u32), i: i128) -> (u64, f64, String) {
    (a as u64 + d + f.iter().sum::<u32>() as u64 + h.1 as u64, c as f64 * e + b as f64, format!("{g}{}{i}", h.0))
}
fn compose(f: impl Fn(i32) -> i32, g: Box<dyn Fn(i32) -> i32>) -> impl Fn(i32) -> i32 { move |x| g(f(x)) }
fn parse(s: &str) -> Result<i32, std::num::ParseIntError> { Ok(s.trim().parse::<i32>()? * 2) }

fn big_frame(n: usize) -> usize {
    let mut a = [0u8; 20000];
    for i in 0..a.len() { a[i] = (i * n) as u8; }
    bb(&a).iter().map(|&x| x as usize).sum()
}

fn main() {
    let shapes = [Shape::Circle(2.0), Shape::Rect { w: 2.0, h: 3.5 },
        Shape::Named("n".into(), Box::new(Shape::Rect { w: 1.0, h: 9.0 })), Shape::Empty];
    let dynamic: Vec<Box<dyn Area>> = vec![Box::new(shapes[2].clone()), Box::new(Unit)];
    for s in &shapes { println!("{s:?} {} {}", s.area(), s.name()); }
    for d in &dynamic { println!("{} {}", d.area(), d.name()); }
    println!("{:?} {}", shapes[0].partial_cmp(&shapes[1]), shapes[2] == shapes[2].clone());

    let log = Rc::new(RefCell::new(vec![]));
    { let _a = Loud("a", log.clone()); let b = Loud("b", log.clone()); let _c = Loud("c", log.clone()); drop(b); }
    println!("{:?} rc={}", log.borrow(), Rc::strong_count(&log));

    println!("{:?}", many(1, -2, 1.5, 1 << 40, 2.5, [1, 2, 3, 4, 5], "s", (9, 7), -12345678901234567890123));
    println!("{}", compose(|x| x + 1, Box::new(|x| x * 10))(bb(4)));
    println!("{:?} {:?}", parse(" 21 "), parse("x"));

    let mut m = Matrix([[1, 1, 0], [0, 1, 1], [1, 0, 1]]);
    for _ in 0..5 { m = m.mul(&Matrix(m.0)); }
    print!("{m}");

    let mut v: Vec<i32> = (0..50).map(|i| (i * 7919) % 101).collect();
    v.sort();
    println!("{v:?} {:?}", v.binary_search(&50));
    v.dedup();
    println!("{} {:?}", v.len(), v.iter().rev().step_by(9).collect::<Vec<_>>());
    println!("{:?}", v.chunks(7).map(|c| c.iter().sum::<i32>()).collect::<Vec<_>>());

    let mut h = HashMap::new();
    for w in "the cat and the dog and the bird".split(' ') { *h.entry(w).or_insert(0) += 1; }
    let b: BTreeMap<_, _> = h.into_iter().collect();
    println!("{b:?}");
    let mut q: VecDeque<_> = (0..5).collect();
    q.rotate_left(2);
    q.push_front(99);
    println!("{q:?}");

    let s = "héllo wörld, ünïcode";
    println!("{} {:?} {:?}", s.to_uppercase(), s.char_indices().nth(3), s.find("wör"));
    println!("[{:>8}|{:<8}|{:^8}|{:08.3}|{:#x}|{:#010b}]", "r", "l", "c", 3.14159, 255, 5);
    if let [first, .., last] = &v[..] { println!("{first} {last}"); }

    let al = [Aligned(1), Aligned(2)];
    println!("{} {}", (&al[1] as *const _ as usize) % 64, al[1].0);
    println!("{} {}", big_frame(bb(3)), size_of_val(&*dynamic[0]));

    let a = AtomicI32::new(5);
    println!("{} {} {} {}", a.fetch_add(3, SeqCst), a.fetch_max(100, SeqCst), a.fetch_xor(6, SeqCst), a.fetch_sub(-1, SeqCst));
    println!("{:?} {:?} {}", a.compare_exchange(99, 1, SeqCst, SeqCst), a.compare_exchange(0, 1, SeqCst, SeqCst), a.load(SeqCst));
    let (u, w) = (AtomicU8::new(200), AtomicU64::new(u64::MAX));
    println!("{} {} {} {}", u.fetch_nand(15, SeqCst), u.swap(3, SeqCst), w.fetch_min(7, SeqCst), w.fetch_and(3, SeqCst));

    let total = Arc::new(Mutex::new(0));
    let (tx, rx) = mpsc::channel();
    let ts: Vec<_> = (0..4).map(|i| {
        let (total, tx) = (total.clone(), tx.clone());
        std::thread::spawn(move || { for _ in 0..1000 { *total.lock().unwrap() += i; } tx.send(i).unwrap(); })
    }).collect();
    drop(tx);
    for t in ts { t.join().unwrap(); }
    let mut got: Vec<i32> = rx.iter().collect();
    got.sort();
    println!("{} {got:?}", total.lock().unwrap());
}
