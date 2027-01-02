// Resolves the imports of a crate on the GPU. The code is in resolve.h, which the CPU uses as well.
#include "inputs.h"
#include "checks.h"
#include "chain.h"
#define FAN 16u
using namespace on_gpu;

struct Query { u64 name; u32 module, pad; };


// Items in bodies, see cpu_all_items. mark: what starts at each word. body: whether the brackets there are those of a module, trait or impl
enum Start : u32 { NO_START, IN_MODULE, IN_BODY, BLOCK };
extern "C" __global__ void n_steps(const u8* s, const Word* w, u32 n, u32* depth) {
    const u32 i = self();
    if (i >= n) return;
    Rounds r; r.w = w; r.n = n; r.s = s;
    depth[i] = r.step(i);
}
extern "C" __global__ void n_in_modules(const Item* items, u32 n, u32* mark, u32* body) {
    const u32 i = self();
    if (i >= n) return;
    mark[items[i].start] = IN_MODULE;
    if (holds_items(items[i])) body[items[i].body] = 1;
}
static __device__ Finder finder(const u8* s, const Word* w, u32 n) { Finder f; f.w = w; f.n = n; f.s = s; return f; }
extern "C" __global__ void n_in_bodies(const u8* s, const Word* w, u32 n, u32 from, const u32* depth, u32* mark, u32* body) {
    const u32 i = self();
    Item it;
    if (i >= n || i < from || depth[i] || mark[i] || !finder(s, w, n).starts_item(i, it)) return;
    mark[i] = IN_BODY;
    if (holds_items(it)) body[it.body] = 1;
}
extern "C" __global__ void n_blocks(const u8* s, const Word* w, u32 n, const u32* body, u32* mark) {
    const u32 i = self();
    const u32 b = i < n && mark[i] == IN_BODY ? finder(s, w, n).braces(i) : NONE;
    if (b != NONE && !body[b] && !mark[b]) mark[b] = BLOCK;
}
extern "C" __global__ void n_is_item(const u32* mark, u32 n, u32* is) { const u32 i = self(); if (i < n) is[i] = mark[i] != NO_START; }
// at: the prefix sum of `is`
extern "C" __global__ void n_items(const u8* s, const Word* w, u32 n, const u32* mark, const u32* at, Item* items) {
    const u32 i = self();
    if (i >= n || !mark[i]) return;
    if (mark[i] == BLOCK) items[at[i]] = finder(s, w, n).block(i); else finder(s, w, n).item(i, items[at[i]]);
}

// Items are in order, and each is completely inside of another one or after it. So the one around an item is the last one
// before it that ends later. A tree with the largest end of 16, 256 and so on finds it.
extern "C" __global__ void n_ends(const Item* items, u32 n, u32* end) {
    const u32 i = self();
    if (i < n) end[i] = holds_items(items[i]) ? items[i].last + 1 : 0;
}
extern "C" __global__ void n_largest(const u32* below, u32 n, u32* level) {
    const u32 i = self();
    if (i * FAN >= n) return;
    u32 m = 0;
    for (u32 k = i * FAN; k < n && k < (i + 1) * FAN; k++) if (below[k] > m) m = below[k];
    level[i] = m;
}
extern "C" __global__ void n_around(const Item* items, u32 n, const u32* level, const u32* tree, u32 levels, u32* around) {
    const u32 i = self();
    if (i >= n) return;
    around[i] = NONE;
    u32 l = 0, k = i; // looks at those before k
    while (!(k % FAN) || tree[level[l] + k - 1] <= items[i].start) {
        if (k % FAN) { k--; continue; }
        k /= FAN;
        if (!k || ++l == levels) return;
    }
    k--;
    while (l) {
        l--;
        k = k * FAN + FAN - 1; // this group is complete, as item i comes after it
        while (tree[level[l] + k] <= items[i].start) k--;
    }
    around[i] = k;
}

