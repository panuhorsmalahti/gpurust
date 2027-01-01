// CPU reference build of the GPU pipeline, for differential testing.
#include "codegen.h"
#include <vector>

// depth, run and spans have room for n + 1 values, and uses for one per local. All start as zeros.
extern "C" void cpu_layout_and_size(const Op* ops, u32 n, Func* funcs, u32 nf, const Local* locals, u32 nl,
                                    u32* depth, u32* run, Span* spans, Use* uses,
                                    u32* off, u32* op_off, u32* rel_idx, u32* code_len, u32* rel_len) {
    for (u32 i = 0; i < n; i++)
        if (back_edge(ops[i], i)) { depth[ops[i].c]++; depth[i + 1]--; }
    for (u32 i = 1; i < n; i++) depth[i] += depth[i - 1];
    for (u32 i = 0, runs = 0; i < n; i++) {
        if (depth[i] && (i == 0 || !depth[i - 1])) { spans[runs].not_first = ~i; runs++; }
        run[i] = runs ? runs - 1 : 0;
        if (depth[i]) spans[run[i]].last = i;
    }
    for (u32 i = 0; i < n; i++) {
        Ref r;
        for (u32 k = 0; slot_ref(ops[i], k, r); k++)
            if (r.slot < nl) note_use(ops[i], i, r, locals, nl, depth[i], spans[run[i]], uses);
    }
    std::vector<u32> list, reg(nl), lasting(nl + 1), temps(nl + 1);
    for (u32 i = 0; i < nf; i++) {
        list.clear();
        for (u32 s = funcs[i].local_start; s < funcs[i].local_start + funcs[i].local_count; s++)
            if (wants_register(funcs, locals, uses, s)) list.push_back(s);
        pick_registers(funcs[i], locals, list.data(), (u32)list.size(), uses, reg.data());
    }
    for (u32 s = 0; s < nl; s++) {
        const Local& l = locals[s];
        Func& f = funcs[l.func];
        const u32 space = slot_space(locals, uses, reg.data(), nl, s);
        lasting[s + 1] = lasting[s] + (l.scope ? 0 : space);
        temps[s + 1] = temps[s] + (l.scope ? space : 0);
        if (l.scope && f.frame_size < temps[s + 1] - temps[l.scope - 1]) f.frame_size = temps[s + 1] - temps[l.scope - 1];
        if (f.max_align < 1u << l.log_align) f.max_align = 1u << l.log_align;
    }
    for (u32 i = 0; i < nf; i++) finish_frame(funcs[i], lasting.data());
    for (u32 s = 0; s < nl; s++) off[s] = slot_offset(funcs, locals, reg.data(), lasting.data(), temps.data(), s);
    u32 c = 0, r = 0;
    for (u32 i = 0; i < n; i++) {
        Enc e = {nullptr, 0, 0, 0, 0, 0, 0};
        Frame fr = {off, funcs, nullptr, uses};
        encode(e, ops, n, i, fr);
        op_off[i] = c; rel_idx[i] = r;
        c += e.n; r += e.rel_cnt;
    }
    *code_len = c; *rel_len = r;
}

extern "C" void cpu_emit(const Op* ops, u32 n, const Func* funcs, const Use* uses, const u32* off, const u32* op_off,
                         const u32* rel_idx, u8* code, Reloc* relocs) {
    for (u32 i = 0; i < n; i++) {
        Enc e = {code + op_off[i], ~0u, 0, 0, 0, 0, 0};
        Frame fr = {off, funcs, op_off, uses};
        encode(e, ops, n, i, fr);
        if (e.rel_cnt) { Reloc r = {op_off[i] + e.rel_off, e.rel_sym, e.rel_kind}; relocs[rel_idx[i]] = r; }
    }
}
