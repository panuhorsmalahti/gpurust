// Imports of all kinds, for tests/names.sh. It only has to compile.
#![feature(decl_macro)]
#![allow(unused, non_camel_case_types, ambiguous_glob_reexports, private_interfaces, hidden_glob_reexports)]
extern crate alloc as heap;
extern crate self as me;
#[path = "files"]
mod inline { pub mod leaf; #[path = "leaf.rs"] pub mod again; }
mod unused_file;

// Every space on its own
mod spaces { pub struct tuple(pub u8); pub struct unit; pub struct fields { pub x: u8 } pub fn name() {} pub mod name {} pub macro name() {} pub union u { a: u8 } pub type t = u8; pub static ST: u8 = 1; pub const C: u8 = 1; const _: u8 = 2; }
use spaces::{fields, name, tuple, unit as renamed, u, t, ST, C};
use spaces::{self as spaces2, name::{self as only_module}};

// Chains that take several rounds, in an order that does not help
use z1 as z0; use z2 as z1; use z3 as z2; use z4 as z3; use spaces::ST as z4;
mod chain { pub use super::chain2::*; pub fn own() {} }
mod chain2 { pub use super::chain3::*; pub fn from2() {} }
mod chain3 { pub use super::chain::*; pub fn from3() {} pub fn own() {} }

// Names of a module hide those of globs.
mod hides { pub use super::chain::*; pub struct from2; pub fn from3() {} }
mod glob_of_glob { pub use crate::hides::*; use crate::diamond::*; }
mod diamond { pub use self::left::*; pub use self::right::*; mod left { pub use super::end::*; } mod right { pub(super) use super::end::*; } mod end { pub struct End; } }
mod ambiguous { pub use self::a::*; pub use self::b::*; mod a { pub fn two() {} pub fn one() {} } mod b { pub fn two() {} } }

// Who can see it
mod seen {
    pub(super) fn sup() {} pub(crate) fn krate() {} pub(self) fn own() {} fn private() {} pub fn all() {}
    pub(in crate::seen) fn path() {}
    pub mod inside { pub(in super::super::seen) fn relative() {} pub(in crate::seen::inside) struct Here; pub(in crate::seen) use super::private; pub(super) use super::all as less; pub struct Half(pub u8, pub(super) u8, pub Vec<(u8, u8)>); pub struct Whole(pub u8); pub struct Quarter(u8); }
    use inside::*;
    mod below { use super::*; use super::super::*; }
}
use seen::{inside::{Half, Whole, *}, krate, *};
mod glob_private { use crate::*; mod more { use crate::glob_private::*; } }

mod layout { pub fn shown() {} fn not_shown() {} mod cast { use crate::*; } }
use layout::*;
mod uses_heap { use heap::string::String as S; }

// Enums and traits
#[repr(u8)] enum Hidden { A, B(u8), C { x: u8 }, D = 1 << 3, E = (1 + 2) * 4, #[non_exhaustive] F }
pub enum Shown<T: Fn(u8) -> u8 = fn(u8) -> u8> { G(T), #[non_exhaustive] H, I(Vec<(u8, u8)>, u8) }
use Hidden::*;
pub use Shown::{G, H as h};
trait Assoc<const N: usize = { 1 }> { type T; const K: u8; fn f(); fn g() where Self: Sized; }
pub trait Alias2: Clone { fn k(&self) {} }
#[non_exhaustive] pub struct Open(pub u8);
struct Generic<T: Fn(u8) -> Option<u8>>(pub T);

// Other crates, and what is known without an import
use names_dep::{self, dep_macro, one::*, public_name, shapes::*, both, Draw, Later};
pub use names_dep::{Kind::Two as Zwei, Kind};
use std::{collections::{hash_map::{self, Entry}, *}, fmt::{self, Debug as _, Display}, io::prelude::*};
use heap::vec::Vec as HeapVec;
use me::spaces::name as by_self;
use ::std::mem::swap;
use Option as Maybe; use Some as Just; use str as text; use String as Str;
use core as the_core; use crate as root_too;
mod no_prelude_names { use super::heap; use names_dep; use names_dep::shapes as Option; use Option::Unit; }

// Macros
macro_rules! textual { () => { pub mod made { pub fn by_macro() {} use super::spaces; } }; }
pub(crate) use textual;
textual!();
use made::by_macro;
macro_rules! items { ($v:vis $n:ident, $($i:item)*) => { $v struct $n; use $n as Alias; $($i)* }; ($v:vis $n:ident; $($i:item)*) => { $v struct $n; $($i)* }; }
items!(pub(crate) Made; pub fn in_item() {} #[cfg(any())] fn gone() {} use spaces::C as FromItem; pub enum InItem { X, Y });
use InItem::X as FromEnum;
#[macro_export] macro_rules! exported { () => { $crate::spaces::name!() }; }
#[macro_export] macro_rules! exported2 { () => {}; }
pub use exported2 as exported3;
macro_rules! documented { ($i:item) => { /// Text
    #[macro_export] $i }; }
documented! { macro_rules! in_group { () => {}; } }
mod uses_macro { use crate::exported; use super::textual as t2; macro_rules! late { () => {}; } pub(crate) use late; }
use uses_macro::late;
macro with_rules { () => {}, (1) => {} }
extern "C" { fn foreign(); static FOREIGN: u8; }
use foreign as f2;
#[cfg(any())] mod not_there { pub fn x() {} }
const _: () = { mod in_body { pub fn no() {} } };
use r#spaces as r#fn; use spaces::r#name as raw;
fn main() { use spaces::*; }

// Macros that are found through paths and imports, also in bodies, where items can be too
mod macros {
    macro_rules! local { () => { pub fn from_local() {} }; }
    pub(crate) use local;
    pub(crate) use local as renamed;
    pub mod inner { pub(crate) use super::renamed as twice; pub use names_dep::dep_items as dep; }
    macro_rules! makes_import { ($n:ident) => { pub(crate) use names_dep::dep_items as $n; }; }
    pub(crate) use makes_import;
}
mod calls { crate::macros::renamed!(); }
mod calls2 { use super::macros::inner::*; twice!(); dep!(in_calls2); }
mod calls3 { names_dep::dep_items!(path); ::names_dep::dep_items!(path2); super::macros::inner::dep! { path3 } }
mod calls4 { late_name!(after); crate::macros::makes_import!(late_name); }
mod calls5 { use names_dep::other_items as dep_items; dep_items!(not_dep_items); names_dep::inner_macros!(two); }
mod calls6 { me::with_rules2!(x); use me::with_rules2 as w; w!(y); mod deep { use super::*; w!(z); } }
pub(crate) macro with_rules2($n:ident) { pub fn $n() {} }
mod std_names { use std::println as say; use std::vec; pub fn f() { say!("{}", vec![1].len()); std::print!(""); core::assert!(true); } }
fn bodies(x: u8) {
    use names_dep::dep_items as things;
    things!(in_body);
    in_body();
    fn first() { enum Inside { A, B } use Inside::*; let _ = (A, B); }
    if x > 1 {
        use names_dep::chain as things;
        things!(hidden);
        struct Hidden(u8);
        impl Hidden { const C: u8 = { const D: u8 = 2; D }; fn m(&self) { mod in_method { pub fn x() {} } in_method::x() } }
        hidden_chained();
    }
    let _ = || { #[allow(dead_code)] static S: u8 = 1; trait T { fn t() { struct U; } } S };
    #[macro_export] macro_rules! from_body { () => {}; }
}

// Modules do not see the names of those around them, unlike blocks. These do not see those of a trait.
mod around { pub mod core { pub struct Hidden; } mod inside { use core::mem::swap as from_core; } use self::core::Hidden; }
trait WithNames { type macros; fn f() { use macros::inner::dep as in_trait; in_trait!(made_in_trait); made_in_trait() } }
macro_rules! after_block { ($b:block) => { fn with_block() { fn g() $b use names_dep::dep_items as after; after!(made_after); made_after() } }; }
after_block!({ });

// `mut` in patterns: until 2024, it makes a copy
pub fn copies(o: &Option<u8>, p: &mut (u8, char)) {
    if let Some(mut a) = o { let b = a; }
    let (mut c, d) = p;
    let e = c;
}
