//! Turns records into machine code: on the GPU, by this process or by the one that `cargo gpurust`
//! runs in, or with the CPU build of the same code.
use crate::cuda::R;
use crate::timer::Timer;
use crate::{batch, server};
use crate::gmir::*;

unsafe extern "C" {
    fn cpu_layout_and_size(ops: *const Op, n: u32, funcs: *mut Func, nf: u32, locals: *const Local, nl: u32,
        depth: *mut u32, run: *mut u32, spans: *mut [u32; 2], uses: *mut [u32; 4], off: *mut u32, op_off: *mut u32, rel_idx: *mut u32, code_len: *mut u32, rel_len: *mut u32);
    fn cpu_emit(ops: *const Op, n: u32, funcs: *const Func, uses: *const [u32; 4], off: *const u32, op_off: *const u32,
        rel_idx: *const u32, code: *mut u8, relocs: *mut Reloc);
}

fn compile_cpu(m: Input) -> Code {
    let _t = Timer::new("CPU encoder");
    let n = m.ops.len();
    let mut funcs = m.funcs.to_vec();
    let nl = m.locals.len();
    let (mut off, mut uses) = (vec![0u32; nl], vec![[0u32; 4]; nl]);
    let (mut depth, mut run, mut spans) = (vec![0u32; n + 1], vec![0u32; n + 1], vec![[0u32; 2]; n + 1]);
    let (mut op_off, mut rel_idx) = (vec![0u32; n], vec![0u32; n]);
    let (mut cl, mut rl) = (0, 0);
    unsafe {
        cpu_layout_and_size(m.ops.as_ptr(), n as u32, funcs.as_mut_ptr(), funcs.len() as u32,
            m.locals.as_ptr(), nl as u32, depth.as_mut_ptr(), run.as_mut_ptr(), spans.as_mut_ptr(), uses.as_mut_ptr(), off.as_mut_ptr(), op_off.as_mut_ptr(), rel_idx.as_mut_ptr(), &mut cl, &mut rl);
        let mut bytes = vec![0u8; cl as usize];
        let mut relocs = vec![Reloc::default(); rl as usize];
        cpu_emit(m.ops.as_ptr(), n as u32, funcs.as_ptr(), uses.as_ptr(), off.as_ptr(), op_off.as_ptr(),
            rel_idx.as_ptr(), bytes.as_mut_ptr(), relocs.as_mut_ptr());
        Code { bytes, relocs, op_offsets: op_off, funcs, slots: if m.want_slots { off } else { vec![] } }
    }
}

/// Starts the GPU in the background, if this process is going to need it.
pub fn prepare() {
    if !std::env::var("GPURUST_BACKEND").is_ok_and(|m| m == "cpu") && !server::available() {
        batch::prepare();
    }
}

fn compile_gpu(m: Input) -> R<Code> {
    let _t = Timer::new("waiting for the GPU");
    server::request(m).unwrap_or_else(|| batch::compile(m))
}

/// `GPURUST_BACKEND` selects `gpu` (default), `cpu` (reference), or `verify` (run both, compare).
/// There is deliberately no silent fallback to the CPU.
pub fn compile(m: Input) -> R<Code> {
    let mode = std::env::var("GPURUST_BACKEND").unwrap_or_else(|_| "gpu".into());
    let code = match mode.as_str() {
        "cpu" => compile_cpu(m),
        "gpu" => compile_gpu(m)?,
        "verify" => {
            let (g, c) = (compile_gpu(m)?, compile_cpu(m));
            if g != c {
                let at = g.bytes.iter().zip(&c.bytes).position(|(a, b)| a != b);
                return Err(format!("GPU and CPU output differ (lengths {} / {}, first difference at {at:?})",
                    g.bytes.len(), c.bytes.len()));
            }
            g
        }
        _ => return Err(format!("unknown GPURUST_BACKEND `{mode}`")),
    };
    if std::env::var_os("GPURUST_STATS").is_some() {
        eprintln!("[gpurust] {mode}: {} functions, {} records -> {} bytes, {} relocations",
            m.funcs.len(), m.ops.len(), code.bytes.len(), code.relocs.len());
    }
    Ok(code)
}
