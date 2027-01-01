//! Lets the compiler processes of one build share a GPU context, since creating one takes longer
//! than generating the code of most crates. `cargo gpurust` holds it and listens on a local port.
#![allow(dead_code)] // the compiler uses one half of this, and `cargo gpurust` the other
use std::io::{Read, Result as Io, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Mutex, OnceLock};

use crate::batch;
use crate::cuda::{R, kernel_hash};
use crate::gmir::*;

/// Address of the server: port, and a secret that keeps out other users of the computer.
const VAR: &str = "GPURUST_SERVER";

/// Structs without padding or pointers, for which all bit patterns are valid.
trait Plain: Copy + Default {}
impl Plain for u8 {}
impl Plain for u32 {}
impl Plain for u64 {}
impl Plain for Op {}
impl Plain for Local {}
impl Plain for Func {}
impl Plain for Reloc {}

fn send<T: Plain>(s: &mut impl Write, v: &[T]) -> Io<()> {
    s.write_all(&(v.len() as u64).to_le_bytes())?;
    s.write_all(unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), size_of_val(v)) })
}

fn receive<T: Plain>(s: &mut impl Read) -> Io<Vec<T>> {
    let mut n = [0; 8];
    s.read_exact(&mut n)?;
    let n = u64::from_le_bytes(n) as usize;
    let mut v = vec![T::default(); n];
    s.read_exact(unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().cast(), n * size_of::<T>()) })?;
    Ok(v)
}

// --- the compiler's side ---

/// Connections that are not in use.
static IDLE: Mutex<Vec<TcpStream>> = Mutex::new(vec![]);

fn connect() -> Option<TcpStream> {
    static ADDRESS: OnceLock<Option<(u16, u64)>> = OnceLock::new();
    let &(port, secret) = ADDRESS.get_or_init(|| {
        let v = std::env::var(VAR).ok()?;
        let (port, secret) = v.split_once(':')?;
        Some((port.parse().ok()?, u64::from_str_radix(secret, 16).ok()?))
    }).as_ref()?;
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).ok()?;
    s.set_nodelay(true).ok()?;
    let hello = [secret, kernel_hash()].map(u64::to_le_bytes);
    s.write_all(hello.as_flattened()).ok()?;
    let mut ok = [0];
    s.read_exact(&mut ok).ok()?;
    Some(s)
}

/// Makes the server start the GPU, if there is a server and it has not done so yet.
pub fn prepare() {
    if !std::env::var("GPURUST_BACKEND").is_ok_and(|m| m == "cpu") && let Some(s) = connect() {
        IDLE.lock().unwrap().push(s);
    }
}

pub fn available() -> bool {
    !IDLE.lock().unwrap().is_empty()
}

/// Has the server generate the code. None without a server.
pub fn request(m: Input) -> Option<R<Code>> {
    let idle = IDLE.lock().unwrap().pop();
    let mut s = idle.or_else(connect)?;
    let mut talk = || -> Io<R<Code>> {
        send(&mut s, m.ops)?;
        send(&mut s, m.locals)?;
        send(&mut s, m.funcs)?;
        send(&mut s, &[m.want_slots as u8])?;
        let error = receive::<u8>(&mut s)?;
        if !error.is_empty() {
            return Ok(Err(String::from_utf8_lossy(&error).into_owned()));
        }
        Ok(Ok(Code { bytes: receive(&mut s)?, relocs: receive(&mut s)?, op_offsets: receive(&mut s)?, funcs: receive(&mut s)?, slots: receive(&mut s)? }))
    };
    let code = talk().ok()?;
    IDLE.lock().unwrap().push(s);
    Some(code)
}

// --- the server's side ---

/// Listens for the processes that `cmd` will start.
pub fn start(cmd: &mut std::process::Command) -> Io<()> {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let secret = RandomState::new().build_hasher().finish();
    cmd.env(VAR, format!("{}:{secret:x}", listener.local_addr()?.port()));
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            std::thread::spawn(move || serve(s, secret));
        }
    });
    Ok(())
}

fn serve(mut s: TcpStream, secret: u64) -> Io<()> {
    s.set_nodelay(true)?;
    let mut hello = [0; 16];
    s.read_exact(&mut hello)?;
    if hello != *[secret, kernel_hash()].map(u64::to_le_bytes).as_flattened() {
        return Ok(()); // the client then uses a context of its own
    }
    s.write_all(&[1])?;
    // Commands that compile nothing do not get here, and need not wait for the GPU to start.
    batch::prepare();
    loop {
        let (ops, locals, funcs) = (receive(&mut s)?, receive(&mut s)?, receive(&mut s)?);
        let want_slots = receive::<u8>(&mut s)? == [1];
        match batch::compile(Input { ops: &ops, locals: &locals, funcs: &funcs, want_slots }) {
            Ok(c) => {
                send::<u8>(&mut s, &[])?;
                send(&mut s, &c.bytes)?;
                send(&mut s, &c.relocs)?;
                send(&mut s, &c.op_offsets)?;
                send(&mut s, &c.funcs)?;
                send(&mut s, &c.slots)?;
            }
            Err(e) => send(&mut s, e.as_bytes())?,
        }
    }
}
