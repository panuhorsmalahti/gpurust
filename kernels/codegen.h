// x86-64 encoder for GMIR. Pure function of one record plus the frame layout, so the same code
// runs per-lane on the GPU and in a plain loop in the CPU reference build.
#pragma once
#include "gmir.h"

enum Reg { RAX, RCX, RDX, RBX, RSP, RBP, RSI, RDI, R8, R9, R10, R11, R12, R13, R14, R15 };

// Writes the first `cap` bytes to p, and counts all of them.
struct Enc {
    u8* p; u32 cap, n;
    u32 rel_off, rel_sym, rel_cnt, rel_kind;
    HD void b(u32 v) { if (n < cap) p[n] = (u8)v; n++; }
    HD void d(u32 v) { b(v); b(v >> 8); b(v >> 16); b(v >> 24); }
    HD void q(u64 v) { d((u32)v); d((u32)(v >> 32)); }
    HD void rel(u32 kind, u32 sym, i32 addend) { rel_off = n; rel_sym = sym; rel_kind = kind; rel_cnt++; d((u32)addend); }

    HD void opc(u32 o) { if (o > 0xff) b(o >> 8); b(o); }
    HD void rex(u32 w, u32 reg, u32 rm, bool force) {
        u32 r = (w << 3) | ((reg >> 3) << 2) | (rm >> 3);
        if (r || force) b(0x40 | r);
    }
    // op reg, [base+disp]
    HD void rm(u32 pfx, u32 w, u32 o, u32 reg, u32 base, i32 disp, bool bytereg = false) {
        if (pfx) b(pfx);
        rex(w, reg, base, bytereg && reg >= 4);
        opc(o);
        bool s = disp >= -128 && disp <= 127;
        b((s ? 0x40 : 0x80) | ((reg & 7) << 3) | (base & 7));
        if ((base & 7) == 4) b(0x24);
        if (s) b((u32)disp); else d((u32)disp);
    }
    // op reg, rm (both registers)
    HD void rr(u32 pfx, u32 w, u32 o, u32 reg, u32 rmr, bool bytereg = false) {
        if (pfx) b(pfx);
        rex(w, reg, rmr, bytereg && (reg >= 4 || rmr >= 4));
        opc(o);
        b(0xC0 | ((reg & 7) << 3) | (rmr & 7));
    }
    HD void movi(u32 r, i64 v) {
        if (v == 0) rr(0, 0, 0x31, r, r);
        else if ((u64)v <= 0xffffffffull) { rex(0, 0, r, false); b(0xB8 | (r & 7)); d((u32)v); }
        else if (v == (i64)(i32)v) { rex(1, 0, r, false); b(0xC7); b(0xC0 | (r & 7)); d((u32)v); }
        else { rex(1, 0, r, false); b(0xB8 | (r & 7)); q((u64)v); }
    }
    // Loads always define the full 64-bit register.
    // op reg, [base + index << k + disp]
    HD void mi(u32 pfx, u32 w, u32 o, u32 reg, u32 base, u32 index, u32 k, i32 disp, bool bytereg = false) {
        if (pfx) b(pfx);
        const u32 r = (w << 3) | ((reg >> 3) << 2) | ((index >> 3) << 1) | (base >> 3);
        if (r || (bytereg && reg >= 4)) b(0x40 | r);
        opc(o);
        const bool s = disp >= -128 && disp <= 127, none = !disp && (base & 7) != 5;
        b((none ? 0 : s ? 0x40 : 0x80) | ((reg & 7) << 3) | 4);
        b((k << 6) | ((index & 7) << 3) | (base & 7));
        if (none) return;
        if (s) b((u32)disp); else d((u32)disp);
    }
    HD void ld(u32 r, u32 w, bool sx, u32 base, i32 disp) {
        if (w == 1) rm(0, sx, sx ? 0x0FBE : 0x0FB6, r, base, disp);
        else if (w == 2) rm(0, sx, sx ? 0x0FBF : 0x0FB7, r, base, disp);
        else if (w == 4) rm(0, sx, sx ? 0x63 : 0x8B, r, base, disp);
        else rm(0, 1, 0x8B, r, base, disp);
    }
    HD void st(u32 r, u32 w, u32 base, i32 disp) {
        if (w == 1) rm(0, 0, 0x88, r, base, disp, true);
        else rm(w == 2 ? 0x66 : 0, w == 8, 0x89, r, base, disp);
    }
    HD void ext(u32 r, u32 w, bool sx) {
        if (w == 1) rr(0, sx, sx ? 0x0FBE : 0x0FB6, r, r, true);
        else if (w == 2) rr(0, sx, sx ? 0x0FBF : 0x0FB7, r, r);
        else if (w == 4) rr(0, sx, sx ? 0x63 : 0x8B, r, r);
    }
    HD void alui(u32 ext_, u32 w, u32 r, i32 v) { // group-1 op r, imm32
        rex(w, 0, r, false); b(0x81); b(0xC0 | (ext_ << 3) | (r & 7)); d((u32)v);
    }
    HD void alu8(u32 ext_, u32 w, u32 r, i32 v) { // same, in the shortest form
        if (v < -128 || v > 127) { alui(ext_, w, r, v); return; }
        rex(w, 0, r, false); b(0x83); b(0xC0 | (ext_ << 3) | (r & 7)); b((u32)v);
    }
    HD void shi(u32 ext_, u32 w, u32 r, u32 n_) {
        rex(w, 0, r, false); b(0xC1); b(0xC0 | (ext_ << 3) | (r & 7)); b(n_);
    }
    HD void setcc(u32 c, u32 r) { rex(0, 0, r, r >= 4); b(0x0F); b(0x90 | c); b(0xC0 | (r & 7)); }
    HD void jcc(u32 c, i32 rel_) { b(0x0F); b(0x80 | c); d((u32)rel_); }
    // Unaligned load (0F10) or store (0F11) of a whole 16 or 32-byte register, or a scalar.
    HD void vmov(u32 w, u32 o, u32 x, u32 base, i32 disp) {
        if (w == 32) {
            b(0xC5); b(0xFC); b(o & 0xff); b(0x80 | (x << 3) | (base & 7));
            if ((base & 7) == 4) b(0x24);
            d((u32)disp);
        } else if (w == 16) rm(0, 0, o, x, base, disp);
        else sse(w, o, x, base, disp);
    }
    // SSE scalar op: pfx selects ss/sd
    HD void sse(u32 w, u32 o, u32 x, u32 base, i32 disp) { rm(w == 8 ? 0xF2 : 0xF3, 0, o, x, base, disp); }
    // Stores a scalar float without touching the memory after it.
    HD void fst(u32 w, u32 x, u32 base, i32 disp) {
        if (w == 2) { rr(0x66, 0, 0x0F7E, x, RAX); st(RAX, 2, base, disp); } // movd eax, xmm
        else sse(w, 0x0F11, x, base, disp);
    }
};

HD void copy_bytes(Enc& e, u32 db, i32 dd, u32 sb, i32 sd, u32 n, bool vector) {
    u32 i = 0;
    // Memory is slow to read right after parts of it were written, so the size should match. Xmm5
    // holds nothing between records: arguments and parameters move without copies in between.
    while (vector && n - i >= 16) { e.rm(0, 0, 0x0F10, 5, sb, sd + i); e.rm(0, 0, 0x0F11, 5, db, dd + i); i += 16; }
    while (n - i >= 8) { e.ld(RAX, 8, false, sb, sd + i); e.st(RAX, 8, db, dd + i); i += 8; }
    for (u32 w = 4; w; w >>= 1)
        if ((n - i) & w) { e.ld(RAX, w, false, sb, sd + i); e.st(RAX, w, db, dd + i); i += w; }
}

// Condition under which an addition, subtraction or multiplication overflowed.
HD u32 overflow_code(const Op& o) {
    return o.w < 4 ? 0x5 : ((o.f & F_SIGNED) || o.cc == B_MUL) ? 0x0 : 0x2;
}

HD u32 cond_code(u32 cc, bool sg) {
    switch (cc) {
    case C_EQ: return 0x4;
    case C_NE: return 0x5;
    case C_LT: return sg ? 0xC : 0x2;
    case C_LE: return sg ? 0xE : 0x6;
    case C_GT: return sg ? 0xF : 0x7;
    default:   return sg ? 0xD : 0x3;
    }
}

// rax = rax <k> rcx, both already extended to 64 bits. May clobber rdx.
HD void bin_regs(Enc& e, u32 k, u32 w, bool sg) {
    switch (k) {
    case B_ADD: e.rr(0, 1, 0x01, RCX, RAX); break;
    case B_SUB: e.rr(0, 1, 0x29, RCX, RAX); break;
    case B_MUL: e.rr(0, 1, 0x0FAF, RAX, RCX); break;
    case B_AND: e.rr(0, 1, 0x21, RCX, RAX); break;
    case B_NAND: e.rr(0, 1, 0x21, RCX, RAX); e.rr(0, 1, 0xF7, 2, RAX); break;
    case B_OR:  e.rr(0, 1, 0x09, RCX, RAX); break;
    case B_XOR: e.rr(0, 1, 0x31, RCX, RAX); break;
    case B_DIV:
    case B_REM:
        if (sg) { e.b(0x48); e.b(0x99); } else e.rr(0, 0, 0x31, RDX, RDX);
        e.rr(0, 1, 0xF7, sg ? 7 : 6, RCX);
        if (k == B_REM) e.rr(0, 1, 0x89, RDX, RAX);
        break;
    case B_SHL:
    case B_SHR:
        e.alui(4, 0, RCX, (i32)(w * 8 - 1));
        e.rr(0, 1, 0xD3, k == B_SHL ? 4 : (sg ? 7 : 5), RAX);
        break;
    case B_ROL:
    case B_ROR: {
        u32 x = k == B_ROL ? 0 : 1;
        if (w == 1) e.rr(0, 0, 0xD2, x, RAX);
        else e.rr(w == 2 ? 0x66 : 0, w == 8, 0xD3, x, RAX);
        break;
    }
    case B_MIN:
    case B_MAX:
        e.rr(0, 1, 0x39, RCX, RAX); // cmp rax, rcx
        e.rr(0, 1, 0x0F40 | cond_code(k == B_MIN ? C_GT : C_LT, sg), RAX, RCX);
        break;
    }
}

// floor(h * 2^64 / d) for h < d, and the remainder.
HD u64 div_wide(u64 h, u64 d, u64& rest) {
    u64 q = 0;
    for (u32 i = 0; i < 64; i++) {
        const bool up = h >> 63;
        h <<= 1;
        q <<= 1;
        if (up || h >= d) { h -= d; q |= 1; }
    }
    rest = h;
    return q;
}

