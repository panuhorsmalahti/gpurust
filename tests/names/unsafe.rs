// What needs `unsafe`, and functions that are private
#![allow(dead_code, unused, static_mut_refs)]
mod inner {
    pub struct Point { pub x: i32 }
    impl Point {
        pub fn new() -> Point { Point { x: 1 } }
        fn hidden(&self) {}
        fn old() {}
        pub(crate) fn here(&self) {}
        pub(super) fn above(&self) {}
        pub fn uses(&self) { self.hidden(); Point::old(); }
    }
    mod deeper { fn f(p: super::Point) { p.hidden(); } }
}
use inner::Point;
fn private(p: Point) {
    Point::new();
    Point::old(); //~ E0624
    p.hidden(); //~ E0624
    p.here();
    p.above();
}

unsafe fn danger(x: u8) -> u8 { x }
unsafe extern "C" { fn far(x: i32); safe fn near(x: i32); static OUTSIDE: u8; safe static KNOWN: u8; }
static mut COUNT: u32 = 0;
static FIXED: u32 = 0;
union Both { a: u32, b: f32 }
struct S;
impl S { unsafe fn risky(&self) {} unsafe fn made() -> S { S } }

fn calls(s: S, f: unsafe fn(u8) -> u8, g: fn(u8) -> u8) {
    danger(1); //~ E0133
    unsafe { danger(1); }
    unsafe { let c = || danger(1); { danger(2) }; }
    far(1); //~ E0133
    near(1);
    s.risky(); //~ E0133
    S::made(); //~ E0133
    f(1); //~ E0133
    g(1);
    let h = danger;
    let c = || danger(1); //~ E0133
}
fn pointers(p: *const u8, q: *mut u8, r: &u8) {
    let a = *p; //~ E0133
    *q = 1; //~ E0133
    let b = *r;
    let c = &raw const *p;
    unsafe { *q = *p; }
}
fn statics() {
    let a = COUNT; //~ E0133
    COUNT = 1; //~ E0133
    let b = &raw const COUNT;
    let c = FIXED;
    let d = OUTSIDE; //~ E0133
    let e = KNOWN;
}
fn unions(mut u: Both) {
    let a = Both { a: 1 };
    let b = u.a; //~ E0133
    u.b = 1.0;
    let c = unsafe { u.b };
}
unsafe fn all(p: *const u8) { danger(*p); fn inside(p: *const u8) -> u8 { *p } } //~ E0133
// Other errors come first.
fn wrong(p: *const u8) { *p; let a: u8 = "a"; } //~ E0308
fn main() {}
