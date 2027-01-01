// For things whose end tells where the next one starts, like tokens (see lexer.cu) and items: finds the real ones, for every
// program that runs on the GPU and needs them.
#pragma once
#include "items.h"
#include "scan.h"
#define SPAN 256u

static __device__ inline u32 self() { return blockIdx.x * blockDim.x + threadIdx.x; }

// Where the chain from each byte leaves its block: at a byte of a later one.
extern "C" __global__ void l_exits(const u32* next, u32 n, u32* exit, u32* used) {
    __shared__ u32 to[2][SPAN];
    const u32 t = threadIdx.x, base = blockIdx.x * SPAN, i = base + t;
    to[0][t] = i < n ? next[i] : i;
    __syncthreads();
    u32 k = 0;
    for (u32 step = 1; step < SPAN; step *= 2, k ^= 1) {
        const u32 x = to[k][t] - base;
        to[k ^ 1][t] = x < SPAN ? to[k][x] : to[k][t];
        __syncthreads();
    }
    if (i >= n) return;
    exit[i] = to[k][t];
    if (t == 0 || to[k][t] != to[k][t - 1]) used[to[k][t]] = 1;
}

extern "C" __global__ void l_files(const u32* files, u32 n, u32* used) { const u32 i = self(); if (i < n) used[files[i]] = 1; }
extern "C" __global__ void l_roots(const u32* files, u32 n, const u32* at, u32* real) { const u32 i = self(); if (i < n) real[at[files[i]]] = 1; }

// at: the prefix sum of used. The end of the text, n, is the last place and points to itself.
extern "C" __global__ void l_places(const u32* at, const u32* exit, u32 n, u32* place, u32* to) {
    const u32 i = self();
    if (i > n || (i < n && at[i] == at[i + 1])) return;
    place[at[i]] = i;
    to[at[i]] = at[i < n ? exit[i] : n];
}

extern "C" __global__ void l_follow(const u32* to, u32 n, u32* real, u32* further) {
    const u32 i = self();
    if (i >= n) return;
    if (real[i]) real[to[i]] = 1;
    further[i] = to[to[i]];
}

extern "C" __global__ void l_entries(const u32* place, const u32* real, u32 places, u32 n, u32* start) {
    const u32 k = self();
    if (k < places && real[k] && place[k] < n) start[place[k]] = 1;
}

// Follows the chains from the entries of a block.
extern "C" __global__ void l_starts(const u32* next, u32 n, u32* start) {
    __shared__ u32 to[2][SPAN], is[SPAN];
    const u32 t = threadIdx.x, base = blockIdx.x * SPAN, i = base + t;
    to[0][t] = i < n ? next[i] - base : SPAN;
    is[t] = i < n && start[i];
    __syncthreads();
    u32 k = 0;
    for (u32 step = 1; step < SPAN; step *= 2, k ^= 1) {
        const u32 x = to[k][t];
        if (x < SPAN && is[t]) is[x] = 1;
        to[k ^ 1][t] = x < SPAN ? to[k][x] : x;
        __syncthreads();
    }
    if (i < n) start[i] = is[t];
}

extern "C" __global__ void l_list(const u32* at, u32 n, u32* list) { const u32 i = self(); if (i < n && at[i] != at[i + 1]) list[at[i]] = i; }

// Items
extern "C" __global__ void i_next(const Word* words, u32 n, u32* next) {
    const u32 i = self();
    if (i >= n) return;
    Item it;
    next[i] = Outline{words, n}.item(i, it);
}
extern "C" __global__ void i_real(const Word* words, u32 n, u32* start) {
    const u32 i = self();
    if (i >= n || !start[i]) return;
    Item it;
    Outline{words, n}.item(i, it);
    if (it.kind == I_NONE) start[i] = 0;
}
extern "C" __global__ void i_items(const Word* words, u32 n, const u32* list, u32 items, Item* out) {
    const u32 k = self();
    if (k < items) Outline{words, n}.item(list[k], out[k]);
}
