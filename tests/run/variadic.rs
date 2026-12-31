// Functions that take C variadic arguments, defined in Rust.
#![feature(c_variadic)]
use std::ffi::{CStr, VaList, c_char, c_double, c_int, c_void};

unsafe extern "C" fn sum(n: c_int, mut ap: ...) -> f64 {
    let mut t = 0.0;
    for i in 0..n {
        t = t * 2.0 + if i % 2 == 0 { unsafe { ap.next_arg::<c_int>() as f64 } } else { unsafe { ap.next_arg::<c_double>() } };
    }
    t
}

// Named arguments of both kinds, some of them on the stack.
unsafe extern "C" fn named(a: f64, b: u8, c: u64, d: f32, e: i64, f: i64, g: i64, h: i64, mut ap: ...) -> f64 {
    let rest = unsafe { [ap.next_arg::<f64>(), ap.next_arg::<i64>() as f64, ap.next_arg::<f64>()] };
    a + b as f64 + c as f64 + d as f64 + (e + f + g + h) as f64 + rest.iter().zip([10., 100., 1000.]).map(|(x, k)| x * k).sum::<f64>()
}

unsafe fn list(fmt: &CStr, mut ap: VaList) -> String {
    let mut s = String::new();
    for c in fmt.to_bytes() {
        s += &match c {
            b'd' => unsafe { ap.next_arg::<c_int>().to_string() },
            b'f' => unsafe { ap.next_arg::<c_double>().to_string() },
            b's' => unsafe { CStr::from_ptr(ap.next_arg::<*const c_char>()).to_str().unwrap().to_owned() },
            b'p' => unsafe { ap.next_arg::<*mut c_void>().is_null().to_string() },
            c => (*c as char).to_string(),
        };
    }
    s
}
unsafe extern "C" fn format(out: &mut String, fmt: *const c_char, ap: ...) {
    let fmt = unsafe { CStr::from_ptr(fmt) };
    let first = unsafe { list(fmt, ap.clone()) };
    *out = first + "|" + &unsafe { list(fmt, ap) };
}

fn main() {
    unsafe {
        println!("{} {}", sum(0), sum(3, 5, 2.5, 7));
        println!("{}", sum(20, 1, 2., 3, 4., 5, 6., 7, 8., 9, 10., 11, 12., 13, 14., 15, 16., 17, 18., 19, 20.));
        println!("{}", named(0.5, 1, 2, 3.0, 4, 5, 6, 7, 1.0, 2i64, 3.0));
        let mut s = String::new();
        format(&mut s, c"d, f, s, p, s, d, d, f".as_ptr(), 1, 2.5, c"three".as_ptr(), std::ptr::null_mut::<c_void>(), c"five".as_ptr(), 6, -7, 8.25);
        println!("{s}");
        let f: unsafe extern "C" fn(c_int, ...) -> f64 = sum;
        println!("{}", f(2, 1, 1.0));
    }
}
