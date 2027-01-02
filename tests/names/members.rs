// Numbers of arguments, and methods and fields that are not there
#![allow(dead_code, unused)]
use std::collections::HashMap;
use std::ops::Deref;

pub struct Point { pub x: i32, pub y: i32 }
pub struct Pair(u8, u16);
pub struct Unit;
pub enum Kind { One(u8), Two { name: String, size: u8 }, Three }
impl Point {
    fn new(x: i32, y: i32) -> Point { Point { x, y } }
    fn sum(&self) -> i32 { self.x + self.y }
}
trait Shape { fn area(&self) -> f32; fn twice(&self) -> f32 { self.area() * 2.0 } }
impl Shape for Point { fn area(&self) -> f32 { 0.0 } }
struct Around(Point);
impl Deref for Around { type Target = Point; fn deref(&self) -> &Point { &self.0 } }
mod inner {
    #[derive(Default)]
    pub struct Hidden { secret: u8, pub open: u8 }
    pub trait Far { fn far(&self) {} }
    impl Far for u8 {}
}

fn takes(a: u32, b: &str) -> u32 { a }
fn arguments(p: Point, f: fn(u8) -> u8) {
    takes(1, "a");
    takes(1); //~ E0061
    takes(1, "a", 2); //~ E0061
    Point::new(1, 2);
    Point::new(1); //~ E0061
    p.sum();
    p.sum(1); //~ E0061
    Kind::One(1);
    Kind::One(1, 2); //~ E0061
    Pair(1); //~ E0061
    f(1);
    f(); //~ E0061
    let c = |x: u8| x;
    c(1);
    c(1, 2); //~ E0057
}
fn methods(p: Point, a: Around, v: Vec<u8>, m: HashMap<u8, String>, s: &str) {
    p.area();
    p.twice();
    p.volume(); //~ E0599
    a.sum();
    a.area();
    a.volume(); //~ E0599
    v.len();
    v.iter().map(|x| x + 1).rev();
    v.size(); //~ E0599
    v
        .iter()
        .nothing(); //~ E0599
    m.get(&1).unwrap().len();
    m.find(1); //~ E0599
    s.to_string().push('a');
    s.append('a'); //~ E0599
    1u8.far(); //~ E0599
    Unit.clone(); //~ E0599
}
fn bounds<T: Shape>(t: T, u: &dyn Shape) {
    t.area();
    u.twice();
    t.sum(); //~ E0599
    u.sum(); //~ E0599
}
fn paths() {
    Point::old(1); //~ E0599
    Kind::Four; //~ E0599
    Kind::Three;
    u8::MAX;
    u8::LARGEST; //~ E0599
    String::with(); //~ E0599
}
fn fields(p: Point, a: Around, q: Pair, h: inner::Hidden, t: (u8, u16), n: i32) {
    p.x + a.y;
    p.z; //~ E0609
    a.z; //~ E0609
    q.0;
    q.2; //~ E0609
    t.1;
    t.2; //~ E0609
    h.open;
    h.secret; //~ E0616
    n.x; //~ E0610
    p.sum; //~ E0615
}
fn values(x: i32, p: Point) {
    Point { x: 1, y: 2 };
    Point { x: 1 }; //~ E0063
    Point { x: 1, ..p };
    Point { x: 1, y: 2, z: 3 }; //~ E0560
    Kind::Two { name: String::new() }; //~ E0063
    Kind::Two { name: String::new(), size: 1, color: 2 }; //~ E0559
    Point { x, y: 1, x: 2 }; //~ E0062
}
fn patterns(p: Point, k: Kind, q: Pair) {
    let Point { x, y } = p;
    let Point { x, .. } = p;
    let Point { x } = p; //~ E0027
    let Point { x, z, .. } = p; //~ E0026
    match k { Kind::One(a) => {} Kind::Two { name, .. } => {} _ => {} }
    match k { Kind::One(a, b) => {} _ => {} } //~ E0023
    let Pair(a, ..) = q;
    let Pair(a) = q; //~ E0023
}
fn others(p: Point, n: i32, r: &i32, v: Vec<u8>, m: HashMap<u8, u8>) -> u8 {
    *r;
    *n; //~ E0614
    n(1); //~ E0618
    v[0];
    m[&1];
    n[0]; //~ E0608
    -n;
    -p; //~ E0600
    p + 1; //~ E0369
    p == p; //~ E0369
    v == v;
    n
        + n;
    !"a"; //~ E0600
    if n == 1 { return; } //~ E0069
    0
}
fn main() {}
extern "C" { fn printf(format: *const u8, ...) -> i32; }
struct Empty<const N: usize>();
fn like_c() {
    unsafe { printf("a".as_ptr(), 1, 2); }
    let e = Empty::<1>();
}
