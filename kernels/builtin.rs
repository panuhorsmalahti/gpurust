// What the macros become that are built into rustc, as rules, in core. Calls in their arguments
// are expanded after that, as nothing here is in the arguments of a call any more. The parser of rustc knows `builtin #` too.
// Missing are those whose arguments do not have calls, and attributes.
#[macro_export]
macro_rules! format_args { ($($t:tt)*) => { builtin # format_args($($t)*) }; }
#[macro_export]
macro_rules! const_format_args { ($($t:tt)*) => { builtin # const_format_args($($t)*) }; }
#[macro_export]
macro_rules! format_args_nl { ($($t:tt)*) => { builtin # format_args_nl($($t)*) }; }
#[macro_export]
macro_rules! concat { ($($t:tt)*) => { builtin # concat($($t)*) }; }
#[macro_export]
macro_rules! concat_bytes { ($($t:tt)*) => { builtin # concat_bytes($($t)*) }; }
#[macro_export]
macro_rules! env { ($($t:tt)*) => { builtin # env($($t)*) }; }
#[macro_export]
macro_rules! option_env { ($($t:tt)*) => { builtin # option_env($($t)*) }; }
#[macro_export]
macro_rules! include_str { ($($t:tt)*) => { builtin # include_str($($t)*) }; }
#[macro_export]
macro_rules! include_bytes { ($($t:tt)*) => { builtin # include_bytes($($t)*) }; }
#[macro_export]
macro_rules! asm { ($($t:tt)*) => { builtin # asm($($t)*) }; }
#[macro_export]
macro_rules! naked_asm { ($($t:tt)*) => { builtin # naked_asm($($t)*) }; }
#[macro_export]
macro_rules! global_asm { ($($t:tt)*) => { builtin # global_asm($($t)*) }; }

#[macro_export]
#[before_2021]
macro_rules! unreachable { ($($t:tt)*) => { $crate::panic::unreachable_2015!($($t)*) }; }
#[macro_export]
#[since_2021]
macro_rules! unreachable { ($($t:tt)*) => { $crate::panic::unreachable_2021!($($t)*) }; }
#[macro_export]
#[before_2021]
macro_rules! assert {
    ($x:expr $(,)?) => { if !$x { $crate::panicking::panic($crate::concat!("assertion failed: ", $crate::stringify!($x))) } };
    ($x:expr, $($t:tt)+) => { if !$x { panic!($($t)+) } };
}
#[macro_export]
#[since_2021]
macro_rules! assert {
    ($x:expr $(,)?) => { if !$x { $crate::panicking::panic($crate::concat!("assertion failed: ", $crate::stringify!($x))) } };
    ($x:expr, $($t:tt)+) => { if !$x { $crate::panic::panic_2021!($($t)+) } };
}
