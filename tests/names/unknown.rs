// Names that stand for nothing, or for something else
use std::fmt::Debug;

pub mod place {
    pub struct Here(pub u8);
    pub fn known() {}
    fn hidden() {}
    mod inner { pub fn deep() {} }
    pub trait Able {}
    pub enum Kind { A, B { x: u8 } }
}
pub struct Plain { x: u8 }
pub struct Tuple(u8);

pub fn types(a: Missing, b: place::Here, c: place::Nowhere) {} //~ E0425 E0425
pub fn paths(a: nowhere::Thing) {} //~ E0433
pub fn values() {
    let a = missing; //~ E0425
    let b = place::known();
    place::unknown(); //~ E0425
    place::hidden(); //~ E0603
    place::inner::deep(); //~ E0603
    nowhere::known(); //~ E0433
    let c = Plain; //~ E0423
    let d = place::Able; //~ E0423
    { let inside = 1; let e = inside; }
    let f = inside; //~ E0425
    let g = Tuple(1);
    let h = Vec::<u8>::new();
    let i = String::from("a");
    let j = Absent { x: 1 }; //~ E0422
}
pub fn patterns(a: Option<u8>, b: place::Kind) {
    match a { Some(x) => {} None => {} }
    match a { Same(x) => {} _ => {} } //~ E0531
    match b { place::Kind::A => {} place::Kind::B { x } => {} }
    match b { place::KIND => {} _ => {} } //~ E0531
}
pub fn bounds<T: Debug, U: Unknown>(t: T, u: U) {} //~ E0405
pub fn structs<T: Plain>(t: T) {} //~ E0404
impl place::Able for Plain {}
impl place::Unable for Plain {} //~ E0405
impl Tuple for Plain {} //~ E0404
pub fn lifetimes<'a>(a: &'a u8, b: &'b u8, c: &'_ u8, d: &'static u8, e: for<'c> fn(&'c u8)) {} //~ E0261
macro_rules! local { ($x:ident) => { let y = 1; $x; } }
pub fn hygiene() { let z = 1; local!(z); }
pub fn hygiene2() {
    local!(y); //~ E0425
}

fn main() {}
