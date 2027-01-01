//! Runs the backend kernels. CUDA and NVRTC are loaded at runtime, so no CUDA toolkit is needed
//! to build this crate.
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock};

use crate::gmir::*;

const GMIR_H: &str = include_str!("../kernels/gmir.h");
const CODEGEN_H: &str = include_str!("../kernels/codegen.h");
const KERNELS: &str = include_str!("../kernels/kernels.cu");

type R<T> = Result<T, String>;
type DevPtr = u64;

struct Lib(*mut c_void, String);
impl Lib {
    fn open(path: &str) -> R<Lib> {
        let h = sys::open(path);
        if h.is_null() { Err(format!("cannot load {path}")) } else { Ok(Lib(h, path.into())) }
    }
    fn sym(&self, name: &str) -> R<*mut c_void> {
        let n = CString::new(name).unwrap();
        let p = unsafe { sys::GetProcAddress(self.0, n.as_ptr()) };
        if p.is_null() { Err(format!("{} has no symbol {name}", self.1)) } else { Ok(p) }
    }
}

#[cfg(windows)]
mod sys {
    use super::*;

    pub const CUDA: &str = "nvcuda.dll";
    pub const NVRTC: &str = "bin/nvrtc64_120_0.dll";
    pub const BUILTINS: (&str, &str) = ("nvrtc-builtins", ".dll");

    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetModuleHandleExW(flags: u32, addr: *const c_void, module: *mut *mut c_void) -> i32;
        fn GetModuleFileNameW(module: *mut c_void, buf: *mut u16, len: u32) -> u32;
        pub fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    pub fn open(path: &str) -> *mut c_void {
        let w: Vec<u16> = path.encode_utf16().chain([0]).collect();
        // LOAD_WITH_ALTERED_SEARCH_PATH lets a DLL find its siblings; it needs an absolute path.
        let flags = if Path::new(path).is_absolute() { 8 } else { 0 };
        unsafe { LoadLibraryExW(w.as_ptr(), null_mut(), flags) }
    }

    /// Path of the module containing `addr`.
    pub fn module_path(addr: *const c_void) -> Option<PathBuf> {
        let (mut module, mut buf) = (null_mut(), vec![0u16; 32768]);
        // FROM_ADDRESS | UNCHANGED_REFCOUNT
        let ok = unsafe { GetModuleHandleExW(4 | 2, addr, &mut module) };
        let n = if ok == 0 { 0 } else { unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } };
        (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]).into())
    }
}

#[cfg(unix)]
mod sys {
    use super::*;

    pub const CUDA: &str = "libcuda.so.1";
    pub const NVRTC: &str = "lib/libnvrtc.so.12";
    pub const BUILTINS: (&str, &str) = ("libnvrtc-builtins", ".so");

    #[repr(C)]
    struct DlInfo {
        fname: *const c_char,
        fbase: *mut c_void,
        sname: *const c_char,
        saddr: *mut c_void,
    }
    unsafe extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
        fn dladdr(addr: *const c_void, info: *mut DlInfo) -> c_int;
        #[link_name = "dlsym"]
        pub fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    pub fn open(path: &str) -> *mut c_void {
        let p = CString::new(path).unwrap();
        unsafe { dlopen(p.as_ptr(), 2) } // RTLD_NOW
    }

    /// Path of the module containing `addr`.
    pub fn module_path(addr: *const c_void) -> Option<PathBuf> {
        let mut i = DlInfo { fname: null_mut(), fbase: null_mut(), sname: null_mut(), saddr: null_mut() };
        if unsafe { dladdr(addr, &mut i) } == 0 || i.fname.is_null() {
            return None;
        }
        std::fs::canonicalize(unsafe { CStr::from_ptr(i.fname) }.to_str().ok()?).ok()
    }
}

macro_rules! api {
    ($s:ident { $($f:ident = $n:literal ( $($t:ty),* );)* }) => {
        #[allow(non_snake_case)]
        struct $s { $($f: unsafe extern "C" fn($($t),*) -> c_int,)* }
        impl $s { fn load(l: &Lib) -> R<$s> { Ok($s { $($f: unsafe {
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($t),*) -> c_int>(l.sym($n)?)
        },)* }) } }
    };
}