// rax = rax / d or the remainder, for a value extended to 64 bits and d > 1. Multiplies by a rounded up
// 2^n / d, as in "Division by Invariant Integers using Multiplication" by Granlund and Montgomery.
HD void div_by(Enc& e, bool rem, u32 w, bool sg, u64 d) {
    u32 l = 0; // 2^l >= d
    while (l < 64 && (1ull << l) < d) l++;
    u64 rest;
    e.rr(0, 1, 0x89, RAX, RCX);
    if (sg && w < 8) {
        e.movi(RAX, (i64)((1ull << (31 + l)) / d + 1));
        e.rr(0, 1, 0x0FAF, RAX, RCX);
        e.shi(7, 1, RAX, 31 + l);
        e.rr(0, 1, 0x89, RCX, RDX);
        e.shi(7, 1, RDX, 63);
        e.rr(0, 1, 0x29, RDX, RAX); // one more for negative numbers
    } else if (sg) {
        e.movi(RAX, (i64)(div_wide(1ull << (l - 1), d, rest) + 1)); // less than 0, as if 2^64 was subtracted
        e.rr(0, 1, 0xF7, 5, RCX);
        e.rr(0, 1, 0x01, RCX, RDX);
        if (l > 1) e.shi(7, 1, RDX, l - 1);
        e.rr(0, 1, 0x89, RCX, RAX);
        e.shi(7, 1, RAX, 63);
        e.rr(0, 1, 0x29, RAX, RDX);
        e.rr(0, 1, 0x89, RDX, RAX);
    } else if (w < 8) {
        e.movi(RAX, (i64)(div_wide(1, d, rest) + 1));
        e.rr(0, 1, 0xF7, 4, RCX);
        e.rr(0, 1, 0x89, RDX, RAX);
    } else {
        const u64 m = div_wide(1ull << (l - 1), d, rest) + 1;
        if (d - rest <= 1ull << (l - 1)) {
            e.movi(RAX, (i64)m);
            e.rr(0, 1, 0xF7, 4, RCX);
            e.rr(0, 1, 0x89, RDX, RAX);
        } else { // The number has 65 bits, of which the first is 1.
            e.movi(RAX, (i64)(div_wide((l < 64 ? 1ull << l : 0) - d, d, rest) + 1));
            e.rr(0, 1, 0xF7, 4, RCX);
            e.rr(0, 1, 0x89, RCX, RAX);
            e.rr(0, 1, 0x29, RDX, RAX);
            e.shi(5, 1, RAX, 1);
            e.rr(0, 1, 0x01, RDX, RAX);
        }
        if (l > 1) e.shi(5, 1, RAX, l - 1);
    }
    if (!rem) return;
    if (d <= 0x7fffffff) { e.rr(0, 1, 0x69, RAX, RAX); e.d((u32)d); }
    else { e.movi(RDX, (i64)d); e.rr(0, 1, 0x0FAF, RAX, RDX); }
    e.rr(0, 1, 0x29, RAX, RCX);
    e.rr(0, 1, 0x89, RCX, RAX);
}

// Registers that functions preserve for their callers, and that can therefore hold variables.
enum { MAX_REGS = 7, SAVE_AREA = 64 };
HD u32 saved_reg(bool win, u32 i) {
    if (win) return i == 0 ? (u32)RBX : i == 1 ? (u32)RSI : i == 2 ? (u32)RDI : R12 + (i - 3);
    return i == 0 ? (u32)RBX : R12 + (i - 1);
}

// off: where each slot is, relative to the base register; a positive value in a frame based on rbp
// is a register number instead.
enum : u32 { NOT_PLAIN = 0x80000000u };
struct Use {
    u32 count;            // number of references to a slot; NOT_PLAIN is added if it must be in memory
    u32 weight;           // same, where references in loops count more
    u32 not_first, last;  // records between which the slot holds a value; the former is inverted
};
struct Frame { const u32* off; const Func* funcs; const u32* op_off; const Use* uses; };

// --- which slots a record refers to ---

// `plain` references read or write a whole integer register of w bytes. Anything else, like taking
// the address, keeps the slot in memory.
struct Ref { u32 slot, off, w; bool write, plain; };

HD bool one_reg(u32 w) { return w == 1 || w == 2 || w == 4 || w == 8; }

// Reference number i of a record, or false after the last.
HD bool slot_ref(const Op& o, u32 i, Ref& r) {
    const Ref dst = {o.dst, o.doff, o.w, true, one_reg(o.w)};
    const Ref a = {o.a, o.aoff, o.w, false, one_reg(o.w)};
    const Ref b = {o.b, o.boff, o.w, false, one_reg(o.w)};
    const Ref none = {0, 0, 0, false, false};
#define WITH(ref, width) (r = ref, r.w = (width), r.plain = one_reg(r.w), true)
#define MEMORY(ref) (r = ref, r.plain = false, true)
    switch (o.op) {
    case OP_NOP: case OP_FUNC: case OP_RET: case OP_CALL: case OP_JMP: case OP_TRAP: case OP_FENCE: case OP_PAUSE:
    case OP_SETAL: case OP_FUNCLET: case OP_FUNCRET: case OP_THUNK:
        r = none;
        return false;
    case OP_CONST: return i == 0 && WITH(dst, o.w);
    case OP_COPY: return i == 0 ? WITH(a, o.c) : i == 1 && WITH(dst, o.c);
    case OP_LOAD: return i == 0 ? WITH(a, 8) : i == 1 ? WITH(dst, o.c) : i == 2 && o.cc >= INDEXED && WITH(b, 8);
    case OP_STORE:
        if (i == 0) return WITH(a, 8);
        if (i == 1 && !(o.f & F_BIMM)) return WITH(b, o.c);
        if (o.cc >= INDEXED && i == ((o.f & F_BIMM) ? 1u : 2u)) {
            const Ref index = {o.dst, o.doff, 8, false, true};
            r = index;
            return true;
        }
        return false;
    case OP_LEA:
        if (o.f & F_STACK) return i == 0 && WITH(dst, 8);
        return i == 0 ? MEMORY(a) : i == 1 && WITH(dst, 8);
    case OP_SYMADDR:
        if (o.cc == S_SECREL) return i == 0 ? WITH(a, 4) : i == 1 && WITH(dst, 8);
        return i == 0 && WITH(dst, 8);
    case OP_BIN:
    case OP_CMP:
    case OP_OVF:
        if (i == 0) return WITH(a, o.w);
        if (i == 1) return WITH(dst, o.op == OP_CMP ? 1 : o.w);
        if (i == 2 && !(o.f & F_BIMM)) return WITH(b, o.w);
        if (o.op == OP_OVF && i == ((o.f & F_BIMM) ? 2u : 3u)) {
            const Ref c = {o.c, 0, 1, true, true};
            r = c;
            return true;
        }
        return false;
    case OP_UN: return i == 0 ? WITH(a, o.w) : i == 1 && WITH(dst, o.cc >= U_CLZ && o.cc <= U_POPCNT && o.w <= 8 ? 4 : o.w);
    case OP_EXT: return i == 0 ? WITH(a, o.w) : i == 1 && WITH(dst, o.cc);
    case OP_SELECT: {
        const Ref c = {o.c, 0, 1, false, true};
        return i == 0 ? WITH(a, o.w) : i == 1 ? WITH(dst, o.w) : i == 2 ? WITH(b, o.w) : i == 3 && WITH(c, 1);
    }
    case OP_BRZ: case OP_BRNZ: case OP_BREQ: return i == 0 && WITH(a, o.w);
    case OP_ARG:
    case OP_RETSET: return i == 0 && !(o.f & F_BIMM) && ((o.f & F_FLOAT) ? MEMORY(a) : WITH(a, o.w));
    case OP_PARAM:
    case OP_RETGET: return i == 0 && ((o.f & F_FLOAT) ? MEMORY(dst) : WITH(dst, o.w));
    case OP_CALLP: return i == 0 && WITH(a, 8);
    case OP_TAIL: return i == 0 && o.cc && WITH(a, 8);
    case OP_FCMP: return i == 0 ? MEMORY(a) : i == 1 ? WITH(dst, 1) : i == 2 && MEMORY(b);
    case OP_I2F: return i == 0 ? WITH(a, o.w) : i == 1 && MEMORY(dst);
    case OP_F2I: return i == 0 ? MEMORY(a) : i == 1 && WITH(dst, o.cc);
    default: {
        const Ref c = {o.c, 0, 16, false, false};
        const bool has_c = o.op == OP_CAS || (o.op == OP_VEC && (((u64)o.imm >> V_HASC | (u64)o.imm >> V_LENS) & 1));
        return i == 0 ? MEMORY(a) : i == 1 ? MEMORY(dst) : i == 2 ? MEMORY(b) : i == 3 && has_c && MEMORY(c);
    }
    }
#undef WITH
#undef MEMORY
}

// Whether a record ends with rax holding the value that it stored to `r`.
HD bool leaves_result(const Op& o, Ref& r) {
    switch (o.op) {
    case OP_CONST: return slot_ref(o, 0, r) && r.plain;
    case OP_RETGET: return o.cc == 0 && slot_ref(o, 0, r) && r.plain;
    case OP_SYMADDR: return slot_ref(o, o.cc == S_SECREL ? 1 : 0, r);
    case OP_LEA: return slot_ref(o, (o.f & F_STACK) ? 0 : 1, r);
    case OP_COPY: case OP_LOAD: case OP_BIN: case OP_CMP: case OP_UN: case OP_EXT: case OP_SELECT: case OP_FCMP: case OP_F2I:
    case OP_OVF:
        return slot_ref(o, 1, r) && r.plain;
    default: return false;
    }
}

// Whether a record can take its operand a (or b) from rax.
HD bool takes_result(const Op& o, bool second, Ref& r) {
    switch (o.op) {
    case OP_BIN: case OP_OVF: case OP_CMP: case OP_SELECT:
        return !(second && (o.f & F_BIMM)) && slot_ref(o, second ? 2 : 0, r) && r.plain;
    case OP_STORE: return !(second && (o.f & F_BIMM)) && slot_ref(o, second ? 1 : 0, r) && r.plain;
    case OP_LOAD: return (!second || o.cc >= INDEXED) && slot_ref(o, second ? 2 : 0, r) && r.plain;
    case OP_COPY: case OP_UN: case OP_EXT: case OP_BRZ: case OP_BRNZ: case OP_BREQ: case OP_ARG: case OP_RETSET:
    case OP_CALLP: case OP_TAIL: case OP_I2F:
        return !second && slot_ref(o, 0, r) && r.plain;
    default: return false;
    }
}

// Whether record i branches or selects on the processor's flags as record i - 1 leaves them, instead of on a bool.
HD bool on_flags(const Op* ops, u32 i) {
    const Op& o = ops[i];
    if (i == 0 || (o.f & F_TARGET)) return false;
    if (o.op == OP_SELECT) return o.w <= 8 && ops[i - 1].op == OP_CMP && ops[i - 1].w <= 8 && ops[i - 1].dst == o.c && !ops[i - 1].doff;
    if (o.w != 1 || o.aoff) return false;
    if (o.op != OP_BRZ && o.op != OP_BRNZ && !(o.op == OP_BREQ && (o.imm == 0 || o.imm == 1))) return false;
    const Op& p = ops[i - 1];
    return p.w <= 8 && ((p.op == OP_CMP && p.dst == o.a && p.doff == 0) || (p.op == OP_OVF && p.c == o.a));
}

// A branch around a jump, `if x goto l; goto m; l:`, becomes `if !x goto m`.
HD bool around_jump(const Op* ops, u32 n, u32 i) {
    const Op& o = ops[i];
    return (o.op == OP_BRZ || o.op == OP_BRNZ || o.op == OP_BREQ) && o.c == i + 2 && i + 1 < n
        && ops[i + 1].op == OP_JMP && !(ops[i + 1].f & F_TARGET);
}

