//! Runs the kernels. CUDA and NVRTC are loaded at runtime, so no CUDA toolkit is needed to build
//! this crate.
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use crate::gmir::*;

/// Kernels that are compiled together.
pub struct Program {
    pub name: &'static str,
    pub source: &'static str,
    pub headers: &'static [(&'static str, &'static str)],
    pub kernels: &'static [&'static str],
}

pub const SCAN: (&str, &str) = ("scan.h", include_str!("../kernels/scan.h"));

pub static CODEGEN: Program = Program {
    name: "kernels",
    source: include_str!("../kernels/kernels.cu"),
    headers: &[("gmir.h", include_str!("../kernels/gmir.h")), ("codegen.h", include_str!("../kernels/codegen.h")), SCAN],
    kernels: &["k_loops", "k_runs", "k_spans", "k_uses", "k_candidates", "k_list", "k_registers", "k_space", "k_largest",
        "k_frame", "k_offsets", "k_size", "k_emit", "k_scan_reduce", "k_scan_totals", "k_scan_apply", "k_rebase_ops", "k_rebase_locals"],
};

pub type R<T> = Result<T, String>;
pub type DevPtr = u64;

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
    module_load = "cuModuleLoadData"(*mut *mut c_void, *const c_void);
    get_function = "cuModuleGetFunction"(*mut *mut c_void, *mut c_void, *const c_char);
    alloc = "cuMemAlloc_v2"(*mut DevPtr, usize);
    free = "cuMemFree_v2"(DevPtr);
    memset = "cuMemsetD32_v2"(DevPtr, c_uint, usize);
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

