// needs-unwind
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any, resume_unwind};

struct D<'a>(&'a RefCell<Vec<u32>>, u32);
impl Drop for D<'_> {
    fn drop(&mut self) { self.0.borrow_mut().push(self.1); }
}

#[inline(never)] fn nest(log: &RefCell<Vec<u32>>, n: u32) -> u32 {
    let d = D(log, n);
    let v = vec![D(log, 100 + n), D(log, 200 + n)];
    if n == 0 { panic!("bottom {}", v.len()); }
    let r = nest(log, n - 1);
    drop(v);
    r + d.1
}
#[inline(never)] fn many(log: &RefCell<Vec<u32>>, a: [u64; 9], b: String, i: usize) -> (u64, String) {
    let _g = D(log, 1);
    let s = b.clone() + "!";
    let x = a[i]; // may panic
    (x, s)
}
struct Bomb;
impl Drop for Bomb { fn drop(&mut self) { if !std::thread::panicking() { panic_any(77i32) } } }

fn main() {
    let log = RefCell::new(vec![]);
    let r = catch_unwind(AssertUnwindSafe(|| nest(&log, 3)));
    println!("{:?} {:?}", r.unwrap_err().downcast_ref::<String>(), log.take());
    for i in [8, 9] {
        let r = catch_unwind(AssertUnwindSafe(|| many(&log, [7; 9], "abc".into(), i)));
        println!("{:?} {:?}", r.ok(), log.take());
    }
    // Nested catch, rethrow, and a panic from a destructor.
    let r = catch_unwind(|| {
        let e = catch_unwind(|| { let _b = Bomb; 5 }).unwrap_err();
        resume_unwind(Box::new(*e.downcast::<i32>().unwrap() + 1));
    });
    println!("{:?}", r.unwrap_err().downcast_ref::<i32>());
    let mut total = 0;
    for i in 0..1000u32 {
        total += catch_unwind(|| if i % 3 == 0 { panic_quiet(i) } else { i }).unwrap_or_else(|e| *e.downcast::<u32>().unwrap() * 2);
    }
    println!("{total}");
    let t = std::thread::spawn(|| { let _x = String::from("x"); let z = std::hint::black_box(0); 1 / z });
    println!("{}", t.join().is_err());
    let m = std::sync::Mutex::new(1);
    let _ = catch_unwind(AssertUnwindSafe(|| { let _g = m.lock().unwrap(); panic!("poison") }));
    println!("{}", m.is_poisoned());
    // Unwinding out of extern "C" must abort.
    extern "C" fn no_unwind() { panic!("stop here") }
    let _ = catch_unwind(|| no_unwind());
    println!("unreachable");
}
fn panic_quiet(i: u32) -> u32 { resume_unwind(Box::new(i)) }