api!(Cuda {
    init = "cuInit"(c_uint);
    device_get = "cuDeviceGet"(*mut c_int, c_int);
    device_attr = "cuDeviceGetAttribute"(*mut c_int, c_int, c_int);
    ctx_create = "cuCtxCreate_v2"(*mut *mut c_void, c_uint, c_int);
    ctx_set = "cuCtxSetCurrent"(*mut c_void);
    ctx_sync = "cuCtxSynchronize"();
    module_load = "cuModuleLoadData"(*mut *mut c_void, *const c_void);
    get_function = "cuModuleGetFunction"(*mut *mut c_void, *mut c_void, *const c_char);
    alloc = "cuMemAlloc_v2"(*mut DevPtr, usize);
    free = "cuMemFree_v2"(DevPtr);
    h2d = "cuMemcpyHtoD_v2"(DevPtr, *const c_void, usize);
    d2h = "cuMemcpyDtoH_v2"(*mut c_void, DevPtr, usize);
    launch = "cuLaunchKernel"(*mut c_void, c_uint, c_uint, c_uint, c_uint, c_uint, c_uint, c_uint,
        *mut c_void, *mut *mut c_void, *mut *mut c_void);
});

api!(Nvrtc {
    create = "nvrtcCreateProgram"(*mut *mut c_void, *const c_char, *const c_char, c_int,
        *const *const c_char, *const *const c_char);
    compile = "nvrtcCompileProgram"(*mut c_void, c_int, *const *const c_char);
    log_size = "nvrtcGetProgramLogSize"(*mut c_void, *mut usize);
    log = "nvrtcGetProgramLog"(*mut c_void, *mut c_char);
    cubin_size = "nvrtcGetCUBINSize"(*mut c_void, *mut usize);
    cubin = "nvrtcGetCUBIN"(*mut c_void, *mut c_char);
});

fn chk(what: &str, code: c_int) -> R<()> {
    if code == 0 { Ok(()) } else { Err(format!("{what} failed with code {code}")) }
}

/// Directory holding `.toolchain` and `.cache`. Found relative to this library rather than fixed at
/// build time, so the project folder can be moved without rebuilding.
fn root() -> PathBuf {
    if let Some(p) = std::env::var_os("GPURUST_HOME") {
        return p.into();
    }
    sys::module_path(root as fn() -> PathBuf as *const c_void)
        .and_then(|p| p.ancestors().find(|d| d.join(".toolchain").is_dir()).map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

fn find_nvrtc() -> R<PathBuf> {
    if let Some(p) = std::env::var_os("GPURUST_NVRTC") {
        return Ok(p.into());
    }
    let dir = root().join(".toolchain").join("nvrtc");
    for e in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten() {
        let p = e.path().join(sys::NVRTC);
        if p.exists() {
            return Ok(p);
        }
    }
    Err(format!("{} not found under {}; run scripts/fetch-nvrtc.sh", sys::NVRTC, dir.display()))
}

/// Compiles the kernels for `arch`, reusing a cached binary when the sources are unchanged.
fn kernel_binary(arch: &str) -> R<Vec<u8>> {
    let mut h = 0xcbf29ce484222325u64;
    for b in [GMIR_H, CODEGEN_H, KERNELS].iter().flat_map(|s| s.bytes()) {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let cache = root().join(".cache").join(format!("kernels-{arch}-{h:016x}.cubin"));
    if let Ok(b) = std::fs::read(&cache) {
        return Ok(b);
    }
    let path = find_nvrtc()?;
    // NVRTC looks its builtins up by bare name; having them loaded already satisfies that.
    for e in path.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(sys::BUILTINS.0) && name.contains(sys::BUILTINS.1) {
            Lib::open(&e.path().to_string_lossy())?;
        }
    }
    let rtc = Nvrtc::load(&Lib::open(path.to_str().ok_or("non-UTF-8 NVRTC path")?)?)?;
    let c = |s: &str| CString::new(s).unwrap();
    let (src, name) = (c(KERNELS), c("kernels.cu"));
    let hdrs = [c(GMIR_H), c(CODEGEN_H)];
    let names = [c("gmir.h"), c("codegen.h")];
    let opts = [c(&format!("--gpu-architecture={arch}")), c("--std=c++17")];
    let ptrs = |v: &[CString]| v.iter().map(|s| s.as_ptr()).collect::<Vec<_>>();
    unsafe {
        let mut prog = null_mut();
        let (hp, np, op) = (ptrs(&hdrs), ptrs(&names), ptrs(&opts));
        chk("nvrtcCreateProgram", (rtc.create)(&mut prog, src.as_ptr(), name.as_ptr(), 2, hp.as_ptr(), np.as_ptr()))?;
        let rc = (rtc.compile)(prog, op.len() as c_int, op.as_ptr());
        if rc != 0 {
            let mut n = 0;
            (rtc.log_size)(prog, &mut n);
            let mut log = vec![0u8; n.max(1)];
            (rtc.log)(prog, log.as_mut_ptr().cast());
            let log = CStr::from_bytes_until_nul(&log).map(|s| s.to_string_lossy().into_owned());
            return Err(format!("kernel compilation failed ({rc}):\n{}", log.unwrap_or_default()));
        }
        let mut n = 0;
        chk("nvrtcGetCUBINSize", (rtc.cubin_size)(prog, &mut n))?;
        let mut bin = vec![0u8; n];
        chk("nvrtcGetCUBIN", (rtc.cubin)(prog, bin.as_mut_ptr().cast()))?;
        // Write then rename, so concurrent rustc processes never read a partial file.
        if let Some(d) = cache.parent() {
            let tmp = cache.with_extension(format!("{}.tmp", std::process::id()));
            if std::fs::create_dir_all(d).is_ok() && std::fs::write(&tmp, &bin).is_ok() {
                let _ = std::fs::rename(&tmp, &cache);
            }
        }
        Ok(bin)
    }
}

struct Gpu {
    cu: Cuda,
    ctx: *mut c_void,
    f: [*mut c_void; 11],
}
// All use goes through the mutex below, and the context is made current on each use.
unsafe impl Send for Gpu {}

const NAMES: [&str; 11] = ["k_frame", "k_size", "k_scan_reduce", "k_scan_totals", "k_scan_apply", "k_emit", "k_zero", "k_loops", "k_uses", "k_runs", "k_spans"];

struct Buf<'a>(&'a Gpu, DevPtr);
impl Drop for Buf<'_> {
    fn drop(&mut self) {
        unsafe { (self.0.cu.free)(self.1) };
    }
}