// Register that the slots of a record are relative to: the function's rbp, unless its frame has
// slots with an alignment that the distance to rbp cannot express.
#define SB ((o.f & F_RSP) ? RSP : (o.f & F_RBX) ? RBX : RBP)

HD void bin128(Enc& e, const Op& o, i32 D, i32 A, i32 B) {
    u32 lo = 0, hi = 0;
    switch (o.cc) {
    case B_ADD: lo = 0x03; hi = 0x13; break;
    case B_SUB: lo = 0x2B; hi = 0x1B; break;
    case B_AND: lo = hi = 0x23; break;
    case B_OR:  lo = hi = 0x0B; break;
    case B_XOR: lo = hi = 0x33; break;
    case B_MUL: // truncated product; correct for both signednesses
        e.ld(RAX, 8, false, SB, A);
        e.ld(R8, 8, false, SB, A + 8);
        e.ld(RCX, 8, false, SB, B);
        e.ld(R9, 8, false, SB, B + 8);
        e.rr(0, 1, 0x0FAF, R8, RCX);
        e.rr(0, 1, 0x0FAF, R9, RAX);
        e.rr(0, 1, 0xF7, 4, RCX);       // rdx:rax = rax * rcx
        e.rr(0, 1, 0x01, R8, RDX);
        e.rr(0, 1, 0x01, R9, RDX);
        e.st(RAX, 8, SB, D); e.st(RDX, 8, SB, D + 8);
        return;
    case B_SHL:
    case B_SHR: {
        bool l = o.cc == B_SHL, sg = o.f & F_SIGNED;
        e.ld(RAX, 8, false, SB, A);
        e.ld(RDX, 8, false, SB, A + 8);
        if (o.f & F_BIMM) e.movi(RCX, o.imm); else e.ld(RCX, 1, false, SB, B);
        if (l) { e.rr(0, 1, 0x0FA5, RAX, RDX); e.rr(0, 1, 0xD3, 4, RAX); }  // shld rdx,rax,cl; shl rax
        else { e.rr(0, 1, 0x0FAD, RDX, RAX); e.rr(0, 1, 0xD3, sg ? 7 : 5, RDX); } // shrd rax,rdx,cl
        // if (cl & 64): move halves
        if (l) e.rr(0, 0, 0x31, R8, R8);
        else if (sg) { e.rr(0, 1, 0x89, RDX, R8); e.shi(7, 1, R8, 63); }
        else e.rr(0, 0, 0x31, R8, R8);
        e.b(0xF6); e.b(0xC1); e.b(64); // test cl, 64
        if (l) { e.rr(0, 1, 0x0F45, RDX, RAX); e.rr(0, 1, 0x0F45, RAX, R8); }
        else { e.rr(0, 1, 0x0F45, RAX, RDX); e.rr(0, 1, 0x0F45, RDX, R8); }
        e.st(RAX, 8, SB, D); e.st(RDX, 8, SB, D + 8);
        return;
    }
    default: e.b(0x0F); e.b(0x0B); return;
    }
    e.ld(RAX, 8, false, SB, A);
    e.ld(RDX, 8, false, SB, A + 8);
    e.rm(0, 1, lo, RAX, SB, B);
    e.rm(0, 1, hi, RDX, SB, B + 8);
    if (o.op == OP_OVF) e.setcc((o.f & F_SIGNED) ? 0x0 : 0x2, RCX);
    e.st(RAX, 8, SB, D); e.st(RDX, 8, SB, D + 8);
}

// Whether a record does nothing but write to a slot that no other record mentions.
HD bool without_use(const Op& o, const Use* uses) {
    Ref r;
    switch (o.op) {
    case OP_BIN: if (o.cc == B_DIV || o.cc == B_REM) return false; break;
    case OP_CONST: case OP_COPY: case OP_LEA: case OP_SYMADDR: case OP_EXT: case OP_CMP: case OP_UN: case OP_SELECT: break;
    default: return false;
    }
    return leaves_result(o, r) && uses[r.slot].count == 1;
}

// Register that holds a slot, or 0.
HD u32 slot_reg(const Frame& fr, const Op& o, u32 s) {
    return !(o.f & (F_RSP | F_RBX)) && (i32)fr.off[s] > 0 && fr.off[s] < 16 ? fr.off[s] : 0;
}
// Whether record i takes operand a (or b) straight from record i - 1, without reading the slot. If the
// slot has a register and is used again, the result goes there instead.
HD bool forwards(const Frame& fr, const Op* ops, u32 i, bool second) {
    Ref from, to;
    return i > 0 && !(ops[i].f & F_TARGET) && leaves_result(ops[i - 1], from) && takes_result(ops[i], second, to)
        && from.slot == to.slot && from.off == to.off && to.w <= from.w
        && (fr.uses[from.slot].count == 2 || !slot_reg(fr, ops[i - 1], from.slot));
}
// Whether the upper bytes of rax are zero after a record of w bytes that leaves its result there.
HD bool extends_result(const Op& o, u32 w) {
    if (o.op == OP_LOAD || o.op == OP_COPY) return o.c == w;
    return o.op == OP_BIN && o.w == 4 && w == 4 && o.cc <= B_XOR && o.cc != B_DIV && o.cc != B_REM;
}
// Vector register that holds a slot, or NO_XMM.
enum : u32 { NO_XMM = 99 };
HD u32 slot_xmm(const Frame& fr, const Op& o, u32 s) {
    return !(o.f & (F_RSP | F_RBX)) && (i32)fr.off[s] >= 16 && fr.off[s] < 32 ? fr.off[s] - 16 : (u32)NO_XMM;
}

HD void leave_frame(Enc& e, const Func& f) {
    for (u32 i = 0; i < f.regs; i++) e.ld(saved_reg(f.win, i), 8, false, RBP, -8 * (i32)(i + 1));
    e.rm(0, 1, 0x8D, RSP, RBP, 0);       // lea rsp, [rbp]
    e.b(0x5D);                           // pop rbp
}

