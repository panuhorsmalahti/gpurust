// Paths of imports in the 2015 edition start at the root of the crate.
#![allow(unused, deprecated)]
#[macro_use] extern crate names_dep;
mod a { pub mod b { pub struct S; } use a::b::S; use self::b::S as T; use names_dep::Later; use std::fmt; pub use ::a::b as same; mod c { use super::*; } }
use a::b::S;
use names_dep::shapes::*;
mod d { use *; }
mod root_path { pub use names_dep::dep_items as mm; pub mod below { dep_items!(from_macro_use); ::root_path::mm!(from_root); } }
fn tries() -> Result<u8, std::num::ParseIntError> { Ok(try!("1".parse())) }
fn main() {}
