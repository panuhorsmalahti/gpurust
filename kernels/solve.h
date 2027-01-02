// Which types have which traits, and what associated types are. Works on signatures (types.h), of this crate and others alike.
// Each thread has its own room for terms, variables and goals, and only reads what all share. There is no recursion: goals are in a
// list that is gone through until nothing changes, and where several impls could apply, each is tried with a list of its own.
#pragma once
#include "types.h"

enum {
    TY_VAR = TY_WITH + 1, // value: its number. Not known yet
    TY_RIGID,             // like TY_PROJECTION, where nothing more is known: T::Item
    // Types that are only in bodies. value: a number of its own. args: parameters, and then the result
    TY_CLOSURE,
    TY_ITEM,              // each function has a type of its own
    TY_ASYNC,             // a block. args: only the result
};
enum FactFlags : u32 { W_INT = 1, W_FLOAT = 2, W_STR = 4, W_STRUCT = 8, W_ADT = 16, W_PHANTOM = 32, W_EXTERN_TYPE = 64, W_TRAIT = 128, W_AUTO = 256, W_TRAIT_ALIAS = 512, W_DERIVE = 1024 /* value: the trait */, W_OPAQUE = 2048, W_ASYNC = 4096,
    W_VARIANT = 8192 /* value: the enum */, W_VALUE = 16384 /* functions, constants and so on. value: their type */, W_UNION = 32768, W_CONST = 65536, W_ALIAS = 131072 /* value: what it is */, W_FUNDAMENTAL = 262144 /* Box and Pin, which count as what is in them, and traits such as Fn, for which a new impl is a breaking change */,
    W_SPECIAL = 524288 /* traits that the language knows */, W_UNSAFE = 1048576 /* statics that need `unsafe` */, W_DEFAULT = 2097152 /* the trait Default */ };
// Traits and others that the language knows, by their place in World::lang
enum Lang : u32 { L_SIZED, L_META_SIZED, L_POINTEE_SIZED, L_COPY, L_CLONE, L_FN_ONCE, L_FN_MUT, L_FN, L_OUTPUT, L_TUPLE, L_POINTEE, L_METADATA, L_DISCRIMINANT_KIND, L_DISCRIMINANT, L_DESTRUCT,
    L_UNSIZE, L_FN_PTR, L_FUTURE, L_FUTURE_OUTPUT, L_USIZE, L_U8,
    L_BOOL, L_CHAR, L_STR, L_I8, L_I16, L_I32, L_I64, L_I128, L_ISIZE, L_U16, L_U32, L_U64, L_U128, L_F16, L_F32, L_F64, L_F128,
    L_DEREF, L_DEREF_TARGET, L_INDEX, L_INDEX_OUTPUT, L_ITERATOR, L_ITERATOR_ITEM, L_INTO_ITERATOR, L_INTO_ITER, L_TRY, L_TRY_OUTPUT, L_NEG, L_NEG_OUTPUT, L_NOT, L_NOT_OUTPUT, L_EQ, L_ORD,
    L_RANGE, L_RANGE_FROM, L_RANGE_TO, L_RANGE_FULL, L_RANGE_INCLUSIVE, L_RANGE_TO_INCLUSIVE,
    L_ADD, L_ADD_OUTPUT, L_ADD_ASSIGN = L_ADD + 20 /* the operators are in the order of Op, in infer.h */, L_INTO_FUTURE = L_ADD_ASSIGN + 10, L_INTO_FUTURE_OUTPUT, L_FROM, L_ARGUMENTS, L_CSTR, L_COUNT };
// What is known of a struct, trait, function, impl and so on. Types are places in World::parts, and lists are in World::lists.
struct Fact {
    u32 flags, params;       // params: with those of the impl or trait around it
    u32 consts;              // a bit for each parameter that is a constant
    u32 parent;              // the fact of the impl or trait around it, or NONE
    u32 conds, cond_count;   // TY_CONDITION. For associated types, what is known of them
    u32 list, list_count;    // the fields of a type. In other crates, the hashes of their names follow. For impls, pairs of an associated type and what it is
    u32 value;               // what an associated type is by default. For traits, their thing
};
// bound: the place of its TY_BOUND. NONE for derived ones, where fact is that of the type
// trait: NONE for what a macro makes for this type that is not expanded: there can be an impl of any trait
struct Impl { u32 fact, trait, bound, key, negative; };
struct World {
    const Part* parts; const Fact* facts; const u32* fact_at; u32 foreign; // fact_at: for the words of names
    const u32* lists; const Impl* impls;
    const u32 *head, *next, *trait_head, *trait_next; u32 buckets; // lists of impls: by trait and type, and by trait
    const u32* lang;

    LX const Fact& fact(u32 thing) const { return facts[thing < foreign ? thing : fact_at[(thing - foreign) / 2]]; }
};
// For impls about any type it is 0.
LX u32 impl_key(u32 kind, u32 value, u32 count) {
    switch (kind) {
    case TY_THING: return kind + 32 * value;
    case TY_PATTERN: return value | 1u << 31;
    case TY_TUPLE: case TY_FN: return kind + 32 * count;
    case TY_REF: case TY_REF_MUT: case TY_POINTER: case TY_POINTER_MUT: case TY_SLICE: case TY_ARRAY: case TY_NEVER: case TY_DYN: case TY_NONE: return kind + 32; // TY_NONE never fits
    }
    return 0;
}
LX u32 impl_bucket(u32 trait, u32 key, u32 buckets) { return (trait * 0x9E3779B1u ^ key * 0x85EBCA6Bu ^ (trait * 0x9E3779B1u) >> 15) & (buckets - 1); }

enum Result : u32 { R_NO, R_MAYBE, R_YES, R_TRY };
struct Goal { u32 term, target, parent, done, site; }; // site: of the first parent, what asked for it. term: TY_BOUND, or TY_PROJECTION that has to be target. parent: the goal that needs it
enum CandKind : u32 { C_BOUND, C_ALIAS, C_OBJECT, C_IMPL, C_AUTO, C_BUILTIN };
struct Cand { u32 kind, what, result; };
struct Snap { u32 terms, args, vars, trail, goals; };
struct Frame { u32 first, next; bool progress, unsure, outer_unsure; Snap snap; u32 cand, cand_end, now, goal; };

// Most need little room and few steps, and get SMALL_ROOM on the GPU. The others are long searches with one step after the other, for
// which a thread of the GPU is too slow: the CPU does those, with BIG_ROOM.
#define BIG_ROOM 16u
#define SMALL_ROOM 2u
enum { SPARE_ARGS = 256 };
struct Room {
    u32 size;
    Term* t; u32 *a, *bind, *var_kind, *trail; Goal* goals; Cand* cands; Frame* frames; u32 *bounds, *equals; Part* out;
    LX u32 terms() const { return 768 * size; }
    LX u32 args() const { return 1024 * size; }
    LX u32 vars() const { return 256 * size; }
    LX u32 goal_room() const { return 64 * size; }
    LX u32 cand_room() const { return 32 * size; }
    LX u32 deep() const { return 16; }
    LX u32 patience() const { return size < BIG_ROOM ? 500 : 20000; } // steps for one question
    u64 until = 0; // when to give up, in cycles of the GPU, or 0
#ifdef __CUDA_ARCH__
    LX bool late() const { return until && (u64)clock64() > until; }
#else
    LX bool late() const { return false; }
#endif
    LX u32 bound_room() const { return 32 * size; }
    LX u32 out_room() const { return 256 * size; }
    // In words. The same as in names.rs
    LX static u64 words(u32 size) { return (768 * 4 + 1024 + 256 * 3 + 64 * 5 + 32 * 3 + 32 * 2 + 256 * 3) * (u64)size + 16 * sizeof(Frame) / 4; }
    LX void place(u32* m, u32 s) {
        size = s;
        t = (Term*)m; m += 4 * terms(); a = m; m += args(); bind = m; m += vars(); var_kind = m; m += vars(); trail = m; m += vars();
        goals = (Goal*)m; m += 5 * goal_room(); cands = (Cand*)m; m += 3 * cand_room(); frames = (Frame*)m; m += deep() * sizeof(Frame) / 4;
        bounds = m; m += bound_room(); equals = m; m += bound_room(); out = (Part*)m;
    }
};
static_assert(sizeof(Frame) == 48, "ROOM in names.rs");

