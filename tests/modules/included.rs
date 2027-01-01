// A part of tests/macros_user.rs
macro_rules! from_include { ($x:expr) => { $x }; }
pub const A: u8 = from_include!(4);
