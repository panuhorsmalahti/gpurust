// Expands macro calls on the GPU, one thread for each. The code is in macros.h, which the CPU uses as well.
#include "macros.h"
#include "scan.h"

static __device__ inline u32 self() { return blockIdx.x * blockDim.x + threadIdx.x; }

extern "C" __global__ void x_sizes(const Word* words, u32 n, u32* at) { const u32 i = self(); if (i < n) at[i] = desugared(words[i].code); }
extern "C" __global__ void x_desugar(const Word* words, u32 n, const u32* at, Word* out) { const u32 i = self(); if (i < n) desugar(words, at, i, out); }

// Runs twice: to count, where `out` is null, and to write. marks: those of each call, which get numbers from first_mark
// found_at: where the list of each call starts
extern "C" __global__ void x_expand(const u8* s, const Word* words, u32 n, const Call* calls, u32 count, Found* found, const u32* found_at,
                                    u32* out_at, u32* outcome, Word* out, u32 first_mark, Mark* marks) {
    const u32 k = self();
    if (k >= count || (out && out_at[k] == out_at[k + 1])) return;
    Expander x;
    x.w = words; x.n = n; x.s = s;
    x.found = found + found_at[k]; x.room = found_at[k + 1] - found_at[k];
    x.base = 0;
    x.first_mark = first_mark + (marks ? k * MARKS : 0);
    x.out = out ? out + out_at[k] : nullptr;
    const Outcome o = x.run(calls[k]);
    if (!out) { outcome[k] = o; out_at[k] = o == X_GOOD ? x.out_count : 0; }
    else if (marks) for (u32 m = 0; m < MARKS; m++) marks[k * MARKS + m] = x.mark(m);
}