struct Solver {
    World w;
    Room* r;
    Term* t; u32* a;
    u32 nt, na, nv, trail, goal_count, cand_count, bound_count, equal_count, env_bounds, env_equals;
    u32 from;            // the goal that needs the next ones
    u64 unsized_params, no_size; // of the item whose bounds count: those with ?Sized, and those with PointeeSized
    bool over, unsure;   // over: too much for the room. unsure: has something in it that is not known here
    bool infer;          // whether _ is a new variable
    bool coherence;      // whether what other crates could add counts
    u32 alias, alias_term; // while reading the bounds of an associated type or `impl Trait`: itself
    u32 around, around_term; // the one that it is an associated type of, if that has the bounds
    u32 steps;
    u32 site;   // for new goals
    u32 failed; // the goal that made run() say no

    LX void start(const World& world, Room* room) {
        w = world; r = room; t = r->t; a = r->a;
        nt = 1; na = SPARE_ARGS; t[0] = {TY_NONE, 0, 0, 0};
        early = false;
        nv = trail = goal_count = cand_count = bound_count = equal_count = env_bounds = env_equals = steps = 0;
        from = alias = around = site = NONE; failed = 0; unsized_params = no_size = 0; over = unsure = infer = coherence = false;
    }
    // --- terms ---
    LX u32 term(u32 kind, u32 value, u32 count) {
        if (nt == r->terms() || na + count > r->args() || count > SPARE_ARGS) { over = true; return 0; }
        t[nt] = {kind, value, na, count}; na += count;
        return nt++;
    }
    LX u32 slice(u32 count) { if (na + count > r->args() || count > SPARE_ARGS) { over = true; return 0; } na += count; return na - count; }
    LX u32 fresh(u32 kind = 0) { // 1: an integer, 2: a float
        if (nv == r->vars()) { over = true; return 0; }
        r->bind[nv] = NONE; r->var_kind[nv] = kind;
        return term(TY_VAR, nv++, 0);
    }
    LX u32 shallow(u32 x) const { while (t[x].kind == TY_VAR && r->bind[t[x].value] != NONE) x = r->bind[t[x].value]; return x; }
    LX u32 arg(u32 x, u32 k) const { return a[t[x].first + k]; }
    LX u32 self_of(u32 bound) const { return shallow(arg(bound, 0)); }
    LX bool automatic(u32 bound) const { return t[bound].kind == TY_BOUND && ((w.fact(t[bound].value).flags & W_AUTO) || same_trait(t[bound].value, L_SIZED) || same_trait(t[bound].value, L_META_SIZED)); }
    // Whether this is in the list already. Types that have each other as fields would otherwise fill it. Only for traits where a type may
    // need itself, and only if that is so for all goals that led here: with others in between, it would be a cycle that is not allowed.
    LX bool repeated(u32 x) {
        if (!automatic(x)) return false;
        u32 depth = 0;
        for (u32 p = from; p != NONE; p = r->goals[p].parent) if (!automatic(r->goals[p].term) || ++depth == 64) return false;
        const u32 self = self_of(x);
        for (u32 p = 0; p < goal_count; p++) {
            const u32 o = r->goals[p].term;
            if (t[o].kind != TY_BOUND || t[o].value != t[x].value) continue;
            const u32 other = self_of(o);
            if (t[other].kind == t[self].kind && t[other].value == t[self].value && unify(o, x, true)) return true;
        }
        return false;
    }
    LX void goal(u32 x, u32 target) { if (target == NONE && repeated(x)) return; if (goal_count == r->goal_room()) { over = true; return; } r->goals[goal_count++] = {x, target, from, 0, from == NONE ? site : r->goals[from].site}; }
    LX u32 project(u32 x) { const u32 v = fresh(); goal(x, v); return v; }
    LX void skip(u32& at) const { for (u32 left = 1; left; left--) left += w.parts[at++].count; }
    // Makes terms of the parts at `at`. params: where in `a` the parameters are, or NONE to keep them. Associated types become variables
    // with a goal. raw: not the outermost one
    LX_NOINLINE u32 read(u32& at, u32 params, bool raw = false) {
        struct Hole { u32 arg, left; bool object; } stack[64];
        u32 depth = 0, root = 0;
        for (bool first = true;; first = false) {
            const Part p = w.parts[at++];
            u32 x, in;
            bool open = false;
            if (p.kind == TY_PARAM && params != NONE) in = x = a[params + p.value];
            else if ((p.kind == TY_PROJECTION || p.kind == TY_OPAQUE) && (p.value == alias || p.value == around)) { at--; skip(at); in = x = p.value == alias ? alias_term : around_term; }
            else if (p.kind == TY_INFER && infer && !(depth && stack[depth - 1].object)) in = x = fresh();
            else {
                in = x = term(p.kind, p.value, p.count);
                if (p.kind == TY_PROJECTION && !(raw && first)) in = project(x);
                if (p.kind == TY_NONE || (p.kind == TY_OPAQUE && p.value == NONE)) unsure = true;
                open = p.count > 0;
            }
            const bool object = p.kind == TY_BOUND && depth > 0;
            if (!depth) root = in; else { Hole& h = stack[depth - 1]; a[h.arg++] = in; h.left--; h.object = false; }
            if (open) { if (depth == 64) { over = true; return 0; } stack[depth++] = {t[x].first, p.count, object}; }
            while (depth && !stack[depth - 1].left) depth--;
            if (!depth || over) return root;
        }
    }

    // --- making things equal ---
    LX Snap snap() const { return {nt, na, nv, trail, goal_count}; }
    LX void undo(const Snap& s) { while (trail > s.trail) r->bind[r->trail[--trail]] = NONE; nt = s.terms; na = s.args; nv = s.vars; goal_count = s.goals; }
    LX bool occurs(u32 v, u32 x) {
        u32 stack[128], depth = 0;
        stack[depth++] = x;
        for (u32 n = 0; depth; n++) {
            x = shallow(stack[--depth]);
            if (t[x].kind == TY_VAR && t[x].value == v) return true;
            if (n == 4096 || depth + t[x].count > 128) { over = true; return true; }
            for (u32 k = 0; k < t[x].count; k++) stack[depth++] = arg(x, k);
        }
        return false;
    }
    // v: the term of a variable. Must not call itself, like everything here: the stack of GPU threads is then too small, without a warning.
    LX bool set(u32 v, u32 x) {
        if (t[x].kind == TY_VAR && r->var_kind[t[v].value] && !r->var_kind[t[x].value]) { const u32 a = v; v = x; x = a; }
        const u32 k = t[v].value, kind = r->var_kind[k];
        if (t[x].kind == TY_VAR) {
            const u32 other = r->var_kind[t[x].value];
            if (kind && other && kind != other) return false;
        } else if (kind) { if (t[x].kind != TY_NONE && (t[x].kind != TY_THING || !(w.fact(t[x].value).flags & (kind == 1 ? W_INT : W_FLOAT)))) return false; }
        else if (occurs(k, x)) return false;
        if (trail == r->vars()) { over = true; return false; }
        r->bind[k] = x; r->trail[trail++] = k;
        return true;
    }
    // only: whether they are the same already
    LX_NOINLINE bool unify(u32 x, u32 y, bool only = false) {
        enum { ROOM = 160 };
        u32 stack[ROOM], depth = 0;
        stack[depth++] = x; stack[depth++] = y;
        for (u32 n = 0; depth; n++) {
            y = shallow(stack[--depth]); x = shallow(stack[--depth]);
            if (x == y) continue;
            if (n == 8192) { over = true; return false; }
            const Term &p = t[x], &q = t[y];
            if (p.kind == TY_VAR || q.kind == TY_VAR) {
                if (p.kind == q.kind && p.value == q.value) continue;
                if (only || !(p.kind == TY_VAR ? set(x, y) : set(y, x))) return false;
                continue;
            }
            if (p.kind == TY_NONE || q.kind == TY_NONE || p.kind == TY_CONST || q.kind == TY_CONST || (p.kind == q.kind && p.kind == TY_LITERAL)) { if (only) return false; unsure = true; continue; }
            if (p.kind != q.kind) return false;
            if (p.kind == TY_DYN) { // in any order
                for (u32 side = 0; side < 2; side++) {
                    const Term &m = side ? q : p, &o = side ? p : q;
                    for (u32 i = 0; i < m.count; i++) {
                        const Term& one = t[a[m.first + i]];
                        u32 k = 0;
                        while (k < o.count && !(t[a[o.first + k]].kind == one.kind && t[a[o.first + k]].value == one.value)) k++;
                        if (k == o.count) return false;
                        if (side) continue;
                        if (depth + 2 > ROOM) { over = true; return false; }
                        stack[depth++] = a[m.first + i]; stack[depth++] = a[o.first + k];
                    }
                }
                continue;
            }
            if (p.value != q.value || p.count != q.count) return false;
            if (depth + 2 * p.count > ROOM) { over = true; return false; }
            for (u32 k = p.count; k--;) { stack[depth++] = a[p.first + k]; stack[depth++] = a[q.first + k]; }
        }
        return true;
    }

