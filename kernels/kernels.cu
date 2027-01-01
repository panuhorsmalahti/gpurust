// GPU backend. Pipeline: loops and slot uses (per record) -> registers (per function) -> frame
// layout (per slot) -> record sizes (per record) -> prefix sums -> encode (per record). Counts are sums and offsets
// come from scans, so output does not depend on scheduling.
#include "codegen.h"

#define BLK 256u

// A batch of several units: bases has one entry per unit, plus the end.
template <class Key> __device__ u32 unit_of(const Base* bases, u32 units, u32 i, Key key) {
    u32 lo = 0, hi = units; // the last unit that starts at or before i, and is not empty
    while (hi - lo > 1) { u32 mid = (lo + hi) / 2; if (key(bases[mid]) <= i) lo = mid; else hi = mid; }
    return lo;
}

extern "C" __global__ void k_rebase_ops(Op* ops, u32 n, const Base* bases, u32 units) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i < n) rebase(ops[i], bases[unit_of(bases, units, i, [](const Base& b) { return b.op; })]);
}

extern "C" __global__ void k_rebase_locals(Local* locals, u32 n, const Base* bases, u32 units) {
    u32 s = blockIdx.x * blockDim.x + threadIdx.x;
    if (s >= n) return;
    const Base& at = bases[unit_of(bases, units, s, [](const Base& b) { return b.slot; })];
    locals[s].func += at.func;
    if (locals[s].scope) locals[s].scope += at.slot;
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

extern "C" __global__ void k_candidates(const Func* funcs, const Local* locals, const Use* uses, u32 nl, u32* flag) {
    u32 s = blockIdx.x * blockDim.x + threadIdx.x;
    if (s <= nl) flag[s] = s < nl && wants_register(funcs, locals, uses, s);
}

// at: the prefix sum of the flags.
extern "C" __global__ void k_list(const u32* at, u32 nl, u32* list) {
    u32 s = blockIdx.x * blockDim.x + threadIdx.x;
    if (s < nl && at[s + 1] != at[s]) list[at[s]] = s;
}

extern "C" __global__ void k_registers(Func* funcs, const Local* locals, const u32* at, const u32* list, const Use* uses, u32* reg, u32 nfuncs) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= nfuncs) return;
    const u32 first = at[funcs[i].local_start], end = at[funcs[i].local_start + funcs[i].local_count];
    pick_registers(funcs[i], locals, list + first, end - first, uses, reg);
}

extern "C" __global__ void k_space(const Local* locals, const Use* uses, const u32* reg, u32 nl, u32* lasting, u32* temps) {
    u32 s = blockIdx.x * blockDim.x + threadIdx.x;
    if (s > nl) return;
    const u32 space = s < nl ? slot_space(locals, uses, reg, nl, s) : 0;
    const bool temp = s < nl && locals[s].scope;
    lasting[s] = temp ? 0 : space;
    temps[s] = temp ? space : 0;
}

extern "C" __global__ void k_largest(Func* funcs, const Local* locals, const u32* temps, u32 nl) {
    u32 s = blockIdx.x * blockDim.x + threadIdx.x;
    if (s >= nl) return;
    const Local& l = locals[s];
    if (l.scope) atomicMax(&funcs[l.func].frame_size, temps[s + 1] - temps[l.scope - 1]);
    atomicMax(&funcs[l.func].max_align, 1u << l.log_align);
}

extern "C" __global__ void k_frame(Func* funcs, const u32* lasting, u32 nfuncs) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i < nfuncs) finish_frame(funcs[i], lasting);
}

extern "C" __global__ void k_offsets(const Func* funcs, const Local* locals, const u32* reg, const u32* lasting,
                                     const u32* temps, u32 nl, u32* off) {
    u32 s = blockIdx.x * blockDim.x + threadIdx.x;
    if (s < nl) off[s] = slot_offset(funcs, locals, reg, lasting, temps, s);
}

// Lanes of the GPU wait for each other when they do different things. So the threads of a block
// exchange their records, such that neighbours have ones with the same key.
#define GROUP 512u
struct Exchange { u32 count[128], record[GROUP]; };
__device__ u32 exchange(Exchange& x, u32 key) {
    const u32 t = threadIdx.x;
    if (t < 128) x.count[t] = 0;
    __syncthreads();
    u32 place = atomicAdd(&x.count[key], 1u); // in any order: which thread does what has no effect
    __syncthreads();
    for (u32 k = 0; k < key; k++) place += x.count[k];
    x.record[place] = t;
    __syncthreads();
    return blockIdx.x * GROUP + x.record[t];
}

// Encodes everything. Most results are final and fit in `bytes`, which has KEEP for each record.
#define KEEP 32u
extern "C" __global__ void k_size(const Op* ops, const Func* funcs, const Use* uses, const u32* off, u32 n,
                                  u32* size, u32* rels, u64* bytes) {
    __shared__ Exchange x;
    u32 i = blockIdx.x * GROUP + threadIdx.x;
    i = exchange(x, i < n ? (ops[i].op & 63) | (ops[i].f & F_BIMM ? 64 : 0) : 127);
    if (i >= n) return;
    u64 kept[KEEP / 8];
    Enc e = {(u8*)kept, KEEP, 0, 0, 0, 0, 0};
    Frame fr = {off, funcs, nullptr, uses};
    encode(e, ops, n, i, fr);
    size[i] = e.n;
    rels[i] = e.rel_cnt;
    for (u32 k = 0; k < KEEP / 8 && 8 * k < e.n; k++) bytes[i * (KEEP / 8) + k] = kept[k];
}

extern "C" __global__ void k_emit(const Op* ops, const Func* funcs, const Use* uses, const u32* off, u32 n,
                                  const u32* op_off, const u32* rel_idx, const u64* bytes, u32 code_len, u32 rel_len,
                                  u8* code, Reloc* relocs) {
    __shared__ Exchange x;
    u32 i = blockIdx.x * GROUP + threadIdx.x, again = 127;
    if (i < n) {
        const u32 len = (i + 1 < n ? op_off[i + 1] : code_len) - op_off[i];
        const bool rel = (i + 1 < n ? rel_idx[i + 1] : rel_len) != rel_idx[i];
        const u32 op = ops[i].op;
        const bool jump = op == OP_JMP || op == OP_BRZ || op == OP_BRNZ || op == OP_BREQ || op == OP_THUNK;
        if (len > KEEP || (len && (jump || rel))) again = op;
        else if (len) {
            u64 v = 0;
            for (u32 k = 0; k < len; k++, v >>= 8) {
                if (k % 8 == 0) v = bytes[i * (KEEP / 8) + k / 8];
                code[op_off[i] + k] = (u8)v;
            }
        }
    }
    i = exchange(x, again);
    if (threadIdx.x >= GROUP - x.count[127]) return;
    Enc e = {code + op_off[i], ~0u, 0, 0, 0, 0, 0};
    Frame fr = {off, funcs, op_off, uses};
    encode(e, ops, n, i, fr);
    if (e.rel_cnt) { Reloc r = {op_off[i] + e.rel_off, e.rel_sym, e.rel_kind}; relocs[rel_idx[i]] = r; }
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

extern "C" __global__ void k_scan_totals(u32* totals, u32 nblocks, u32* sum) {
    u32 acc = 0;
    for (u32 i = 0; i < nblocks; i++) { u32 v = totals[i]; totals[i] = acc; acc += v; }
    *sum = acc;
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
