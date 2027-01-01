// A module of tests/macros_cfg.rs
macro_rules! private { () => { 1 }; }
#[macro_export] macro_rules! from_module { ($x:expr) => { m!($x right 50) }; }
const X: u8 = private!();
