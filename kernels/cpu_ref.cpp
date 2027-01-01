// CPU reference build of the GPU pipeline, for differential testing.
#include "codegen.h"

// depth has room for n + 1 values; uses and weight, which start as zeros, for one per local.
extern "C" void cpu_layout_and_size(const Op* ops, u32 n, Func* funcs, u32 nf, const Local* locals, u32 nl,
                                    u32* depth, u32* uses, u32* weight,
                                    u32* off, u32* op_off, u32* rel_idx, u32* code_len, u32* rel_len) {
    for (u32 i = 0; i < n; i++)
        if (back_edge(ops[i], i)) { depth[ops[i].c]++; depth[i + 1]--; }
    u32 d = 0;
    for (u32 i = 0; i < n; i++) {
        d += depth[i];
        Ref r;
        for (u32 k = 0; slot_ref(ops[i], k, r); k++) {
            if (r.slot >= nl) continue;
            uses[r.slot]++;
            weight[r.slot] += loop_weight(d);
            if (!fits(ops[i], r, locals[r.slot])) uses[r.slot] |= NOT_PLAIN;
        }
    }
    for (u32 i = 0; i < nf; i++) layout_frame(funcs[i], locals, uses, weight, off);
    u32 c = 0, r = 0;
    for (u32 i = 0; i < n; i++) {
        Enc e = {nullptr, 0, 0, 0, 0, 0};
        Frame fr = {off, funcs, nullptr, uses};
        encode(e, ops, n, i, fr);
        op_off[i] = c; rel_idx[i] = r;
        c += e.n; r += e.rel_cnt;
    }
    *code_len = c; *rel_len = r;
}

extern "C" void cpu_emit(const Op* ops, u32 n, const Func* funcs, const u32* uses, const u32* off, const u32* op_off,
                         const u32* rel_idx, u8* code, Reloc* relocs) {
    for (u32 i = 0; i < n; i++) {
        Enc e = {code + op_off[i], 0, 0, 0, 0, 0};
        Frame fr = {off, funcs, op_off, uses};
        encode(e, ops, n, i, fr);
        if (e.rel_cnt) { Reloc r = {op_off[i] + e.rel_off, e.rel_sym, e.rel_kind}; relocs[rel_idx[i]] = r; }
    }
}
