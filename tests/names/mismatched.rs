// Types that do not fit, and traits that are missing. The lines without a mark look similar, but are right.
#![allow(dead_code, unused)]
use std::cell::{Cell, RefCell};
use std::fmt::Display;
use std::rc::Rc;

struct Point { x: i32, y: i32 }
struct Plain;
trait Shape { fn area(&self) -> f32; }
impl Shape for Point { fn area(&self) -> f32 { 0.0 } }
enum Kind { One(u8), Two { name: String } }

fn takes(a: u32, b: &str) -> u32 { a }
fn shows<T: Display>(t: T) {}
fn sums<I: Iterator<Item = u32>>(i: I) -> u32 { i.sum() }

fn arguments() {
    takes(1, "a");
    takes("a", "b"); //~ E0308
    takes(1, 2); //~ E0308
    takes(1, &String::new());
    takes(1, String::new()); //~ E0308
}
fn locals() {
    let a: u8 = 1;
    let b: u8 = 1.5; //~ E0308
    let c: u16 = a; //~ E0308
    let d: u16 = a as u16;
    let e: String = "text"; //~ E0308
    let f: &str = &String::new();
    let g: [u8; 3] = [1, 2]; //~ E0308
    let h: &[u8] = &[1, 2];
    let i: (i32, bool) = (1, 2); //~ E0308
    let j: Option<u8> = 3; //~ E0308
    let k: char = 'k';
}
fn references(a: &u8, b: &mut u8, c: *const u8, s: &String, v: &mut Vec<u8>) {
    let d: &u8 = b;
    let e: &mut u8 = a; //~ E0308
    let f: &u8 = c; //~ E0308
    let g: *const u8 = a;
    let h: *mut u8 = a; //~ E0308
    let i: &str = s;
    let j: &[u8] = v;
    let k: &mut [u8] = v;
    let l: &u16 = a; //~ E0308
    let m: &str = &&&String::new();
}
fn no_value() -> String { //~ E0308
    String::new();
}
fn never() -> String { panic!() }
fn returns(x: bool) -> u8 {
    if x { return 1; }
    if !x { return "no"; } //~ E0308
    2
}
fn branches(x: bool) {
    let a = if x { 1 } else { 2 };
    let b = if x { 1 } else { "two" }; //~ E0308
    let c = match x { true => 1u8, false => 2u16 }; //~ E0308
    let d = match x { true => 1u8, false => return };
    let (p, q, r) = (&mut 1u8 as *mut u8, &1u8 as *const u8, &mut 2u8);
    let e = if x { p.cast() } else { q };
    let f = if x { q } else { p };
    let g = if x { r } else { &3 };
    let h = if x { &4u8 } else { q };
    let i = if x { q } else { 5 }; //~ E0308
    if 1 {} //~ E0308
    while x {}
}
fn fields(p: Point) {
    let a = Point { x: 1, y: 2 };
    let b = Point { x: 1, y: 2.0 }; //~ E0308
    let c = Kind::Two { name: 'n' }; //~ E0308
    let d = Kind::One(300 as u8);
    let e = Kind::One("1"); //~ E0308
}
fn patterns(k: Option<u8>, t: (u8, bool)) {
    match k { Some(1) => {} Some(_) => {} None => {} }
    match k { Some("1") => {} _ => {} } //~ E0308
    match k { Ok(x) => {} _ => {} } //~ E0308
    let (a, b) = t;
    let (a, b, c) = t; //~ E0308
}
fn conversions(p: Point, c: Cell<&Point>, q: Plain) {
    let a: &dyn Shape = &p;
    let b: Box<dyn Shape> = Box::new(Point { x: 1, y: 2 });
    let c: Rc<RefCell<dyn Shape>> = Rc::new(RefCell::new(Point { x: 1, y: 2 }));
    let d: &dyn Shape = &q; //~ E0277
    let e: fn(u32, &str) -> u32 = takes;
    let f: fn(u32) -> u32 = takes; //~ E0308
    let g: fn(u8) -> u8 = |x| x + 1;
}
fn cells<'a>(c: Cell<&'a Point>) -> Cell<&'a dyn Shape> { c }
fn bounds() {
    shows(1);
    shows("text");
    shows(Plain); //~ E0277
    let a = 1 + 2;
    let b = vec![1, 2].into_iter().map(|x| x * 2).collect::<Vec<i32>>();
    sums(vec![1u32].into_iter());
    sums(vec![1u32].iter().map(|x| *x));
    sums(vec![1u8].into_iter()); //~ E0271
}
fn main() {}