impl Gpu {
    fn new() -> R<Gpu> {
        let cu = Cuda::load(&Lib::open(sys::CUDA)?)?;
        unsafe {
            chk("cuInit", (cu.init)(0))?;
            let (mut dev, mut maj, mut min) = (0, 0, 0);
            chk("cuDeviceGet", (cu.device_get)(&mut dev, 0))?;
            chk("cuDeviceGetAttribute", (cu.device_attr)(&mut maj, 75, dev))?;
            chk("cuDeviceGetAttribute", (cu.device_attr)(&mut min, 76, dev))?;
            let bin = kernel_binary(&format!("sm_{maj}{min}"))?;
            let mut ctx = null_mut();
            chk("cuCtxCreate", (cu.ctx_create)(&mut ctx, 0, dev))?;
            let mut m = null_mut();
            chk("cuModuleLoadData", (cu.module_load)(&mut m, bin.as_ptr().cast()))?;
            let mut f = [null_mut(); 11];
            for (f, n) in f.iter_mut().zip(NAMES) {
                let n = CString::new(n).unwrap();
                chk("cuModuleGetFunction", (cu.get_function)(f, m, n.as_ptr()))?;
            }
            Ok(Gpu { cu, ctx, f })
        }
    }

    fn buf(&self, bytes: usize) -> R<Buf<'_>> {
        let mut p = 0;
        chk("cuMemAlloc", unsafe { (self.cu.alloc)(&mut p, bytes.max(16)) })?;
        Ok(Buf(self, p))
    }
    fn upload<T: Copy>(&self, v: &[T]) -> R<Buf<'_>> {
        let b = self.buf(size_of_val(v))?;
        if !v.is_empty() {
            chk("cuMemcpyHtoD", unsafe { (self.cu.h2d)(b.1, v.as_ptr().cast(), size_of_val(v)) })?;
        }
        Ok(b)
    }
    fn download<T: Copy + Default>(&self, p: DevPtr, n: usize) -> R<Vec<T>> {
        let mut v = vec![T::default(); n];
        if n > 0 {
            chk("cuMemcpyDtoH", unsafe {
                (self.cu.d2h)(v.as_mut_ptr().cast(), p, n * size_of::<T>())
            })?;
        }
        Ok(v)
    }

    /// Launches kernel `k` with one thread per item. Every argument is passed as 8 bytes; the
    /// driver reads only as many as the kernel's parameter declares.
    fn run(&self, k: usize, items: usize, block: u32, args: &[u64]) -> R<()> {
        if items == 0 {
            return Ok(());
        }
        let mut ptrs: Vec<*mut c_void> = args.iter().map(|a| a as *const u64 as *mut c_void).collect();
        let grid = items.div_ceil(block as usize) as c_uint;
        chk(NAMES[k], unsafe {
            (self.cu.launch)(self.f[k], grid, 1, 1, block, 1, 1, 0, null_mut(), ptrs.as_mut_ptr(), null_mut())
        })
    }

    /// In-place exclusive prefix sum. Returns the total.
    fn scan(&self, v: DevPtr, n: usize) -> R<u32> {
        let blocks = n.div_ceil(256);
        let t = self.buf((blocks + 1) * 4)?;
        self.run(2, n, 256, &[v, n as u64, t.1])?;
        self.run(3, 1, 1, &[t.1, blocks as u64])?;
        self.run(4, n, 256, &[v, n as u64, t.1])?;
        Ok(self.download::<u32>(t.1 + 4 * blocks as u64, 1)?[0])
    }

    fn compile(&self, m: &Module) -> R<Code> {
        chk("cuCtxSetCurrent", unsafe { (self.cu.ctx_set)(self.ctx) })?;
        let n = m.ops.len();
        let ops = self.upload(&m.ops)?;
        let funcs = self.upload(&m.funcs)?;
        let locals = self.upload(&m.locals)?;
        let off = self.buf(m.locals.len() * 4)?;
        let size = self.buf(n * 4)?;
        let rels = self.buf(n * 4)?;
        let nl = m.locals.len();
        let (depth, run) = (self.buf((n + 1) * 4)?, self.buf((n + 1) * 4)?);
        let (spans, uses) = (self.buf((n + 1) * 8)?, self.buf(nl * 16)?);
        for (b, n) in [(&depth, n + 1), (&run, n + 1), (&spans, 2 * (n + 1)), (&uses, 4 * nl)] {
            self.run(6, n, 128, &[b.1, n as u64])?;
        }
        self.run(7, n, 128, &[ops.1, n as u64, depth.1])?;
        self.scan(depth.1, n + 1)?;
        self.run(9, n, 128, &[depth.1, n as u64, run.1])?;
        self.scan(run.1, n + 1)?;
        self.run(10, n, 128, &[depth.1, run.1, n as u64, spans.1])?;
        self.run(8, n, 128, &[ops.1, n as u64, locals.1, nl as u64, depth.1, run.1, spans.1, uses.1])?;
        self.run(0, m.funcs.len(), 128, &[funcs.1, locals.1, uses.1, off.1, m.funcs.len() as u64])?;
        self.run(1, n, 128, &[ops.1, funcs.1, uses.1, off.1, n as u64, size.1, rels.1])?;
        let code_len = self.scan(size.1, n)? as usize;
        let rel_len = self.scan(rels.1, n)? as usize;
        let code = self.buf(code_len)?;
        let relocs = self.buf(rel_len * size_of::<Reloc>())?;
        self.run(5, n, 128, &[ops.1, funcs.1, uses.1, off.1, n as u64, size.1, rels.1, code.1, relocs.1])?;
        chk("cuCtxSynchronize", unsafe { (self.cu.ctx_sync)() })?;
        let op_off = self.download::<u32>(size.1, n)?;
        Ok(Code {
            bytes: self.download(code.1, code_len)?,
            relocs: self.download(relocs.1, rel_len)?,
            func_offsets: m.funcs.iter().map(|f| op_off[f.op_start as usize]).collect(),
            op_offsets: op_off,
            funcs: self.download(funcs.1, m.funcs.len())?,
        })
    }
}

