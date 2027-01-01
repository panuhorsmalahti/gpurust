// GMIR: the flat, monomorphic, layout-resolved IR shared by the exporter (Rust), the GPU
// kernels and the CPU reference build. Keep in sync with src/gmir.rs.
#pragma once

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef int i32;
typedef unsigned long long u64;
typedef long long i64;

#ifdef __CUDACC__
#define HD __host__ __device__ inline
#else
#define HD inline
#endif

// Operands are (slot, byte offset) pairs naming stack memory, unless noted otherwise.
// Every record loads its inputs from memory and stores its result, so records can be encoded
// independently of each other. All sizes `w` are in bytes.
enum OpCode : u8 {
    OP_NOP = 0,
    OP_FUNC,      // c = function index. Emits the prologue. Large frames call symbol a (__chkstk),
                  // or touch their pages inline if cc == 1
                  // imm = size of an area for huge variables below the other slots
    OP_RET,       // epilogue + ret ; imm = bytes of arguments to remove from the stack
    OP_CONST,     // dst:w = imm
    OP_COPY,      // dst = a, c bytes
    // Copies, loads and stores with w = 16 are of vectors.
    OP_LOAD,      // dst = *(ptr in a + imm), c bytes ; cc = 1: volatile, like for OP_STORE ; cc = INDEXED + k: + (b << k)
    OP_STORE,     // *(ptr in a + imm) = b, c bytes ; F_BIMM: the number b, sign-extended ; cc = INDEXED + k: + (dst << k)
    OP_LEA,       // dst = &a ; F_STACK: dst = rbp + c, or rsp + c if cc == 1,
                  // or the start of the frame of function b without the huge area, + imm if cc == 2
    OP_SYMADDR,   // dst = &symbol c + imm ; cc = SymAccess ; S_SECREL: a = _tls_index
    OP_BIN,       // dst:w = a <cc> b ; F_SIGNED, F_BIMM
    OP_OVF,       // same, plus overflow flag byte in slot c, offset 0
    OP_CMP,       // dst:1 = a <cc> b ; F_SIGNED, F_BIMM
    OP_UN,        // dst:w = <cc> a
    OP_EXT,       // dst:cc = extend/truncate a:w ; F_SIGNED
    OP_SELECT,    // dst:w = (byte slot c, offset 0) ? a : b
    OP_JMP,       // c = target record index
    OP_BRZ,       // if a:w == 0 goto c
    OP_BRNZ,      // if a:w != 0 goto c
    OP_BREQ,      // if a:w == imm goto c
    OP_ARG,       // register cc = a:w ; F_FLOAT for xmm ; F_STACK: [rsp + c] = a:w, or [rbp + c] if cc == 1
                  // F_BIMM: imm instead of a
    OP_CALL,      // call symbol c ; imm = bytes of arguments that the callee removes, w = 1 to add a nop.
                  // Both also for OP_CALLP
    OP_CALLP,     // call *(ptr in a)
    OP_RETGET,    // dst:w = return register cc ; F_FLOAT
    OP_RETSET,    // return register cc = a:w ; F_FLOAT
    OP_PARAM,     // dst:w = register cc ; F_FLOAT for xmm ; F_STACK: dst:w = [rbp + c]
    OP_TRAP,      // ud2, or __fastfail(ecx) if cc == 1
    OP_FBIN,      // dst:w = a <cc> b, floats
    OP_FCMP,      // dst:1 = a <cc> b, floats
    OP_FSQRT,     // dst:w = sqrt a
    OP_I2F,       // dst:cc(float) = a:w(int) ; F_SIGNED
    OP_F2I,       // dst:cc(int) = a:w(float), saturating ; F_SIGNED
    OP_F2F,       // dst:cc = a:w
    OP_XCHG,      // dst:w = atomic swap(*(ptr in a), b)
    OP_XADD,      // dst:w = atomic add(*(ptr in a), b)
    OP_CAS,       // dst:w = old; *(ptr in a): if == b then slot c (offset imm)
    OP_RMW,       // dst:w = old; atomic *(ptr in a) = old <cc> b ; F_SIGNED
    OP_FENCE,
    OP_PAUSE,
    OP_SETAL,     // eax = c: xmm registers used by a System V variadic call
    OP_VEC,       // dst:w = vector instruction with opcode cc on a, b and (c, 0) ; imm = VecBits
    OP_SAVE,      // dst = registers that Win64 functions preserve and System V ones do not; cc = 1: restore
    OP_TAIL,      // leaves the frame and jumps to symbol c, or to the pointer in a if cc == 1
                  // w = 1: imm & 0xffffffff bytes of arguments at rsp replace the imm >> 32 that this function got
    // Cleanup code on Windows: a function of its own that uses the frame of the one it belongs to.
    OP_FUNCLET,   // c = function index. Prologue: gets the frame in rdx, continues at the address in rax
    OP_FUNCRET,   // c = function index. Epilogue of the above, and ret
    OP_THUNK,     // enters the funclet at record c, to continue at record a
    OP__COUNT
};