HD void encode(Enc& e, const Op* ops, u32 n, u32 idx, const Frame& fr) {
    const Op& o = ops[idx];
    const bool sg = o.f & F_SIGNED;
    const u32 w = o.w;
    const bool fa = forwards(fr, ops, idx, false), fb = !fa && forwards(fr, ops, idx, true);
    // The next record takes the result from rax, or from the flags. The result then needs no slot if
    // nothing else refers to that.
    const bool to_rax = idx + 1 < n && (forwards(fr, ops, idx + 1, false) || forwards(fr, ops, idx + 1, true));
    const bool to_flags = idx + 1 < n && on_flags(ops, idx + 1);
    Ref out;
    const bool skip = (to_rax || (to_flags && o.op == OP_CMP)) && leaves_result(o, out) && fr.uses[out.slot].count == 2;
    // Loads a plain operand from a slot, or from the register that stands for it.
    auto get = [&](u32 r, u32 size, bool sx, u32 s, u32 at) {
        const u32 from = slot_reg(fr, o, s), x = slot_xmm(fr, o, s);
        if (x != NO_XMM) e.rr(0x66, size == 8, 0x0F7E, x, r);
        else if (!from) e.ld(r, size, sx, SB, (i32)(fr.off[s] + at));
        else if (size == 1) e.rr(0, sx, sx ? 0x0FBE : 0x0FB6, r, from, true);
        else if (size == 2) e.rr(0, sx, sx ? 0x0FBF : 0x0FB7, r, from);
        else if (size == 4) e.rr(0, sx, sx ? 0x63 : 0x8B, r, from);
        else if (r != from) e.rr(0, 1, 0x8B, r, from);
    };
    auto pass = [&](u32 r, u32 size, bool sx) { // rax to r
        if (size < 8) {
            if (size == 1) e.rr(0, sx, sx ? 0x0FBE : 0x0FB6, r, RAX);
            else if (size == 2) e.rr(0, sx, sx ? 0x0FBF : 0x0FB7, r, RAX);
            else e.rr(0, sx, sx ? 0x63 : 0x8B, r, RAX);
        } else if (r != RAX) e.rr(0, 1, 0x8B, r, RAX);
    };
    auto get_a = [&](u32 r, u32 size, bool sx) { if (fa) pass(r, size, sx); else get(r, size, sx, o.a, o.aoff); };
    auto get_b = [&](u32 r, u32 size, bool sx) { if (fb) pass(r, size, sx); else get(r, size, sx, o.b, o.boff); };
    auto put = [&](u32 r, u32 size) { // the result
        if (r == RAX && skip) return;
        const u32 to = slot_reg(fr, o, o.dst), x = slot_xmm(fr, o, o.dst);
        if (x != NO_XMM) e.rr(0x66, size == 8, 0x0F6E, x, r);
        else if (to) { if (r != to) e.rr(0, size == 8, 0x8B, to, r); }
        else e.st(r, size, SB, (i32)(fr.off[o.dst] + o.doff));
    };
    auto put_flag = [&]() { // rcx to slot c
        const u32 to = slot_reg(fr, o, o.c);
        if (to) e.rr(0, 0, 0x8B, to, RCX); else e.st(RCX, 1, SB, (i32)fr.off[o.c]);
    };
    // Floats: xmm<x> = a slot, the result = xmm<x>, and instructions with a slot as their operand.
    auto fget = [&](u32 x, u32 size, u32 s, u32 at) {
        const u32 from = slot_xmm(fr, o, s);
        if (from == NO_XMM) e.sse(size, 0x0F10, x, SB, (i32)(fr.off[s] + at));
        else if (from != x) e.rr(0, 0, 0x0F28, x, from);
    };
    auto fput = [&](u32 x, u32 size) {
        const u32 to = slot_xmm(fr, o, o.dst);
        if (to == NO_XMM) e.fst(size, x, SB, (i32)(fr.off[o.dst] + o.doff));
        else if (to != x) e.rr(0, 0, 0x0F28, to, x);
    };
    auto fop = [&](u32 pfx, u32 code, u32 x, u32 s, u32 at) {
        const u32 from = slot_xmm(fr, o, s);
        if (from == NO_XMM) e.rm(pfx, 0, code, x, SB, (i32)(fr.off[s] + at)); else e.rr(pfx, 0, code, x, from);
    };
    // Operands and results of OP_VEC, whose slots may be in registers of both kinds.
    auto vget = [&](u32 x, u32 size, u32 s, u32 at) {
        const u32 from = slot_xmm(fr, o, s), r = slot_reg(fr, o, s);
        if (r) e.rr(0x66, size == 8, 0x0F6E, x, r);
        else if (from == NO_XMM) e.vmov(size, 0x0F10, x, SB, (i32)(fr.off[s] + at));
        else if (size == 8) e.rr(0xF3, 0, 0x0F7E, x, from); // clears the rest
        else e.rr(0, 0, 0x0F28, x, from);
    };
    auto vput = [&](u32 x, u32 size) {
        const u32 to = slot_xmm(fr, o, o.dst), r = slot_reg(fr, o, o.dst);
        if (r) e.rr(0x66, size == 8, 0x0F7E, x, r);
        else if (to == NO_XMM) e.vmov(size, 0x0F11, x, SB, (i32)(fr.off[o.dst] + o.doff));
        else e.rr(0, 0, 0x0F28, to, x);
    };
    // rax = a, rcx = b or the immediate
    auto get_both = [&]() {
        if (fb) { get_b(RCX, w, sg); get_a(RAX, w, sg); return; }
        get_a(RAX, w, sg);
        if (o.f & F_BIMM) e.movi(RCX, o.imm); else get_b(RCX, w, sg);
    };
    // Best register to compute the result in.
    auto target = [&]() -> u32 {
        const u32 to = to_rax ? 0 : slot_reg(fr, o, o.dst);
        return to ? to : (u32)RAX;
    };
    // t = a <op> b for at least 4 bytes, where the instruction's opcode is `code` and that with an
    // immediate operand is `ext`, or a multiplication for ext == 8. Returns t. Compares leave t alone.
    auto alu = [&](u32 code, u32 ext) -> u32 {
        const bool wide = w == 8, mul = ext == 8, compare = ext == 7;
        const bool imm = (o.f & F_BIMM) && (!wide || o.imm == (i64)(i32)o.imm);
        const u32 b = (o.f & F_BIMM) || fb ? 0 : slot_reg(fr, o, o.b);
        u32 t = compare ? (fa ? 0u : slot_reg(fr, o, o.a)) : target();
        if (!t || (!compare && t == b)) t = RAX;
        if (fb && t == RAX && !compare && ext != 5) { // a and b can change places
            const u32 a = slot_reg(fr, o, o.a);
            if (a) e.rr(0, wide, code, RAX, a); else e.rm(0, wide, code, RAX, SB, (i32)(fr.off[o.a] + o.aoff));
            return t;
        }
        if (fb && t == RAX) {
            e.rr(0, 1, 0x8B, RCX, RAX);
            get_a(RAX, w, false);
            e.rr(0, wide, code, RAX, RCX);
            return t;
        }
        if (!compare && ext != 5 && !fa && b && b == target() && b != slot_reg(fr, o, o.a)) { // b stays in place
            const u32 a = slot_reg(fr, o, o.a);
            if (a) e.rr(0, wide, code, b, a); else e.rm(0, wide, code, b, SB, (i32)(fr.off[o.a] + o.aoff));
            return b;
        }
        if ((o.f & F_BIMM) && !imm) e.movi(RCX, o.imm);
        // Instructions of 32 bits ignore the upper half, and clear it in their result.
        if (wide || t != (fa ? (u32)RAX : slot_reg(fr, o, o.a)) || (t == RAX && !fa)) get_a(t, w, false);
        if (imm && mul) { e.rr(0, wide, 0x69, t, t); e.d((u32)o.imm); }
        else if (imm && compare && o.imm == 0) e.rr(0, wide, 0x85, t, t);
        else if (imm) e.alu8(ext, wide, t, (i32)o.imm);
        else if (o.f & F_BIMM) e.rr(0, wide, code, t, RCX);
        else if (fb) e.rr(0, wide, code, t, RAX);
        else if (b) e.rr(0, wide, code, t, b);
        else e.rm(0, wide, code, t, SB, (i32)(fr.off[o.b] + o.boff));
        return t;
    };
    // Register with the pointer in a: not rax, unless `any` is fine.
    auto pointer = [&](bool any = false) -> u32 {
        if (any && fa) return RAX;
        const u32 in = slot_reg(fr, o, o.a);
        if (in && !fa) return in;
        get_a(RCX, 8, false);
        return RCX;
    };
#define SLOT(s, off_) ((i32)(fr.off[s] + (off_)))
    if (without_use(o, fr.uses)) return;
    switch (o.op) {
    case OP_FUNC: {
        const Func& f = fr.funcs[o.c];
        // Aligning the stack afterwards must not skip pages either.
        const u32 size = f.frame_size + (f.max_align > 4096 ? f.max_align : 0);
        const u64 whole = size + (u64)o.imm;
        e.b(0x55);                       // push rbp
        e.rr(0, 1, 0x89, RSP, RBP);      // mov rbp, rsp
        // Each stack page must be touched in order, so that overflow always hits the guard page.
        if (whole >= 4096 && o.cc == 1) {
            if (o.imm) {
                e.movi(R11, -(i64)(whole & ~4095ull));
                e.rr(0, 1, 0x01, RSP, R11);
            } else e.rm(0, 1, 0x8D, R11, RSP, -(i32)(size & ~4095u)); // lea r11, [rsp - pages]
            u32 top = e.n;
            e.alui(5, 1, RSP, 4096);
            e.b(0x48); e.b(0x83); e.b(0x0C); e.b(0x24); e.b(0); // or qword [rsp], 0
            e.rr(0, 1, 0x39, R11, RSP);
            e.b(0x75); e.b(top - (e.n + 1)); // jne top
            e.alui(5, 1, RSP, (i32)(whole & 4095));
        } else if (whole >= 4096) {
            if (o.imm) e.movi(RAX, (i64)whole); else { e.b(0xB8); e.d(size); }
            e.b(0xE8); e.rel(REL_CALL, o.a, 0);
            e.rr(0, 1, 0x29, RAX, RSP);
        } else e.alui(5, 1, RSP, (i32)size);
        if (size != f.frame_size) e.alui(0, 1, RSP, (i32)f.max_align);
        if (f.max_align > 16) e.alui(4, 1, RSP, -(i32)f.max_align);
        for (u32 i = 0; i < f.regs; i++) e.st(saved_reg(f.win, i), 8, RBP, -8 * (i32)(i + 1));
        break;
    }
    case OP_RET:
        leave_frame(e, fr.funcs[o.c]);
        if (o.imm) { e.b(0xC2); e.b((u32)o.imm); e.b((u32)(o.imm >> 8)); } else e.b(0xC3);
        break;
    case OP_FUNCLET: {
        const Func& f = fr.funcs[o.c];
        e.b(0x55); e.b(0x53);            // push rbp; push rbx
        e.alui(5, 1, RSP, (i32)funclet_area(f));
        // Windows identifies a frame by the address that its unwind table is relative to.
        e.rm(0, 1, 0x8D, RBP, RDX, f.regs ? SAVE_AREA : 0);
        if (f.max_align > 16) {
            e.rm(0, 1, 0x8D, RBX, RDX, -(i32)f.frame_size);
            e.alui(4, 1, RBX, -(i32)f.max_align);
        }
        e.b(0xFF); e.b(0xE0);            // jmp rax
        break;
    }
    case OP_FUNCRET:
        e.alui(0, 1, RSP, (i32)funclet_area(fr.funcs[o.c]));
        e.b(0x5B); e.b(0x5D); e.b(0xC3);
        break;
    case OP_THUNK: {
        const i32 here = fr.op_off ? (i32)fr.op_off[idx] : 0;
        e.b(0x48); e.b(0x8D); e.b(0x05); e.d(fr.op_off ? (u32)((i32)fr.op_off[o.a] - here - 7) : 0);
        e.b(0xE9); e.d(fr.op_off ? (u32)((i32)fr.op_off[o.c] - here - 12) : 0);
        break;
    }
    case OP_CONST:
        if (slot_xmm(fr, o, o.dst) != NO_XMM) {
            const u32 x = slot_xmm(fr, o, o.dst);
            if (o.imm == 0 && !to_rax) { e.rr(0, 0, 0x0F57, x, x); break; } // xorps
        } else if (!to_rax && !slot_reg(fr, o, o.dst) && (w < 8 || o.imm == (i64)(i32)o.imm)) {
            e.rm(w == 2 ? 0x66 : 0, w == 8, w == 1 ? 0xC6 : 0xC7, 0, SB, SLOT(o.dst, o.doff));
            if (w == 1) e.b((u32)o.imm);
            else if (w == 2) { e.b((u32)o.imm); e.b((u32)(o.imm >> 8)); }
            else e.d((u32)o.imm);
            break;
        }
        e.movi(target(), o.imm);
        put(target(), w);
        break;
    case OP_COPY:
        if (one_reg(o.c)) {
            if (!fa && !to_rax) {
                const u32 in = slot_xmm(fr, o, o.a), to = slot_xmm(fr, o, o.dst);
                if (in != NO_XMM ? !slot_reg(fr, o, o.dst) : to != NO_XMM && !slot_reg(fr, o, o.a)) {
                    const u32 x = to != NO_XMM ? to : in;
                    fget(x, o.c, o.a, o.aoff);
                    fput(x, o.c);
                    break;
                }
            }
            const u32 from = fa || to_rax ? 0 : slot_reg(fr, o, o.a), t = from ? from : target();
            if (!from) get_a(t, o.c, false);
            put(t, o.c);
        }
        else if (o.c == 16 && (slot_xmm(fr, o, o.a) != NO_XMM || slot_xmm(fr, o, o.dst) != NO_XMM)) {
            const u32 in = slot_xmm(fr, o, o.a);
            if (in == NO_XMM) vget(slot_xmm(fr, o, o.dst), 16, o.a, o.aoff); else vput(in, 16);
        } else copy_bytes(e, SB, SLOT(o.dst, o.doff), SB, SLOT(o.a, o.aoff), o.c, w == 16);
        break;
    case OP_LOAD:
        if (o.cc >= INDEXED) {
            u32 a = fa ? 0 : slot_reg(fr, o, o.a), b = fb ? (u32)RAX : slot_reg(fr, o, o.b);
            if (!b && !fb) { b = RCX; get_b(RCX, 8, false); }
            if (!a) { a = fb ? RCX : RAX; if (!fa) get(a, 8, false, o.a, o.aoff); }
            const u32 k = o.cc - INDEXED, x = slot_xmm(fr, o, o.dst);
            if (!to_rax && x != NO_XMM) { e.mi(o.c == 8 ? 0xF2 : 0xF3, 0, 0x0F10, x, a, b, k, (i32)o.imm); break; }
            e.mi(0, o.c == 8, o.c == 1 ? 0x0FB6 : o.c == 2 ? 0x0FB7 : 0x8B, target(), a, b, k, (i32)o.imm);
            put(target(), o.c);
            break;
        }
        if (one_reg(o.c) && !to_rax && slot_xmm(fr, o, o.dst) != NO_XMM) e.sse(o.c, 0x0F10, slot_xmm(fr, o, o.dst), pointer(true), (i32)o.imm);
        else if (one_reg(o.c)) { e.ld(target(), o.c, false, pointer(true), (i32)o.imm); put(target(), o.c); }
        else if (o.c == 16 && slot_xmm(fr, o, o.dst) != NO_XMM) e.vmov(16, 0x0F10, slot_xmm(fr, o, o.dst), pointer(true), (i32)o.imm);
        else copy_bytes(e, SB, SLOT(o.dst, o.doff), pointer(), (i32)o.imm, o.c, w == 16);
        break;
    case OP_STORE:
        if (o.cc >= INDEXED) {
            const u32 k = o.cc - INDEXED, x = (o.f & F_BIMM) ? (u32)NO_XMM : slot_xmm(fr, o, o.b);
            u32 a = fa ? 0 : slot_reg(fr, o, o.a), b = slot_reg(fr, o, o.dst);
            if (!b) { b = RCX; get(RCX, 8, false, o.dst, o.doff); }
            if (fa && ((o.f & F_BIMM) || x != NO_XMM || slot_reg(fr, o, o.b))) a = RAX;
            else if (!a) { a = RDX; get_a(RDX, 8, false); } // as the value needs rax
            u32 v = RAX;
            if (x == NO_XMM && !(o.f & F_BIMM) && !fb) {
                v = slot_reg(fr, o, o.b);
                if (!v) { v = RAX; get_b(RAX, o.c, false); }
            }
            const u32 pfx = x != NO_XMM ? (o.c == 8 ? 0xF2 : 0xF3) : o.c == 2 ? 0x66 : 0;
            const u32 code = x != NO_XMM ? 0x0F11 : (o.f & F_BIMM) ? (o.c == 1 ? 0xC6 : 0xC7) : o.c == 1 ? 0x88 : 0x89;
            const u32 reg = x != NO_XMM ? x : (o.f & F_BIMM) ? 0 : v;
            const bool wide = x == NO_XMM && o.c == 8, byte = x == NO_XMM && o.c == 1;
            e.mi(pfx, wide, code, reg, a, b, k, (i32)o.imm, byte);
            if (o.f & F_BIMM) {
                e.b(o.b);
                if (o.c > 1) e.b(o.b >> 8);
                if (o.c > 2) { e.b(o.b >> 16); e.b(o.b >> 24); }
            }
            break;
        }
        if (o.f & F_BIMM) {
            e.rm(o.c == 2 ? 0x66 : 0, o.c == 8, o.c == 1 ? 0xC6 : 0xC7, 0, pointer(true), (i32)o.imm);
            e.b(o.b);
            if (o.c > 1) e.b(o.b >> 8);
            if (o.c > 2) { e.b(o.b >> 16); e.b(o.b >> 24); }
        } else if (one_reg(o.c)) {
            const u32 in = slot_reg(fr, o, o.b), x = slot_xmm(fr, o, o.b), p = pointer(!fb && (in || x != NO_XMM));
            if (x != NO_XMM && !fb) { e.sse(o.c, 0x0F11, x, p, (i32)o.imm); break; }
            if (!in && !fb) get_b(RAX, o.c, false);
            e.st(in && !fb ? in : (u32)RAX, o.c, p, (i32)o.imm);
        } else if (o.c == 16 && slot_xmm(fr, o, o.b) != NO_XMM) e.vmov(16, 0x0F11, slot_xmm(fr, o, o.b), pointer(true), (i32)o.imm);
        else copy_bytes(e, pointer(), (i32)o.imm, SB, SLOT(o.b, o.boff), o.c, w == 16);
        break;
    case OP_LEA:
        if ((o.f & F_STACK) && o.cc == 2) {
            e.movi(target(), o.imm - (i64)fr.funcs[o.b].frame_size);
            e.rr(0, 1, 0x01, RBP, target());
        } else if (o.f & F_STACK) e.rm(0, 1, 0x8D, target(), o.cc ? RSP : RBP, (i32)o.c);
        else e.rm(0, 1, 0x8D, target(), SB, SLOT(o.a, o.aoff));
        put(target(), 8);
        break;
    case OP_SYMADDR:
        if (o.cc == S_GUARD) { e.b(0x64); e.b(0x48); e.b(0x8B); e.b(0x04); e.b(0x25); e.d(0x28); } // mov rax, fs:[0x28]
        else if (o.cc == S_DIRECT) { e.b(0x48); e.b(0x8D); e.b(0x05); e.rel(REL_PC, o.c, (i32)o.imm); } // lea rax, [rip+sym]
        else if (o.cc == S_SECREL) { // Windows thread-locals: the thread's block for this module, plus an offset
            get_a(RCX, 4, false);
            e.b(0x65); e.b(0x48); e.b(0x8B); e.b(0x04); e.b(0x25); e.d(0x58); // mov rax, gs:[0x58]
            e.b(0x48); e.b(0x8B); e.b(0x04); e.b(0xC8);                       // mov rax, [rax+rcx*8]
            e.b(0x48); e.b(0x05); e.rel(REL_SECREL, o.c, (i32)o.imm);         // add rax, sym@secrel
        } else {
            if (o.cc == S_GOT) { e.b(0x48); e.b(0x8B); e.b(0x05); e.rel(REL_GOT, o.c, 0); } // mov rax, [rip+sym@got]
            else {
                e.b(0x64); e.b(0x48); e.b(0x8B); e.b(0x04); e.b(0x25); e.d(0);  // mov rax, fs:[0]
                e.b(0x48); e.b(0x03); e.b(0x05); e.rel(REL_TPOFF, o.c, 0);      // add rax, [rip+sym@gottpoff]
            }
            if (o.imm) e.alui(0, 1, RAX, (i32)o.imm);
        }
        put(RAX, 8);
        break;
    case OP_BIN:
        if (w == 16) { bin128(e, o, SLOT(o.dst, o.doff), SLOT(o.a, o.aoff), (o.f & F_BIMM) ? 0 : SLOT(o.b, o.boff)); break; }
        if (w >= 4) {
            const u32 k = o.cc;
            u32 code = 0, ext = 0;
            if (k == B_ADD) { code = 0x03; ext = 0; }
            else if (k == B_SUB) { code = 0x2B; ext = 5; }
            else if (k == B_AND) { code = 0x23; ext = 4; }
            else if (k == B_OR) { code = 0x0B; ext = 1; }
            else if (k == B_XOR) { code = 0x33; ext = 6; }
            else if (k == B_MUL) { code = 0x0FAF; ext = 8; }
            const u32 a = fa ? (u32)RAX : slot_reg(fr, o, o.a), b = fb ? (u32)RAX : (o.f & F_BIMM) ? 0 : slot_reg(fr, o, o.b);
            const u32 t = target();
            // Into another register, lea needs no copy first.
            if ((a || fa) && t != a && (k == B_ADD || (k == B_SUB && (o.f & F_BIMM)))) {
                const i64 v = k == B_ADD ? o.imm : -o.imm;
                if ((o.f & F_BIMM) && v == (i64)(i32)v) { e.rm(0, w == 8, 0x8D, t, a, (i32)v); put(t, w); break; }
                if (!(o.f & F_BIMM) && (b || fb) && t != b) { e.mi(0, w == 8, 0x8D, t, a, b, 0, 0); put(t, w); break; }
            }
            if (code) { put(alu(code, ext), w); break; }
        }
        if ((o.cc == B_SHL || o.cc == B_SHR) && (o.f & F_BIMM)) {
            const u32 t = target();
            get_a(t, w, sg);
            e.shi(o.cc == B_SHL ? 4 : sg ? 7 : 5, 1, t, (u32)o.imm & (w * 8 - 1));
            put(t, w);
            break;
        }
        if ((o.cc == B_ROL || o.cc == B_ROR) && (o.f & F_BIMM) && w >= 4) {
            const u32 t = target();
            get_a(t, w, false);
            e.shi(o.cc == B_ROL ? 0 : 1, w == 8, t, (u32)o.imm & (w * 8 - 1));
            put(t, w);
            break;
        }
        if ((o.cc == B_DIV || o.cc == B_REM) && (o.f & F_BIMM) && o.imm > 1) {
            get_a(RAX, w, sg);
            div_by(e, o.cc == B_REM, w, sg, (u64)o.imm);
            put(RAX, w);
            break;
        }
        if (w < 4 && (o.f & F_BIMM) && o.imm == (i64)(i32)o.imm && o.cc <= B_XOR && o.cc != B_MUL && o.cc != B_DIV && o.cc != B_REM) {
            get_a(RAX, w, sg);
            e.alu8(o.cc == B_ADD ? 0 : o.cc == B_SUB ? 5 : o.cc == B_AND ? 4 : o.cc == B_OR ? 1 : 6, 0, RAX, (i32)o.imm);
            put(RAX, w);
            break;
        }
        get_both();
        bin_regs(e, o.cc, w, sg);
        put(RAX, w);
        break;
    case OP_OVF:
        if (w == 16) {
            bin128(e, o, SLOT(o.dst, o.doff), SLOT(o.a, o.aoff), SLOT(o.b, o.boff));
            put_flag();
            break;
        }
        {
            u32 t = RAX;
            if (w < 4) {
                // The exact result fits in 64 bits: overflow iff it differs from its own truncation.
                get_both();
                bin_regs(e, o.cc, w, sg);
                e.rr(0, 1, 0x89, RAX, RDX);
                e.ext(RDX, w, sg);
                e.rr(0, 1, 0x39, RDX, RAX);
            } else if (o.cc == B_MUL && !sg) {
                get_both();
                e.rr(0, w == 8, 0xF7, 4, RCX);
            } else t = o.cc == B_ADD ? alu(0x03, 0) : o.cc == B_SUB ? alu(0x2B, 5) : alu(0x0FAF, 8);
            // None of the moves below changes the flags.
            if (!to_flags || fr.uses[o.c].count != 2) {
                e.setcc(overflow_code(o), RCX);
                put_flag();
            }
            put(t, w);
        }
        break;
    case OP_CMP: {
        u32 k = o.cc;
        if (w == 16) {
            u32 a = o.a, ao = o.aoff, b = o.b, bo = o.boff;
            if (k == C_GT || k == C_LE) { u32 t = a; a = b; b = t; t = ao; ao = bo; bo = t; k = k == C_GT ? C_LT : C_GE; }
            e.ld(RAX, 8, false, SB, SLOT(a, ao));
            e.ld(RDX, 8, false, SB, SLOT(a, ao + 8));
            if (k == C_EQ || k == C_NE) {
                e.rm(0, 1, 0x33, RAX, SB, SLOT(b, bo));
                e.rm(0, 1, 0x33, RDX, SB, SLOT(b, bo + 8));
                e.rr(0, 1, 0x09, RDX, RAX);
            } else {
                e.rm(0, 1, 0x3B, RAX, SB, SLOT(b, bo));
                e.rm(0, 1, 0x1B, RDX, SB, SLOT(b, bo + 8));
            }
        } else if (w >= 4) alu(0x3B, 7);
        else if ((o.f & F_BIMM) && o.imm == (i64)(i32)o.imm) {
            get_a(RAX, w, sg);
            if (o.imm == 0) e.rr(0, 1, 0x85, RAX, RAX); else e.alu8(7, 1, RAX, (i32)o.imm);
        } else {
            get_both();
            e.rr(0, 1, 0x39, RCX, RAX);
        }
        if (to_flags && skip) break;
        e.setcc(cond_code(k, sg), RAX);
        put(RAX, 1);
        break;
    }
    case OP_UN: {
        i32 D = SLOT(o.dst, o.doff), A = SLOT(o.a, o.aoff);
        if (w == 16) {
            e.ld(RAX, 8, false, SB, A); e.ld(RDX, 8, false, SB, A + 8);
            if (o.cc == U_NOT) { e.rr(0, 1, 0xF7, 2, RAX); e.rr(0, 1, 0xF7, 2, RDX); }
            else if (o.cc == U_NEG) {
                e.rr(0, 1, 0xF7, 3, RAX);        // neg rax: CF = (rax != 0)
                e.alui(2, 1, RDX, 0);            // adc rdx, 0
                e.rr(0, 1, 0xF7, 3, RDX);        // neg rdx
            } else { e.b(0x0F); e.b(0x0B); }
            e.st(RAX, 8, SB, D); e.st(RDX, 8, SB, D + 8);
            break;
        }
        get_a(RAX, w, false);
        switch (o.cc) {
        case U_NEG: e.rr(0, 1, 0xF7, 3, RAX); break;
        case U_NOT: e.rr(0, 1, 0xF7, 2, RAX); break;
        case U_BSWAP:
            if (w > 1) { e.b(0x48); e.b(0x0F); e.b(0xC8); if (w < 8) e.shi(5, 1, RAX, 64 - 8 * w); }
            break;
        case U_CLZ: // baseline x86-64 has no lzcnt: bsr, with 2*bits-1 substituted for zero
            e.movi(RCX, 2 * w * 8 - 1);
            e.rr(0, 1, 0x0FBD, RAX, RAX);
            e.rr(0, 1, 0x0F44, RAX, RCX);
            e.alui(6, 0, RAX, (i32)(w * 8 - 1));
            break;
        case U_CTZ:
            e.movi(RCX, w * 8);
            e.rr(0, 1, 0x0FBC, RAX, RAX);
            e.rr(0, 1, 0x0F44, RAX, RCX);
            break;
        case U_POPCNT: // SWAR; popcnt is not in the baseline ISA
            e.rr(0, 1, 0x89, RAX, RCX); e.shi(5, 1, RCX, 1);
            e.movi(RDX, 0x5555555555555555ll); e.rr(0, 1, 0x21, RDX, RCX); e.rr(0, 1, 0x29, RCX, RAX);
            e.movi(RDX, 0x3333333333333333ll);
            e.rr(0, 1, 0x89, RAX, RCX); e.shi(5, 1, RCX, 2); e.rr(0, 1, 0x21, RDX, RCX);
            e.rr(0, 1, 0x21, RDX, RAX); e.rr(0, 1, 0x01, RCX, RAX);
            e.rr(0, 1, 0x89, RAX, RCX); e.shi(5, 1, RCX, 4); e.rr(0, 1, 0x01, RCX, RAX);
            e.movi(RDX, 0x0F0F0F0F0F0F0F0Fll); e.rr(0, 1, 0x21, RDX, RAX);
            e.movi(RDX, 0x0101010101010101ll); e.rr(0, 1, 0x0FAF, RAX, RDX);
            e.shi(5, 1, RAX, 56);
            break;
        case U_BITREV:
            for (u32 s = 1; s <= 4; s <<= 1) {
                e.movi(RDX, s == 1 ? 0x5555555555555555ll : s == 2 ? 0x3333333333333333ll : 0x0F0F0F0F0F0F0F0Fll);
                e.rr(0, 1, 0x89, RAX, RCX); e.shi(5, 1, RCX, s); e.rr(0, 1, 0x21, RDX, RCX);
                e.rr(0, 1, 0x21, RDX, RAX); e.shi(4, 1, RAX, s); e.rr(0, 1, 0x09, RCX, RAX);
            }
            e.b(0x48); e.b(0x0F); e.b(0xC8);
            if (w < 8) e.shi(5, 1, RAX, 64 - 8 * w);
            break;
        }
        // Counting ops produce a u32 regardless of the operand width.
        put(RAX, (o.cc == U_CLZ || o.cc == U_CTZ || o.cc == U_POPCNT) ? 4 : w);
        break;
    }
    case OP_EXT:
        {
            const u32 t = o.cc == 16 ? (u32)RAX : target();
            const bool done = fa && !sg && extends_result(ops[idx - 1], w);
            get_a(t, w >= 8 || done ? 8 : w, sg);
            put(t, o.cc >= 8 ? 8 : o.cc);
        }
        if (o.cc == 16) {
            if (w == 16) e.ld(RAX, 8, false, SB, SLOT(o.a, o.aoff + 8));
            else if (sg) e.shi(7, 1, RAX, 63);
            else e.movi(RAX, 0);
            e.st(RAX, 8, SB, SLOT(o.dst, o.doff + 8));
        }
        break;
    case OP_SELECT:
        if (on_flags(ops, idx)) {
            const Op& p = ops[idx - 1];
            const u32 b = fb ? 0 : slot_reg(fr, o, o.b), t = target(), to = t == b ? (u32)RAX : t;
            if (fb) get_b(RCX, w, false); // none of these change the flags
            get_a(to, w, false);
            if (!fb && !b) get_b(RCX, w, false);
            e.rr(0, 1, 0x0F40 | (cond_code(p.cc, p.f & F_SIGNED) ^ 1), to, b ? b : (u32)RCX);
            put(to, w);
            break;
        }
        if (w <= 8) {
            const u32 b = fb ? 0 : slot_reg(fr, o, o.b), c = slot_reg(fr, o, o.c), t = target(), to = t == b || t == c ? (u32)RAX : t;
            if (fb) get_b(RCX, w, false);
            get_a(to, w, false);
            if (!fb && !b) get_b(RCX, w, false);
            if (c) e.rr(0, 0, 0x84, c, c, true); else { e.rm(0, 0, 0x80, 7, SB, SLOT(o.c, 0)); e.b(0); }
            e.rr(0, 1, 0x0F44, to, b ? b : (u32)RCX);
            put(to, w);
            break;
        }
        get(RDX, 1, false, o.c, 0);
        for (u32 i = 0; i < w; i += 8) {
            e.ld(RAX, 8, false, SB, SLOT(o.a, o.aoff + i));
            e.ld(RCX, 8, false, SB, SLOT(o.b, o.boff + i));
            e.rr(0, 0, 0x85, RDX, RDX);
            e.rr(0, 1, 0x0F44, RAX, RCX);
            e.st(RAX, 8, SB, SLOT(o.dst, o.doff + i));
        }
        break;
    case OP_JMP:
        if (o.c == idx + 1 || (idx > 0 && around_jump(ops, n, idx - 1))) break;
        e.b(0xE9); e.d(fr.op_off ? fr.op_off[o.c] - fr.op_off[idx] - (e.n + 4) : 0);
        break;
    case OP_BRZ:
    case OP_BRNZ:
    case OP_BREQ: {
        u32 code = o.op == OP_BRNZ ? 0x5 : 0x4; // condition under which to branch
        if (on_flags(ops, idx)) {
            const Op& p = ops[idx - 1];
            code = p.op == OP_OVF ? overflow_code(p) : cond_code(p.cc, p.f & F_SIGNED);
            if (o.op == OP_BRZ || (o.op == OP_BREQ && o.imm == 0)) code ^= 1;
        } else {
            const u32 size = w >= 8 ? 8 : w;
            const i64 v = o.op == OP_BREQ ? o.imm : 0;
            const u32 in = fa ? 0 : slot_reg(fr, o, o.a);
            if (size == 2 || (size == 8 && v != (i64)(i32)v)) {
                get_a(RAX, size, false);
                e.movi(RCX, v);
                e.rr(0, 1, 0x39, RCX, RAX);
            } else if (!fa && !in) {
                e.rm(0, size == 8, size == 1 ? 0x80 : (v >= -128 && v <= 127) ? 0x83 : 0x81, 7, SB, SLOT(o.a, o.aoff));
                if (size == 1 || (v >= -128 && v <= 127)) e.b((u32)v); else e.d((u32)v);
            } else if (v == 0) e.rr(0, size == 8, size == 1 ? 0x84 : 0x85, in, in, size == 1);
            else if (size == 1) { e.rr(0, 0, 0x80, 7, in, true); e.b((u32)v); }
            else e.alu8(7, size == 8, in, (i32)v);
        }
        u32 to = o.c;
        if (around_jump(ops, n, idx)) { to = ops[idx + 1].c; code ^= 1; }
        e.jcc(code, fr.op_off ? (i32)(fr.op_off[to] - fr.op_off[idx] - (e.n + 6)) : 0);
        break;
    }
    case OP_ARG: {
        if (o.f & F_BIMM) {
            if (!(o.f & F_STACK)) e.movi(o.cc, o.imm);
            else if (o.imm == (i64)(i32)o.imm) { e.rm(0, 1, 0xC7, 0, o.cc ? RBP : RSP, (i32)o.c); e.d((u32)o.imm); }
            else { e.movi(RAX, o.imm); e.st(RAX, 8, o.cc ? RBP : RSP, (i32)o.c); }
            break;
        }
        i32 A = SLOT(o.a, o.aoff);
        if (o.f & F_STACK) {
            if (w <= 8) { get_a(RAX, w, sg); e.st(RAX, 8, o.cc ? RBP : RSP, (i32)o.c); }
            else for (u32 i = 0; i < w; i += 8) { e.ld(RAX, 8, sg, SB, A + i); e.st(RAX, 8, o.cc ? RBP : RSP, (i32)(o.c + i)); }
        } else if (o.f & F_FLOAT) {
            if (w == 16) e.rm(0, 0, 0x0F10, o.cc, SB, A); else fget(o.cc, w, o.a, o.aoff);
        } else get_a(o.cc, w, sg);
        break;
    }
    case OP_CALL:
        e.b(0xE8); e.rel(REL_CALL, o.c, 0);
        if (w) e.b(0x90); // nop
        if (o.imm) e.alui(5, 1, RSP, (i32)o.imm);
        break;
    case OP_TAIL:
        if (o.cc) get_a(RAX, 8, false);
        if (w) {
            // The new arguments may overlap this frame, so they move starting with the last. The return
            // address moves too. Free registers: r10, r11, and a vector register without an argument.
            const Func& f = fr.funcs[o.b];
            const i32 size = (i32)o.imm, up = (i32)(o.imm >> 32) - size;
            const u32 x = f.win ? 5 : 8;
            for (u32 i = 0; i < f.regs; i++) e.ld(saved_reg(f.win, i), 8, false, RBP, -8 * (i32)(i + 1));
            e.ld(R10, 8, false, RBP, 8);
            e.ld(R11, 8, false, RBP, 0);
            for (i32 at = size - 8; at >= 0; at -= 8) { e.sse(8, 0x0F10, x, RSP, at); e.sse(8, 0x0F11, x, RBP, 16 + up + at); }
            e.st(R10, 8, RBP, 8 + up);
            e.rm(0, 1, 0x8D, RSP, RBP, 8 + up);
            e.rr(0, 1, 0x89, R11, RBP);
        } else leave_frame(e, fr.funcs[o.b]);
        if (o.cc) { e.b(0xFF); e.b(0xE0); } else { e.b(0xE9); e.rel(REL_CALL, o.c, 0); }
        break;
    case OP_CALLP: {
        const u32 in = fa ? (u32)RAX : slot_reg(fr, o, o.a);
        if (fa || in) e.rr(0, 0, 0xFF, 2, in); else e.rm(0, 0, 0xFF, 2, SB, SLOT(o.a, o.aoff));
        if (w) e.b(0x90);
        if (o.imm) e.alui(5, 1, RSP, (i32)o.imm);
        break;
    }
    case OP_RETGET:
        if (w == 16) e.rm(0, 0, 0x0F11, o.cc, SB, SLOT(o.dst, o.doff)); // movups
        else if (w == 10) e.rm(0, 0, 0xDB, 7, SB, SLOT(o.dst, o.doff)); // fstp
        else if (o.f & F_FLOAT) fput(o.cc, w);
        else put(o.cc ? RDX : RAX, w);
        break;
    case OP_RETSET:
        if (w == 16) e.rm(0, 0, 0x0F10, o.cc, SB, SLOT(o.a, o.aoff));
        else if (w == 10) e.rm(0, 0, 0xDB, 5, SB, SLOT(o.a, o.aoff)); // fld
        else if (o.f & F_FLOAT) fget(o.cc, w, o.a, o.aoff);
        else get_a(o.cc ? RDX : RAX, w, sg);
        break;
    case OP_PARAM: {
        i32 D = SLOT(o.dst, o.doff);
        if (o.f & F_STACK) {
            if (w <= 8) { e.ld(RAX, w, false, RBP, (i32)o.c); put(RAX, w); }
            else for (u32 i = 0; i < w; i += 8) { e.ld(RAX, 8, false, RBP, (i32)(o.c + i)); e.st(RAX, 8, SB, D + i); }
        } else if (o.f & F_FLOAT) {
            if (w == 16) e.rm(0, 0, 0x0F11, o.cc, SB, D); else fput(o.cc, w);
        } else put(o.cc, w);
        break;
    }
    case OP_TRAP:
        if (o.cc == 1) { e.b(0xCD); e.b(0x29); } // __fastfail, code in ecx
        else { e.b(0x0F); e.b(0x0B); }
        break;
    case OP_FBIN: {
        const u32 k[4] = {0x0F58, 0x0F5C, 0x0F59, 0x0F5E};
        const u32 to = slot_xmm(fr, o, o.dst), t = to == NO_XMM || (to == slot_xmm(fr, o, o.b) && o.a != o.b) ? 0 : to;
        fget(t, w, o.a, o.aoff);
        fop(w == 8 ? 0xF2 : 0xF3, k[o.cc & 3], t, o.b, o.boff);
        fput(t, w);
        break;
    }
    case OP_FSQRT:
        fop(w == 8 ? 0xF2 : 0xF3, 0x0F51, 0, o.a, o.aoff);
        fput(0, w);
        break;
    case OP_FCMP: {
        // ucomis sets CF for "unordered", so < and <= are tested as swapped > and >=.
        bool swap = o.cc == C_LT || o.cc == C_LE;
        if (swap) fget(0, w, o.b, o.boff); else fget(0, w, o.a, o.aoff);
        if (swap) fop(w == 8 ? 0x66 : 0, 0x0F2E, 0, o.a, o.aoff); else fop(w == 8 ? 0x66 : 0, 0x0F2E, 0, o.b, o.boff);
        if (o.cc == C_EQ) { e.setcc(0xB, RCX); e.setcc(0x4, RAX); e.rr(0, 0, 0x21, RCX, RAX); }
        else if (o.cc == C_NE) { e.setcc(0xA, RCX); e.setcc(0x5, RAX); e.rr(0, 0, 0x09, RCX, RAX); }
        else e.setcc((o.cc == C_LT || o.cc == C_GT) ? 0x7 : 0x3, RAX);
        put(RAX, 1);
        break;
    }
    case OP_I2F: {
        u32 p = o.cc == 8 ? 0xF2 : 0xF3;
        get_a(RAX, w, sg);
        if (w == 8 && !sg) {
            // Values with the top bit set: halve with a sticky low bit, convert, then double.
            e.rr(0, 1, 0x89, RAX, RCX); e.shi(5, 1, RCX, 1);
            e.rr(0, 1, 0x89, RAX, RDX); e.alui(4, 0, RDX, 1); e.rr(0, 1, 0x09, RDX, RCX);
            e.rr(0, 1, 0x85, RAX, RAX);
            e.rr(0, 1, 0x0F48, RAX, RCX);           // cmovs rax, rcx
            e.setcc(0x8, RDX);                      // dl = was negative
            e.b(p); e.b(0x48); e.b(0x0F); e.b(0x2A); e.b(0xC0); // cvtsi2ss/sd xmm0, rax
            e.b(0x84); e.b(0xD2);                   // test dl, dl
            e.b(0x74); e.b(0x04);                   // jz +4
            e.b(p); e.b(0x0F); e.b(0x58); e.b(0xC0); // adds xmm0, xmm0
        } else { e.b(p); e.b(0x48); e.b(0x0F); e.b(0x2A); e.b(0xC0); }
        fput(0, o.cc);
        break;
    }
    case OP_F2F:
        fop(w == 8 ? 0xF2 : 0xF3, 0x0F5A, 0, o.a, o.aoff); // cvtss2sd / cvtsd2ss
        fput(0, o.cc);
        break;
    case OP_F2I: {
        // Rust `as` semantics: saturate at the bounds, NaN becomes 0.
        u32 bits = o.cc * 8;
        u32 p = 0xF2;
        // Work in f64: exact for f32 inputs and for every power-of-two bound.
        if (w == 4) fop(0xF3, 0x0F5A, 0, o.a, o.aoff); else fget(0, 8, o.a, o.aoff);
        u32 hi_exp = sg ? bits - 1 : bits;               // upper bound 2^hi_exp, exclusive
        u64 himask = bits == 64 ? ~0ull : (1ull << bits) - 1;
        u64 maxv = sg ? himask >> 1 : himask, minv = sg ? (maxv + 1) : 0;
        // Convert first (possibly garbage), then override with cmov.
        if (bits == 64 && !sg) {
            e.movi(RCX, (i64)0x43E0000000000000ull);     // 2^63
            e.b(0x66); e.b(0x48); e.b(0x0F); e.b(0x6E); e.b(0xC9); // movq xmm1, rcx
            e.b(p); e.b(0x48); e.b(0x0F); e.b(0x2C); e.b(0xC0);    // cvttsd2si rax, xmm0
            e.b(0x0F); e.b(0x28); e.b(0xD0);                       // movaps xmm2, xmm0
            e.b(p); e.b(0x0F); e.b(0x5C); e.b(0xD1);               // subsd xmm2, xmm1
            e.b(p); e.b(0x48); e.b(0x0F); e.b(0x2C); e.b(0xD2);    // cvttsd2si rdx, xmm2
            e.b(0x48); e.b(0x0F); e.b(0xBA); e.b(0xFA); e.b(63);   // btc rdx, 63
            e.b(0x66); e.b(0x0F); e.b(0x2E); e.b(0xC1);            // ucomisd xmm0, xmm1
            e.rr(0, 1, 0x0F43, RAX, RDX);                          // cmovae rax, rdx
        } else { e.b(p); e.b(0x48); e.b(0x0F); e.b(0x2C); e.b(0xC0); }
        e.movi(RCX, (i64)((u64)(1023 + hi_exp) << 52));
        e.b(0x66); e.b(0x48); e.b(0x0F); e.b(0x6E); e.b(0xC9);     // movq xmm1, rcx (upper bound)
        e.movi(RCX, (i64)maxv);
        e.b(0x66); e.b(0x0F); e.b(0x2E); e.b(0xC1);                // ucomisd xmm0, xmm1
        e.rr(0, 1, 0x0F43, RAX, RCX);                              // cmovae: too large
        e.movi(RCX, sg ? (i64)((u64)(1023 + bits - 1) << 52 | 1ull << 63) : 0);
        e.b(0x66); e.b(0x48); e.b(0x0F); e.b(0x6E); e.b(0xC9);     // movq xmm1, rcx (lower bound)
        e.movi(RCX, (i64)minv);
        e.b(0x66); e.b(0x0F); e.b(0x2E); e.b(0xC8);                // ucomisd xmm1, xmm0
        e.rr(0, 1, 0x0F43, RAX, RCX);                              // cmovae: too small
        e.movi(RCX, 0);
        e.b(0x66); e.b(0x0F); e.b(0x2E); e.b(0xC0);                // ucomisd xmm0, xmm0
        e.rr(0, 1, 0x0F4A, RAX, RCX);                              // cmovp: NaN
        put(RAX, o.cc);
        break;
    }
    case OP_XCHG:
    case OP_XADD:
        e.ld(RAX, w, false, SB, SLOT(o.b, o.boff));
        e.ld(RCX, 8, false, SB, SLOT(o.a, o.aoff));
        if (o.op == OP_XADD) {
            e.b(0xF0);
            e.rm(w == 2 ? 0x66 : 0, w == 8, w == 1 ? 0x0FC0 : 0x0FC1, RAX, RCX, 0);
        } else e.rm(w == 2 ? 0x66 : 0, w == 8, w == 1 ? 0x86 : 0x87, RAX, RCX, 0);
        e.st(RAX, w, SB, SLOT(o.dst, o.doff));
        break;
    case OP_CAS:
        e.ld(RAX, w, false, SB, SLOT(o.b, o.boff));
        e.ld(RDX, w, false, SB, SLOT(o.c, (u32)o.imm));
        e.ld(RCX, 8, false, SB, SLOT(o.a, o.aoff));
        e.b(0xF0); e.rm(w == 2 ? 0x66 : 0, w == 8, w == 1 ? 0x0FB0 : 0x0FB1, RDX, RCX, 0);
        e.st(RAX, w, SB, SLOT(o.dst, o.doff));
        break;
    case OP_RMW: {
        // r8 = ptr, r9 = operand; loop: rax = old, r10 = new; cmpxchg
        e.ld(R8, 8, false, SB, SLOT(o.a, o.aoff));
        e.ld(R9, w, sg, SB, SLOT(o.b, o.boff));
        e.ld(R11, w, sg, R8, 0);
        u32 top = e.n;
        e.rr(0, 1, 0x89, R11, RAX);
        e.rr(0, 1, 0x89, R9, RCX);
        bin_regs(e, o.cc, w, sg);
        e.rr(0, 1, 0x89, RAX, R10);
        e.rr(0, 1, 0x89, R11, RAX);
        e.b(0xF0); e.rm(w == 2 ? 0x66 : 0, w == 8, w == 1 ? 0x0FB0 : 0x0FB1, R10, R8, 0, true);
        e.b(0x74);                       // je done, skipping the reload and back-edge
        Enc m{nullptr, 0, 0, 0, 0, 0, 0};
        m.ext(RAX, w, sg); m.rr(0, 1, 0x89, RAX, R11);
        e.b(m.n + 5);
        e.ext(RAX, w, sg); e.rr(0, 1, 0x89, RAX, R11);
        e.b(0xE9); e.d(top - (e.n + 4));
        e.st(R11, w, SB, SLOT(o.dst, o.doff));
        break;
    }
    case OP_VEC: {
        u64 v = (u64)o.imm;
#define BIT(k) ((u32)(v >> (k)) & 1)
        const u32 pfx = (v >> V_PFX) & 3, map = (v >> V_MAP) & 3, res = (v >> V_RES) & 7;
        const u32 aw = 1u << ((v >> V_AW) & 7), bw = 1u << ((v >> V_BW) & 7);
        const u32 ra = BIT(V_AGPR) ? (u32)RAX : 1u, rb = BIT(V_BGPR) ? (u32)RCX : 2u;
        if (BIT(V_AGPR)) get(RAX, aw, false, o.a, o.aoff);
        else vget(1, aw, o.a, o.aoff);
        if (!BIT(V_UNARY)) {
            if (BIT(V_BGPR)) get(RCX, bw, false, o.b, o.boff);
            else vget(2, bw, o.b, o.boff);
        }
        if (BIT(V_HASC)) vget(0, 16, o.c, 0);
        if (BIT(V_LENS)) { e.ld(RAX, 4, false, SB, SLOT(o.c, 0)); e.ld(RDX, 4, false, SB, SLOT(o.c, 4)); }
        const u32 reg = res == VR_GPR ? (u32)RAX : ra, rm = BIT(V_UNARY) ? ra : rb;
        const bool ymm = aw == 32 || w == 32;
        if (BIT(V_VEX)) {
            // Instructions without a separate destination have no vvvv operand.
            u32 vvvv = (BIT(V_UNARY) || res == VR_FLAGS) ? 0 : ra;
            e.b(0xC4); e.b(0xE0 | map);
            e.b((BIT(V_W) << 7) | ((~vvvv & 15) << 3) | (ymm ? 4 : 0) | pfx);
        } else {
            if (pfx) e.b(pfx == 1 ? 0x66 : pfx == 2 ? 0xF3 : 0xF2);
            if (BIT(V_W)) e.b(0x48);
            e.b(0x0F);
            if (map > 1) e.b(map == 2 ? 0x38 : 0x3A);
        }
        e.b(o.cc);
        e.b(0xC0 | (reg << 3) | rm);
        if (BIT(V_HASIMM)) e.b((u32)v & 0xff);
        if (res == VR_FLAGS) {
            e.setcc((v >> V_COND) & 15, RAX);
            e.ext(RAX, 1, false);
            put(RAX, w);
        } else if (res == VR_GPR) put(RAX, w);
        else if (res == VR_ECX) put(RCX, w);
        else vput(res == VR_XMM0 ? 0 : 1, w);
        if (ymm) { e.b(0xC5); e.b(0xF8); e.b(0x77); } // vzeroupper
#undef BIT
        break;
    }
    case OP_SAVE: {
        const i32 D = SLOT(o.dst, 0);
        for (u32 i = 0; i < 2; i++) {
            const u32 r = i ? (u32)RDI : (u32)RSI;
            if (o.cc) e.ld(r, 8, false, SB, D + 8 * i); else e.st(r, 8, SB, D + 8 * i);
        }
        for (u32 i = 6; i < 16; i++) e.rm(0, 0, o.cc ? 0x0F10 : 0x0F11, i, SB, D + 16 * (i - 5));
        break;
    }
    case OP_SETAL: e.b(0xB8); e.d(o.c); break;
    case OP_PAUSE: e.b(0xF3); e.b(0x90); break;
    case OP_FENCE: e.b(0x0F); e.b(0xAE); e.b(o.cc ? o.cc : 0xF0); break;
    default: break;
    }
#undef SLOT
}

