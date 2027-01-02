// Imports that stand for nothing, or for something private
pub mod place {
    pub fn known() {}
    fn hidden() {}
    mod inner { pub fn deep() {} }
    pub mod outer { pub fn far() {} pub struct S; }
    pub enum Kind { A, B }
}
use place::known;
use place::unknown; //~ E0432
use place::hidden; //~ E0603
use place::inner::deep; //~ E0603
use place::{outer::far, Kind::A};
use place::{
    outer::near, //~ E0432
    outer::{self, S},
};
use place::{
    Kind::{
        B,
        C, //~ E0432
    },
};
use crate::place::outer as renamed;
use crate::place::other as again; //~ E0432
use nothing::at_all; //~ E0432
use nowhere::*; //~ E0432
use place::outer::*;
use std::collections::HashMap;
use std::collections::HashMop; //~ E0432

pub fn uses() { known(); far(); renamed::far(); unknown(); again::f(); at_all(); let m: HashMop = 1; }

fn main() {}