enum BinKind : u8 { B_ADD, B_SUB, B_MUL, B_DIV, B_REM, B_AND, B_OR, B_XOR, B_SHL, B_SHR,
                    B_ROL, B_ROR, B_NAND, B_MIN, B_MAX };
enum CmpKind : u8 { C_EQ, C_NE, C_LT, C_LE, C_GT, C_GE };
enum UnKind : u8 { U_NEG, U_NOT, U_BSWAP, U_CLZ, U_CTZ, U_POPCNT, U_BITREV };
enum FBinKind : u8 { FB_ADD, FB_SUB, FB_MUL, FB_DIV };
enum OpFlags : u8 { F_SIGNED = 1, F_BIMM = 2, F_FLOAT = 4, F_STACK = 8,
                   F_RSP = 16, F_RBX = 32 /* what slots are relative to, instead of rbp */,
                   F_TARGET = 64 /* control may arrive here from elsewhere */,
                   F_MEM = 128 /* Windows cleanup code: registers do not hold variables here */ };
enum : u8 { INDEXED = 8 }; // cc of loads and stores that add another variable to the address
enum SymAccess : u8 { S_DIRECT, S_GOT, S_TLS, S_SECREL, S_GUARD }; // S_GUARD: dst = the stack protector's secret, c unused
enum RelKind : u8 { REL_PC, REL_CALL, REL_GOT, REL_TPOFF, REL_SECREL };

// Fields of OP_VEC's imm. Operands: a in xmm1 or rax, b in xmm2 or rcx, c in xmm0.
enum VecBits : u32 {
    V_IMM = 0,        // 8 bits: immediate operand
    V_PFX = 8,        // 2 bits: 0, 66, F3, F2
    V_MAP = 10,       // 2 bits: 1 = 0F, 2 = 0F38, 3 = 0F3A
    V_RES = 12,       // 3 bits: VecResult
    V_COND = 16,      // 4 bits: condition code of VR_FLAGS
    V_AW = 20,        // 3 bits: log2 of the size of a
    V_BW = 23,        // 3 bits: log2 of the size of b
    V_HASIMM = 26, V_VEX, V_W, V_UNARY, V_AGPR, V_BGPR, V_HASC,
    V_LENS            // c holds the two string lengths for eax and edx
};
enum VecResult : u8 { VR_A, VR_GPR, VR_FLAGS, VR_ECX, VR_XMM0 };

struct Op {
    u8 op, w, f, cc;
    u32 dst, doff, a, aoff, b, boff, c;
    i64 imm;
};

// A stack slot. Slots with scope 0 last for the whole function. Others belong to one statement, and
// share memory with those of other statements: scope is 1 + the first slot of the statement.
// Slots for pairs of scalars come in two parts, where the second one is `glued`: in memory, it directly
// follows the first. `width` is the size of the scalar in a slot, which is all that a register keeps.
// The optimizer may have chosen a register, `reg`, already: 1 to 15, or 16 and up for xmm0 and up.
struct Local { u32 size, scope, func; u8 log_align, width, glued, reg; };

enum : u32 { REGS_CHOSEN = 0x100 };
struct Func {
    u32 op_start, op_count;
    u32 local_start, local_count;
    u32 out_area;   // bytes for outgoing arguments, including shadow space
    u32 frame_size; // filled by the frame pass, like max_align. Both start as zero
    u32 max_align;
    u32 reserved;   // bytes right below rbp that no slot uses
    u32 regs;       // how many registers may hold variables; the frame pass sets how many do.
                    // With REGS_CHOSEN, that many do, and the slots say which
    u32 win;        // follows the Windows rules on which registers to preserve
};

// What a funclet subtracts from rsp, after pushing two registers.
HD u32 funclet_area(const Func& f) { return ((f.out_area + 15) & ~15u) + 8; }

struct Reloc { u32 off, sym, kind; }; // rel32 against sym (addend already applied for end-of-field)

// Where a unit starts when several are compiled at once.
struct Base { u32 op, slot, func; };
