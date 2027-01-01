// Functions and statics in sections chosen by the program, and statics that nothing refers to.
use std::hint::black_box;
use std::sync::atomic::{AtomicU32, Ordering};

static STARTED: AtomicU32 = AtomicU32::new(0);

// Runs before main, if the linker keeps it.
extern "C" fn start() {
    STARTED.fetch_add(1, Ordering::Relaxed);
}

#[used]
#[cfg_attr(windows, unsafe(link_section = ".CRT$XCU"))]
#[cfg_attr(not(windows), unsafe(link_section = ".init_array"))]
static START: extern "C" fn() = start;

#[unsafe(link_section = ".mine")]
fn one(x: u32) -> u32 {
    if x == 0 { panic!("zero") }
    x + 1
}

#[unsafe(link_section = ".mine")]
#[inline(never)]
fn two(x: u32) -> u32 {
    one(x) * 2
}

#[unsafe(link_section = ".other")]
extern "C" fn three(x: u32) -> u32 {
    two(x) + 3
}

fn main() {
    println!("started {}", STARTED.load(Ordering::Relaxed));
    println!("{}", black_box(three as extern "C" fn(u32) -> u32)(black_box(4)));
    let near = |a: usize, b: usize| a.abs_diff(b) < 4096;
    println!("together {}", near(one as fn(u32) -> u32 as usize, two as fn(u32) -> u32 as usize));
    println!("apart {}", !near(two as fn(u32) -> u32 as usize, main as fn() as usize));
}
