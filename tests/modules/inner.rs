// A module of tests/macros_cfg.rs. The next one only exists after a macro is expanded.
macro_rules! modules { ($($m:ident)*) => { $(pub mod $m;)* }; }
modules! { deep }
const Y: u8 = m!(right 51);
