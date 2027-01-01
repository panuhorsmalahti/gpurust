// x86-64 encoder for GMIR. Pure function of one record plus the frame layout, so the same code
// runs per-lane on the GPU and in a plain loop in the CPU reference build.
#pragma once
#include "gmir.h"

enum Reg { RAX, RCX, RDX, RBX, RSP, RBP, RSI, RDI, R8, R9, R10, R11, R12, R13, R14, R15 };

// With p == nullptr this only measures. Both passes therefore run identical logic.
struct Enc {
    u8* p; u32 n;
    u32 rel_off, rel_sym, rel_cnt, rel_kind;
    HD void b(u32 v) { if (p) p[n] = (u8)v; n++; }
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

HD void copy_bytes(Enc& e, u32 db, i32 dd, u32 sb, i32 sd, u32 n) {
    u32 i = 0;
    while (n - i >= 8) { e.ld(RAX, 8, false, sb, sd + i); e.st(RAX, 8, db, dd + i); i += 8; }
    for (u32 w = 4; w; w >>= 1)
        if ((n - i) & w) { e.ld(RAX, w, false, sb, sd + i); e.st(RAX, w, db, dd + i); i += w; }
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

// Registers that functions preserve for their callers, and that can therefore hold variables.
enum { MAX_REGS = 7, SAVE_AREA = 64 };
HD u32 saved_reg(bool win, u32 i) {
    if (win) return i == 0 ? RBX : i == 1 ? RSI : i == 2 ? RDI : R12 + (i - 3);
    return i == 0 ? (u32)RBX : R12 + (i - 1);
}

// off: where each slot is, relative to the base register; a positive value in a frame based on rbp
// is a register number instead. uses: number of references to each slot, or NOT_PLAIN.
struct Frame { const u32* off; const Func* funcs; const u32* op_off; const u32* uses; };
enum : u32 { NOT_PLAIN = 0x80000000u };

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
    case OP_LOAD: return i == 0 ? WITH(a, 8) : i == 1 && WITH(dst, o.c);
    case OP_STORE: return i == 0 ? WITH(a, 8) : i == 1 && WITH(b, o.c);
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
        if (i == 1) {
            if (o.op == OP_OVF) return MEMORY(dst);
            return WITH(dst, o.op == OP_CMP ? 1 : o.w);
        }
        return i == 2 && !(o.f & F_BIMM) && WITH(b, o.w);
    case OP_UN: return i == 0 ? WITH(a, o.w) : i == 1 && WITH(dst, o.cc >= U_CLZ && o.cc <= U_POPCNT && o.w <= 8 ? 4 : o.w);
    case OP_EXT: return i == 0 ? WITH(a, o.w) : i == 1 && WITH(dst, o.cc);
    case OP_SELECT: {
        const Ref c = {o.c, 0, 1, false, true};
        return i == 0 ? WITH(a, o.w) : i == 1 ? WITH(dst, o.w) : i == 2 ? WITH(b, o.w) : i == 3 && WITH(c, 1);
    }
    case OP_BRZ: case OP_BRNZ: case OP_BREQ: return i == 0 && WITH(a, o.w);
    case OP_ARG:
    case OP_RETSET: return i == 0 && ((o.f & F_FLOAT) ? MEMORY(a) : WITH(a, o.w));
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
        return slot_ref(o, 1, r) && r.plain;
    case OP_OVF: r.slot = o.dst; r.off = o.doff; r.w = o.w; return o.w <= 8;
    default: return false;
    }
}

// Whether a record can take its operand a (or b) from rax.
HD bool takes_result(const Op& o, bool second, Ref& r) {
    switch (o.op) {
    case OP_BIN: case OP_OVF: case OP_CMP: case OP_SELECT:
        return slot_ref(o, second ? 2 : 0, r) && r.plain;
    case OP_STORE: return slot_ref(o, second ? 1 : 0, r) && r.plain;
    case OP_COPY: case OP_LOAD: case OP_UN: case OP_EXT: case OP_BRZ: case OP_BRNZ: case OP_BREQ: case OP_ARG: case OP_RETSET:
    case OP_CALLP: case OP_TAIL: case OP_I2F:
        return !second && slot_ref(o, 0, r) && r.plain;
    default: return false;
    }
}

