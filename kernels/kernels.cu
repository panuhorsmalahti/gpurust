// GPU backend. Pipeline: loops and slot uses (per record) -> registers and frame layout (per function)
// -> record sizes (per record) -> prefix sums -> encode (per record). Counts are sums and offsets
// come from scans, so output does not depend on scheduling.
#include "codegen.h"

#define BLK 256u

extern "C" __global__ void k_zero(u32* v, u32 n) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i < n) v[i] = 0;
}

// The prefix sum that follows is exclusive, so everything lands one place later than in the CPU
// build: depth has n + 1 values, and record i finds its depth at i + 1.
extern "C" __global__ void k_loops(const Op* ops, u32 n, u32* depth) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i < n && back_edge(ops[i], i)) {
        atomicAdd(depth + ops[i].c, 1u);
        atomicAdd(depth + i + 1, ~0u);
    }
}

// Stretches of loops: run gets a 1 where one starts, whose prefix sum then numbers them.
extern "C" __global__ void k_runs(const u32* depth, u32 n, u32* run) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i < n) run[i] = depth[i + 1] && !depth[i];
}

extern "C" __global__ void k_spans(const u32* depth, const u32* run, u32 n, Span* spans) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n || !depth[i + 1]) return;
    Span& s = spans[run[i + 1] - 1];
    if (!depth[i]) s.not_first = ~i;
    if (i + 1 == n || !depth[i + 2]) s.last = i;
}

extern "C" __global__ void k_uses(const Op* ops, u32 n, const Local* locals, u32 nl, const u32* depth, const u32* run,
                                  const Span* spans, Use* uses) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    Ref r;
    for (u32 k = 0; slot_ref(ops[i], k, r); k++)
        if (r.slot < nl) note_use(ops[i], i, r, locals, nl, depth[i + 1], spans[run[i + 1] ? run[i + 1] - 1 : 0], uses);
}

extern "C" __global__ void k_frame(Func* funcs, const Local* locals, const Use* uses, u32* off, u32 nfuncs) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i < nfuncs) layout_frame(funcs[i], locals, uses, off);
}

extern "C" __global__ void k_size(const Op* ops, const Func* funcs, const Use* uses, const u32* off, u32 n,
                                  u32* size, u32* rels) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    Enc e = {nullptr, 0, 0, 0, 0, 0};
    Frame fr = {off, funcs, nullptr, uses};
    encode(e, ops, n, i, fr);
    size[i] = e.n;
    rels[i] = e.rel_cnt;
}

// Exclusive scan in three steps: per-block totals, scan of totals, per-block scan.
extern "C" __global__ void k_scan_reduce(const u32* v, u32 n, u32* totals) {
    __shared__ u32 s[BLK];
    u32 t = threadIdx.x, i = blockIdx.x * BLK + t;
    s[t] = i < n ? v[i] : 0;
    __syncthreads();
    for (u32 h = BLK / 2; h; h >>= 1) {
        if (t < h) s[t] += s[t + h];
        __syncthreads();
    }
    if (t == 0) totals[blockIdx.x] = s[0];
}

extern "C" __global__ void k_scan_totals(u32* totals, u32 nblocks) {
    u32 acc = 0;
    for (u32 i = 0; i < nblocks; i++) { u32 v = totals[i]; totals[i] = acc; acc += v; }
    totals[nblocks] = acc;
}

extern "C" __global__ void k_scan_apply(u32* v, u32 n, const u32* totals) {
    __shared__ u32 s[2][BLK];
    u32 t = threadIdx.x, i = blockIdx.x * BLK + t;
    s[0][t] = (t && i - 1 < n) ? v[i - 1] : 0;
    __syncthreads();
    u32 cur = 0;
    for (u32 h = 1; h < BLK; h <<= 1) {
        s[cur ^ 1][t] = s[cur][t] + (t >= h ? s[cur][t - h] : 0);
        cur ^= 1;
        __syncthreads();
    }
    if (i < n) v[i] = s[cur][t] + totals[blockIdx.x];
}

extern "C" __global__ void k_emit(const Op* ops, const Func* funcs, const Use* uses, const u32* off, u32 n,
                                  const u32* op_off, const u32* rel_idx, u8* code, Reloc* relocs) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    Enc e = {code + op_off[i], 0, 0, 0, 0, 0};
    Frame fr = {off, funcs, op_off, uses};
    encode(e, ops, n, i, fr);
    if (e.rel_cnt) { Reloc r = {op_off[i] + e.rel_off, e.rel_sym, e.rel_kind}; relocs[rel_idx[i]] = r; }
}
