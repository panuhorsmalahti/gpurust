// Thread-local variables, with and without destructors, on several threads.
use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex, atomic::{AtomicU32, Ordering}, mpsc};
use std::thread;

static DROPS: AtomicU32 = AtomicU32::new(0);
struct Noisy(u32);
impl Drop for Noisy {
    fn drop(&mut self) { DROPS.fetch_add(self.0, Ordering::SeqCst); }
}
#[repr(align(64))]
struct Aligned([u8; 3]);

thread_local! {
    static PLAIN: Cell<u32> = const { Cell::new(7) };
    static TABLE: Cell<[u64; 4]> = const { Cell::new([1, 2, 3, 4]) };
    static LAZY: RefCell<Vec<String>> = RefCell::new(vec!["start".into()]);
    static NOISY: RefCell<Option<Noisy>> = const { RefCell::new(None) };
    static ALIGNED: Aligned = const { Aligned([1, 2, 3]) };
}

fn work(n: u32) -> (u32, usize, u64) {
    PLAIN.set(PLAIN.get() * 10 + n);
    LAZY.with_borrow_mut(|v| for i in 0..n { v.push(i.to_string()) });
    let mut t = TABLE.get();
    t[3] += n as u64;
    TABLE.set(t);
    NOISY.set(Some(Noisy(n)));
    ALIGNED.with(|a| assert!(a as *const _ as usize % 64 == 0 && a.0 == [1, 2, 3]));
    (PLAIN.get(), LAZY.with_borrow(|v| v.len()), TABLE.get().iter().sum())
}

fn main() {
    println!("{:?}", work(1));
    let hs: Vec<_> = (2..6).map(|n| thread::spawn(move || work(n))).collect();
    for h in hs { println!("{:?}", h.join().unwrap()); }
    println!("{:?} drops {}", work(9), DROPS.load(Ordering::SeqCst));

    let total = Arc::new(Mutex::new(0u64));
    let (tx, rx) = mpsc::channel();
    thread::scope(|s| {
        for i in 0..8u64 {
            let (total, tx) = (total.clone(), tx.clone());
            s.spawn(move || { for k in 0..1000 { *total.lock().unwrap() += i * k; } tx.send(i).unwrap(); });
        }
    });
    drop(tx);
    println!("{} {}", total.lock().unwrap(), rx.iter().sum::<u64>());
}