unsafe extern "C" {
    fn cpu_layout_and_size(ops: *const Op, n: u32, funcs: *mut Func, nf: u32, locals: *const Local, nl: u32,
        depth: *mut u32, run: *mut u32, spans: *mut [u32; 2], uses: *mut [u32; 4], off: *mut u32, op_off: *mut u32, rel_idx: *mut u32, code_len: *mut u32, rel_len: *mut u32);
    fn cpu_emit(ops: *const Op, n: u32, funcs: *const Func, uses: *const [u32; 4], off: *const u32, op_off: *const u32,
        rel_idx: *const u32, code: *mut u8, relocs: *mut Reloc);
}

fn compile_cpu(m: &Module) -> Code {
    let n = m.ops.len();
    let mut funcs = m.funcs.clone();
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
        Code { bytes, relocs, func_offsets: m.funcs.iter().map(|f| op_off[f.op_start as usize]).collect(), op_offsets: op_off, funcs }
    }
}

fn compile_gpu(m: &Module) -> R<Code> {
    static GPU: OnceLock<Mutex<R<Gpu>>> = OnceLock::new();
    let g = GPU.get_or_init(|| Mutex::new(Gpu::new())).lock().unwrap();
    g.as_ref().map_err(|e| e.clone())?.compile(m)
}

/// `GPURUST_BACKEND` selects `gpu` (default), `cpu` (reference), or `verify` (run both, compare).
/// There is deliberately no silent fallback to the CPU.
pub fn compile(m: &Module) -> R<Code> {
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