    // --- bounds that are known ---
    LX void add_bound(u32 x, u32 first) {
        for (u32 k = first; k < bound_count; k++) if (unify(r->bounds[k], x, true)) return;
        if (bound_count == r->bound_room()) { over = true; return; }
        r->bounds[bound_count++] = x;
    }
    // 0: an ordinary condition, 1: ?Sized, 2: PointeeSized, where not even the size of a value is known
    LX u32 about_size(const Part& condition, const Part& bound) const { return condition.value == 2 || bound.value == w.lang[L_POINTEE_SIZED] ? 2 : condition.value & 3; }
    LX static bool about_self(const Part& s) { return s.kind == TY_PARAM && s.value == 0; }
    // Adds the conditions of f. Of traits only those about `Self`, which every type with the trait fulfills. Of associated types, those about it
    enum Which { ALL, OF_TRAIT, OF_ALIAS };
    LX void conditions(const Fact& f, u32 params, Which which, u32 first) {
        for (u32 c = 0; c < f.cond_count; c++) {
            u32 at = w.lists[f.conds + c];
            const Part p = w.parts[at++], b = w.parts[at], s = w.parts[at + 1];
            if (p.kind != TY_CONDITION || b.kind != TY_BOUND || !b.count) continue;
            const u32 size = about_size(p, b);
            if (size) { if (which == ALL && s.kind == TY_PARAM && s.value < 64) { unsized_params |= 1ull << s.value; if (size == 2) no_size |= 1ull << s.value; } continue; }
            if (which == OF_TRAIT && !about_self(s) && !(p.value & 4)) continue;
            if (which == OF_ALIAS && !((s.kind == TY_PROJECTION || s.kind == TY_OPAQUE) && s.value == alias)) continue;
            add_bound(read(at, params), first);
            for (u32 k = 1; k < p.count; k++) {
                at++;
                const u32 left = read(at, params, true), right = read(at, params), e = term(TY_EQUAL, 0, 2);
                a[t[e].first] = left; a[t[e].first + 1] = right;
                if (equal_count == r->bound_room()) { over = true; return; }
                r->equals[equal_count++] = e;
            }
        }
    }
    // Adds what the traits need
    LX void elaborate(u32 first) {
        for (u32 k = first; k < bound_count && !over; k++) {
            const u32 b = r->bounds[k];
            conditions(w.fact(t[b].value), t[b].first, OF_TRAIT, first);
        }
    }
    LX u32 identity(u32 params) { const u32 s = slice(params); for (u32 k = 0; k < params; k++) a[s + k] = term(TY_PARAM, k, 0); return s; }
    // What counts inside of an item
    LX_NOINLINE void environment(u32 f) {
        for (u32 i = f; i != NONE; i = w.facts[i].parent) {
            const Fact& x = w.facts[i];
            if (x.flags & W_TRAIT) {
                unsized_params |= 1;
                const u32 b = term(TY_BOUND, x.value, 0), first = identity(x.params);
                t[b].first = first; t[b].count = x.params;
                add_bound(b, 0);
            }
            conditions(x, NONE, ALL, 0);
        }
        elaborate(0);
        env_bounds = bound_count; env_equals = equal_count;
        early = true;
        run();
        early = false;
        // What nothing is known of stays like this. Conditions that cannot be true are not checked here.
        goal_count = 0;
    }

