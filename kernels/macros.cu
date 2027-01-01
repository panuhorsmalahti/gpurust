// Expands macro calls on the GPU, one thread for each. The code is in macros.h, which the CPU uses as well.
#include "macros.h"
#include "scan.h"

static __device__ inline u32 self() { return blockIdx.x * blockDim.x + threadIdx.x; }

extern "C" __global__ void x_sizes(const Word* words, u32 n, u32* at) { const u32 i = self(); if (i < n) at[i] = desugared(words[i].code); }
extern "C" __global__ void x_desugar(const Word* words, u32 n, const u32* at, Word* out) { const u32 i = self(); if (i < n) desugar(words, at, i, out); }

// Runs twice: to count, where `out` is null, and to write. found_at: where the list of each call starts
extern "C" __global__ void x_expand(const u8* s, const Word* words, u32 n, const Call* calls, u32 count, Found* found, const u32* found_at,
                                    u32* out_at, u32* outcome, Word* out) {
    const u32 k = self();
    if (k >= count || (out && out_at[k] == out_at[k + 1])) return;
    Expander x;
    x.w = words; x.n = n; x.s = s;
    x.found = found + found_at[k]; x.room = found_at[k + 1] - found_at[k];
    x.out = out ? out + out_at[k] : nullptr;
    const Outcome o = x.run(calls[k]);
    if (!out) { outcome[k] = o; out_at[k] = o == X_GOOD ? x.out_count : 0; }
}