// Makes the numbers in a record relative to the start of the batch instead of the unit's.
HD void rebase(Op& o, const Base& at) {
    switch (o.op) {
    case OP_FUNC: case OP_RET: case OP_FUNCLET: case OP_FUNCRET: o.c += at.func; return;
    case OP_THUNK: o.a += at.op; o.c += at.op; return;
    case OP_JMP: o.c += at.op; return;
    case OP_BRZ: case OP_BRNZ: case OP_BREQ: o.c += at.op; o.a += at.slot; return;
    case OP_TAIL: o.a += at.slot; o.b += at.func; return;
    case OP_LEA:
        if (!(o.f & F_STACK) || o.cc != 2) break;
        o.dst += at.slot; o.b += at.func;
        return;
    case OP_OVF: case OP_SELECT: case OP_CAS: o.c += at.slot; break;
    case OP_VEC: if (((u64)o.imm >> V_HASC | (u64)o.imm >> V_LENS) & 1) o.c += at.slot; break;
    }
    o.dst += at.slot;
    o.a += at.slot;
    if (o.op != OP_STORE || !(o.f & F_BIMM)) o.b += at.slot;
}

// Whether a reference allows its slot to live in a register: the register then always holds the
// whole value, so writes must set all of it.
HD bool fits(const Op& o, const Ref& r, const Local& l) {
    return r.plain && r.off == 0 && l.width && !(o.f & F_MEM) && (r.write ? r.w == l.width : r.w <= l.width);
}

