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