extern "C" __global__ void n_is_scope(const Item* items, u32 n, const u32* around, u32* is) {
    const u32 i = self();
    if (i >= n || !is_scope(items[i].kind)) return;
    bool in_impl;
    Around{items, around, n, nullptr, 0}.scope(i, in_impl);
    is[i] = !in_impl;
}
// at: the prefix sum of `is`
extern "C" __global__ void n_scopes(const Item* items, u32 n, const u32* around, const u32* at, u32 foreign, u32 root,
                                    Scope* scopes, u32* module_of, u32* item_scope, u32* own_scope) {
    const u32 i = self();
    if (i >= n) return;
    const Around a = {items, around, n, at, root};
    bool in_impl;
    const u32 k = a.scope(i, in_impl), m = in_impl ? NONE : a.number(k);
    item_scope[i] = m;
    own_scope[i] = NONE;
    if (at[i] == at[i + 1]) return;
    const u32 own = own_scope[i] = a.number(i);
    scopes[own] = a.make(i, m, foreign);
    if (items[i].name != NONE) module_of[foreign + items[i].name] = own;
}

static __device__ Collector collector(const u8* s, const Word* w, u32 n, const Crate* crates, u32 crate_count, const Scope* scopes, u32 root, u32 foreign) {
    Collector c;
    c.w = w; c.n = n; c.s = s; c.crates = crates; c.crate_count = crate_count;
    c.scopes = scopes; c.root = root; c.foreign = foreign; c.entries = nullptr; c.before = nullptr; c.left = false; c.count = 0;
    return c;
}
extern "C" __global__ void n_visible(const u8* s, const Word* w, u32 n, const Crate* crates, u32 crate_count, Scope* scopes, u32 root, u32 foreign,
                                     const Item* items, u32 count, const u32* item_scope, const u32* own_scope) {
    const u32 i = self();
    if (i >= count || own_scope[i] == NONE) return;
    if (items[i].kind != I_BLOCK) scopes[own_scope[i]].vis = collector(s, w, n, crates, crate_count, scopes, root, foreign).scope_vis(items[i], item_scope[i], own_scope[i]);
}
// Runs twice: to count, where entries is null, and to write.
extern "C" __global__ void n_collect(const u8* s, const Word* w, u32 n, const Crate* crates, u32 crate_count, const Scope* scopes, u32 root, u32 foreign,
                                     const Item* items, u32 count, const u32* item_scope, const u32* own_scope, u32* at, Entry* entries, u32* before, u32* left) {
    const u32 i = self();
    if (i >= count || item_scope[i] == NONE) return;
    Collector c = collector(s, w, n, crates, crate_count, scopes, root, foreign);
    if (entries) { if (at[i] == at[i + 1]) return; c.entries = entries + at[i]; c.before = before; }
    c.collect(items[i], item_scope[i], own_scope[i]);
    if (!entries) at[i] = c.count;
    if (c.left) *left = 1;
}
extern "C" __global__ void n_lists(const Input* in, u32* head, u32* next, u32* globs) {
    const u32 e = self();
    const Names& t = in->t;
    if (e >= t.count) return;
    const Entry& x = t.entries[e];
    next[e] = atomicExch(x.kind == E_GLOB ? &globs[x.module] : &head[bucket(x.module, x.name, t.buckets)], e);
}
extern "C" __global__ void n_definitions(const u8* s, const Word* w, u32 n, const u32* depth, u32* is) {
    const u32 i = self();
    if (i >= n) return;
    Rounds r; r.w = w; r.n = n; r.s = s;
    is[i] = !depth[i] && r.definition(i);
}
extern "C" __global__ void n_macros(const u8* s, const Word* w, u32 n, const u32* at, Macro* out) {
    const u32 i = self();
    if (i >= n || at[i] == at[i + 1]) return;
    Rounds r; r.w = w; r.n = n; r.s = s;
    out[at[i]] = r.macro(i);
}

