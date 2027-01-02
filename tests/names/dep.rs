// What tests/names/main.rs imports from another crate
pub mod shapes { pub struct Unit; pub struct Tuple(pub u8); pub struct Closed(u8); pub enum Kind { One, Two(u8), Three { x: u8 } } pub(crate) fn hidden() {} }
pub use shapes::Kind::{self, *};
pub trait Draw { type Out; const SIZE: u8; fn draw(&self); }
pub mod inner { pub fn deep() {} pub fn twice() {} }
pub mod one { pub use crate::inner::*; pub fn twice() {} }
pub use self::inner as public_name;
pub fn both() {}
pub mod both {}
#[macro_export] macro_rules! dep_macro { () => {}; }
#[non_exhaustive] pub struct Later;
#[macro_export] macro_rules! dep_items { ($n:ident) => { pub fn $n() {} }; }
#[macro_export] macro_rules! chain { ($n:ident) => { $crate::chain!(@ $n); }; (@ hidden) => { pub fn hidden_chained() {} }; (@ $n:ident) => { $crate::dep_items!($n); }; }
#[macro_export(local_inner_macros)] macro_rules! inner_macros { ($n:ident) => { dep_items!($n); }; }
#[macro_export] macro_rules! other_items { ($n:ident) => { pub struct $n; }; }
// For types.rs
pub struct Hidden<T>(T);
pub type Shown<'a, T = u8, const N: usize = 2> = (&'a Hidden<T>, [T; N]);
pub trait Fixed<T>: Iterator<Item = (T, <u8 as Sort>::Name)> {}
pub trait Sort { type Name; }
impl Sort for u8 { type Name = u16; }
pub const WIDTH: usize = 3 * 5 + 1;
pub const NARROW: u8 = WIDTH as u8 / 2;