// Loops: a jump backwards makes the records it spans count more. Adds +1 where a loop starts and -1
// after its end, so that a prefix sum gives the nesting depth of each record.
HD bool back_edge(const Op& o, u32 idx) {
    return (o.op == OP_JMP || o.op == OP_BRZ || o.op == OP_BRNZ || o.op == OP_BREQ) && o.c <= idx;
}
// A stretch of records that are all in some loop: overlapping and adjacent loops are one stretch.
struct Span { u32 not_first, last; };
HD u32 loop_weight(u32 depth) { return 1u << 3 * (depth > 3 ? 3 : depth); }

#ifdef __CUDACC__
#define ADD(p, v) atomicAdd(&(p), v)
#define OR(p, v) atomicOr(&(p), v)
#define MAX(p, v) atomicMax(&(p), v)
__device__ inline
#else
#define ADD(p, v) ((p) += (v))
#define OR(p, v) ((p) |= (v))
#define MAX(p, v) ((p) = (p) < (v) ? (v) : (p))
inline
#endif
// Adds reference r of record i to what is known about its slot.
void note_use(const Op& o, u32 i, const Ref& r, const Local* locals, u32 nl, u32 depth, const Span& loops, Use* uses) {
    Use& u = uses[r.slot];
    // Counts stay far below the flag, which is a separate step so that it cannot be added twice.
    ADD(u.count, 1u);
    ADD(u.weight, loop_weight(depth));
    if (!fits(o, r, locals[r.slot])) {
        OR(u.count, NOT_PLAIN);
        if (r.slot + 1 < nl && locals[r.slot + 1].glued) OR(uses[r.slot + 1].count, NOT_PLAIN); // may reach into it
    }
    // Variables may keep their value from one iteration to the next. Those of a statement do not,
    // and ones in statements that are loops themselves have no width.
    const bool around = depth && !locals[r.slot].scope;
    MAX(u.not_first, around ? loops.not_first : ~i);
    MAX(u.last, around ? loops.last : i);
}
#undef ADD
#undef OR
#undef MAX

