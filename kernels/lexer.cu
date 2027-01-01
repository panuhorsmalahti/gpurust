// Finds the tokens of many files at once. Every byte gets the end of the token that would start there.
// From the first byte of a file those ends form a chain, which visits exactly the real starts:
//
// 1. Blocks of 256 bytes: where a chain that is at some byte leaves the block. Most chains meet, so there
//    are only a few such places per block.
// 2. Those places point to each other. Following the pointers in steps of 1, 2, 4, ... from the start of
//    every file marks the ones that are real.
// 3. From these, every block marks the starts in it.
#include "syntax.h"
#include "scan.h"
#define SPAN 256u

static __device__ u32 self() { return blockIdx.x * blockDim.x + threadIdx.x; }

// The same as `stops`, for eight bytes at once: each result is the top bit of its byte.
#define EACH 0x0101010101010101ull
#define TOP (0x80 * EACH)
static __device__ u64 is(u64 w, u8 c) { const u64 x = w ^ c * EACH; return ~(((x & ~TOP) + ~TOP) | x) & TOP; }
static __device__ u64 within(u64 w, u8 from, u8 to) { // only ASCII
    const u64 x = w & ~TOP;
    return (x + (0x80 - from) * EACH) & ~(x + (0x7F - to) * EACH) & ~w & TOP;
}
static __device__ u64 stop_bytes(u32 which, u64 w) {
    switch (which) {
    case AT_LINE_END: return is(w, '\n');
    case AT_QUOTE: return is(w, '"');
    case AT_QUOTE_OR_ESCAPE: return is(w, '"') | is(w, '\\');
    case AT_STAR_OR_SLASH: return is(w, '*') | is(w, '/');
    case NOT_IN_NAME: return TOP & ~(within(w | 0x20 * EACH, 'a', 'z') | within(w, '0', '9') | is(w, '_'));
    default: return TOP & ~(within(w, 9, 13) | is(w, ' '));
    }
}

// has: whether there are any, for the prefix sum that leads to `next` of Skips. The text has room for
// whole groups.
extern "C" __global__ void l_masks(const u64* s, u32 n, u32 groups, u64* mask, u32* has) {
    const u32 g = self();
    if (g >= groups) return;
    const u64 valid = n - g * 64 < 64 ? (1ull << (n - g * 64)) - 1 : ~0ull;
    u64 m[STOPS] = {};
    for (u32 k = 0; k < 8; k++) {
        const u64 w = s[g * 8 + k], end = is(w, END_BYTE);
        // Multiplying moves the eight bits together.
        for (u32 c = 0; c < STOPS; c++) m[c] |= (((stop_bytes(c, w) | end) >> 7) * 0x0102040810204080ull >> 56) << (8 * k);
    }
    for (u32 c = 0; c < STOPS; c++) { mask[c * groups + g] = m[c] & valid; has[c * groups + g] = (m[c] & valid) != 0; }
}
extern "C" __global__ void l_next(const u32* at, const u32* list, u32 total, u32 found, u32* next) {
    const u32 i = self();
    if (i < total) next[i] = at[i + 1] < found ? list[at[i + 1]] : total - 1;
}

extern "C" __global__ void l_ends(const u8* s, u32 n, const u16* page, const u8* flags, u32* next, const u64* mask, const u32* skip, u32 groups) {
    const u32 i = self();
    if (i >= n) return;
    // Not within a character
    if ((s[i] & 0xC0) == 0x80) { next[i] = i + 1; return; }
    Lexer l = {s, i, {page, flags}, {mask, skip, groups}};
    u32 suffix;
    l.lex(suffix);
    next[i] = l.p;
}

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

extern "C" __global__ void l_tokens(const u8* s, const u16* page, const u8* flags, const u32* list, u32 tokens, Token* out, const u64* mask, const u32* skip, u32 groups) {
    const u32 k = self();
    if (k >= tokens) return;
    Lexer l = {s, list[k], {page, flags}, {mask, skip, groups}};
    Token t;
    t.start = l.p;
    t.kind = l.lex(t.suffix);
    out[k] = t;
}

// --- brackets ---
// An opening bracket belongs to the first later token after which the depth is what it was before. To find
// it, a tree has the smallest depth of every 16 tokens, of every 16 of those, and so on.
#define FAN 16u