// changed: whether any import is different now, and whether this is for rustc
extern "C" __global__ void n_resolve(const Input* in, const u32* before, const Meaning* known, Meaning* now, u32* changed) {
    const u32 e = self();
    if (e >= in->t.count) return;
    if (in->t.entries[e].kind == E_DEFINED) { now[e] = known[e]; return; }
    Resolver r = resolver(*in, known);
    const Meaning m = now[e] = r.resolve(e, before);
    for (u32 k = 0; k < SPACES; k++) if (m.res[k] != known[e].res[k] || m.vis[k] != known[e].vis[k]) changed[0] = 1;
    if (r.left) changed[1] = 1;
}
extern "C" __global__ void n_answer(const Input* in, const Meaning* known, const Query* queries, u32 count, Meaning* answers, u32* several, u32* left) {
    const u32 q = self();
    if (q >= count) return;
    Resolver r = resolver(*in, known);
    u32 all = 0;
    for (u32 k = 0; k < SPACES; k++) {
        bool two = false;
        const Hit h = r.within(queries[q].module, queries[q].name, k, NONE, queries[q].module, two);
        answers[q].res[k] = h.res; answers[q].vis[k] = h.vis;
        all |= two << k;
    }
    several[q] = all;
    if (r.left) *left = 1;
}
// The rules of the macro for every word where a call starts, or NONE
extern "C" __global__ void n_calls(const Input* in, const Meaning* known, const u32* depth, u32 from, const Item* items, const u32* around, u32 count, const u32* at, u32 root,
                                   u32* rules, u32* left) {
    const u32 i = self();
    if (i >= in->n) return;
    Resolver r = resolver(*in, known);
    const u32 k = !depth[i] && i >= from ? r.call(i) : NONE;
    rules[i] = k != NONE ? r.rules(i, k, Around{items, around, count, at, root}.scope_at(i)) : NONE;
    if (r.left) *left = 1;
}

// --- bodies --- see cpu_bodies, which has the same steps
extern "C" __global__ void b_parents(const Input* in, const Meaning* known, const BodiesInput* b, u32* parent, u32* which, u32* node_of) {
    const u32 j = self();
    if (j >= b->node_count) return;
    const Bodies r = bodies(*in, known, *b);
    r.tell(j, parent);
    if (r.kind(j) != N_ITEM) return;
    which[j] = r.item_at(r.from(j));
    if (which[j] != NONE) node_of[which[j]] = j;
}
extern "C" __global__ void b_owners(const Input* in, const Meaning* known, const BodiesInput* b, const u32* node_of, u32* owner) {
    const u32 j = self();
    if (j < b->node_count) owner[j] = bodies(*in, known, *b).find_owner(j, node_of);
}
extern "C" __global__ void b_constants(const Input* in, const Meaning* known, const BodiesInput* b, u32* constant, u32* left) {
    const u32 j = self();
    if (j >= b->node_count) return;
    Bodies r = bodies(*in, known, *b);
    constant[j] = r.find_constant(j);
    if (r.left) *left = 1;
}
extern "C" __global__ void b_bindings(const Input* in, const Meaning* known, const BodiesInput* b, Binding* bindings, u32* head, u32* next) {
    const u32 j = self();
    if (j >= b->node_count) return;
    const Bodies r = bodies(*in, known, *b);
    const Binding x = bindings[j] = r.binding(j);
    if (x.kind != B_NONE) next[j] = atomicExch(&head[r.binding_bucket(x.item, x.name)], j);
}
extern "C" __global__ void b_answers(const Input* in, const Meaning* known, const BodiesInput* b, Answer* answers, u32* left) {
    const u32 j = self();
    if (j >= b->node_count) return;
    Bodies r = bodies(*in, known, *b);
    answers[j] = r.answer(j);
    if (r.left) *left = 1;
}