// --- frame layout ---
// [outgoing args][lasting slots][slots of one statement][reserved or saved registers], then rbp.
// Offsets count from rbp, or from rsp if that is aligned in a way that hides the distance.

// Whether a slot would gain from a register.
HD bool wants_register(const Func* funcs, const Local* locals, const Use* uses, u32 s) {
    const Use& u = uses[s];
    if (funcs[locals[s].func].regs & REGS_CHOSEN) return locals[s].reg;
    if (!funcs[locals[s].func].regs || !locals[s].width || (u.count & NOT_PLAIN) || u.count < 2) return false;
    return !(u.count == 2 && u.last - ~u.not_first == 1); // one record passes it to the next
}

// Chooses among the n slots in `list`, all from one function. The most used ones win, and those that
// hold values at different times can share a register.
HD void pick_registers(Func& f, const Local* locals, const u32* list, u32 n, const Use* uses, u32* reg) {
    if (f.regs & REGS_CHOSEN) {
        for (u32 i = 0; i < n; i++) reg[list[i]] = locals[list[i]].reg;
        f.regs &= REGS_CHOSEN - 1;
        return;
    }
    enum { CANDIDATES = 64 };
    struct { u32 slot, weight, first, last, reg; } best[CANDIDATES];
    u32 count = 0, used = 0;
    const u32 limit = f.regs < MAX_REGS ? f.regs : (u32)MAX_REGS;
    for (u32 i = 0; i < n; i++) {
        const u32 weight = uses[list[i]].weight;
        if (count == CANDIDATES && best[count - 1].weight >= weight) continue;
        if (count < CANDIDATES) count++;
        u32 at = count - 1;
        for (; at > 0 && best[at - 1].weight < weight; at--) { best[at].slot = best[at - 1].slot; best[at].weight = best[at - 1].weight; }
        best[at].slot = list[i];
        best[at].weight = weight;
    }
    for (u32 i = 0; i < count; i++) {
        auto& b = best[i];
        b.first = ~uses[b.slot].not_first;
        b.last = uses[b.slot].last;
        u32 busy = 0;
        for (u32 k = 0; k < i; k++)
            if (b.first <= best[k].last && best[k].first <= b.last) busy |= 1u << best[k].reg;
        u32 g = 0;
        while (g < limit && (busy >> g & 1)) g++;
        // Another register must pay for saving and restoring it.
        if (g >= used && b.weight < 4) g = limit;
        b.reg = g < limit ? g : 31;
        if (g == limit) continue;
        if (g >= used) used = g + 1;
        reg[b.slot] = saved_reg(f.win, g);
    }
    f.regs = used;
}