impl Program {
    /// Identifies this version of the kernels.
    pub fn hash(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for b in self.headers.iter().map(|h| h.1).chain([self.source]).flat_map(|s| s.bytes()) {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
        h
    }
}

/// Compiles the kernels for `arch`, reusing a cached binary when the sources are unchanged.
fn kernel_binary(program: &Program, arch: &str) -> R<Vec<u8>> {
    let cache = root().join(".cache").join(format!("{}-{arch}-{:016x}.cubin", program.name, program.hash()));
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
    let (src, name) = (c(program.source), c(&format!("{}.cu", program.name)));
    let hdrs: Vec<_> = program.headers.iter().map(|h| c(h.1)).collect();
    let names: Vec<_> = program.headers.iter().map(|h| c(h.0)).collect();
    let opts = [c(&format!("--gpu-architecture={arch}")), c("--std=c++17")];
    let ptrs = |v: &[CString]| v.iter().map(|s| s.as_ptr()).collect::<Vec<_>>();
    unsafe {
        let mut prog = null_mut();
        let (hp, np, op) = (ptrs(&hdrs), ptrs(&names), ptrs(&opts));
        chk("nvrtcCreateProgram", (rtc.create)(&mut prog, src.as_ptr(), name.as_ptr(), hdrs.len() as c_int, hp.as_ptr(), np.as_ptr()))?;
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

pub struct Gpu {
    cu: Cuda,
    ctx: *mut c_void,
    f: Vec<*mut c_void>,
    program: &'static Program,
    /// Memory that units take turns to use: buffers, of which only the last has room left.
    arena: RefCell<Vec<(DevPtr, usize)>>,
    used: Cell<usize>,
    /// How long each piece of it is
    pieces: RefCell<HashMap<DevPtr, usize>>,
}
// All use goes through the mutex below, and the context is made current on each use.
unsafe impl Send for Gpu {}

impl Gpu {
    pub fn new(program: &'static Program) -> R<Gpu> {
        let cu = Cuda::load(&Lib::open(sys::CUDA)?)?;
        unsafe {
            chk("cuInit", (cu.init)(0))?;
            let (mut dev, mut maj, mut min) = (0, 0, 0);
            chk("cuDeviceGet", (cu.device_get)(&mut dev, 0))?;
            chk("cuDeviceGetAttribute", (cu.device_attr)(&mut maj, 75, dev))?;
            chk("cuDeviceGetAttribute", (cu.device_attr)(&mut min, 76, dev))?;
            let bin = kernel_binary(program, &format!("sm_{maj}{min}"))?;
            let mut ctx = null_mut();
            chk("cuCtxCreate", (cu.ctx_create)(&mut ctx, 0, dev))?;
            let mut m = null_mut();
            chk("cuModuleLoadData", (cu.module_load)(&mut m, bin.as_ptr().cast()))?;
            let mut f = vec![null_mut(); program.kernels.len()];
            for (f, n) in f.iter_mut().zip(program.kernels) {
                let n = CString::new(*n).unwrap();
                chk("cuModuleGetFunction", (cu.get_function)(f, m, n.as_ptr()))?;
            }
            Ok(Gpu { cu, ctx, f, program, arena: RefCell::default(), used: Cell::new(0), pieces: RefCell::default() })
        }
    }

    /// Takes memory that the next `compile` reuses.
    pub fn alloc(&self, bytes: usize) -> R<DevPtr> {
        let mut arena = self.arena.borrow_mut();
        let at = self.used.get().next_multiple_of(256);
        if let Some(&(p, size)) = arena.last() && at + bytes <= size {
            self.used.set(at + bytes);
            self.pieces.borrow_mut().insert(p + at as u64, bytes);
            return Ok(p + at as u64);
        }
        let size = (2 * arena.last().map_or(0, |a| a.1)).max(bytes).max(16 << 20);
        let mut p = 0;
        chk("cuMemAlloc", unsafe { (self.cu.alloc)(&mut p, size) })?;
        arena.push((p, size));
        self.used.set(bytes);
        self.pieces.borrow_mut().insert(p, bytes);
        Ok(p)
    }
    /// A copy of what `alloc` gave, for the CPU
    pub fn copy(&self, p: DevPtr) -> R<Vec<u64>> {
        let bytes = *self.pieces.borrow().get(&p).ok_or("not the start of a piece of memory")?;
        self.download(p, bytes.div_ceil(8))
    }
    /// Memory that is given back right after `f`, for what needs so much that other processes would have too little.
    pub fn with_memory<T>(&self, bytes: usize, f: impl FnOnce(DevPtr) -> R<T>) -> R<T> {
        let mut p = 0;
        chk("cuMemAlloc", unsafe { (self.cu.alloc)(&mut p, bytes.max(1)) })?;
        let result = f(p);
        let freed = chk("cuMemFree", unsafe { (self.cu.free)(p) });
        let result = result?;
        freed.map(|()| result)
    }
    pub fn zeros(&self, words: usize) -> R<DevPtr> {
        let p = self.alloc(4 * words)?;
        self.fill(p, 0, words)?;
        Ok(p)
    }
    pub fn fill(&self, p: DevPtr, value: u32, words: usize) -> R<()> {
        if words == 0 { Ok(()) } else { chk("cuMemsetD32", unsafe { (self.cu.memset)(p, value, words) }) }
    }
    pub fn upload<T: Copy>(&self, p: DevPtr, v: &[T]) -> R<()> {
        if v.is_empty() {
            return Ok(());
        }
        chk("cuMemcpyHtoD", unsafe { (self.cu.h2d)(p, v.as_ptr().cast(), size_of_val(v)) })
    }
    pub fn download<T: Copy + Default>(&self, p: DevPtr, n: usize) -> R<Vec<T>> {
        let mut v = vec![T::default(); n];
        if n > 0 {
            chk("cuMemcpyDtoH", unsafe { (self.cu.d2h)(v.as_mut_ptr().cast(), p, n * size_of::<T>()) })?;
        }
        Ok(v)
    }

    pub fn download_one<T: Copy>(&self, p: DevPtr) -> R<T> {
        let mut v = std::mem::MaybeUninit::<T>::uninit();
        chk("cuMemcpyDtoH", unsafe { (self.cu.d2h)(v.as_mut_ptr().cast(), p, size_of::<T>()) })?;
        Ok(unsafe { v.assume_init() })
    }

    /// Launches kernel `k` with one thread per item. Every argument is passed as 8 bytes; the
    /// driver reads only as many as the kernel's parameter declares.
    pub fn run(&self, name: &str, items: usize, args: &[u64]) -> R<()> {
        let block = match name {
            "k_scan_reduce" | "k_scan_apply" | "l_exits" | "l_starts" => 256,
            "k_size" | "k_emit" => 512,
            "k_scan_totals" => 1,
            _ => 128,
        };
        let k = self.program.kernels.iter().position(|n| *n == name).unwrap();
        if items == 0 {
            return Ok(());
        }
        let mut ptrs: Vec<*mut c_void> = args.iter().map(|a| a as *const u64 as *mut c_void).collect();
        let grid = items.div_ceil(block as usize) as c_uint;
        chk(name, unsafe {
            (self.cu.launch)(self.f[k], grid, 1, 1, block, 1, 1, 0, null_mut(), ptrs.as_mut_ptr(), null_mut())
        })
    }

    /// Replaces `n` values by the sums of those before each. Stores the total of all `n` at `sum`.
    pub fn scan(&self, v: DevPtr, n: usize, sum: DevPtr) -> R<()> {
        let blocks = n.div_ceil(256);
        let t = self.alloc(blocks * 4)?;
        self.run("k_scan_reduce", n, &[v, n as u64, t])?;
        if blocks > 4096 { self.scan(t, blocks, sum)? } else { self.run("k_scan_totals", 1, &[t, blocks as u64, sum])? }
        self.run("k_scan_apply", n, &[v, n as u64, t])
    }

    /// Makes this the GPU of the current thread, with all of its memory free.
    pub fn start(&self) -> R<()> {
        chk("cuCtxSetCurrent", unsafe { (self.cu.ctx_set)(self.ctx) })?;
        // Memory for a large unit replaces what was there.
        let mut arena = self.arena.borrow_mut();
        let keep = arena.len().saturating_sub(1);
        for (p, _) in arena.drain(..keep) {
            chk("cuMemFree", unsafe { (self.cu.free)(p) })?;
        }
        self.used.set(0);
        self.pieces.borrow_mut().clear();
        Ok(())
    }

    /// Compiles several units at once.
    pub fn compile(&self, units: &[Input]) -> R<Vec<Code>> {
        self.start()?;

        let mut bases = vec![Base::default()];
        let mut all_funcs = vec![];
        for u in units {
            let at = *bases.last().unwrap();
            all_funcs.extend(u.funcs.iter().map(|f| Func { op_start: f.op_start + at.op, local_start: f.local_start + at.slot, ..*f }));
            bases.push(Base {
                op: at.op + u.ops.len() as u32,
                slot: at.slot + u.locals.len() as u32,
                func: at.func + u.funcs.len() as u32,
            });
        }
        let end = *bases.last().unwrap();
        let (n, nl, nf) = (end.op as usize, end.slot as usize, end.func as usize);
        let (records, slots, functions) = (n as u64, nl as u64, nf as u64);
        let (ops, locals, funcs) = (self.alloc(n * size_of::<Op>())?, self.alloc(nl * size_of::<Local>())?, self.alloc(nf * size_of::<Func>())?);
        self.upload(funcs, &all_funcs)?;
        for (u, at) in units.iter().zip(&bases) {
            self.upload(ops + at.op as u64 * size_of::<Op>() as u64, u.ops)?;
            self.upload(locals + at.slot as u64 * size_of::<Local>() as u64, u.locals)?;
        }
        if units.len() > 1 {
            let p = self.alloc(size_of_val(&bases[..]))?;
            self.upload(p, &bases)?;
            self.run("k_rebase_ops", n, &[ops, records, p, units.len() as u64])?;
            self.run("k_rebase_locals", nl, &[locals, slots, p, units.len() as u64])?;
        }
        let (size, rels, off, sums) = (self.alloc(n * 4)?, self.alloc(n * 4)?, self.alloc(nl * 4)?, self.alloc(8)?);
        let (depth, run) = (self.zeros(n + 1)?, self.zeros(n + 1)?);
        let (spans, uses) = (self.zeros(2 * (n + 1))?, self.zeros(4 * nl)?);
        self.run("k_loops", n, &[ops, records, depth])?;
        self.scan(depth, n + 1, sums)?;
        self.run("k_runs", n, &[depth, records, run])?;
        self.scan(run, n + 1, sums)?;
        self.run("k_spans", n, &[depth, run, records, spans])?;
        self.run("k_uses", n, &[ops, records, locals, slots, depth, run, spans, uses])?;

        let (at, list, reg) = (self.alloc((nl + 1) * 4)?, self.alloc(nl * 4)?, self.zeros(nl)?);
        let (lasting, temps) = (self.alloc((nl + 1) * 4)?, self.alloc((nl + 1) * 4)?);
        self.run("k_candidates", nl + 1, &[funcs, locals, uses, slots, at])?;
        self.scan(at, nl + 1, sums)?;
        self.run("k_list", nl, &[at, slots, list])?;
        self.run("k_registers", nf, &[funcs, locals, at, list, uses, reg, functions])?;
        self.run("k_space", nl + 1, &[locals, uses, reg, slots, lasting, temps])?;
        self.scan(lasting, nl + 1, sums)?;
        self.scan(temps, nl + 1, sums)?;
        self.run("k_largest", nl, &[funcs, locals, temps, slots])?;
        self.run("k_frame", nf, &[funcs, lasting, functions])?;
        self.run("k_offsets", nl, &[funcs, locals, reg, lasting, temps, slots, off])?;

        let kept = self.alloc(n * 32)?;
        self.run("k_size", n, &[ops, funcs, uses, off, records, size, rels, kept])?;
        self.scan(size, n, sums)?;
        self.scan(rels, n, sums + 4)?;
        let lens = self.download::<u32>(sums, 2)?;
        let (code_len, rel_len) = (lens[0] as usize, lens[1] as usize);
        let (code, relocs) = (self.alloc(code_len)?, self.alloc(rel_len * size_of::<Reloc>())?);
        self.run("k_emit", n, &[ops, funcs, uses, off, records, size, rels, kept, code_len as u64, rel_len as u64, code, relocs])?;
        let (bytes, all_relocs) = (self.download::<u8>(code, code_len)?, self.download::<Reloc>(relocs, rel_len)?);
        let (offsets, all_funcs) = (self.download::<u32>(size, n)?, self.download::<Func>(funcs, nf)?);

        let slots = if units.iter().any(|u| u.want_slots) { self.download::<u32>(off, nl)? } else { vec![] };

        let start = |op: u32| offsets.get(op as usize).copied().unwrap_or(code_len as u32);
        Ok(bases.windows(2).zip(units).map(|(w, unit)| {
            let (at, end) = (w[0], w[1]);
            let (from, to) = (start(at.op), start(end.op));
            let first = all_relocs.partition_point(|r| r.off < from);
            let last = all_relocs.partition_point(|r| r.off < to);
            Code {
                bytes: bytes[from as usize..to as usize].to_vec(),
                relocs: all_relocs[first..last].iter().map(|r| Reloc { off: r.off - from, ..*r }).collect(),
                op_offsets: offsets[at.op as usize..end.op as usize].iter().map(|o| o - from).collect(),
                funcs: all_funcs[at.func as usize..end.func as usize].iter()
                    .map(|f| Func { op_start: f.op_start - at.op, local_start: f.local_start - at.slot, ..*f }).collect(),
                slots: if unit.want_slots { slots[at.slot as usize..end.slot as usize].to_vec() } else { vec![] },
            }
        }).collect())
    }
}