    // --- choosing ---
    LX bool same_trait(u32 thing, u32 l) const { return thing == w.lang[l]; }
    LX void candidate(u32 kind, u32 what) { if (cand_count == r->cand_room()) { over = true; return; } r->cands[cand_count++] = {kind, what, R_MAYBE}; }
    LX u32 impl_header(const Impl& x, u32& params) {
        const Fact& f = w.facts[x.fact];
        params = slice(f.params);
        for (u32 k = 0; k < f.params; k++) { const u32 v = fresh(); a[params + k] = v; }
        if (x.bound != NONE) { u32 at = x.bound; return read(at, params); }
        // Derived: Trait for Type<..>, or Trait<Type<..>> for Type<..>
        const u32 self = term(TY_THING, x.key / 32, 0);
        t[self].first = params; t[self].count = f.params;
        const u32 count = w.fact(x.trait).params, b = term(TY_BOUND, x.trait, count);
        for (u32 k = 0; k < count; k++) a[t[b].first + k] = self;
        return b;
    }
    LX bool could_match(u32 b, u32 kind, u32 what) {
        const Snap s = snap();
        const bool before = unsure;
        u32 params;
        const bool ok = unify(b, kind == C_IMPL ? impl_header(w.impls[what], params) : what);
        undo(s);
        unsure = before;
        return ok;
    }
    bool early; // in environment()
    LX void from_list(u32 b, u32 kind, u32 first, u32 end) {
        // While the conditions themselves are not solved, those about a type that is not known yet only count if there is nothing else.
        const u32 before = cand_count;
        for (u32 pass = 0; pass < (early ? 2u : 1u) && cand_count == before; pass++)
            for (u32 k = first; k < end; k++) {
                if (t[r->bounds[k]].value != t[b].value || (early && (t[self_of(r->bounds[k])].kind == TY_VAR) != (pass == 1))) continue;
                if (could_match(b, kind, r->bounds[k])) candidate(kind, r->bounds[k]);
            }
    }
    LX u32 alias_params(u32 self) {
        if (t[self].kind == TY_OPAQUE) return t[self].first;
        const u32 trait = arg(self, 0), n = t[trait].count, own = t[self].count - 1, params = slice(n + own);
        for (u32 k = 0; k < n; k++) a[params + k] = arg(trait, k);
        for (u32 k = 0; k < own; k++) a[params + n + k] = arg(self, 1 + k);
        return params;
    }
    // The bounds of the associated type or `impl Trait` `self`, after those of the environment
    LX void alias_bounds(u32 self) {
        alias = t[self].value; alias_term = self;
        conditions(w.fact(alias), alias_params(self), OF_ALIAS, env_bounds);
        // And for Item in `impl Iterator<Item: Trait>`
        for (u32 o = self; t[o].kind == TY_RIGID;) {
            o = self_of(arg(o, 0));
            if (t[o].kind != TY_RIGID && t[o].kind != TY_OPAQUE) break;
            around = t[o].value; around_term = o;
            conditions(w.fact(around), alias_params(o), OF_ALIAS, env_bounds);
        }
        alias = around = NONE;
        elaborate(env_bounds);
    }
    LX void object_bounds(u32 self) {
        for (u32 k = 0; k < t[self].count; k++) {
            const u32 x = arg(self, k);
            if (t[x].kind != TY_BOUND) continue;
            const u32 b = term(TY_BOUND, t[x].value, t[x].count);
            for (u32 i = 0; i < t[x].count; i++) a[t[b].first + i] = i ? arg(x, i) : self;
            add_bound(b, env_bounds);
        }
        elaborate(env_bounds);
    }
    LX void forget_bounds() { bound_count = env_bounds; equal_count = env_equals; }
    // Returns whether there are impls for this type
    LX bool impls(u32 b, u32 self) {
        const u32 trait = t[b].value;
        bool any = false;
        if (t[self].kind == TY_VAR && r->var_kind[t[self].value]) { // a number of a type that is not known yet
            static constexpr u32 whole_[] = {L_I8, L_I16, L_I32, L_I64, L_I128, L_ISIZE, L_U8, L_U16, L_U32, L_U64, L_U128, L_USIZE}, floats[] = {L_F16, L_F32, L_F64, L_F128};
            const bool int_ = r->var_kind[t[self].value] == 1;
            for (u32 k = 0; k < (int_ ? 13u : 5u); k++) {
                const u32 l = k ? w.lang[int_ ? whole_[k - 1] : floats[k - 1]] : NONE, key = k ? impl_key(TY_THING, l, 0) : 0;
                if (k && l == NONE) continue;
                for (u32 i = w.head[impl_bucket(trait, key, w.buckets)]; i != NONE; i = w.next[i]) if (w.impls[i].trait == trait && w.impls[i].key == key && could_match(b, C_IMPL, i)) { candidate(C_IMPL, i); any = true; }
            }
            return any;
        }
        if (t[self].kind == TY_VAR) {
            for (u32 i = w.trait_head[impl_bucket(trait, 0, w.buckets)]; i != NONE; i = w.trait_next[i]) if (w.impls[i].trait == trait && could_match(b, C_IMPL, i)) { candidate(C_IMPL, i); any = true; }
            return any;
        }
        const u32 key = impl_key(t[self].kind, t[self].value, t[self].count), first = cand_count;
        for (u32 pass = 0; pass < (key ? 2u : 1u); pass++) {
            const u32 x = pass ? key : 0;
            for (u32 i = w.head[impl_bucket(trait, x, w.buckets)]; i != NONE; i = w.next[i]) {
                if (w.impls[i].trait != trait || w.impls[i].key != x) continue;
                any = true;
                if (could_match(b, C_IMPL, i)) candidate(C_IMPL, i);
            }
        }
        // The order of the lists can change.
        for (u32 k = first + 1; k < cand_count; k++) for (u32 j = k; j > first && r->cands[j].what < r->cands[j - 1].what; j--) { const Cand c = r->cands[j]; r->cands[j] = r->cands[j - 1]; r->cands[j - 1] = c; }
        return any;
    }
    LX bool sized_param(u32 x) const { return !(t[x].value < 64 && unsized_params >> t[x].value & 1); }
    LX u32 sized(u32 b, u32 self, bool meta) {
        const Term& x = t[self];
        switch (x.kind) {
        case TY_SLICE: case TY_DYN: return meta ? R_YES : R_NO;
        case TY_THING: {
            const Fact& f = w.fact(x.value);
            if (f.flags & W_STR) return meta ? R_YES : R_NO;
            if (f.flags & W_EXTERN_TYPE) return R_NO;
            if (!(f.flags & W_STRUCT) || !f.list_count) return R_YES;
            u32 at = w.lists[f.list + f.list_count - 1];
            const u32 last = read(at, x.first);
            need(b, last);
            return R_YES;
        }
        case TY_TUPLE: if (x.count) need(b, a[x.first + x.count - 1]); return R_YES;
        case TY_PARAM: if (meta ? !(x.value < 64 && no_size >> x.value & 1) : sized_param(self)) return R_YES; break;
        case TY_RIGID: case TY_OPAQUE: {
            if (meta) return R_YES;
            const Fact& f = w.fact(x.value);
            bool may_not = false;
            for (u32 c = 0; c < f.cond_count; c++) { const u32 at = w.lists[f.conds + c]; may_not |= w.parts[at].kind == TY_CONDITION && w.parts[at].value & 3 && (w.parts[at + 2].kind == TY_PROJECTION || w.parts[at + 2].kind == TY_OPAQUE) && w.parts[at + 2].value == x.value; }
            if (!may_not) return R_YES;
            break;
        }
        default: return R_YES;
        }
        return NONE; // look for bounds
    }
    // The same trait for another type. derived: Trait<type> for type
    LX void need(u32 b, u32 type, bool derived = false) {
        const u32 n = t[b].count, x = term(TY_BOUND, t[b].value, n);
        for (u32 k = 0; k < n; k++) a[t[x].first + k] = k && !derived ? arg(b, k) : type;
        goal(x, NONE);
    }
    LX bool is_fn(u32 trait) const { return same_trait(trait, L_FN) || same_trait(trait, L_FN_MUT) || same_trait(trait, L_FN_ONCE); }
    // For types that the compiler knows the trait of. NONE: no candidate
    LX bool builtin(u32 trait, u32 self) const {
        const u32 k = t[self].kind;
        if (same_trait(trait, L_COPY) || same_trait(trait, L_CLONE)) return k == TY_TUPLE || k == TY_FN || k == TY_PATTERN || k == TY_ITEM;
        if (is_fn(trait)) return (k == TY_FN && !(t[self].value & 3)) || k == TY_CLOSURE || k == TY_ITEM;
        if (same_trait(trait, L_FUTURE)) return k == TY_ASYNC || (k == TY_OPAQUE && w.fact(t[self].value).flags & W_ASYNC);
        if (same_trait(trait, L_TUPLE)) return k == TY_TUPLE;
        if (same_trait(trait, L_FN_PTR)) return k == TY_FN;
        return same_trait(trait, L_DESTRUCT) || same_trait(trait, L_POINTEE) || same_trait(trait, L_DISCRIMINANT_KIND) || (w.fact(trait).flags & W_TRAIT_ALIAS);
    }
    LX void constituents(u32 b, u32 self) {
        const Term x = t[self];
        switch (x.kind) {
        case TY_REF: case TY_REF_MUT: case TY_POINTER: case TY_POINTER_MUT: case TY_SLICE: case TY_ARRAY: case TY_PATTERN: need(b, a[x.first]); return;
        case TY_TUPLE: for (u32 k = 0; k < x.count; k++) need(b, a[x.first + k]); return;
        case TY_THING: {
            const Fact& f = w.fact(x.value);
            if (f.flags & W_PHANTOM) { need(b, a[x.first]); return; }
            for (u32 k = 0; k < f.list_count; k++) { u32 at = w.lists[f.list + k]; need(b, read(at, x.first)); }
        }
        }
    }
    LX u32 tuple(const u32 first, u32 count) { const u32 x = term(TY_TUPLE, 0, 0); t[x].first = first; t[x].count = count; return x; }
    LX bool own_args(u32 projection, u32 x) { for (u32 k = 1; k < t[projection].count; k++) if (!unify(arg(projection, k), arg(x, k))) return false; return true; }
    LX bool rigid(const Goal& g) {
        const Term p = t[g.term];
        const u32 x = term(TY_RIGID, p.value, 0);
        t[x].first = p.first; t[x].count = p.count;
        return unify(g.target, x);
    }
    // Adds the conditions of something with these parameters as goals. derived: for an impl that #[derive] makes, for the type in `header`
    // around: how many of the parameters are of the trait or impl around it, which has conditions of its own about them
    LX void require(const Fact& f, u32 params, u32 header, bool derived, u32 around = 0) {
        u64 may_not = 0, no_meta = 0;
        // #[derive(Default)] asks nothing of the parameters of an enum
        const bool default_enum = derived && w.fact(t[header].value).flags & W_DEFAULT && !(f.flags & (W_STRUCT | W_UNION));
        for (u32 k = 0; k < f.cond_count; k++) {
            u32 at = w.lists[f.conds + k];
            const Part p = w.parts[at++], bound = w.parts[at], s = w.parts[at + 1];
            if (p.kind != TY_CONDITION || bound.kind != TY_BOUND) { unsure = true; continue; }
            const u32 size = about_size(p, bound);
            if (size) { if (s.kind == TY_PARAM && s.value < 64) { may_not |= 1ull << s.value; if (size == 2) no_meta |= 1ull << s.value; } continue; }
            goal(read(at, params), NONE);
            for (u32 i = 1; i < p.count; i++) { at++; const u32 left = read(at, params, true), right = read(at, params); goal(left, right); }
        }
        for (u32 k = around; k < f.params; k++) {
            if (k < 32 && f.consts >> k & 1) continue;
            const u32 type = a[params + k];
            if (!(k < 64 && no_meta >> k & 1)) { const u32 s = term(TY_BOUND, w.lang[k < 64 && may_not >> k & 1 ? L_META_SIZED : L_SIZED], 1); a[t[s].first] = type; goal(s, NONE); }
            if (derived && !default_enum) need(header, type, true);
        }
    }
    LX bool commit(u32 gi, const Cand& c) {
        const Goal g = r->goals[gi];
        const bool projects = t[g.term].kind == TY_PROJECTION;
        const u32 b = projects ? arg(g.term, 0) : g.term, self = self_of(b), trait = t[b].value;
        from = gi;
        switch (c.kind) {
        case C_BOUND: case C_ALIAS: case C_OBJECT: return unify(b, c.what) && (!projects || rigid(g));
        case C_AUTO: constituents(b, self); return true;
        case C_BUILTIN: return commit_builtin(g, projects, b, self, trait);
        }
        const Impl& x = w.impls[c.what];
        const Fact& f = w.facts[x.fact];
        u32 params;
        const u32 header = impl_header(x, params);
        if (!unify(b, header)) return false;
        if (x.negative) return false;
        const u32 before = goal_count;
        require(f, params, header, x.bound == NONE);
        if (coherence) supertraits(before);
        if (x.bound == NONE) for (u32 k = 0; k < f.list_count; k++) { // fields with T::Name in them
            u32 at = w.lists[f.list + k], end = at;
            for (skip(end); at < end;) {
                const Part p = w.parts[at], q = w.parts[at + 1 < end ? at + 1 : at], s = w.parts[at + 2 < end ? at + 2 : at];
                if (p.kind == TY_PROJECTION && q.kind == TY_BOUND && s.kind == TY_PARAM) need(header, read(at, params), true); else at++;
            }
        }
        if (!projects) return true;
        const u32 own = t[g.term].count - 1;
        for (u32 k = 0; k < f.list_count && x.bound != NONE; k++) {
            if (w.lists[f.list + 2 * k] != t[g.term].value) continue;
            const u32 all = slice(f.params + own);
            for (u32 i = 0; i < f.params; i++) a[all + i] = a[params + i];
            for (u32 i = 0; i < own; i++) a[all + f.params + i] = arg(g.term, 1 + i);
            u32 at = w.lists[f.list + 2 * k + 1];
            return unify(g.target, read(at, all));
        }
        const u32 by_default = w.fact(t[g.term].value).value;
        if (by_default == NONE) { unsure = true; return true; }
        const u32 n = t[b].count, all = slice(n + own);
        for (u32 i = 0; i < n; i++) a[all + i] = arg(b, i);
        for (u32 i = 0; i < own; i++) a[all + n + i] = arg(g.term, 1 + i);
        u32 at = by_default;
        return unify(g.target, read(at, all));
    }
    LX bool commit_builtin(const Goal& g, bool projects, u32 b, u32 self, u32 trait) {
        const Term x = t[self];
        if (w.fact(trait).flags & W_TRAIT_ALIAS) {
            const Fact& f = w.fact(trait);
            for (u32 k = 0; k < f.cond_count; k++) {
                u32 at = w.lists[f.conds + k];
                const Part p = w.parts[at++];
                if (p.kind != TY_CONDITION || about_size(p, w.parts[at])) continue;
                goal(read(at, t[b].first), NONE);
                for (u32 i = 1; i < p.count; i++) { at++; const u32 left = read(at, t[b].first, true), right = read(at, t[b].first); goal(left, right); }
            }
            return true;
        }
        if (is_fn(trait)) {
            if (!unify(arg(b, 1), tuple(x.first, x.count - 1))) return false;
            return !projects || unify(g.target, a[x.first + x.count - 1]);
        }
        if (same_trait(trait, L_COPY) || same_trait(trait, L_CLONE)) { if (x.kind != TY_FN && x.kind != TY_ITEM) constituents(b, self); return true; }
        if (!projects) return true;
        if (same_trait(t[g.term].value, L_FUTURE_OUTPUT)) return unify(g.target, a[x.first + x.count - 1]);
        if (same_trait(t[g.term].value, L_METADATA)) {
            if (x.kind == TY_SLICE || (x.kind == TY_THING && w.fact(x.value).flags & W_STR)) return unify(g.target, term(TY_THING, w.lang[L_USIZE], 0));
            u32 last = NONE;
            if (x.kind == TY_TUPLE && x.count) last = a[x.first + x.count - 1];
            if (x.kind == TY_THING) { const Fact& f = w.fact(x.value); if (f.flags & W_STRUCT && f.list_count) { u32 at = w.lists[f.list + f.list_count - 1]; last = read(at, x.first); } }
            if (last != NONE) {
                const u32 bound = term(TY_BOUND, trait, 1), p = term(TY_PROJECTION, t[g.term].value, 1);
                a[t[bound].first] = last; a[t[p].first] = bound;
                goal(p, g.target);
                return true;
            }
            if (x.kind != TY_DYN && ((x.kind != TY_PARAM && x.kind != TY_RIGID && x.kind != TY_OPAQUE) || sized(b, self, false) == R_YES)) return unify(g.target, term(TY_TUPLE, 0, 0));
        }
        if (x.kind == TY_PARAM || x.kind == TY_RIGID || x.kind == TY_OPAQUE) return rigid(g);
        unsure = true;
        return true;
    }
    // Whether one of the goals that led to this one is the same, or one that is done. NONE if not
    LX u32 known(u32 gi) {
        const u32 x = r->goals[gi].term;
        bool all = true;
        u32 depth = 0;
        for (u32 p = gi; p != NONE; p = r->goals[p].parent) {
            if (++depth == 64) { over = true; return R_MAYBE; }
            const u32 o = r->goals[p].term;
            if (t[o].kind != TY_BOUND) continue;
            all &= automatic(o);
            if (p != gi && t[o].value == t[x].value && unify(o, x, true)) return all ? R_YES : R_NO;
        }
        for (u32 p = 0; p < goal_count; p++) if (p != gi && r->goals[p].done && t[r->goals[p].term].kind == TY_BOUND && t[r->goals[p].term].value == t[x].value && unify(r->goals[p].term, x, true)) return R_YES;
        return NONE;
    }
    // Associated types that bounds name: R_YES if one of them is for this goal
    LX u32 from_equals(const Goal& g, u32 b, u32 first, u32 end) {
        u32 found = NONE;
        for (u32 k = first; k < end; k++) {
            const u32 e = r->equals[k], left = arg(e, 0);
            if (t[left].value != t[g.term].value) continue;
            const Snap s = snap();
            const bool before = unsure, ok = unify(b, arg(left, 0)) && own_args(g.term, left);
            undo(s); unsure = before;
            if (!ok) continue;
            if (found != NONE && !unify(arg(found, 1), arg(e, 1), true)) return R_MAYBE;
            if (found == NONE) found = e;
        }
        if (found == NONE) return NONE;
        const u32 left = arg(found, 0);
        // Another bound of the same trait can be meant as well.
        if (has_vars(b)) for (u32 k = 0; k < env_bounds; k++) {
            if (t[r->bounds[k]].value != t[b].value || unify(r->bounds[k], arg(left, 0), true)) continue;
            const Snap s = snap();
            const bool before = unsure, ok = unify(b, r->bounds[k]);
            undo(s); unsure = before;
            if (ok) return R_MAYBE;
        }
        return unify(b, arg(left, 0)) && own_args(g.term, left) && unify(g.target, arg(found, 1)) ? R_YES : R_NO;
    }
    // Solves one goal, where that can add others. R_TRY: there are several candidates, from `first` on
    // What x was when only the first `until` of the trail were bound
    LX u32 earlier(u32 x, u32 until) const {
        while (t[x].kind == TY_VAR && r->bind[t[x].value] != NONE) {
            for (u32 k = until; k < trail; k++) if (r->trail[k] == t[x].value) return x;
            x = r->bind[t[x].value];
        }
        return x;
    }
    // Whether x is the same as y was then, except for which variables are in them
    LX bool alike(u32 x, u32 y, u32 until) {
        enum { ROOM = 96, VARS = 16 };
        u32 stack[ROOM], depth = 0, from_[VARS], to[VARS], n = 0;
        stack[depth++] = x; stack[depth++] = y;
        while (depth) {
            y = earlier(stack[--depth], until); x = shallow(stack[--depth]);
            const Term &p = t[x], &q = t[y];
            if (p.kind != q.kind || p.count != q.count) return false;
            if (p.kind == TY_VAR) {
                u32 k = 0;
                if (r->var_kind[p.value] != r->var_kind[q.value]) return false;
                while (k < n && from_[k] != p.value && to[k] != q.value) k++;
                if (k == VARS || (k < n && (from_[k] != p.value || to[k] != q.value))) return false;
                from_[k] = p.value; to[k] = q.value; if (k == n) n++;
                continue;
            }
            if (p.value != q.value || depth + 2 * p.count > ROOM) return false;
            for (u32 k = 0; k < p.count; k++) { stack[depth++] = arg(x, k); stack[depth++] = a[t[y].first + k]; }
        }
        return true;
    }
    // Whether goal gi asks the same as one that needs it, about something that is not known. As rustc, this then gives no answer.
    LX bool circles(u32 gi, u32 depth) {
        const u32 x = r->goals[gi].term;
        bool open = false;
        if (t[x].kind != TY_BOUND) return false;
        for (u32 k = 0; k < t[x].count; k++) open |= t[arg(x, k)].kind == TY_VAR;
        for (u32 d = depth; open && d; d--) { const u32 o = r->goals[r->frames[d].goal].term; if (t[o].kind == TY_BOUND && t[o].value == t[x].value && alike(x, o, r->frames[d].snap.trail)) return true; }
        return false;
    }
    // For coherence: whether this crate knows all impls that there can be for a bound. Crates that use this one have their own types, and
    // the crates of a trait and a type can add an impl without that being a breaking change.
    LX bool knowable(u32 b) const {
        const u32 trait = t[b].value;
        bool ours = trait >= w.foreign || w.fact(trait).flags & W_FUNDAMENTAL;
        for (u32 k = 0; k < t[b].count; k++) {
            u32 x = shallow(arg(b, k));
            while ((t[x].kind == TY_REF || t[x].kind == TY_REF_MUT || (t[x].kind == TY_THING && w.fact(t[x].value).flags & W_FUNDAMENTAL)) && t[x].count) x = shallow(arg(x, 0));
            if (t[x].kind == TY_VAR && !r->var_kind[t[x].value]) return false;
            if (t[x].kind == TY_THING && t[x].value >= w.foreign) ours = true;
            if (t[x].kind == TY_DYN) for (u32 i = 0; i < t[x].count; i++) ours |= t[shallow(arg(x, i))].value >= w.foreign;
        }
        return ours;
    }
    // For coherence: what has a trait has what the trait needs as well. So if that is not possible, the first is not either.
    LX_NOINLINE void supertraits(u32 first) {
        for (u32 k = first; k < goal_count && k < first + 24; k++) {
            const u32 b = r->goals[k].term;
            if (t[b].kind != TY_BOUND || !t[b].count) continue;
            const Fact& f = w.fact(t[b].value);
            for (u32 c = 0; c < f.cond_count; c++) {
                u32 at = w.lists[f.conds + c];
                const Part p = w.parts[at++], x = w.parts[at];
                if (p.kind != TY_CONDITION || x.kind != TY_BOUND || !x.count || x.value == t[b].value || about_size(p, x) || !about_self(w.parts[at + 1])) continue;
                goal(read(at, t[b].first), NONE);
            }
        }
    }
    // Whether the compiler makes impls of a trait for some types, and this does not know which
    LX_NOINLINE bool hidden_impls(u32 trait) const {
        if (!(w.fact(trait).flags & W_SPECIAL)) return false;
        for (u32 l = 0; l < L_COUNT; l++) if (w.lang[l] == trait) return false;
        return true;
    }
    LX u32 select(u32 gi, u32& first) {
        const Goal g = r->goals[gi];
        const bool projects = t[g.term].kind == TY_PROJECTION;
        const u32 b = projects ? arg(g.term, 0) : g.term;
        if (t[b].kind != TY_BOUND || !t[b].count) { unsure = true; return R_MAYBE; }
        const u32 self = self_of(b), trait = t[b].value, k = t[self].kind;
        first = cand_count;
        from = gi;
        if (k == TY_NONE || k == TY_CONST || (k == TY_OPAQUE && t[self].value == NONE)) { unsure = true; return R_MAYBE; }
        if (k == TY_VAR && !r->var_kind[t[self].value]) return R_MAYBE;
        if (coherence && !knowable(b)) return R_MAYBE;
        if (!projects) {
            const u32 x = known(gi);
            if (x != NONE) return x;
            if (same_trait(trait, L_POINTEE_SIZED)) return R_YES;
            if (same_trait(trait, L_SIZED) || same_trait(trait, L_META_SIZED)) {
                for (u32 i = 0; i < env_bounds; i++) if (t[r->bounds[i]].value == trait && unify(r->bounds[i], b, true)) return R_YES;
                const u32 x = sized(b, self, same_trait(trait, L_META_SIZED));
                if (x != NONE) return x;
            }
            if (same_trait(trait, L_UNSIZE)) { unsure = true; return R_MAYBE; }
            // That depends on what they capture, which is only known after the body.
            if ((k == TY_CLOSURE || k == TY_ASYNC) && (w.fact(trait).flags & W_AUTO || same_trait(trait, L_COPY) || same_trait(trait, L_CLONE))) return R_MAYBE;
        } else {
            const u32 x = from_equals(g, b, 0, env_equals);
            if (x != NONE) return x;
            if (k == TY_DYN) for (u32 i = 0; i < t[self].count; i++) { const u32 o = arg(self, i); if (t[o].kind == TY_BINDING && t[o].value == t[g.term].value) return unify(g.target, arg(o, 0)) ? R_YES : R_NO; }
        }
        from_list(b, C_BOUND, 0, env_bounds);
        if (k == TY_RIGID || k == TY_OPAQUE || k == TY_DYN) {
            if (k == TY_DYN) object_bounds(self); else alias_bounds(self);
            if (projects) { const u32 x = from_equals(g, b, env_equals, equal_count); if (x != NONE) { forget_bounds(); cand_count = first; return x; } }
            from_list(b, k == TY_DYN ? C_OBJECT : C_ALIAS, env_bounds, bound_count);
            forget_bounds();
        }
        const bool any = impls(b, self);
        if (builtin(trait, self)) candidate(C_BUILTIN, 0);
        if (w.fact(trait).flags & W_AUTO && k == TY_OPAQUE && cand_count == first) { unsure = true; return R_MAYBE; } // the body tells
        if (w.fact(trait).flags & W_AUTO && !any && k != TY_OPAQUE) {
            if (k == TY_VAR) candidate(C_BUILTIN, 0);
            else if (!(k == TY_DYN || k == TY_PARAM || k == TY_RIGID || (k == TY_THING && w.fact(t[self].value).flags & W_EXTERN_TYPE))) candidate(C_AUTO, 0);
        }
        if (over) return R_MAYBE;
        if (cand_count == first) return R_NO;
        if (cand_count > first + 1) return R_TRY;
        const Cand c = r->cands[--cand_count];
        return commit(gi, c) ? R_YES : R_NO;
    }
    LX bool has_vars(u32 x) {
        u32 stack[128], depth = 0;
        stack[depth++] = x;
        while (depth) {
            x = shallow(stack[--depth]);
            if (t[x].kind == TY_VAR) return true;
            if (depth + t[x].count > 128) { over = true; return true; }
            for (u32 k = 0; k < t[x].count; k++) stack[depth++] = arg(x, k);
        }
        return false;
    }
    // Whether only yes or no is asked for
    LX bool settled(u32 x) { return t[x].kind == TY_BOUND && !has_vars(x); }
    // Whether everything that impl x is for, y is for as well
    LX bool special(u32 x, u32 y) {
        if (w.impls[x].bound == NONE || w.impls[y].bound == NONE) return false;
        const Snap s = snap();
        const bool before = unsure;
        u32 at = w.impls[x].bound, params;
        const u32 mine = read(at, NONE);
        const bool ok = unify(mine, impl_header(w.impls[y], params));
        undo(s); unsure = before;
        return ok;
    }
    // Which of the candidates that are left to take, or NONE
    LX u32 winner(u32 gi, u32 first, u32 end) {
        const u32 x = r->goals[gi].term, b = t[x].kind == TY_PROJECTION ? arg(x, 0) : x;
        const bool vars = has_vars(b);
        for (u32 kind = C_BOUND; kind <= C_OBJECT; kind++) {
            u32 found = NONE;
            for (u32 k = first; k < end; k++) {
                const Cand& c = r->cands[k];
                if (c.kind != kind || c.result == R_NO) continue;
                if (found == NONE) found = k;
                else if (!unify(r->cands[found].what, c.what, true) && (vars || kind == C_BOUND)) return NONE;
            }
            if (found != NONE) return found;
        }
        u32 found = NONE;
        for (u32 k = first; k < end; k++) {
            const Cand& c = r->cands[k];
            if (c.result == R_NO) continue;
            if (found == NONE) { found = k; continue; }
            const Cand& f = r->cands[found];
            if (c.kind != C_IMPL || f.kind != C_IMPL || vars) return NONE;
            if (special(c.what, f.what)) found = k; else if (!special(f.what, c.what)) return NONE;
        }
        return found;
    }
    // Goes through all goals until nothing changes. R_MAYBE: some have to wait for variables
    LX_NOINLINE u32 run(u32 first_goal = 0) {
        Frame* f = r->frames;
        u32 depth = 0;
        f[0] = {first_goal, first_goal, false, false, unsure, {}, 0, 0, 0, 0};
        unsure = false;
        for (;;) {
            Frame& x = f[depth];
            u32 result;
            if (over || ++steps > r->patience() || r->late()) { over = true; unsure = true; return R_MAYBE; }
            if (x.next == goal_count) {
                bool waits = false;
                for (u32 k = x.first; k < goal_count; k++) waits |= !r->goals[k].done;
                if (waits && x.progress) { x.next = x.first; x.progress = false; continue; }
                result = waits || unsure ? R_MAYBE : R_YES;
            } else {
                const u32 gi = x.next;
                if (r->goals[gi].done) { x.next++; continue; }
                u32 first = 0;
                if (circles(gi, depth)) { x.next++; continue; }
                result = select(gi, first);
                if (result == R_MAYBE) { x.next++; continue; }
                if (result == R_YES) { r->goals[gi].done = 1; x.progress = true; x.next++; continue; }
                if (result == R_TRY) {
                    if (depth + 1 == r->deep()) { over = true; continue; }
                    Frame& y = f[++depth];
                    y.goal = gi; y.cand = first; y.cand_end = cand_count; y.now = first;
                    y.outer_unsure = unsure;
                    attempt(y);
                    continue;
                }
            }
            // This list is done.
            for (;;) {
                if (!depth) { unsure |= f[0].outer_unsure; if (result == R_NO) failed = f[0].next; return result; }
                Frame& y = f[depth];
                r->cands[y.now].result = result;
                undo(y.snap);
                cand_count = y.cand_end;
                if (++y.now < y.cand_end) { attempt(y); break; }
                unsure = y.outer_unsure;
                depth--;
                bool any = false;
                for (u32 k = y.cand; k < y.cand_end; k++) any |= r->cands[k].result != R_NO;
                const u32 won = any ? winner(y.goal, y.cand, y.cand_end) : NONE;
                cand_count = y.cand;
                Frame& up = f[depth];
                if (won == NONE) { if (any) { up.next++; break; } result = R_NO; continue; }
                const Cand c = r->cands[won];
                // Solving it again would add nothing, and doubles the work of each level.
                if (c.result == R_YES && settled(r->goals[y.goal].term)) { r->goals[y.goal].done = 1; up.progress = true; up.next++; break; }
                if (commit(y.goal, c)) { r->goals[y.goal].done = 1; up.progress = true; up.next++; break; }
                result = R_NO;
            }
        }
    }
    LX void attempt(Frame& y) {
        y.snap = snap(); y.first = y.next = goal_count; y.progress = false;
        unsure = false;
        if (!commit(y.goal, r->cands[y.now])) { // the list fails at once: one goal that cannot be true
            const u32 x = term(TY_BOUND, w.lang[L_SIZED], 1), s = term(TY_SLICE, 0, 1);
            a[t[s].first] = s; a[t[x].first] = s;
            goal(x, NONE);
        }
    }