// Whether a slot is the second part of a pair in memory.
HD bool is_rest(const Local* locals, const u32* reg, u32 s) { return locals[s].glued && !reg[s - 1]; }

// Bytes to set aside for a slot, always a multiple of 8. Enough to align it from there.
HD u32 slot_space(const Local* locals, const Use* uses, const u32* reg, u32 nl, u32 s) {
    if (reg[s] || is_rest(locals, reg, s)) return 0;
    u32 size = locals[s].size;
    bool used = uses[s].count;
    if (s + 1 < nl && locals[s + 1].glued && !reg[s + 1]) { size += locals[s + 1].size; used = used || uses[s + 1].count; }
    const u32 al = 1u << locals[s].log_align;
    return used ? ((size + 7) & ~7u) + (al > 8 ? al - 8 : 0) : 0;
}

// The arrays `lasting` and `temps` hold the space of all slots of either kind before each slot.
HD u32 lasting_size(const Func& f, const u32* lasting) { return lasting[f.local_start + f.local_count] - lasting[f.local_start]; }
HD u32 slots_start(const Func& f) { return (f.out_area + 15) & ~15u; }

// On entry, frame_size is the space for the slots of the largest statement.
HD void finish_frame(Func& f, const u32* lasting) {
    if (f.max_align < 16) f.max_align = 16;
    f.frame_size += slots_start(f) + lasting_size(f, lasting) + (f.regs ? (u32)SAVE_AREA : f.reserved);
    f.frame_size = (f.frame_size + f.max_align - 1) & ~(f.max_align - 1);
}

HD u32 slot_offset(const Func* funcs, const Local* locals, const u32* reg, const u32* lasting, const u32* temps, u32 s) {
    if (reg[s]) return reg[s];
    const u32 first = is_rest(locals, reg, s) ? s - 1 : s;
    const Local& l = locals[first];
    const Func& f = funcs[l.func];
    const u32 al = 1u << l.log_align;
    u32 o = slots_start(f) + (l.scope ? lasting_size(f, lasting) + temps[first] - temps[l.scope - 1] : lasting[first] - lasting[f.local_start]);
    o = (o + al - 1) & ~(al - 1);
    return o + (first == s ? 0 : l.size) - (f.max_align <= 16 ? f.frame_size : 0);
}
