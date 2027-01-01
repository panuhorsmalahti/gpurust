//! The thread that owns the GPU context. Units that wait for it are compiled together, because a
//! small unit takes the GPU nearly as long as a large one.
use std::sync::mpsc::{Sender, channel};
use std::sync::{Condvar, Mutex, Once};

use crate::cuda::{CODEGEN, Gpu, R};
use crate::gmir::*;
use crate::timer::Timer;

/// Keeps the memory that a batch takes within that of small GPUs.
const MAX_RECORDS: usize = 4 << 20;

struct Job {
    /// Valid until the reply, which `compile` waits for.
    unit: Input<'static>,
    reply: Sender<R<Code>>,
}

static JOBS: Mutex<Vec<Job>> = Mutex::new(vec![]);
static NEW_JOB: Condvar = Condvar::new();
/// Locked while the GPU starts or works.
static BUSY: Mutex<()> = Mutex::new(());

/// Starts the GPU in the background, because that takes a while.
pub fn prepare() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let (started, wait) = channel();
        std::thread::spawn(move || work(started));
        let _ = wait.recv(); // so that `finish` finds it busy
    });
}

/// Waits until the GPU is idle. Exiting while it starts could hang in the driver.
#[allow(dead_code)] // only for `cargo gpurust`
pub fn finish() {
    std::mem::forget(BUSY.lock());
}

fn work(started: Sender<()>) {
    let mut busy = BUSY.lock().unwrap();
    let _ = started.send(());
    let gpu = {
        let _t = Timer::new("starting the GPU");
        Gpu::new(&CODEGEN)
    };
    loop {
        drop(busy);
        let mut jobs = NEW_JOB.wait_while(JOBS.lock().unwrap(), |j| j.is_empty()).unwrap();
        let mut records = 0;
        let fits = jobs.iter().take_while(|j| {
            records += j.unit.ops.len();
            records <= MAX_RECORDS
        }).count();
        let batch: Vec<Job> = jobs.drain(..fits.max(1)).collect();
        drop(jobs);
        busy = BUSY.lock().unwrap();
        let _t = Timer::new("GPU");
        let units: Vec<Input> = batch.iter().map(|j| j.unit).collect();
        match gpu.as_ref().map_err(String::clone).and_then(|g| g.compile(&units)) {
            Ok(codes) => for (j, c) in batch.iter().zip(codes) {
                let _ = j.reply.send(Ok(c));
            },
            Err(e) => for j in &batch {
                let _ = j.reply.send(Err(e.clone()));
            },
        }
    }
}

pub fn compile(unit: Input) -> R<Code> {
    prepare();
    let (reply, result) = channel();
    // The borrow outlives its use: this function returns only after the worker is done with it.
    let unit = unsafe { std::mem::transmute::<Input<'_>, Input<'static>>(unit) };
    JOBS.lock().unwrap().push(Job { unit, reply });
    NEW_JOB.notify_one();
    result.recv().unwrap_or_else(|_| Err("the GPU thread crashed".into()))
}