// --- types --- see lower_types
extern "C" __global__ void t_is_param(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, u32* rank) {
    const u32 j = self();
    if (j < b->node_count) rank[j] = types(*in, known, *b, *x).is_param(j);
}
// The lists of TypeLists
extern "C" __global__ void t_params(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, u32* param_at, u32* param_node, u32* head, u32* next) {
    const u32 j = self();
    if (j >= b->node_count) return;
    const Types r = types(*in, known, *b, *x);
    if (x->l.rank[j] != x->l.rank[j + 1]) { param_at[x->l.rank[j]] = j; param_node[r.from(j)] = j; }
    const u32 f = r.made_for(j);
    if (f != NONE) next[j] = atomicExch(&head[f], j);
}
extern "C" __global__ void t_bounds(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, u32* head, u32* next) {
    const u32 j = self();
    if (j >= b->node_count) return;
    const u32 k = types(*in, known, *b, *x).bound_key(j);
    if (k != NONE) next[j] = atomicExch(&head[k], j);
}
// The same lists by the order of the nodes
extern "C" __global__ void t_order(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const u32* head, const u32* next, u32* first, u32* then) {
    const u32 j = self();
    if (j >= b->node_count) return;
    for (u32 k = head[j]; k != NONE; k = next[k]) if (k < first[j]) first[j] = k;
    const u32 key = types(*in, known, *b, *x).bound_key(j);
    if (key == NONE) return;
    for (u32 k = head[key]; k != NONE; k = next[k]) if (k > j && k < then[j]) then[j] = k;
}
// Without terms, this counts them and their arguments.
extern "C" __global__ void t_lower(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, Term* terms, u32* args, u32* term_at, u32* arg_at, u32 first_arg, u32* left) {
    const u32 j = self();
    if (j >= b->node_count) return;
    Types r = types(*in, known, *b, *x);
    if (terms) { r.terms = terms; r.args = args; r.next_term = x->l.first_extra + term_at[j]; r.next_arg = first_arg + arg_at[j]; }
    r.lower(j);
    if (!terms) { term_at[j] = r.made; arg_at[j] = r.used; }
    if (r.left) *left = 1;
}
extern "C" __global__ void t_write(const Node* nodes, u32 count, u32 first_node, const Term* terms, const u32* args, const u32* term_at, u32 first_extra, u32* at, Part* out, const Answer* answers) {
    const u32 j = self();
    if (j >= count || !Types::has_signature(nodes[j].kind, answers[j])) return;
    Writer x;
    x.terms = terms; x.args = args;
    const u32 size = x.write(Types::signature(nodes[j].kind, first_node + j, first_extra + term_at[j]), out ? out + at[j] : nullptr, out ? at[j + 1] - at[j] : 0);
    if (!out) at[j] = size;
}