// step: what a token adds to the depth. file: whether it ends a file.
extern "C" __global__ void b_steps(const Token* tokens, u32 n, u32* step, u32* file) {
    const u32 i = self();
    if (i >= n) return;
    step[i] = opens(tokens[i].kind) ? 1u : closes(tokens[i].kind) ? ~0u : 0u;
    file[i] = tokens[i].kind == T_END;
}

// Writes n / 16 values for the n below.
extern "C" __global__ void b_smallest(const i32* below, u32 n, i32* level) {
    const u32 i = self();
    if (i * FAN >= n) return;
    i32 m = below[i * FAN];
    for (u32 k = i * FAN + 1; k < n && k < (i + 1) * FAN; k++) if (below[k] < m) m = below[k];
    level[i] = m;
}

// depth: before every token, and after the last one. Level 0 of the tree is depth + 1, so has n values.
extern "C" __global__ void b_partners(const Token* tokens, const i32* depth, const u32* file, u32 n, const u32* level, const i32* tree, u32 levels,
                                      u32* partner, u32* bad) {
    const u32 i = self();
    if (i >= n || !opens(tokens[i].kind)) return;
    const i32 want = depth[i];
    u32 l = 0, k = i + 1;
    const auto size = [&](u32 l) { return level[l + 1] - level[l]; };
    const auto low = [&](u32 l, u32 k) { return l ? tree[level[l] + k] : depth[k + 1]; };
    for (;;) {
        while (k < size(l) && k % FAN && low(l, k) > want) k++;
        if (k >= size(l)) { bad[file[i]] = 1; return; }
        if (low(l, k) <= want) break;
        // All of this group are larger.
        if (l + 1 == levels) { bad[file[i]] = 1; return; }
        k /= FAN; l++;
        if (k >= size(l)) { bad[file[i]] = 1; return; }
        if (low(l, k) <= want) break;
        k++;
    }
    while (l) { l--; k *= FAN; while (low(l, k) > want) k++; }
    if (file[k] != file[i]) { bad[file[i]] = 1; return; }
    partner[i] = k;
    partner[k] = i;
    if (!fits(tokens[i].kind, tokens[k].kind)) bad[file[i]] = 1;
}

extern "C" __global__ void b_closing(const Token* tokens, const u32* file, const u32* partner, u32 n, u32* bad) {
    const u32 i = self();
    if (i < n && closes(tokens[i].kind) && partner[i] == NONE) bad[file[i]] = 1;
}

// --- items ---

extern "C" __global__ void i_keep(const Token* tokens, u32 n, u32* keep) { const u32 i = self(); if (i < n) keep[i] = is_word(tokens[i].kind); }

// at: the prefix sum of keep. starts: of files, as words.
extern "C" __global__ void i_words(const u8* s, const Token* tokens, const u32* partner, const u32* at, const u32* file, u32 n, Word* words, u32* starts) {
    const u32 i = self();
    if (i >= n || at[i] == at[i + 1]) return;
    const Token t = tokens[i];
    Word w = {t.start, i + 1 < n ? tokens[i + 1].start : t.start + 1, 0, partner[i] == NONE ? NONE : at[partner[i]]};
    w.code = word_code(s, w.start, w.end, t.kind);
    words[at[i]] = w;
    if (t.kind == T_END) starts[file[i] + 1] = at[i] + 1;
}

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

// What is inside of items (syntax.h). Runs twice for every level of brackets: to count, where `nodes` is
// null, and to write.
extern "C" __global__ void p_items(const Item* items, u32 n, Group* groups) { const u32 i = self(); if (i < n) groups[i] = {items[i].start, IN_ITEM, items[i].start, NONE}; }

extern "C" __global__ void p_parse(const u8* s, const Word* words, u32 n, const Group* groups, u32 count, u32* node_at, u32* inside_at, u32* bad,
                                   Node* nodes, Group* inside, u32 node_base, u32 group_base) {
    const u32 k = self();
    if (k >= count || (nodes && node_at[k] == node_at[k + 1])) return;
    Parser p;
    p.w = words; p.n = n; p.s = s;
    p.nodes = nodes ? nodes + node_at[k] : nullptr;
    p.groups = nodes ? inside + inside_at[k] : nullptr;
    p.node_base = node_base + node_at[k]; p.group_base = group_base + inside_at[k];
    const bool good = p.run(groups[k]);
    if (nodes) return;
    if (good) { node_at[k] = p.node_count; inside_at[k] = p.group_count; } else bad[groups[k].open] = 1;
}