    // --- results ---
    // Writes a term as in types.h. Returns the size. keep: variables with a smaller number stay what they are
    LX_NOINLINE u32 write(u32 x, Part* out, u32 room, u32 keep = 0) {
        struct Level { u32 first, left; } stack[96];
        u32 depth = 0, size = 0;
        for (;;) {
            x = shallow(x);
            const Term p = t[x];
            if (size == room || depth == 96) { over = true; return 0; }
            out[size++] = {p.kind == TY_RIGID ? (u32)TY_PROJECTION : p.kind == TY_VAR && !(p.value < keep) ? (u32)TY_INFER : p.kind, p.kind == TY_VAR && !(p.value < keep) ? r->var_kind[p.value] : p.value, p.count};
            stack[depth++] = {p.first, p.count};
            while (depth && !stack[depth - 1].left) depth--;
            if (!depth) return size;
            Level& l = stack[depth - 1];
            x = a[l.first++]; l.left--;
        }
    }
};

// --- what this crate adds ---
// The local part of the world. Items come after the things of other crates.
struct LocalFacts : Types {
    const Part* written; const u32* written_at; // signatures, and where that of each node is
    u32 first_part;                            // what to add to these for World::parts
    const Fact* foreign_facts;

    LX u32 place(u32 j) const { return first_part + written_at[j]; }
    LX u32 fact_of(u32 j) const { return j == NONE ? NONE : t.foreign + which[j]; }
    const u32* hidden_at; u32 items; // the facts of `impl Trait` come after those of items
    // Whether node j makes a type that only its traits are known of
    LX bool hides(u32 j) const { return kind(j) == Y_IMPL ? made_for(j) == NONE && item_around(j) != NONE && which[item_around(j)] != NONE : item_kind(j) == I_FN && is_async(j); }
    LX u32 hidden_word(u32 j) const { return kind(j) == Y_IMPL ? from(j) : around.items[which[j]].name - 1; }
    LX Fact hidden_fact(u32 j) const {
        const u32 i = kind(j) == Y_IMPL ? item_around(j) : j;
        Fact f = fact(i);
        f.flags = W_OPAQUE | (kind(j) == Y_IMPL ? 0u : (u32)W_ASYNC); f.parent = f.value = NONE;
        return f;
    }
    // What bound j is a condition of, by its place after the facts of other crates, or NONE
    LX u32 condition_of(u32 j) const {
        if (kind(j) != N_BOUND) return NONE;
        u32 p = parent[j];
        for (; p != NONE && kind(p) != N_ITEM; p = parent[p]) { if (kind(p) == Y_OBJECT) return NONE; if (kind(p) == Y_IMPL && made_for(p) == NONE) return hides(p) ? items + hidden_at[p] : NONE; }
        if (p == NONE || which[p] == NONE) return NONE;
        if (item_kind(p) == I_IMPL) { u32 type, trait; impl_parts(p, type, trait); if (trait == j) return NONE; }
        return which[p];
    }
    LX bool has_fields(u32 k) const { return k == I_STRUCT || k == I_ENUM || k == I_UNION; }
    // The type or impl that has node j as a field or associated type, or NONE
    LX u32 member_of(u32 j) const {
        const u32 p = kind(j) == N_FIELD ? owner[j] : item_kind(j) == I_TYPE ? outer(j) : NONE, k = item_kind(p);
        if (kind(j) == N_FIELD) return has_fields(k) ? which[p] : NONE;
        if (k != I_IMPL) return NONE;
        u32 type, trait;
        impl_parts(p, type, trait);
        return trait != NONE && bound_trait(trait) != NONE ? which[p] : NONE;
    }
    LX u32 member_size(u32 j) const { return kind(j) == N_FIELD ? 1 : 2; }
    LX void member(u32 j, u32* out) const {
        if (kind(j) == N_FIELD) { out[0] = place(j); return; }
        u32 type, trait;
        impl_parts(outer(j), type, trait);
        out[0] = associated(bound_trait(trait), hash(around.items[which[j]].name)); out[1] = place(j);
    }
    // Without the lists
    LX Fact fact(u32 j) const {
        Fact f = {0, 0, 0, NONE, 0, 0, 0, 0, NONE};
        const u32 k = item_kind(j), own = own_params(j), before = params_before(j);
        f.params = all_params(j);
        for (u32 i = 0; i < own; i++) { const u32 p = from(l.param_at[l.rank[first(j)] + i]); if (before + i < 32 && p && at(p - 1) == K_CONST) f.consts |= 1u << (before + i); }
        f.parent = fact_of(outer(j));
        if (has_fields(k)) f.flags = W_ADT | (k == I_STRUCT ? (u32)W_STRUCT : k == I_UNION ? (u32)W_UNION : 0u);
        if (is_trait(j)) { f.flags = W_TRAIT | (k == I_TRAIT_ALIAS ? (u32)W_TRAIT_ALIAS : 0u); f.value = thing_of_item(j); }
        if (k == I_TRAIT) for (u32 i = around.items[which[j]].start; i < around.items[which[j]].name; i++) if (at(i) == K_AUTO) f.flags |= W_AUTO;
        if (k == I_TYPE && is_trait(outer(j)) && written[written_at[j]].kind != TY_NONE) f.value = place(j);
        if (k == I_TYPE && item_kind(owner[j]) == I_FOREIGN_MOD) f.flags = W_EXTERN_TYPE;
        return f;
    }
    // How many types of a signature to check
    LX u32 checked_parts(u32 j) const {
        const u32 k = item_kind(j);
        if (!(kind(j) == N_FIELD ? member_of(j) != NONE : kind(j) == N_ITEM && (k == I_FN || k == I_CONST || k == I_STATIC || k == I_IMPL))) return 0;
        const Part& p = written[written_at[j]];
        return k == I_FN ? p.count : p.kind != TY_NONE;
    }
    // The macro that the name or path at word x stands for, in an attribute of item j, or NONE. end: its last word
    LX u32 macro_at(u32 x, u32 j, u32& end) {
        u32 path[32], n = 0;
        for (end = x; path_sep(end + 1) && Parser::path_name(at(end + 3));) end += 3;
        for (u32 y = end; n < 32; y -= 3) { path[n++] = y; if (y < x + 3) break; }
        return follow(path, n, around.scope_at(around.items[which[j]].start), path_sep(x - 2) ? P_CRATES : P_ANYWHERE, PUBLIC, false, S_MACRO, NONE).res[S_MACRO];
    }
    // The impls that item j makes, where it can have several with #[derive]. out can be null.
    LX u32 impls_of(u32 j, Impl* out) {
        const u32 k = item_kind(j);
        u32 count = 0;
        if (k == I_IMPL) {
            u32 type, trait;
            impl_parts(j, type, trait);
            if (trait == NONE || bound_trait(trait) == NONE) return 0;
            if (out) {
                const Part* p = written + written_at[j];
                u32 x = 1;
                for (u32 left = 1; left; left--) left += p[x++].count;
                *out = {fact_of(j), bound_trait(trait), place(j) + x, impl_key(p[1].kind, p[1].value, p[1].count), at(word_before(trait)) == '!'};
            }
            return 1;
        }
        if (!has_fields(k)) return 0;
        const Item& it = around.items[which[j]];
        for (u32 i = it.start; i > 2;) {
            if (at(i - 1) == W_DOC || at(i - 1) == G_ITEM) { i--; continue; }
            if (at(i - 1) != ']' || w[i - 1].partner == NONE || w[i - 1].partner < 1 || at(w[i - 1].partner - 1) != '#') break;
            const u32 open = w[i - 1].partner, last = i - 1;
            i = open - 1;
            // cfg_attr can leave several in the same brackets.
            bool inside = false;
            for (u32 x = open + 1; x < last; x++) {
                if (invisible(at(x))) continue;
                if (!inside) {
                    u32 p = x - 1;
                    while (invisible(at(p))) p--;
                    if ((p == open || at(p) == ',') && (text(x, "derive") || text(x, "derive_const")) && at(x + 1) == '(') { inside = true; x++; }
                    else {
                        u32 end = x;
                        if ((p == open || at(p) == ',') && Parser::path_name(at(x)) && macro_at(x, j, end) != NONE) { if (out) out[count] = {fact_of(j), NONE, NONE, 0, 0}; count++; }
                        x = after(end) - 1;
                    }
                    continue;
                }
                if (at(x) == ')') { inside = false; continue; }
                if (!(Parser::path_name(at(x)) && (at(x + 1) == ')' || at(x + 1) == ','))) continue;
                u32 path[32], n = 0;
                for (u32 y = x; n < 32; y -= 3) { path[n++] = y; if (!path_sep(y - 2) || !Parser::path_name(at(y - 3))) break; }
                const u32 head = path[n - 1];
                const u32 res = follow(path, n, around.scope_at(it.start), path_sep(head - 2) ? P_CRATES : P_ANYWHERE, PUBLIC, false, S_MACRO, NONE).res[S_MACRO];
                if (res >= t.foreign || !(foreign_facts[res].flags & W_DERIVE)) { if (out) out[count] = {fact_of(j), NONE, NONE, 0, 0}; count++; continue; }
                if (out) out[count] = {fact_of(j), foreign_facts[res].value, NONE, impl_key(TY_THING, thing_of_item(j), 0), 0};
                count++;
            }
        }
        return count;
    }
};