// --- traits --- see check_types, which has the same steps
extern "C" __global__ void s_hides(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, u32* hides) {
    const u32 j = self();
    if (j < b->node_count) hides[j] = local_facts(*in, known, *b, *x, *s).hides(j);
}
// How much each item has: conditions, and then fields or associated types. And how many impls each node makes, and how many types there are to check
extern "C" __global__ void s_count(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, u32* sizes, u32* impls, u32* checks, u32* left) {
    const u32 j = self();
    if (j >= b->node_count) return;
    LocalFacts r = local_facts(*in, known, *b, *x, *s);
    const u32 c = r.condition_of(j), m = r.member_of(j);
    if (c != NONE) atomicAdd(&sizes[2 * c], 1);
    if (m != NONE) atomicAdd(&sizes[2 * m + 1], r.member_size(j));
    checks[j] = r.checked_parts(j);
    if (r.kind(j) == N_ITEM && r.which[j] != NONE) impls[j] = r.impls_of(j, nullptr);
    if (r.left) *left = 1;
}
// starts: where the lists of each item are. filled: how much of them
extern "C" __global__ void s_fill(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, const u32* starts, u32* filled, const u32* impl_at, const u32* check_at,
                                  Fact* facts, u32* fact_at, u32* lists, Impl* impls, u32* jobs, u32* left) {
    const u32 j = self();
    if (j >= b->node_count) return;
    LocalFacts r = local_facts(*in, known, *b, *x, *s);
    const u32 c = r.condition_of(j), m = r.member_of(j), foreign = r.t.foreign;
    lists += s->first_list;
    if (c != NONE) lists[starts[2 * c] + atomicAdd(&filled[2 * c], 1)] = r.place(j);
    if (m != NONE) r.member(j, lists + starts[2 * m + 1] + atomicAdd(&filled[2 * m + 1], r.member_size(j)));
    for (u32 k = check_at[j]; k < check_at[j + 1]; k++) { jobs[2 * k] = j; jobs[2 * k + 1] = k - check_at[j]; }
    if (r.hides(j)) {
        const u32 i = s->items + s->hidden_at[j];
        Fact f = r.hidden_fact(j);
        f.conds = s->first_list + starts[2 * i]; f.cond_count = starts[2 * i + 1] - starts[2 * i];
        facts[foreign + i] = f; fact_at[r.hidden_word(j)] = foreign + i;
    }
    if (r.kind(j) != N_ITEM || r.which[j] == NONE) return;
    const u32 i = r.which[j];
    Fact f = r.fact(j);
    f.conds = s->first_list + starts[2 * i]; f.cond_count = starts[2 * i + 1] - starts[2 * i];
    f.list = s->first_list + starts[2 * i + 1]; f.list_count = starts[2 * i + 2] - starts[2 * i + 1];
    if (!(f.flags & W_ADT)) f.list_count /= 2;
    facts[foreign + i] = f;
    if (r.around.items[i].name != NONE) fact_at[r.around.items[i].name] = foreign + i;
    if (impl_at[j] != impl_at[j + 1]) r.impls_of(j, impls + s->first_impl + impl_at[j]);
    if (r.left) *left = 1;
}
// Puts the lists of each item in order
extern "C" __global__ void s_sort(const SolveInput* s, const u32* starts, u32* lists) {
    const u32 i = self();
    if (i >= s->lists) return;
    lists += s->first_list;
    for (u32 side = 0; side < 2; side++) {
        const bool pairs = side && !(s->world.facts[s->world.foreign + i].flags & W_ADT);
        const u32 from = starts[2 * i + side], n = (starts[2 * i + side + 1] - from) / (pairs ? 2 : 1);
        u32* v = lists + from;
        for (u32 k = 1; k < n; k++) for (u32 q = k; q; q--) {
            if (!pairs) { if (v[q - 1] <= v[q]) break; const u32 a = v[q]; v[q] = v[q - 1]; v[q - 1] = a; continue; }
            if (v[2 * q - 1] <= v[2 * q + 1]) break;
            for (u32 y = 0; y < 2; y++) { const u32 a = v[2 * q + y]; v[2 * q + y] = v[2 * q - 2 + y]; v[2 * q - 2 + y] = a; }
        }
    }
}
extern "C" __global__ void s_tables(const World* w, u32 count, u32* head, u32* next, u32* trait_head, u32* trait_next) {
    const u32 i = self();
    if (i >= count) return;
    const Impl& x = w->impls[i];
    next[i] = atomicExch(&head[impl_bucket(x.trait, x.key, w->buckets)], i);
    trait_next[i] = atomicExch(&trait_head[impl_bucket(x.trait, 0, w->buckets)], i);
}
// Each thread takes types to check until none are left. Those of one item are next to each other, and share what is known inside of it.
// Of what does not fit it leaves the type and the item for cpu_check.
extern "C" __global__ void s_check(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, const u32* jobs, u32 end, const Question* questions, u32 question_count,
                                   u32* rooms, u32* state, Checked* out, Part* parts, u32 parts_room, u32 workers) {
    const u32 me = self();
    if (me >= workers) return;
    LocalFacts r = local_facts(*in, known, *b, *x, *s);
    Room room;
    room.place(rooms + me * Room::words(SMALL_ROOM), SMALL_ROOM);
    Checker c;
    u32 last = NONE, env = NONE;
    for (;;) {
        const u32 i = atomicAdd(&state[0], 1);
        if (i >= end) return;
        const u32 j = jobs[2 * i], k = jobs[2 * i + 1];
        if (j != last) { c.start(s->world, &room); env = r.fact_of(r.kind(j) == N_ITEM ? j : r.owner[j]); c.environment(env); c.no_environment = c.over; last = j; }
        Checked y = {j, k, 0, {}, 0, 0};
        u32 at;
        c.parts_of(r.place(j), k, at, r.item_kind(j) == I_FN);
        const u32 type = at;
        y.type_count = c.check(at, questions, question_count, y, room.out, room.out_room());
        if (c.lacked) { y = {j, k, 8, {env}, type, 0}; out[i] = y; atomicAdd(&state[2], 1); last = NONE; continue; }
        y.types = atomicAdd(&state[1], y.type_count);
        if (y.types + y.type_count <= parts_room) for (u32 q = 0; q < y.type_count; q++) parts[y.types + q] = room.out[q];
        out[i] = y;
    }
}