// Whether record i takes operand a (or b) straight from record i - 1, without reading the slot.
HD bool forwards(const Op* ops, u32 i, bool second) {
    Ref from, to;
    return i > 0 && !(ops[i].f & F_TARGET) && leaves_result(ops[i - 1], from) && takes_result(ops[i], second, to)
        && from.slot == to.slot && from.off == to.off && to.w <= from.w;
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

// Register that holds a slot, or 0.
HD u32 slot_reg(const Frame& fr, const Op& o, u32 s) {
    return !(o.f & (F_RSP | F_RBX)) && (i32)fr.off[s] > 0 ? fr.off[s] : 0;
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
    const bool fa = forwards(ops, idx, false), fb = !fa && forwards(ops, idx, true);
    // The result needs no slot if the next record takes it and nothing else refers to it.
    Ref out;
    const bool skip = leaves_result(o, out) && idx + 1 < n && (forwards(ops, idx + 1, false) || forwards(ops, idx + 1, true))
        && fr.uses[out.slot] == 2;
    // Loads a plain operand from a slot, or from the register that stands for it.
    auto get = [&](u32 r, u32 size, bool sx, u32 s, u32 at) {
        const u32 from = slot_reg(fr, o, s);
        if (!from) e.ld(r, size, sx, SB, (i32)(fr.off[s] + at));
        else if (size == 1) e.rr(0, sx, sx ? 0x0FBE : 0x0FB6, r, from, true);
        else if (size == 2) e.rr(0, sx, sx ? 0x0FBF : 0x0FB7, r, from);
        else if (size == 4) e.rr(0, sx, sx ? 0x63 : 0x8B, r, from);
        else e.rr(0, 1, 0x8B, r, from);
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
        const u32 to = slot_reg(fr, o, o.dst);
        if (to) e.rr(0, size == 8, 0x8B, to, r);
        else e.st(r, size, SB, (i32)(fr.off[o.dst] + o.doff));
    };
    // rax = a, rcx = b or the immediate
    auto get_both = [&]() {
        if (fb) { get_b(RCX, w, sg); get_a(RAX, w, sg); return; }
        get_a(RAX, w, sg);
        if (o.f & F_BIMM) e.movi(RCX, o.imm); else get_b(RCX, w, sg);
    };
    // Register with the pointer in a. Leaves rax alone unless the pointer comes from there.
    auto pointer = [&]() -> u32 {
        const u32 in = slot_reg(fr, o, o.a);
        if (in && !fa) return in;
        get_a(RCX, 8, false);
        return RCX;
    };
#define SLOT(s, off_) ((i32)(fr.off[s] + (off_)))
    switch (o.op) {
    case OP_FUNC: {
        const Func& f = fr.funcs[o.c];
        e.b(0x55);                       // push rbp
        e.rr(0, 1, 0x89, RSP, RBP);      // mov rbp, rsp
        // Each stack page must be touched in order, so that overflow always hits the guard page.
        if (f.frame_size >= 4096 && o.cc == 1) {
            e.rm(0, 1, 0x8D, R11, RSP, -(i32)(f.frame_size & ~4095u)); // lea r11, [rsp - pages]
            u32 top = e.n;
            e.alui(5, 1, RSP, 4096);
            e.b(0x48); e.b(0x83); e.b(0x0C); e.b(0x24); e.b(0); // or qword [rsp], 0
            e.rr(0, 1, 0x39, R11, RSP);
            e.b(0x75); e.b(top - (e.n + 1)); // jne top
            e.alui(5, 1, RSP, (i32)(f.frame_size & 4095));
        } else if (f.frame_size >= 4096) {
            e.b(0xB8); e.d(f.frame_size);
            e.b(0xE8); e.rel(REL_CALL, o.a, 0);
            e.rr(0, 1, 0x29, RAX, RSP);
        } else e.alui(5, 1, RSP, (i32)f.frame_size);
        if (f.max_align > 16) e.alui(4, 1, RSP, -(i32)f.max_align);
        for (u32 i = 0; i < f.regs; i++) e.st(saved_reg(f.win, i), 8, RBP, -8 * (i32)(i + 1));
        break;
    }
    case OP_RET:
        leave_frame(e, fr.funcs[o.c]);
        e.b(0xC3);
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
        e.movi(RAX, o.imm);
        put(RAX, w);
        break;
    case OP_COPY:
        if (one_reg(o.c)) { get_a(RAX, o.c, false); put(RAX, o.c); }
        else copy_bytes(e, SB, SLOT(o.dst, o.doff), SB, SLOT(o.a, o.aoff), o.c);
        break;
    case OP_LOAD:
        if (one_reg(o.c)) { e.ld(RAX, o.c, false, pointer(), (i32)o.imm); put(RAX, o.c); }
        else copy_bytes(e, SB, SLOT(o.dst, o.doff), pointer(), (i32)o.imm, o.c);
        break;
    case OP_STORE:
        if (one_reg(o.c)) {
            const u32 p = pointer(), in = slot_reg(fr, o, o.b);
            if (!in && !fb) get_b(RAX, o.c, false);
            e.st(in && !fb ? in : RAX, o.c, p, (i32)o.imm);
        } else copy_bytes(e, pointer(), (i32)o.imm, SB, SLOT(o.b, o.boff), o.c);
        break;
    case OP_LEA:
        if (o.f & F_STACK) e.rm(0, 1, 0x8D, RAX, o.cc ? RSP : RBP, (i32)o.c);
        else e.rm(0, 1, 0x8D, RAX, SB, SLOT(o.a, o.aoff));
        put(RAX, 8);
        break;
    case OP_SYMADDR:
        if (o.cc == S_DIRECT) { e.b(0x48); e.b(0x8D); e.b(0x05); e.rel(REL_PC, o.c, (i32)o.imm); } // lea rax, [rip+sym]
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
        get_both();
        bin_regs(e, o.cc, w, sg);
        put(RAX, w);
        break;
    case OP_OVF:
        if (w == 16) {
            bin128(e, o, SLOT(o.dst, o.doff), SLOT(o.a, o.aoff), SLOT(o.b, o.boff));
            e.st(RCX, 1, SB, SLOT(o.dst, o.c));
            break;
        }
        get_both();
        if (w == 8) {
            if (o.cc == B_MUL && !sg) { e.rr(0, 1, 0xF7, 4, RCX); e.setcc(0x0, RCX); }
            else { bin_regs(e, o.cc, w, sg); e.setcc((sg || o.cc == B_MUL) ? 0x0 : 0x2, RCX); }
        } else {
            // The exact result fits in 64 bits: overflow iff it differs from its own truncation.
            bin_regs(e, o.cc, w, sg);
            e.rr(0, 1, 0x89, RAX, RDX);
            e.ext(RDX, w, sg);
            e.rr(0, 1, 0x39, RDX, RAX);
            e.setcc(0x5, RCX);
        }
        e.st(RAX, w, SB, SLOT(o.dst, o.doff));
        e.st(RCX, 1, SB, SLOT(o.dst, o.c));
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
        } else {
            get_both();
            e.rr(0, 1, 0x39, RCX, RAX);
        }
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
        get_a(RAX, w >= 8 ? 8 : w, sg);
        put(RAX, o.cc >= 8 ? 8 : o.cc);
        if (o.cc == 16) {
            if (w == 16) e.ld(RAX, 8, false, SB, SLOT(o.a, o.aoff + 8));
            else if (sg) e.shi(7, 1, RAX, 63);
            else e.movi(RAX, 0);
            e.st(RAX, 8, SB, SLOT(o.dst, o.doff + 8));
        }
        break;
    case OP_SELECT:
        for (u32 i = 0; i < w; i += 8) {
            u32 ww = w > 8 ? 8 : w;
            if (w > 8) {
                e.ld(RAX, 8, false, SB, SLOT(o.a, o.aoff + i));
                e.ld(RCX, 8, false, SB, SLOT(o.b, o.boff + i));
            } else {
                if (fb) get_b(RCX, ww, false);
                get_a(RAX, ww, false);
                if (!fb) get_b(RCX, ww, false);
            }
            get(RDX, 1, false, o.c, 0);
            e.rr(0, 0, 0x85, RDX, RDX);
            e.rr(0, 1, 0x0F44, RAX, RCX);
            if (w > 8) e.st(RAX, 8, SB, SLOT(o.dst, o.doff + i)); else put(RAX, ww);
        }
        break;
    case OP_JMP:
        e.b(0xE9); e.d(fr.op_off ? fr.op_off[o.c] - fr.op_off[idx] - (e.n + 4) : 0);
        break;
    case OP_BRZ:
    case OP_BRNZ:
    case OP_BREQ: {
        get_a(RAX, w >= 8 ? 8 : w, false);
        if (o.op == OP_BREQ) { e.movi(RCX, o.imm); e.rr(0, 1, 0x39, RCX, RAX); }
        else e.rr(0, 1, 0x85, RAX, RAX);
        i32 t = fr.op_off ? (i32)(fr.op_off[o.c] - fr.op_off[idx] - (e.n + 6)) : 0;
        e.jcc(o.op == OP_BRNZ ? 5 : 4, t);
        break;
    }
    case OP_ARG: {
        i32 A = SLOT(o.a, o.aoff);
        if (o.f & F_STACK) {
            if (w <= 8) { get_a(RAX, w, sg); e.st(RAX, 8, o.cc ? RBP : RSP, (i32)o.c); }
            else for (u32 i = 0; i < w; i += 8) { e.ld(RAX, 8, sg, SB, A + i); e.st(RAX, 8, o.cc ? RBP : RSP, (i32)(o.c + i)); }
        } else if (o.f & F_FLOAT) {
            if (w == 16) e.rm(0, 0, 0x0F10, o.cc, SB, A); else e.sse(w, 0x0F10, o.cc, SB, A);
        } else get_a(o.cc, w, sg);
        break;
    }
    case OP_CALL: e.b(0xE8); e.rel(REL_CALL, o.c, 0); break;
    case OP_TAIL:
        if (o.cc) get_a(RAX, 8, false);
        leave_frame(e, fr.funcs[o.b]);
        if (o.cc) { e.b(0xFF); e.b(0xE0); } else { e.b(0xE9); e.rel(REL_CALL, o.c, 0); }
        break;
    case OP_CALLP: {
        const u32 in = fa ? (u32)RAX : slot_reg(fr, o, o.a);
        if (fa || in) e.rr(0, 0, 0xFF, 2, in); else e.rm(0, 0, 0xFF, 2, SB, SLOT(o.a, o.aoff));
        break;
    }
    case OP_RETGET:
        if (w == 16) e.rm(0, 0, 0x0F11, o.cc, SB, SLOT(o.dst, o.doff)); // movups
        else if (o.f & F_FLOAT) e.fst(w, o.cc, SB, SLOT(o.dst, o.doff));
        else put(o.cc ? RDX : RAX, w);
        break;
    case OP_RETSET:
        if (w == 16) e.rm(0, 0, 0x0F10, o.cc, SB, SLOT(o.a, o.aoff));
        else if (o.f & F_FLOAT) e.sse(w, 0x0F10, o.cc, SB, SLOT(o.a, o.aoff));
        else get_a(o.cc ? RDX : RAX, w, sg);
        break;
    case OP_PARAM: {
        i32 D = SLOT(o.dst, o.doff);
        if (o.f & F_STACK) {
            if (w <= 8) { e.ld(RAX, w, false, RBP, (i32)o.c); put(RAX, w); }
            else for (u32 i = 0; i < w; i += 8) { e.ld(RAX, 8, false, RBP, (i32)(o.c + i)); e.st(RAX, 8, SB, D + i); }
        } else if (o.f & F_FLOAT) {
            if (w == 16) e.rm(0, 0, 0x0F11, o.cc, SB, D); else e.fst(w, o.cc, SB, D);
        } else put(o.cc, w);
        break;
    }
    case OP_TRAP:
        if (o.cc == 1) { e.b(0xCD); e.b(0x29); } // __fastfail, code in ecx
        else { e.b(0x0F); e.b(0x0B); }
        break;
    case OP_FBIN: {
        const u32 k[4] = {0x0F58, 0x0F5C, 0x0F59, 0x0F5E};
        e.sse(w, 0x0F10, 0, SB, SLOT(o.a, o.aoff));
        e.sse(w, k[o.cc & 3], 0, SB, SLOT(o.b, o.boff));
        e.sse(w, 0x0F11, 0, SB, SLOT(o.dst, o.doff));
        break;
    }
    case OP_FSQRT:
        e.sse(w, 0x0F51, 0, SB, SLOT(o.a, o.aoff));
        e.sse(w, 0x0F11, 0, SB, SLOT(o.dst, o.doff));
        break;
    case OP_FCMP: {
        // ucomis sets CF for "unordered", so < and <= are tested as swapped > and >=.
        bool swap = o.cc == C_LT || o.cc == C_LE;
        i32 A = SLOT(o.a, o.aoff), B = SLOT(o.b, o.boff);
        e.sse(w, 0x0F10, 0, SB, swap ? B : A);
        e.rm(w == 8 ? 0x66 : 0, 0, 0x0F2E, 0, SB, swap ? A : B);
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
        e.sse(o.cc, 0x0F11, 0, SB, SLOT(o.dst, o.doff));
        break;
    }
    case OP_F2F:
        e.sse(w, 0x0F5A, 0, SB, SLOT(o.a, o.aoff)); // cvtss2sd / cvtsd2ss
        e.sse(o.cc, 0x0F11, 0, SB, SLOT(o.dst, o.doff));
        break;
    case OP_F2I: {
        // Rust `as` semantics: saturate at the bounds, NaN becomes 0.
        u32 bits = o.cc * 8;
        i32 A = SLOT(o.a, o.aoff);
        u32 p = 0xF2;
        // Work in f64: exact for f32 inputs and for every power-of-two bound.
        if (w == 4) e.rm(0xF3, 0, 0x0F5A, 0, SB, A); else e.rm(0xF2, 0, 0x0F10, 0, SB, A);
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
        Enc m{nullptr, 0, 0, 0, 0, 0};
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
        if (BIT(V_AGPR)) e.ld(RAX, aw, false, SB, SLOT(o.a, o.aoff));
        else e.vmov(aw, 0x0F10, 1, SB, SLOT(o.a, o.aoff));
        if (!BIT(V_UNARY)) {
            if (BIT(V_BGPR)) e.ld(RCX, bw, false, SB, SLOT(o.b, o.boff));
            else e.vmov(bw, 0x0F10, 2, SB, SLOT(o.b, o.boff));
        }
        if (BIT(V_HASC)) e.vmov(16, 0x0F10, 0, SB, SLOT(o.c, 0));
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
        const i32 D = SLOT(o.dst, o.doff);
        if (res == VR_FLAGS) {
            e.setcc((v >> V_COND) & 15, RAX);
            e.ext(RAX, 1, false);
            e.st(RAX, w, SB, D);
        } else if (res == VR_GPR) e.st(RAX, w, SB, D);
        else if (res == VR_ECX) e.st(RCX, w, SB, D);
        else e.vmov(w, 0x0F11, res == VR_XMM0 ? 0 : 1, SB, D);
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

// Whether a reference allows its slot to live in a register: the register then always holds the
// whole value, so writes must set all of it.
HD bool fits(const Op& o, const Ref& r, const Local& l) {
    return r.plain && r.off == 0 && !(o.f & F_MEM) && (r.write ? r.w == l.size : r.w <= l.size);
}

// Loops: a jump backwards makes the records it spans count more. Adds +1 where a loop starts and -1
// after its end, so that a prefix sum gives the nesting depth of each record.
HD bool back_edge(const Op& o, u32 idx) {
    return (o.op == OP_JMP || o.op == OP_BRZ || o.op == OP_BRNZ || o.op == OP_BREQ) && o.c <= idx;
}
HD u32 loop_weight(u32 depth) { return 1u << 3 * (depth > 3 ? 3 : depth); }

// Assigns registers and stack offsets to one function's slots.
// Layout: [outgoing args][lasting slots][slots of one statement][reserved or saved registers], then
// rbp. Offsets count from rbp, or from rsp if that is aligned in a way that hides the distance.
// weight: references to each slot, counting those in loops more.
HD void layout_frame(Func& f, const Local* locals, const u32* uses, const u32* weight, u32* off) {
    // The most used variables go to registers, if they pay for saving and restoring those.
    u32 best[MAX_REGS], count = 0;
    const u32 limit = f.regs < MAX_REGS ? f.regs : (u32)MAX_REGS;
    for (u32 s = f.local_start; limit && s < f.local_start + f.local_count; s++) {
        const u32 v = weight[s];
        if (locals[s].scope || (uses[s] & NOT_PLAIN) || !one_reg(locals[s].size) || v < 4) continue;
        u32 at = count;
        while (at > 0 && weight[best[at - 1]] < v) at--;
        if (at == limit) continue;
        if (count < limit) count++;
        for (u32 i = count - 1; i > at; i--) best[i] = best[i - 1];
        best[at] = s;
    }
    f.regs = count;

    u32 ma = 16, base = f.out_area, top = base;
    for (u32 lasting = 1; lasting != 2; lasting = lasting ? 0 : 2) {
        u32 o = base, scope = 0;
        for (u32 s = f.local_start; s < f.local_start + f.local_count; s++) {
            const Local& l = locals[s];
            if (!l.scope != lasting) continue;
            if (l.scope != scope) { scope = l.scope; o = base; }
            bool reg = false;
            for (u32 i = 0; i < count; i++) reg = reg || best[i] == s;
            if (reg) continue;
            const u32 al = l.align ? l.align : 1;
            if (al > ma) ma = al;
            o = (o + al - 1) & ~(al - 1);
            off[s] = o;
            o += l.size;
            if (o > top) top = o;
        }
        if (lasting) base = top;
    }
    const u32 reserved = count ? (u32)SAVE_AREA : f.reserved;
    f.max_align = ma;
    f.frame_size = (top + reserved + ma - 1) & ~(ma - 1);
    if (ma <= 16)
        for (u32 s = f.local_start; s < f.local_start + f.local_count; s++) off[s] -= f.frame_size;
    for (u32 i = 0; i < count; i++) off[best[i]] = saved_reg(f.win, i);
}
