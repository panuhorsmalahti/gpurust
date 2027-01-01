// panic! is the only one that core and std both have. See builtin.rs.
#[macro_export]
#[before_2021]
macro_rules! panic { ($($t:tt)*) => { $crate::panic::panic_2015!($($t)*) }; }
#[macro_export]
#[since_2021]
macro_rules! panic { ($($t:tt)*) => { $crate::panic::panic_2021!($($t)*) }; }