// --- bodies --- see infer_types, which has the same steps
// Lists of things by their group: how many each group has, then which (starts: the sums of these), and then in order of `key`, linked
extern "C" __global__ void i_sizes(const u32* group, u32 n, u32* sizes) { const u32 i = self(); if (i < n && group[i] != NONE) atomicAdd(&sizes[group[i]], 1); }
extern "C" __global__ void i_group(const u32* group, u32 n, const u32* starts, u32* filled, u32* list) {
    const u32 i = self();
    if (i < n && group[i] != NONE) list[starts[group[i]] + atomicAdd(&filled[group[i]], 1)] = i;
}
// key: null if the order is that of the numbers. Sorts with a heap, as some groups are long.
extern "C" __global__ void i_link(u32 groups, const u32* starts, u32* list, const u32* key, u32* head, u32* next) {
    const u32 g = self();
    if (g >= groups || starts[g] == starts[g + 1]) return;
    u32* v = list + starts[g];
    const u32 n = starts[g + 1] - starts[g];
    auto less = [&](u32 a, u32 b) { return key && key[a] != key[b] ? key[a] < key[b] : a < b; };
    for (u32 top = n / 2, end = n; end > 1;) {
        u32 x;
        if (top) x = v[--top]; else { x = v[--end]; v[end] = v[0]; }
        u32 hole = top;
        for (u32 c; (c = 2 * hole + 1) < end; hole = c) { if (c + 1 < end && less(v[c], v[c + 1])) c++; if (!less(x, v[c])) break; v[hole] = v[c]; }
        v[hole] = x;
    }
    head[g] = v[0];
    for (u32 k = 0; k < n; k++) next[v[k]] = k + 1 < n ? v[k + 1] : NONE;
}
extern "C" __global__ void i_tree(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, u32* up, u32* key, u32* named) {
    const u32 j = self();
    if (j >= b->node_count) return;
    const Flatten r = flatten(*in, known, *b, *x, *s);
    up[j] = r.up(j); key[j] = r.from(j);
    const u32 i = r.variant_name(j);
    if (i != NONE) named[i] = j;
}
extern "C" __global__ void i_count(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, const InferInput* o, u32* members, u32* jobs) {
    const u32 j = self();
    if (j >= b->node_count) return;
    const Flatten r = flatten(*in, known, *b, *x, *s);
    members[j] = r.is_member(j); jobs[j] = r.body_of(o->tree, j) != NONE;
}
extern "C" __global__ void i_fill(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, const InferInput* o, const u32* member_at, Member* members, const u32* job_at, u32* jobs) {
    const u32 j = self();
    if (j >= b->node_count) return;
    const Flatten r = flatten(*in, known, *b, *x, *s);
    if (member_at[j] != member_at[j + 1]) members[member_at[j]] = r.member_info(j, s->world.parts, o->tree.head, o->tree.next);
    if (job_at[j] != job_at[j + 1]) jobs[job_at[j]] = j;
}
// Runs twice: to count, where out is null, and to write
extern "C" __global__ void i_traits(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, u32* at, TraitName* out) {
    const u32 e = self();
    if (e >= in->t.count) return;
    TraitName y;
    if (!flatten(*in, known, *b, *x, *s).trait_name(s->world, e, y)) return;
    if (out) out[at[e]] = y; else at[e] = 1;
}
extern "C" __global__ void i_member_group(const Member* m, u32 n, u32 buckets, u32* group) { const u32 i = self(); if (i < n) group[i] = bucket(0, m[i].name, buckets); }
extern "C" __global__ void i_trait_group(const TraitName* m, u32 n, u32 buckets, u32* group) { const u32 i = self(); if (i < n) group[i] = bucket(m[i].module, m[i].trait, buckets); }
// Each thread takes bodies until none are left. state: the next one, how many parts and nodes were written, and how many bodies are left to cpu_infer
struct Work { u32 end, size, cycles, workers, out_room, parts_room, stride, pad; }; // cycles: after this much time a body is left to the CPU
extern "C" __global__ void i_check(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, const InferInput* o, const Work* k, const u32* jobs,
                                   u8* rooms, u32* state, Checked* out, Part* parts, u32* again) {
    // The threads of a warp take turns when they do different things, so only one of each has work.
    const u32 me = self() / 32;
    if (self() % 32 || me >= k->workers) return;
    const Flatten r = flatten(*in, known, *b, *x, *s);
    rooms += (u64)me * k->stride;
    Infer& c = *(Infer*)rooms; // too large for the stack
    static_assert(sizeof(Infer) <= 16384, "INFER in names.rs");
    Room room;
    room.place((u32*)(rooms + 16384), k->size);
    c.m = o->m; c.f = &r; c.tree = o->tree; c.type_of = o->type_of; c.seen = o->seen; c.type_of_word = o->type_of_word;
    for (;;) {
        const u32 i = atomicAdd(&state[0], 1);
        if (i >= k->end) return;
        room.until = clock64() + k->cycles;
        if (!c.body(s->world, &room, jobs[i])) continue;
        if (c.lacked || c.broken) { again[atomicAdd(&state[3], 1)] = jobs[i]; continue; }
        for (u32 q = 0; q < c.wrong_count; q++) { const u32 at = atomicAdd(&state[2], 1); if (at < k->out_room) out[at] = {c.wrong_node[q], c.wrong_code[q], c.wrong_flags[q], {}, 0, 0}; }
        for (u32 j = c.last_seen; j != NONE; j = o->seen[j]) {
            Checked y = {j, c.broken, 0, {}, 0, 0};
            if (!c.broken) y.type_count = c.write(c.look(o->type_of[j]), room.out, room.out_room());
            y.types = atomicAdd(&state[1], y.type_count);
            if (y.types + y.type_count <= k->parts_room) for (u32 q = 0; q < y.type_count; q++) parts[y.types + q] = room.out[q];
            const u32 at = atomicAdd(&state[2], 1);
            if (at < k->out_room) out[at] = y;
        }
    }
}

