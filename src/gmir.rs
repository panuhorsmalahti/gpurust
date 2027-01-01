//! GMIR: the flat IR handed to the GPU. Mirrors `kernels/gmir.h`; keep both in sync.
#![allow(dead_code)]

macro_rules! consts { ($t:ty; $($n:ident)*) => { consts!(@ $t, 0; $($n)*); };
    (@ $t:ty, $v:expr; $h:ident $($r:ident)*) => { pub const $h: $t = $v; consts!(@ $t, $v + 1; $($r)*); };
    (@ $t:ty, $v:expr;) => {}; }

pub mod op {
    consts!(u8; NOP FUNC RET CONST COPY LOAD STORE LEA SYMADDR BIN OVF CMP UN EXT SELECT JMP BRZ BRNZ
        BREQ ARG CALL CALLP RETGET RETSET PARAM TRAP FBIN FCMP FSQRT I2F F2I F2F XCHG XADD CAS RMW
        FENCE PAUSE SETAL VEC SAVE TAIL FUNCLET FUNCRET THUNK COUNT);
    /// The variable `dst` of size `c` ends. Only for the optimizer.
    pub const DEAD: u8 = 255;
    /// Sets each of the `c` bytes at `dst` to `imm`. Only for the optimizer.
    pub const FILL: u8 = 254;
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
/// `cc` of loads and stores that add another variable to the address, shifted left by up to 3: `b` of
/// a load, `dst` of a store.
pub const INDEXED: u8 = 8;
pub mod access {
    consts!(u8; DIRECT GOT TLS SECREL GUARD);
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
    // Values of RES
    pub const A: u8 = 0;
    pub const GPR: u8 = 1;
    pub const FLAGS: u8 = 2;
    pub const ECX: u8 = 3;
    pub const XMM0: u8 = 4;
    pub const RES_GPR: i64 = 1;
    pub const RES_FLAGS: i64 = 2;
    pub const RES_ECX: i64 = 3;
    pub const RES_XMM0: i64 = 4;
}
consts!(u32; REL_PC REL_CALL REL_GOT REL_TPOFF REL_SECREL);

/// Added to `Func::regs` if the slots already say which register they are in.
pub const REGS_CHOSEN: u32 = 0x100;

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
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
    pub scope: u32,
    pub func: u32,
    pub log_align: u8,
    pub width: u8,
    pub glued: u8,
    pub reg: u8,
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

/// Where a unit starts when several are compiled at once.
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct Base {
    pub op: u32,
    pub slot: u32,
    pub func: u32,
}

/// Machine code produced by either backend.
#[derive(PartialEq, Eq)]
pub struct Code {
    pub bytes: Vec<u8>,
    pub relocs: Vec<Reloc>,
    /// Offset of the code of each record.
    pub op_offsets: Vec<u32>,
    /// The functions, with the frame layout filled in.
    pub funcs: Vec<Func>,
    /// If requested: the offset of each slot from rbp, or from rsp in functions that align it, or its
    /// register if the number is that small.
    pub slots: Vec<u32>,
}

impl Code {
    pub fn func_offsets(&self) -> Vec<u32> {
        self.funcs.iter().map(|f| self.op_offsets[f.op_start as usize]).collect()
    }
}

/// What the kernels work on.
#[derive(Copy, Clone)]
pub struct Input<'a> {
    pub ops: &'a [Op],
    pub locals: &'a [Local],
    pub funcs: &'a [Func],
    /// Whether to return where the slots are.
    pub want_slots: bool,
}