// --- checking all types in signatures --- for tests/names.sh
// assoc: what to ask for, or NONE for whether there is an impl. All parameters of the trait are the type itself.
struct Question { u32 trait, assoc; };
#define QUESTION_WORDS 4u // room for two bits for each question
struct Checked { u32 node, part, flags, bits[QUESTION_WORDS]; u32 types, type_count; }; // types: where the parts are: the type itself, and then those of the questions with assoc
struct Checker : Solver {
    bool no_environment; // the bounds of the item did not fit
    bool lacked; // whether a limit was reached, also for only one question
    // The parts of a signature that are types of values. Returns how many, and sets where part k starts.
    LX u32 parts_of(u32 at, u32 k, u32& start, bool function) const {
        const Part p = w.parts[at];
        if (!(p.kind == TY_FN && function) && p.kind != TY_IMPL) { start = at; return 1; }
        start = at + 1;
        for (u32 i = 0; i < k; i++) skip(start);
        return p.kind == TY_IMPL ? 1 : p.count;
    }
    // What is left of something that had no room
    LX void clean() { cand_count = 0; from = alias = around = NONE; forget_bounds(); }
    // Returns the number of parts in `out`
    LX u32 check(u32 at, const Question* q, u32 count, Checked& c, Part* out, u32 room) {
        const Snap s = snap();
        u32 size = 0;
        for (u32 k = 0; k < QUESTION_WORDS; k++) c.bits[k] = 0;
        lacked = over; unsure = false; steps = 0;
        clean();
        const u32 type = read(at, NONE);
        const u32 result = run();
        c.flags = result | (over ? 4 : 0);
        if (result == R_YES) {
            size = write(type, out, room);
            goal_count = s.goals;
            for (u32 i = 0; i < count && !over; i++) {
                const Snap here = snap();
                steps = 0; unsure = false; from = NONE;
                clean();
                const u32 n = w.fact(q[i].trait).params, b = term(TY_BOUND, q[i].trait, n);
                for (u32 k = 0; k < n; k++) a[t[b].first + k] = type;
                u32 v = NONE;
                if (q[i].assoc == NONE) goal(b, NONE);
                else { const u32 p = term(TY_PROJECTION, q[i].assoc, 1); a[t[p].first] = b; v = project(p); }
                u32 x = run();
                if (over) { x = 3; over = false; lacked = true; if (r->size < BIG_ROOM) { undo(here); break; } }
                c.bits[i / 16] |= x << (2 * (i % 16));
                if (v != NONE && x == R_YES) size += write(v, out + size, room - size);
                undo(here);
            }
        }
        if (over) { c.flags |= 4; size = 0; lacked = true; }
        undo(s);
        over = no_environment;
        return size;
    }
};
