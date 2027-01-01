//! GMIR: the flat IR handed to the GPU. Mirrors `kernels/gmir.h`; keep both in sync.
#![allow(dead_code)]

macro_rules! consts { ($t:ty; $($n:ident)*) => { consts!(@ $t, 0; $($n)*); };
    (@ $t:ty, $v:expr; $h:ident $($r:ident)*) => { pub const $h: $t = $v; consts!(@ $t, $v + 1; $($r)*); };
    (@ $t:ty, $v:expr;) => {}; }

pub mod op {
    consts!(u8; NOP FUNC RET CONST COPY LOAD STORE LEA SYMADDR BIN OVF CMP UN EXT SELECT JMP BRZ BRNZ
        BREQ ARG CALL CALLP RETGET RETSET PARAM TRAP FBIN FCMP FSQRT I2F F2I F2F XCHG XADD CAS RMW
        FENCE PAUSE SETAL VEC SAVE TAIL FUNCLET FUNCRET THUNK COUNT);
}
pub mod bin {
    consts!(u8; ADD SUB MUL DIV REM AND OR XOR SHL SHR ROL ROR NAND MIN MAX);
}
pub mod cmp {
    consts!(u8; EQ NE LT LE GT GE);
}
pub mod un {
    consts!(u8; NEG NOT BSWAP CLZ CTZ POPCNT BITREV);
}
pub mod fbin {
    consts!(u8; ADD SUB MUL DIV);
}
/// Size of the area that `SAVE` uses: rsi, rdi and xmm6 to xmm15.
pub const SAVE_SIZE: u64 = 176;
pub const F_SIGNED: u8 = 1;
pub const F_BIMM: u8 = 2;
pub const F_FLOAT: u8 = 4;
pub const F_STACK: u8 = 8;
pub const F_RSP: u8 = 16;
pub const F_RBX: u8 = 32;
pub const F_TARGET: u8 = 64;
pub const F_MEM: u8 = 128;
/// How `SYMADDR` reaches its symbol.
pub mod access {
    consts!(u8; DIRECT GOT TLS SECREL);
}
/// Bit positions in the `imm` of `VEC`.
pub mod vec {
    pub const PFX: u32 = 8;
    pub const MAP: u32 = 10;
    pub const RES: u32 = 12;
    pub const COND: u32 = 16;
    pub const AW: u32 = 20;
    pub const BW: u32 = 23;
    pub const HASIMM: u32 = 26;
    pub const VEX: u32 = 27;
    pub const W: u32 = 28;
    pub const UNARY: u32 = 29;
    pub const AGPR: u32 = 30;
    pub const BGPR: u32 = 31;
    pub const HASC: u32 = 32;
    pub const LENS: u32 = 33;
    pub const RES_GPR: i64 = 1;
    pub const RES_FLAGS: i64 = 2;
    pub const RES_ECX: i64 = 3;
    pub const RES_XMM0: i64 = 4;
}
consts!(u32; REL_PC REL_CALL REL_GOT REL_TPOFF REL_SECREL);

#[repr(C)]
#[derive(Copy, Clone, Default, Debug)]
pub struct Op {
    pub op: u8,
    pub w: u8,
    pub f: u8,
    pub cc: u8,
    pub dst: u32,
    pub doff: u32,
    pub a: u32,
    pub aoff: u32,
    pub b: u32,
    pub boff: u32,
    pub c: u32,
    pub imm: i64,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Debug)]
pub struct Local {
    pub size: u32,
    pub align: u32,
    pub scope: u32,
    pub width: u16,
    pub glued: u16,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Func {
    pub op_start: u32,
    pub op_count: u32,
    pub local_start: u32,
    pub local_count: u32,
    pub out_area: u32,
    pub frame_size: u32,
    pub max_align: u32,
    pub reserved: u32,
    pub regs: u32,
    pub win: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Reloc {
    pub off: u32,
    pub sym: u32,
    pub kind: u32,
}

impl Func {
    /// What a funclet subtracts from rsp, after pushing two registers.
    pub fn funclet_area(&self) -> u32 {
        self.out_area.next_multiple_of(16) + 8
    }
}

const _: () = assert!(size_of::<Op>() == 40 && size_of::<Func>() == 40 && size_of::<Local>() == 16);

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Linkage {
    Import,
    Export,
    Local,
    /// Defined here, but a definition elsewhere takes precedence.
    Weak,
    /// Null if no other object defines it.
    WeakImport,
}

pub struct Symbol {
    pub name: String,
    pub linkage: Linkage,
    pub tls: bool,
}

/// A call record, and where its caller continues if the callee unwinds.
#[derive(Copy, Clone)]
pub struct CallSite {
    pub op: u32,
    /// First record of the landing pad, or `u32::MAX` to keep unwinding. On Windows, cleanups start
    /// at a `THUNK` record.
    pub pad: u32,
    pub action: PadAction,
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum PadAction {
    /// Runs destructors, then resumes unwinding.
    Cleanup,
    /// Stops the unwinding.
    Catch,
    /// Unwinding is not allowed here: the landing pad aborts.
    Terminate,
}

pub struct Data {
    pub sym: u32,
    /// Other symbols with the same contents.
    pub aliases: Vec<u32>,
    pub bytes: Vec<u8>,
    pub align: u32,
    pub writable: bool,
    pub section: Option<String>,
    /// (offset, target symbol); the addend is already stored in `bytes`.
    pub relocs: Vec<(u32, u32)>,
}

/// One codegen unit, ready to be sent to the GPU.
#[derive(Default)]
pub struct Module {
    /// Name of the unit, usable in symbols.
    pub unit: String,
    /// Linux (ELF, System V) rather than Windows (COFF, Win64).
    pub linux: bool,
    pub ops: Vec<Op>,
    pub locals: Vec<Local>,
    pub funcs: Vec<Func>,
    /// Symbol of each function, parallel to `funcs`.
    pub func_syms: Vec<u32>,
    /// Requested alignment of each function, parallel to `funcs`.
    pub func_align: Vec<u32>,
    /// Windows: the `FUNCLET` record of each function with cleanup code, or `u32::MAX`; parallel to
    /// `funcs`. Everything from there to the end of the function is cleanup code.
    pub funclets: Vec<u32>,
    /// Windows: the functions that decide whether to stop at a `Catch` and at a `Terminate` pad.
    pub filters: Option<(u32, u32)>,
    /// Every call that may unwind, in record order. Empty with panic=abort.
    pub calls: Vec<CallSite>,
    /// Symbol of the function that interprets the exception tables, if any landing pad exists.
    pub personality: Option<u32>,
    pub syms: Vec<Symbol>,
    /// (new symbol, symbol it is another name of)
    pub aliases: Vec<(u32, u32)>,
    pub data: Vec<Data>,
    /// Where the code comes from, if debug info was requested.
    pub debug: Option<crate::debug::Debug>,
    /// Assembly that goes into an object file of its own.
    pub asm: String,
    /// Rust source that goes into the same object file: calls to rare LLVM intrinsics.
    pub shims: String,
    /// The rustc that assembles it, and the target to pass.
    pub assembler: Option<(std::path::PathBuf, String)>,
}

/// Machine code produced by either backend.
#[derive(PartialEq, Eq)]
pub struct Code {
    pub bytes: Vec<u8>,
    pub relocs: Vec<Reloc>,
    pub func_offsets: Vec<u32>,
    /// Offset of the code of each record.
    pub op_offsets: Vec<u32>,
    /// The functions, with the frame layout filled in.
    pub funcs: Vec<Func>,
}
