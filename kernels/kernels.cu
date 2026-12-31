// GPU backend. Pipeline: frame layout (per function) -> record sizes (per record) -> prefix sums
// -> encode (per record). Offsets come from scans, so output does not depend on scheduling.
#include "codegen.h"

#define BLK 256u

extern "C" __global__ void k_frame(Func* funcs, const Local* locals, u32* off, u32 nfuncs) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i < nfuncs) layout_frame(funcs[i], locals, off);
}

extern "C" __global__ void k_size(const Op* ops, const Func* funcs, const u32* off, u32 n,
                                  u32* size, u32* rels) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    Enc e = {nullptr, 0, 0, 0, 0, 0};
    Frame fr = {off, funcs, nullptr};
    encode(e, ops[i], i, fr);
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

extern "C" __global__ void k_emit(const Op* ops, const Func* funcs, const u32* off, u32 n,
                                  const u32* op_off, const u32* rel_idx, u8* code, Reloc* relocs) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    Enc e = {code + op_off[i], 0, 0, 0, 0, 0};
    Frame fr = {off, funcs, op_off};
    encode(e, ops[i], i, fr);
    if (e.rel_cnt) { Reloc r = {op_off[i] + e.rel_off, e.rel_sym, e.rel_kind}; relocs[rel_idx[i]] = r; }
}