extern "C" __global__ void c_outer(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, u32* up) {
    const u32 j = self();
    if (j < b->node_count) up[j] = flatten(*in, known, *b, *x, *s).outer_of(j);
}
// --- errors --- state: how many there are. Those that do not fit in out are only counted.
extern "C" __global__ void c_check(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, const InferInput* o, u32* state, Checked* out, u32 room, const u32* item_head, const u32* item_next) {
    const u32 j = self();
    if (j >= b->node_count) return;
    Checks c;
    (Flatten&)c = flatten(*in, known, *b, *x, *s);
    c.tree = o->tree; c.world = &s->world; c.inside = {item_head, item_next, nullptr};
    c.check(j);
    for (u32 k = 0; k < c.n; k++) { const u32 at = atomicAdd(state, 1); if (at < room) out[at] = {c.where[k], c.code[k], 0, {}, 0, 0}; }
}
// See Overlaps. Each thread takes jobs until `end`. state: how many errors there are, and the next job
extern "C" __global__ void c_overlaps(const Input* in, const Meaning* known, const BodiesInput* b, const TypesInput* x, const SolveInput* s, const InferInput* o, u32* state, Checked* out, u32 room_out,
                                      u32 impl_count, u32 member_count, u32 end, u32* rooms, u32 workers) {
    const u32 me = self();
    if (me >= workers) return;
    Flatten r = flatten(*in, known, *b, *x, *s);
    Room room;
    room.place(rooms + me * Room::words(SMALL_ROOM), SMALL_ROOM);
    Overlaps c;
    c.f = &r; c.m = &o->m; c.first_impl = s->first_impl; c.impl_count = impl_count; c.member_count = member_count;
    for (;;) {
        const u32 j = atomicAdd(&state[1], 1);
        if (j >= end) return;
        c.job(s->world, &room, j);
        if (c.code) { const u32 at = atomicAdd(state, 1); if (at < room_out) out[at] = {c.node, c.code, c.word, {}, 0, 0}; }
    }
}