// --- rounds ---
extern "C" __global__ void r_steps(const u8* s, const Word* w, u32 n, u32* depth) {
    const u32 i = self();
    if (i >= n) return;
    Rounds r; r.w = w; r.n = n; r.s = s;
    depth[i] = r.step(i);
}
// depth: the sum of the steps before each word
extern "C" __global__ void r_definitions(const u8* s, const Word* w, u32 n, const u32* depth, u32* is) {
    const u32 i = self();
    if (i >= n) return;
    Rounds r; r.w = w; r.n = n; r.s = s;
    is[i] = !depth[i] && r.definition(i);
}
// at: the sum of what the one before wrote
extern "C" __global__ void r_macros(const u8* s, const Word* w, u32 n, const u32* at, Macro* out) {
    const u32 i = self();
    if (i >= n || at[i] == at[i + 1]) return;
    Rounds r; r.w = w; r.n = n; r.s = s;
    out[at[i]] = r.macro(i);
}
extern "C" __global__ void r_find(const u8* s, const Word* w, u32 n, const u32* depth, u32 from, const Crate* crates, u32 crate_count, const Macro* macros, u32 count,
                                  const u32* known, u32* rules, u32* is) {
    const u32 i = self();
    if (i >= n) return;
    Rounds r; r.w = w; r.n = n; r.s = s; r.crates = crates; r.crate_count = crate_count;
    const u32 k = !depth[i] && i >= from ? r.call(i) : NONE;
    rules[i] = k == NONE ? NONE : known ? known[i] : r.find(i, k, macros, count);
    is[i] = rules[i] != NONE;
}
extern "C" __global__ void r_calls(const Word* w, const u32* rules, u32 n, const u32* at, const Crate* crates, u32 crate_count, Call* calls) {
    const u32 i = self();
    if (i >= n || at[i] == at[i + 1]) return;
    Rounds r; r.w = w; r.n = n; r.s = nullptr; r.crates = crates; r.crate_count = crate_count;
    calls[at[i]] = {rules[i], r.call(i) + 2, crates[r.crate_of(rules[i])].edition, i};
}
extern "C" __global__ void r_rooms(const Word* w, const Call* calls, u32 count, u32* room) {
    const u32 k = self();
    if (k < count) room[k] = found_room(w[calls[k].args].partner - calls[k].args);
}
// How many words there will be in place of each. covered has zeros, and is then what calls cover, as steps.
extern "C" __global__ void r_cover(const Word* w, const Call* calls, u32 count, const u32* outcome, u32* covered) {
    const u32 k = self();
    if (k >= count || outcome[k] != X_GOOD) return;
    atomicAdd(&covered[calls[k].start], 1u);
    atomicAdd(&covered[w[calls[k].args].partner + 1], ~0u);
}
extern "C" __global__ void r_plain(const u32* covered, u32 n, u32* size) { const u32 i = self(); if (i < n) size[i] = !covered[i + 1]; }
extern "C" __global__ void r_sizes(const Call* calls, u32 count, const u32* outcome, const u32* result_at, u32* size) {
    const u32 k = self();
    if (k < count && outcome[k] == X_GOOD) size[calls[k].start] = result_at[k + 1] - result_at[k] + 2;
}
extern "C" __global__ void r_copy(const Word* w, u32 n, const u32* covered, const u32* at, Word* out) {
    const u32 i = self();
    if (i >= n || covered[i + 1]) return;
    Word x = w[i];
    if (x.partner != NONE) x.partner = at[x.partner];
    out[at[i]] = x;
}
// Puts the results, whose partners are numbers within them, in their places.
extern "C" __global__ void r_place(const Word* w, const Call* calls, u32 count, const u32* outcome, const u32* result_at, const u32* at, Word* out) {
    const u32 k = self();
    if (k >= count) return;
    const u32 i = calls[k].start;
    if (outcome[k] != X_GOOD) { out[at[calls[k].args - 1]].code = W_LEFT; return; }
    const u32 here = at[i], size = result_at[k + 1] - result_at[k], a = w[i].start, b = w[w[calls[k].args].partner].end;
    out[here] = {a, a, G_RESULT, here + size + 1};
    out[here + size + 1] = {b, b, G_RESULT + 1, here};
}
// owner: for every word of the results, which call it belongs to
extern "C" __global__ void r_owner(const u32* result_at, u32 count, u32 total, u32* owner) {
    const u32 j = self();
    if (j >= total) return;
    u32 lo = 0, hi = count; // the last call that starts at or before j
    while (hi - lo > 1) { const u32 m = (lo + hi) / 2; if (result_at[m] <= j) lo = m; else hi = m; }
    owner[j] = lo;
}
extern "C" __global__ void r_results(const Word* results, const u32* owner, u32 total, const Call* calls, const u32* result_at, const u32* at, Word* out) {
    const u32 j = self();
    if (j >= total) return;
    const u32 k = owner[j], here = at[calls[k].start] + 1;
    Word x = results[j];
    if (x.partner != NONE) x.partner += here;
    out[here + j - result_at[k]] = x;
}

// --- conditional compilation ---
// covered: zeros, and then what is removed, as steps
extern "C" __global__ void c_cover(const u8* s, const Word* w, u32 n, const u32* depth, u32 from, const u8* set, u32 set_size, u32* covered, u32* left) {
    const u32 i = self();
    if (i >= n || i < from || depth[i] || w[i].code != '#') return;
    Conditions c;
    c.w = w; c.n = n; c.s = s; c.set = set; c.set_size = set_size;
    c.p.w = w; c.p.n = n; c.p.s = s; c.p.nodes = nullptr; c.p.groups = nullptr;
    u32 a, b, e;
    if (c.removes(i, a, b, e)) {
        atomicAdd(&covered[a], 1u); atomicAdd(&covered[b], ~0u);
        if (e != NONE) { atomicAdd(&covered[e], 1u); atomicAdd(&covered[e + 1], ~0u); }
    }
    else if (c.left) atomicAdd(left, 1u);
}
