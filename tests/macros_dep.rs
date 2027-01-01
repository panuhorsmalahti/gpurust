// The macros that tests/macros_user.rs uses from another crate, in an older edition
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
