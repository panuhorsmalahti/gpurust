// The macros that tests/macros_user.rs uses from another crate, in an older edition and without std.
// It uses some that are built into rustc.
#![no_std]
#[macro_export]
macro_rules! outer { ($($x:expr),*) => { [$($crate::__inner!($x)),*] }; }
#[doc(hidden)]
#[macro_export]
macro_rules! __inner { ($x:expr) => { $crate::twice($x) }; }
/// Both crates have one with this name.
#[macro_export]
macro_rules! same_name { () => { 1 }; }
#[macro_export]
macro_rules! calls_same_name { () => { $crate::same_name!() }; }
// Here, | is not part of a pattern.
#[macro_export]
macro_rules! old_pattern { ($($p:pat)|+) => { [$(stringify!($p)),+] }; }
// The standard library has one with this name too.
#[macro_export]
macro_rules! matches { ($x:expr) => { $x == 1 }; }
macro_rules! make { ($($n:ident)*) => { $(#[macro_export] macro_rules! $n { () => { stringify!($n) }; })* }; }
make! { made_one made_two }
#[cfg(any())]
#[macro_export]
macro_rules! made_one { () => { wrong }; }
#[allow(unused_parens)]
pub type Never = (fn() -> !);
pub fn twice(x: u8) -> u8 { x * 2 }
#[macro_export]
macro_rules! check { ($x:expr) => { debug_assert!($x, "checked {}", stringify!($x)) }; }
macro_rules! id { ($x:expr) => { $x }; }
pub fn built_in(x: u8) {
    if x == 9 { panic!("nine") }
    if x == 8 { unreachable!("eight") }
    if x == 7 { todo!("seven {}", id!(x)) }
    assert!(id!(x) < 7);
    assert!(x < 7, "{}", id!(x));
    debug_assert!(x != 6, "six");
    check!(x != 5);
    let _ = core::format_args!(concat!("{}", "{}"), id!(x), { #[cfg(any())] let x = id!(1); x });
}
