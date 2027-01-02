// The types of expressions and patterns in bodies. Follows the order of rustc_hir_typeck, since types can depend on it.
// What is not done here yet has the type TY_NONE. That spreads to all variables that it meets, so that nothing is guessed from
// incomplete knowledge. Without recursion: each node that is being checked has a frame, and functions continue where they were.
#pragma once
#include "solve.h"

#define FN_ITEM (1u << 31) // in the value of TY_FN, for functions themselves: these become TY_ITEM

// The syntax tree without N_GROUP: what is in them belongs to the node around them
struct Flat {
    const u32 *head, *next; // the first node inside, and the next one after each
    const u32* named;       // for words that are the name of a variant: its node
};

// How a type is expected. The value is only converted to it with HAS. HINT: for `as`. LIKE: a type without a size, behind a reference
enum Expect : u32 { NOTHING, HINT, LIKE, HAS, TAKES /* (a, b) in (a, b) = c */ };

enum Mode : u32 { MOVE, BY_REF, BY_REF_MUT, ANY_MODE /* not known */ };

// The functions and constants of traits, and of impls without one
enum MemberFlags : u32 { M_METHOD = 1 /* has self */, M_CONST = 2, M_HIDDEN = 4 /* unstable, or private in another crate */ };
struct Member {
    u64 name;
    u32 thing, of;  // of: the trait, or NONE
    u32 self, key;  // without a trait: where the type of the impl is, and its impl_key
    u32 place, flags; // place: where its type is
};
// Which traits modules have names for, maybe `_`
struct TraitName { u32 module, trait, vis; };
struct Members {
    const Member* list; const u32 *head, *next; u32 buckets; // by name
    const TraitName* traits; const u32 *trait_head, *trait_next; u32 trait_buckets; // by module and trait
};

// What is made for all bodies, in the same way on the CPU and the GPU. Each list is in order.
struct Flatten : LocalFacts {
    // The node around node j, or NONE
    LX u32 up(u32 j) const {
        if (kind(j) == N_GROUP) return NONE;
        u32 p = parent[j];
        while (p != NONE && kind(p) == N_GROUP) p = parent[p];
        return p;
    }
    // The word with the name of variant j, after attributes and `pub`
    LX u32 variant_name(u32 j) const {
        if (kind(j) == N_VARIANT) for (u32 i = from(j); i < to(j); i++) {
            const u32 c = at(i);
            if (c == '#') { i = w[i + 1].partner; continue; }
            if (c == G_VIS) { i = w[i].partner; continue; }
            if (c == K_PUB) { if (at(i + 1) == '(') i = w[i + 1].partner; continue; }
            if (Parser::path_name(c)) return i;
        }
        return NONE;
    }
    // Whether an import that stands for nothing has this name. It already has an error.
    LX bool failed_import(u32 m, u32 i, u32 except = NONE) const {
        for (;;) {
            for (u32 e = t.head[bucket(m, hash(i), t.buckets)]; e != NONE; e = t.next[e]) {
                const Entry& x = t.entries[e];
                if (e != except && x.name == hash(i) && x.module == m && (x.kind == E_IMPORT || x.kind == E_MODULE_ITSELF) && known[e].res[0] == NONE && known[e].res[1] == NONE && known[e].res[2] == NONE) return true;
            }
            if (t.scopes[m].normal == m || t.scopes[m].parent == NONE) return false;
            m = t.scopes[m].parent;
        }
    }
    // The attributes of an item have this word in them.
    LX bool marked(u32 item, const char* name) const {
        for (u32 i = around.items[item].start; i > 2;) {
            const u32 c = at(i - 1);
            if (c == W_DOC || c == G_ITEM) { i--; continue; }
            const u32 open = c == ']' ? w[i - 1].partner : NONE;
            if (open == NONE || !open || at(open - 1) != '#') return false;
            for (u32 k = open + 1; k < i - 1; k++) if (text(k, name)) return true;
            i = open - 1;
        }
        return false;
    }
    // Whether the crate starts with #![feature(..)]. Then other rules can count than those known here.
    LX_NOINLINE bool uses_features() const {
        for (u32 k = shift; k + 2 < n; k++) {
            if (at(k) == W_DOC || invisible(at(k))) continue;
            if (at(k) != '#' || at(k + 1) != '!' || w[k + 2].partner == NONE) return false;
            const u32 end = w[k + 2].partner;
            for (k += 3; k < end; k++) if (text(k, "feature") && at(k + 1) == '(') return true;
        }
        return false;
    }
    LX u32 outer_of(u32 j) const { return kind(j) == N_ITEM ? outer(j) : NONE; }
    // Whether node j is a member of a trait or an impl without one
    LX_NOINLINE bool is_member(u32 j) const {
        const u32 k = item_kind(j), in = kind(j) == N_ITEM ? outer(j) : NONE;
        if (in == NONE || which[j] == NONE || !(k == I_FN || k == I_CONST)) return false;
        if (is_trait(in)) return true;
        if (item_kind(in) != I_IMPL) return false;
        u32 type, trait;
        impl_parts(in, type, trait);
        return trait == NONE;
    }
    LX static bool pattern(u32 k) { return k >= P_WILD && k <= P_MACRO; }
    LX Member member_info(u32 j, const Part* parts, const u32* head, const u32* next) const {
        const u32 k = item_kind(j), in = outer(j);
        Member y = {hash(around.items[which[j]].name), thing_of_item(j), NONE, NONE, 0, place(j), k == I_CONST ? (u32)M_CONST : 0u};
        if (is_trait(in)) y.of = thing_of_item(in);
        else {
            y.self = place(in) + (parts[place(in)].kind == TY_IMPL);
            const Part& p = parts[y.self];
            y.key = impl_key(p.kind, p.value, p.count);
        }
        u32 c = head[j];
        while (c != NONE && kind(c) != N_PARAM) c = next[c];
        if (c != NONE) for (u32 i = from(c); i < to(c) && (head[c] == NONE || i < from(head[c]) || !pattern(kind(head[c]))); i++) if (at(i) == K_SELF) { y.flags |= M_METHOD; break; }
        return y;
    }
    // What is checked of node j, or NONE
    LX u32 body_of(const Flat& tree, u32 j) const {
        if (kind(j) != N_ITEM) return NONE;
        const u32 k = item_kind(j);
        u32 value = NONE;
        for (u32 c = tree.head[j]; c != NONE; c = tree.next[c]) if (k == I_FN ? kind(c) == N_BLOCK : (k == I_CONST || k == I_STATIC) && kind(c) < Y_SLICE) value = c;
        return value;
    }
    // Whether entry e is a name for a trait
    LX bool trait_name(const World& world, u32 e, TraitName& y) const {
        const Entry& x = t.entries[e];
        const u32 thing = x.kind == E_DEFINED ? x.a : x.kind == E_IMPORT ? known[e].res[S_TYPE] : NONE;
        if (thing == NONE || (thing >= world.foreign && ((thing - world.foreign) & 1 || world.fact_at[(thing - world.foreign) / 2] == NONE)) || !(world.fact(thing).flags & W_TRAIT)) return false;
        y = {x.module, thing, x.kind == E_DEFINED ? x.vis : known[e].vis[S_TYPE]};
        return true;
    }
};

struct Infer : Solver {
    struct Choice { u32 member, fixed, first; }; // fixed: what Self is, or NONE. first: whether it counts before the traits in scope
    enum { CHOICES = 64, STEPS = 24 };
    Members m;
    Choice choices[CHOICES]; u32 choice_count;
    bool private_choice; // whether there are others of this crate that are private
    bool hidden_choice; // whether there are others that are unstable or private
    bool was_const; // whether the last value() is a constant
    u32 own_count;  // how many types of their own functions have got
    struct Frame_ {
        u32 node, line, expect, how; // for patterns: the type of the value, and its Mode
        u32 c, x, y, z;
        u32 merged, pushed;          // for what several values can become: what they have in common, and how many there were
        u32 ends;                    // whether what comes after this is never reached. 0: it is, 1: maybe, 2: it is not
    };
    enum { DEEP_NODES = 256 };
    const Flatten* f;
    Flat tree;
    u32 *type_of, *seen;  // for each node: its type, and the one seen before it
    u32* type_of_word;    // for the names of variables
    u32 last_seen, depth, item, result;
    bool unsafe_body;     // whether all of it can do what needs `unsafe`
    bool lacked;          // whether a limit was met
    u32 broken;           // where something did not fit, so that nothing is known, or 0
    Frame_ frames[DEEP_NODES];

    LX void fail(u32 line) { if (!broken) broken = line; }
    // Errors in the source: a code and a node each. Only what is sure, as most of what does not fit can also be something not known here.
    enum { ERRORS = 32, IS_ERROR = 16 /* in the flags of Checked, with the code as part */, AT_WORD = 32 /* and a word as node */ };
    u32 wrong_code[ERRORS], wrong_node[ERRORS], wrong_flags[ERRORS], wrong_count, last_left; // last_left: the node that got a type last
    // Whether there can be impls that are not known, from macros that are not expanded
    LX bool impls_hidden() const {
        for (u32 i = w.trait_head[impl_bucket(NONE, 0, w.buckets)]; i != NONE; i = w.trait_next[i]) if (w.impls[i].trait == NONE) return true;
        return false;
    }
    LX void wrong_name(u32 code, u32 word) { wrong(code, word, IS_ERROR | AT_WORD); }
    LX_NOINLINE void wrong(u32 code, u32 node, u32 flags = IS_ERROR) {
        if (broken || over || ((code == 277 || code == 271 || code == 599) && impls_hidden())) return;
        for (u32 k = 0; k < wrong_count; k++) if (wrong_node[k] == node && wrong_flags[k] == flags) return;
        if (f->uses_features()) return;
        if (wrong_count < ERRORS) { wrong_code[wrong_count] = code; wrong_flags[wrong_count] = flags; wrong_node[wrong_count++] = node; }
    }
    // Whether all of a type is known. What stands for `impl Trait` is the same as the type behind it where that is defined, and
    // what an associated type is can depend on conditions.
    LX bool sure(u32 x) const {
        u32 stack[128], n = 0;
        for (stack[n++] = x; n;) {
            x = look(stack[--n]);
            const u32 k = t[x].kind;
            if (k == TY_NONE || k == TY_OPAQUE || k == TY_RIGID || n + t[x].count > 128) return false;
            for (u32 i = 0; i < t[x].count; i++) stack[n++] = arg(x, i);
        }
        return true;
    }
    LX void mismatch(u32 x, u32 y) { if (last_left != NONE && kind_of(x) != TY_NEVER && kind_of(y) != TY_NEVER && sure(x) && sure(y)) wrong(308, last_left); }
    // All goals. Where one is an error, the others go on without it.
    LX_NOINLINE u32 run_all() {
        for (;;) {
            from = NONE; steps = 0; cand_count = 0; forget_bounds();
            const u32 x = run();
            if (x != R_NO || over) return x;
            // A type does not have a trait, or an associated type is another one.
            Goal& g = r->goals[failed];
            const u32 before = wrong_count;
            const u32 trait = t[t[g.term].kind == TY_PROJECTION ? arg(g.term, 0) : g.term].value;
            if (g.site != NONE && !hidden_impls(trait) && sure(g.term) && (g.target == NONE || sure(g.target))) wrong(t[g.term].kind == TY_PROJECTION ? 271 : 277, g.site);
            if (never_count) wrong_count = before; // what never has a value can be () or !
            if (wrong_count == before) return x;
            g.done = 1;
            spoil(g.term); spoil(g.target);
        }
    }
    // --- terms ---
    LX u32 look(u32 x) const { return shallow(x); }
    LX u32 kind_of(u32 x) const { return t[shallow(x)].kind; }
    LX u32 make(u32 kind, u32 value = 0) { return term(kind, value, 0); }
    LX u32 make(u32 kind, u32 value, u32 x) { const u32 m = term(kind, value, 1); if (m) a[t[m].first] = x; return m; }
    LX u32 language(u32 l) { return w.lang[l] == NONE ? 0 : make(TY_THING, w.lang[l]); }
    LX bool is(u32 x, u32 l) const { const Term& p = t[look(x)]; return p.kind == TY_THING && p.value == w.lang[l]; }
    LX u32 flags_of(u32 x) const { const Term& p = t[look(x)]; return p.kind == TY_THING ? w.fact(p.value).flags : 0; }
    LX bool unknown(u32 x) const { return kind_of(x) == TY_NONE; }
    LX bool is_ref(u32 x) const { const u32 k = kind_of(x); return k == TY_REF || k == TY_REF_MUT; }
    LX bool open_var(u32 x) const { const u32 y = look(x); return t[y].kind == TY_VAR && !r->var_kind[t[y].value]; }
    LX u32 number(u32 x) const { const u32 y = look(x); return t[y].kind == TY_VAR ? r->var_kind[t[y].value] : 0; } // 1: integer, 2: float
    // Like shallow, but solves what is waiting if that is needed
    LX u32 known(u32 x) { x = look(x); if (open_var(x) && waiting()) { solve(); x = look(x); } return x; }
    LX bool waiting() const { for (u32 k = 0; k < goal_count; k++) if (!r->goals[k].done) return true; return false; }
    // Nothing more can be said about the variables in x.
    LX_NOINLINE void spoil(u32 x) {
        u32 stack[128], n = 0;
        if (x == NONE) return;
        for (stack[n++] = x; n;) {
            x = look(stack[--n]);
            if (t[x].kind == TY_VAR) { r->bind[t[x].value] = 0; if (trail == r->vars()) { over = true; return; } r->trail[trail++] = t[x].value; continue; }
            if (n + t[x].count > 128) { fail(__LINE__); return; }
            for (u32 k = 0; k < t[x].count; k++) stack[n++] = arg(x, k);
        }
    }
    // --- goals ---
    LX_NOINLINE void solve() {
        const bool before = unsure;
        const u32 x = run_all();
        if (x == R_NO || over) fail(__LINE__);
        unsure = before;
        // Those that are done are not needed any more.
        u32 n = 0;
        for (u32 k = 0; k < goal_count; k++) if (!r->goals[k].done) { r->goals[n] = r->goals[k]; r->goals[n++].parent = NONE; }
        goal_count = n; from = NONE;
        // What an associated type is will never be known if something in the goal is not.
        for (bool more = true; more && !broken;) {
            more = false;
            for (u32 k = 0; k < goal_count; k++) if (r->goals[k].target != NONE && open_var(r->goals[k].target) && has_unknown(r->goals[k].term)) { spoil(r->goals[k].target); more = true; }
        }
    }
    LX bool has_unknown(u32 x) const {
        u32 stack[128], n = 0;
        for (stack[n++] = x; n;) { x = look(stack[--n]); if (t[x].kind == TY_NONE || n + t[x].count > 128) return true; for (u32 k = 0; k < t[x].count; k++) stack[n++] = arg(x, k); }
        return false;
    }
    // An associated type of a trait, or NONE if the type does not have the trait, or 0
    LX_NOINLINE u32 associated(u32 trait, u32 name, u32 type, u32 other = NONE) {
        if (w.lang[trait] == NONE || w.lang[name] == NONE) return 0;
        const u32 first = goal_count, b = term(TY_BOUND, w.lang[trait], other == NONE ? 1 : 2), p = make(TY_PROJECTION, w.lang[name], b);
        if (!b || !p) return 0;
        a[t[b].first] = type;
        if (other != NONE) a[t[b].first + 1] = other;
        const Snap s = snap();
        from = NONE; steps = 0; cand_count = 0; forget_bounds();
        const bool before = unsure;
        const u32 v = project(p), x = run(first);
        const bool sure = !unsure;
        unsure = before; from = NONE;
        if (over) { fail(__LINE__); return 0; }
        if (x == R_NO) { undo(s); return NONE; }
        // What [_; 0][..] gives is known before the type of its elements is.
        if (x == R_MAYBE && sure && t[look(v)].kind != TY_VAR) return look(v);
        if (x == R_MAYBE || !sure) { undo(s); return 0; }
        goal_count = first;
        return look(v);
    }
    // Whether nothing of this type has the trait, whatever its parameter is
    LX_NOINLINE bool lacks(u32 trait, u32 type) {
        if (w.lang[trait] == NONE || !sure(type) || open_var(type)) return false;
        const Snap s = snap();
        const bool before = unsure;
        const u32 n = w.fact(w.lang[trait]).params, b = term(TY_BOUND, w.lang[trait], n), first = goal_count;
        for (u32 k = 0; k < n; k++) { const u32 v = k ? fresh() : type; a[t[b].first + k] = v; }
        from = NONE; steps = 0; cand_count = 0; forget_bounds();
        goal(b, NONE);
        const bool no = goal_count > first && run(first) == R_NO && !over;
        unsure = before; from = NONE;
        if (over) { fail(__LINE__); return false; }
        undo(s);
        return no;
    }
    // The same, but it can wait. Returns a variable.
    LX_NOINLINE u32 later(u32 trait, u32 name, u32 type, u32 other = NONE) {
        if (w.lang[trait] == NONE || w.lang[name] == NONE) return 0;
        const u32 b = term(TY_BOUND, w.lang[trait], other == NONE ? 1 : 2), p = make(TY_PROJECTION, w.lang[name], b);
        if (!b || !p) return 0;
        a[t[b].first] = type;
        if (other != NONE) a[t[b].first + 1] = other;
        from = NONE;
        return project(p);
    }

    // --- conversions ---
    LX bool try_unify(u32 x, u32 y) { const Snap s = snap(); const bool before = unsure,
        ok = (unsure = false, unify(x, y)), part = unsure; unsure = before; if (!ok) undo(s); else if (part) { spoil(x); spoil(y); } return ok; }
    LX void equal(u32 x, u32 y) { if (!try_unify(x, y)) { mismatch(x, y); spoil(x); spoil(y); } }
    // What * gives. NONE: nothing, 0: not known
    LX_NOINLINE u32 deref(u32 x) {
        x = known(x);
        const u32 k = t[x].kind;
        if (k == TY_REF || k == TY_REF_MUT) return known(arg(x, 0));
        if (k == TY_NONE || k == TY_VAR || k == TY_OPAQUE) return number(x) ? NONE : 0;
        if (k != TY_THING && k != TY_PARAM && k != TY_RIGID) return NONE;
        if (k == TY_THING && !(w.fact(t[x].value).flags & W_ADT)) return NONE;
        if (waiting() && has_vars(x)) solve(); // like Pin<&mut _>
        return associated(L_DEREF, L_DEREF_TARGET, x);
    }
    LX static bool is_pointer(u32 k) { return k == TY_REF || k == TY_REF_MUT || k == TY_POINTER || k == TY_POINTER_MUT; }
    // Converts a value of type x to type e where the language does that, and returns what it is then
    // For the end of the body: variables that are `!` if nothing else is known, and casts to types with `_` in them (pairs)
    enum { KEPT = 64 };
    u32 nevers[KEPT], casts[KEPT], never_count, cast_count;
    LX void keep(u32* list, u32& n, u32 x) { if (n < KEPT) list[n++] = x; else spoil(x); }
    // Struct<[A; 3]> to Struct<[A]>, or to Struct<dyn B>: behind a pointer, the last field can lose its size
    LX_NOINLINE bool unsize_struct(u32 s, u32 d) {
        for (u32 level = 0; level < 8; level++) {
            s = look(s); d = look(d);
            if (t[s].kind != TY_THING || t[d].kind != TY_THING || t[s].value != t[d].value || !(flags_of(s) & W_STRUCT)) return false;
            u32 i = NONE;
            for (u32 k = 0; k < t[s].count; k++) {
                const u32 pk = kind_of(arg(s, k)), qk = kind_of(arg(d, k));
                if ((no_size(qk) && pk != qk) || (i == NONE && qk == TY_THING && pk == TY_THING && !unify(arg(s, k), arg(d, k), true))) i = k;
            }
            if (i == NONE) return false;
            const u32 p = look(arg(s, i)), q = look(arg(d, i));
            if (t[p].kind == TY_NONE || open_var(p) || (t[q].kind == TY_SLICE && t[p].kind != TY_ARRAY)) return false;
            for (u32 k = 0; k < t[s].count; k++) if (k != i) equal(arg(s, k), arg(d, k));
            if (t[q].kind == TY_DYN) { unsize(p, q); return true; }
            if (t[q].kind == TY_SLICE) { equal(arg(p, 0), arg(q, 0)); return true; }
            s = p; d = q;
        }
        return false;
    }
    LX_NOINLINE u32 coerce(u32 x, u32 e) {
        if (waiting() && ((is_pointer(kind_of(x)) && has_vars(x)) || (is_pointer(kind_of(e)) && has_vars(e)))) solve(); // what &_ is decides how it is converted
        x = look(x); e = known(e);
        const u32 k = t[x].kind, to = t[e].kind;
        if (k == TY_NONE || to == TY_NONE) { spoil(x); spoil(e); return e; }
        if (k == TY_NEVER) { if (open_var(e)) keep(nevers, never_count, e); return e; }
        if ((k == TY_ITEM || k == TY_CLOSURE) && to == TY_FN && t[x].count == t[e].count) { for (u32 i = 0; i < t[x].count; i++) equal(arg(x, i), arg(e, i)); return e; }
        if (k == TY_VAR || to == TY_VAR) { equal(x, e); return e; }
        if (k == TY_FN && to == TY_FN && t[x].value != t[e].value && (t[x].value | 1) == t[e].value && t[x].count == t[e].count) { for (u32 i = 0; i < t[x].count; i++) equal(arg(x, i), arg(e, i)); return e; } // fn to unsafe fn
        if (is_pointer(k) && is_pointer(to)) {
            u32 from_ = look(arg(x, 0));
            // What can only be read does not become something to write to, and a pointer no reference.
            if (((to == TY_REF_MUT || to == TY_POINTER_MUT) && (k == TY_REF || k == TY_POINTER)) || ((to == TY_REF || to == TY_REF_MUT) && (k == TY_POINTER || k == TY_POINTER_MUT))) { mismatch(x, e); spoil(x); spoil(e); return e; }
            const u32 want = look(arg(e, 0)), fk = t[from_].kind, wk = t[want].kind;
            if (wk == TY_SLICE && fk == TY_ARRAY) { equal(arg(from_, 0), arg(want, 0)); return e; }
            if (wk == TY_DYN && !open_var(from_) && fk != TY_NONE) { if (fk != TY_DYN) unsize(from_, want); else if (!try_unify(from_, want)) { spoil(from_); spoil(want); } return e; }
            if (try_unify(from_, want) || unsize_struct(from_, want)) return e;
            if (to == TY_REF || to == TY_REF_MUT) for (u32 n = 0; n < 16; n++) {
                from_ = deref(from_);
                if (from_ == NONE || !from_) break;
                if (try_unify(from_, want)) return e;
            }
            if (!has_vars(x)) mismatch(x, e);
            spoil(x); spoil(e);
            return e;
        }
        // Box<T> to Box<dyn A>, and the like
        for (u32 s = x, d = e; t[s].kind == TY_THING && t[d].kind == TY_THING && t[s].value == t[d].value && t[s].count;) {
            const u32 p = look(arg(s, 0)), q = look(arg(d, 0)), pk = t[p].kind, qk = t[q].kind;
            const bool object = qk == TY_DYN && pk != TY_DYN, list_ = qk == TY_SLICE && pk == TY_ARRAY;
            if (pk == TY_NONE || open_var(p)) break;
            if (pk == TY_DYN && qk == TY_DYN) { if (!try_unify(p, q)) { spoil(p); spoil(q); } return e; } // dyn A + Send to dyn A
            if (is_pointer(pk) && is_pointer(qk)) { // Cell<&A> to Cell<&dyn B>
                const u32 m = look(arg(p, 0)), n = look(arg(q, 0)), mk = t[m].kind, nk = t[n].kind;
                if (nk == TY_DYN && mk != TY_DYN && mk != TY_NONE && !open_var(m)) { unsize(m, n); return e; }
                if (nk == TY_SLICE && mk == TY_ARRAY) { equal(arg(m, 0), arg(n, 0)); return e; }
                break;
            }
            if (!object && !list_ && !(pk == TY_THING && qk == TY_THING)) break;
            for (u32 i = 1; i < t[s].count; i++) equal(arg(s, i), arg(d, i));
            if (object) { unsize(p, q); return e; }
            if (list_) { equal(arg(p, 0), arg(q, 0)); return e; }
            s = p; d = q;
        }
        equal(x, e);
        return e;
    }
    // A value of type s is used as `dyn` d: it has to have the traits
    LX_NOINLINE void unsize(u32 s, u32 d) {
        u32 first = NONE;
        for (u32 k = 0; k < t[d].count; k++) {
            const u32 x = look(arg(d, k));
            if (t[x].kind == TY_BOUND) {
                const u32 n = t[x].count, b = term(TY_BOUND, t[x].value, n);
                for (u32 i = 0; i < n; i++) a[t[b].first + i] = i ? arg(x, i) : s;
                if (first == NONE) first = b;
                from = NONE; goal(b, NONE);
            } else if (t[x].kind == TY_BINDING && first != NONE) {
                const u32 in = w.fact(t[x].value).parent;
                if (in == NONE) { spoil(s); spoil(d); return; }
                const u32 trait = w.facts[in].value, n = w.facts[in].params;
                const bool call_ = t[x].value == w.lang[L_OUTPUT];
                if (!call_ && trait != t[first].value && n != 1) { spoil(s); spoil(d); return; }
                const u32 b = term(TY_BOUND, trait, n), p = make(TY_PROJECTION, t[x].value, b);
                for (u32 i = 0; i < n; i++) a[t[b].first + i] = i ? arg(first, i) : s;
                from = NONE; goal(p, arg(x, 0));
            } else if (t[x].kind == TY_NONE) { spoil(s); spoil(d); return; }
        }
    }
    // Adds a value of type x to what the node becomes
    LX_NOINLINE void merge(Frame_& g, u32 x) {
        x = look(x);
        if (!g.pushed++) { g.merged = coerce(x, g.y); return; }
        if ((t[x].kind == TY_ITEM || t[x].kind == TY_CLOSURE) && kind_of(g.merged) == TY_FN) { coerce(x, g.merged); return; }
        if (t[x].kind == TY_NEVER) return;
        const u32 m = look(g.merged);
        if (unknown(x) || unknown(m)) { spoil(x); spoil(m); g.merged = 0; return; }
        if (try_unify(x, m)) return;
        // The earlier one can become the later one as well: &mut to &, and both to pointers.
        const u32 from_ = t[m].kind, to_ = t[x].kind;
        if ((from_ == TY_REF_MUT && to_ == TY_REF) || (from_ == TY_POINTER_MUT && to_ == TY_POINTER) || (is_ref(m) && (to_ == TY_POINTER || to_ == TY_POINTER_MUT))) { coerce(m, x); g.merged = x; return; }
        if (is_ref(m) && is_ref(x) && !unify(arg(m, 0), arg(x, 0), true)) {
            u32 y = arg(m, 0);
            for (u32 k = 0; k < 16; k++) {
                y = deref(y);
                if (!y || y == NONE || unknown(y) || open_var(y)) break;
                if (unify(y, arg(x, 0), true)) { coerce(m, x); g.merged = x; return; } // &Vec<A> to &[A]
            }
        }
        if (is_pointer(to_) && is_pointer(from_)) {
            if (kind_of(arg(m, 0)) == TY_ARRAY && kind_of(arg(x, 0)) == TY_SLICE) { coerce(m, x); g.merged = x; } else coerce(x, m);
            return;
        }
        if (t[x].kind == TY_THING && t[m].kind == TY_THING && t[x].count && t[m].count && kind_of(arg(x, 0)) == TY_DYN && kind_of(arg(m, 0)) != TY_DYN) { coerce(m, x); g.merged = x; return; }
        if (t[x].kind == TY_THING && t[m].kind == TY_THING) { coerce(x, m); return; } // Arc<A> and Arc<dyn B>
        // Two closures, or one and a function, become a pointer to a function.
        const u32 xk = t[x].kind, mk = t[m].kind, n = t[m].count;
        if ((xk == TY_CLOSURE && (mk == TY_CLOSURE || mk == TY_ITEM)) || (xk == TY_ITEM && mk == TY_CLOSURE)) {
            if (t[x].count == n) {
                const u32 y = term(TY_FN, 0, n);
                for (u32 k = 0; k < n; k++) { a[t[y].first + k] = arg(m, k); equal(arg(x, k), arg(m, k)); }
                g.merged = y;
                return;
            }
        }
        if (xk != TY_ITEM && mk != TY_ITEM && xk != TY_CLOSURE && mk != TY_CLOSURE && mk != TY_NEVER) mismatch(x, m);
        spoil(x); spoil(m); g.merged = 0;
    }
    // What the values of a node are converted to
    LX u32 target(const Frame_& g) { return g.how == HAS ? g.expect : fresh(); }

    // --- paths ---
    LX u32 at(u32 i) const { return f->at(i); }
    LX u32 kids(u32 j) const { return tree.head[j]; }
    LX u32 kind(u32 j) const { return j == NONE ? NONE : f->kind(j); }
    LX static bool is_type(u32 k) { return k >= Y_SLICE && k <= Y_VARIADIC; }
    LX static bool is_pattern(u32 k) { return k >= P_WILD && k <= P_MACRO; }
    LX static bool is_expr(u32 k) { return k < Y_SLICE; }
    LX u32 written_type(u32 y, bool holes = true) { // as it is in the program
        u32 p = f->place(y);
        infer = holes; from = NONE;
        const u32 x = read(p, NONE);
        infer = false;
        return x;
    }
    // The parameters of a thing with this fact, as in `f::<A, B>` at node j
    // The same for a function or constant of a trait: <Self as Trait<A>>::name::<B>, or Trait::<A>::name::<B>
    LX_NOINLINE u32 trait_parameters(u32 j, const Fact& x) {
        const u32 before = w.facts[x.parent].params, s = fresh_slice(x.params);
        u32 p[32], count = 0, start = 0, as = NONE, i = f->from(j), own = before, of_trait = 1;
        bool too_long = false, good = true, self = false;
        while (invisible(at(i))) i++;
        const bool typed = at(i) == '<';
        f->names(typed ? f->skip_angles(i, as) + 2 : i, p, count, start, too_long);
        if (!count || too_long) good = false;
        for (u32 c = kids(j); good && c != NONE; c = tree.next[c]) {
            const u32 k = kind(c);
            if (k == N_LIFETIME) continue;
            if (!is_type(k) && !is_expr(k) && k != N_BLOCK) { good = false; break; }
            u32& to = f->from(c) > p[count - 1] ? own : of_trait;
            const u32 y = is_type(k) ? written_type(c) : length(c);
            if (typed && !self) { a[s] = y; self = true; continue; }
            if (to >= (&to == &own ? x.params : before)) good = false; else a[s + to++] = y;
        }
        if (!good) for (u32 k = 0; k < x.params; k++) a[s + k] = 0;
        return s;
    }
    LX_NOINLINE u32 parameters(u32 j, const Fact& x) {
        if (j != NONE && x.parent != NONE && w.facts[x.parent].flags & W_TRAIT && kind(j) == E_PATH) return trait_parameters(j, x);
        u32 written[32], n = 0;
        bool good = true;
        if (j != NONE) for (u32 c = kids(j); c != NONE; c = tree.next[c]) {
            const u32 k = kind(c);
            if (k == N_LIFETIME) continue;
            if (k == E_LITERAL || k == E_BLOCK || k == E_UNARY) { if (kind(j) == E_STRUCT && !before_fields(c)) break; }
            if (!is_type(k) && !(k == E_LITERAL || k == E_BLOCK || k == N_BLOCK || k == E_UNARY)) break;
            if (n == 32) good = false; else written[n++] = is_type(k) ? written_type(c) : length(c);
        }
        const u32 s = slice(x.params);
        for (u32 k = 0; k < x.params; k++) a[s + k] = good && n == x.params ? written[k] : n ? 0 : x.consts >> (k & 31) & 1 && k < 32 ? fresh() : fresh();
        return s;
    }
    LX u32 enum_of(u32 variant) const { u32 p = f->parent[variant]; while (p != NONE && f->kind(p) == N_GROUP) p = f->parent[p]; return p; }
    LX u32 field_type(u32 field) const { for (u32 c = kids(field); c != NONE; c = tree.next[c]) if (is_type(kind(c))) return c; return NONE; }
    // A struct or variant: the type that it makes, and where its fields are
    struct Shape { u32 type, node, fact; };
    LX Shape shape(u32 j, u32 thing) { // node j has the path
        const u32 foreign = w.foreign;
        if (thing >= foreign) {
            const u32 word = (thing - foreign) / 2;
            u32 v = f->node_of_thing(foreign + 2 * word), owner = v;
            if (v == NONE) { v = tree.named[word]; if (v == NONE) return {0, NONE, NONE}; owner = enum_of(v); }
            if (owner != NONE && f->item_kind(owner) == I_TYPE && f->outer(owner) == NONE) return shape_of(read_at(f->place(owner), parameters(j, w.fact(f->thing_of_item(owner)))));
            if (owner == NONE || kind(owner) != N_ITEM || !f->has_fields(f->item_kind(owner))) return {0, NONE, NONE};
            const u32 adt = f->thing_of_item(owner);
            const Fact& x = w.fact(adt);
            const u32 args = parameters(j, x), type = make(TY_THING, adt);
            t[type].first = args; t[type].count = x.params;
            from = NONE; require(x, args, 0, false);
            return {type, v, NONE};
        }
        const Fact& x = w.facts[thing];
        if (x.flags & W_ALIAS) return shape_of(read_at(x.value, parameters(j, x)));
        if (!(x.flags & (W_ADT | W_VARIANT)) || x.value == NONE) return {0, NONE, NONE};
        const u32 args = parameters(j, x), type = make(TY_THING, x.value);
        t[type].first = args; t[type].count = x.params;
        from = NONE; require(w.facts[x.value], args, 0, false);
        return {type, NONE, thing};
    }
    LX u32 read_at(u32 place, u32 params) { u32 p = place; from = NONE; return read(p, params); }
    // The type of field number k, or with this name (for a number as well, if it is in the source). NONE: there is none, 0: not known
    LX_NOINLINE u32 field(const Shape& s, u32 k, u64 name) {
        const u32 args = t[look(s.type)].first;
        if (s.node != NONE) {
            for (u32 c = kids(s.node), n = 0; c != NONE; c = tree.next[c]) {
                if (kind(c) != N_FIELD) continue;
                const u32 y = field_type(c);
                if (y == NONE) return 0;
                const u32 colon = f->word_before(y);
                const bool has_name = at(colon) == ':';
                if (k == NONE ? has_name && f->hash(colon - 1) == name : n == k && !(name && has_name)) return read_at(f->place(c), args);
                n++;
            }
            return NONE;
        }
        if (s.fact == NONE) return 0;
        const Fact& x = w.facts[s.fact];
        for (u32 n = 0; n < x.list_count; n++) {
            const u32* h = w.lists + x.list + x.list_count + 2 * n;
            if (name ? (h[0] | (u64)h[1] << 32) == name : n == k) return read_at(w.lists[x.list + n], args);
        }
        return NONE;
    }
    LX u32 field_count(const Shape& s) const {
        if (s.node == NONE) return s.fact == NONE ? 0 : w.facts[s.fact].list_count;
        u32 n = 0;
        for (u32 c = kids(s.node); c != NONE; c = tree.next[c]) n += kind(c) == N_FIELD;
        return n;
    }
    // The type of a struct whose value has this type
    LX Shape shape_of(u32 x) const {
        x = look(x);
        if (t[x].kind != TY_THING) return {x, NONE, NONE};
        const u32 thing = t[x].value, fl = w.fact(thing).flags;
        if (!(fl & W_ADT)) return {x, NONE, NONE};
        return {x, thing < w.foreign ? NONE : f->node_of_thing(thing), thing < w.foreign ? thing : NONE};
    }
    LX bool has_fields(const Shape& s) const { return s.node != NONE || s.fact != NONE; }
    // A function from its fields to it, or the type alone if it has none
    // Functions have types of their own. TAKES_MORE: after its parameters, as in C
    enum : u32 { TAKES_MORE = 1u << 31, NEEDS_UNSAFE = 1u << 30 };
    LX void own_type(u32 x) { const u32 more = (t[x].value & F_VARIADIC ? (u32)TAKES_MORE : 0) | (t[x].value & F_UNSAFE ? (u32)NEEDS_UNSAFE : 0); t[x].kind = TY_ITEM; t[x].value = own_count++ | more; }
    LX_NOINLINE u32 constructor(const Shape& s, bool call) {
        if (!s.type) return 0;
        if (!call) return s.type;
        const u32 n = field_count(s), x = term(TY_ITEM, own_count++, n + 1);
        if (!x) return 0;
        for (u32 k = 0; k < n; k++) { const u32 y = field(s, k, 0); a[t[x].first + k] = y == NONE ? 0 : y; }
        a[t[x].first + n] = s.type;
        return x;
    }
    LX bool tuple_like(u32 node) const { for (u32 c = kids(node); c != NONE; c = tree.next[c]) if (kind(c) == N_FIELD) { const u32 y = field_type(c); return y != NONE && at(f->word_before(y)) != ':'; } return empty_tuple(node); }
    LX bool empty_tuple(u32 node) const { // struct A();
        u32 i = f->to(node) - 1;
        if (at(i) == ';') i--;
        return at(i) == ')' && f->w[i].partner == i - 1 && (Parser::path_name(at(i - 2)) || (kind(node) == N_ITEM && at(i - 2) == '>')) && (kind(node) != N_VARIANT || f->variant_name(node) == i - 2);
    }
    // Conditions of a function, and of the impl or trait around it
    LX_NOINLINE void conditions_of(u32 fact, u32 params) {
        for (u32 k = fact; k != NONE; k = w.facts[k].parent) {
            const Fact& x = w.facts[k];
            from = NONE;
            if (!(x.flags & W_TRAIT)) require(x, params, 0, false, x.parent == NONE ? 0 : w.facts[x.parent].params);
            else { const u32 b = term(TY_BOUND, x.value, x.params); for (u32 i = 0; i < x.params; i++) a[t[b].first + i] = a[params + i]; goal(b, NONE); }
        }
    }
    // The type of a path that stands for a value
    LX_NOINLINE u32 value(u32 j) {
        const Answer& p = f->answers[j];
        was_const = false;
        if (p.rest) return p.rest == 1 || Types::has_front(p) ? of_type(j) : 0;
        if (p.kind == A_PARAM) { // a constant
            const u32 n = f->l.param_node[p.value];
            for (u32 c = n == NONE ? NONE : kids(n); c != NONE; c = tree.next[c]) if (is_type(kind(c))) return read_at(f->place(c), NONE);
            return 0;
        }
        if (p.kind == A_LOCAL) return type_of_word[p.value] == NONE ? 0 : type_of_word[p.value];
        if (p.kind == A_SELF_CTOR) {
            const Shape s = shape_of(self_type(p.value));
            return has_fields(s) && s.node != NONE ? constructor(s, tuple_like(s.node)) : 0;
        }
        if (p.kind != A_THING) return 0;
        const u32 thing = p.value, foreign = w.foreign;
        if (thing < foreign) {
            const Fact& x = w.facts[thing];
            if (!(x.flags & W_VALUE) || x.value == NONE) return 0;
            was_const = x.flags & W_CONST;
            const u32 args = parameters(j, x), y = read_at(x.value, args);
            conditions_of(thing, args);
            if (t[y].kind == TY_FN && t[y].value & FN_ITEM) { own_type(y); }
            return y;
        }
        const u32 word = (thing - foreign) / 2, node = f->node_of_thing(foreign + 2 * word);
        if ((thing - foreign) & 1 || node == NONE) { const Shape s = shape(j, thing & ~0u); return s.type ? constructor(s, tuple_like(s.node)) : 0; }
        const u32 k = f->item_kind(node);
        was_const = k == I_CONST;
        if (f->outer(node) == NONE && (k == I_CONST || k == I_STATIC)) return read_at(f->place(node), NONE);
        if ((k != I_FN && k != I_CONST) || w.fact_at[word] == NONE) return 0;
        const u32 fact = w.fact_at[word], args = parameters(j, w.facts[fact]), x = read_at(f->place(node), args);
        conditions_of(fact, args);
        if (was_const) return x;
        if (t[x].kind != TY_FN) return 0;
        own_type(x);
        return x;
    }
    LX_NOINLINE u32 self_type(u32 number) {
        const u32 node = f->l.node_of[number];
        if (node == NONE) return 0;
        if (f->is_trait(node)) return make(TY_PARAM, 0);
        u32 p = f->place(node);
        if (w.parts[p].kind == TY_IMPL) p++;
        else if (w.parts[p].kind != TY_THING) return 0;
        return read_at(p, NONE);
    }
    // --- members ---
    // The names of a path, where the last one needs the type before it
    struct Path { u32 count, name, before, type, trait; }; // words of the last two names. type: that the name is looked for in, or 0. trait: if it says which one
    LX bool is_associated(const Answer& x) const { return x.kind == A_THING && x.rest == 1 && f->kind_of(x.value) == INFO_ASSOCIATED; }
    LX u32 front(u32 j) { const u32 x = written_type(j); return t[x].kind == TY_CONST || t[x].kind == TY_NONE ? 0 : x; }
    LX_NOINLINE Path path_of(u32 j) {
        u32 p[32], count = 0, start = 0, as = NONE;
        bool too_long = false;
        u32 k = f->from(j);
        while (invisible(at(k))) k++;
        const Answer& x = f->answers[j];
        const bool typed = at(k) == '<';
        f->names(typed ? f->skip_angles(k, as) + 2 : k, p, count, start, too_long);
        Path q = {too_long ? 0 : count, count ? p[count - 1] : NONE, count > 1 ? p[count - 2] : 0, 0, NONE};
        if (!q.count) return q;
        if (typed) {
            const u32 c = kids(j);
            if (count == 2 && is_associated(x)) { q.type = front(j); return q; } // <T as Trait>::Name::value
            if (count != 1 || c == NONE || !is_type(kind(c))) { q.count = 0; return q; }
            q.type = written_type(c);
            if (as != NONE) { if (x.kind == A_THING) q.trait = x.value; else q.count = 0; }
            return q;
        }
        if (count < 2) { q.count = 0; return q; }
        if (x.kind != A_THING && Types::has_front(x)) { q.type = front(j); return q; }
        if (x.kind == A_SELF) { q.type = self_type(x.value); return q; }
        if (x.kind == A_PARAM) { const u32 n = f->l.param_node[x.value]; q.type = n == NONE ? 0 : make(TY_PARAM, f->param_number(n)); return q; }
        if (x.kind != A_THING || (x.value >= w.foreign && (x.value - w.foreign) & 1)) { q.count = 0; return q; }
        if (x.value >= w.foreign && w.fact_at[(x.value - w.foreign) / 2] == NONE) { q.count = 0; return q; }
        const Fact& y = w.fact(x.value);
        if (y.flags & W_TRAIT) { q.trait = x.value; q.type = fresh(); return q; }
        const u32 node = x.value < w.foreign ? NONE : f->node_of_thing(x.value);
        const bool alias = x.value < w.foreign ? y.flags & W_ALIAS : node != NONE && f->item_kind(node) == I_TYPE && f->outer(node) == NONE;
        if (!alias && x.value >= w.foreign && !(y.flags & W_ADT)) { q.count = 0; return q; }
        const u32 args = written_args(j, q.before, q.name, y.params);
        if (alias) q.type = read_at(x.value < w.foreign ? y.value : f->place(node), args);
        else { q.type = make(TY_THING, x.value); t[q.type].first = args; t[q.type].count = y.params; }
        return q;
    }
    // What is written between two words of a path for n parameters. The others are found later.
    LX_NOINLINE u32 written_args(u32 j, u32 from_, u32 to, u32 n) {
        const u32 s = slice(n);
        u32 k = 0;
        for (u32 c = kids(j); c != NONE; c = tree.next[c]) {
            if (f->from(c) < from_ || f->from(c) > to || kind(c) == N_LIFETIME) continue;
            if (!is_type(kind(c)) && !is_expr(kind(c)) && kind(c) != N_BLOCK) continue;
            if (k == n) { for (u32 i = 0; i < n; i++) a[s + i] = 0; return s; }
            a[s + k++] = is_type(kind(c)) ? written_type(c) : length(c);
        }
        for (; k < n; k++) { const u32 v = fresh(); a[s + k] = v; }
        return s;
    }
    LX Shape variant_of(u32 type, u32 name) {
        const Shape s = shape_of(type);
        if (s.node == NONE || f->item_kind(s.node) != I_ENUM) return {0, NONE, NONE};
        for (u32 c = kids(s.node); c != NONE; c = tree.next[c]) if (kind(c) == N_VARIANT) for (u32 i = f->from(c); i < f->to(c); i++) if (tree.named[i] == c) { if (f->hash(i) == f->hash(name)) return {s.type, c, NONE}; break; }
        return {0, NONE, NONE};
    }
    // Whether the methods of a trait can be used at word i
    LX_NOINLINE bool among(u32 m0, u32 trait, u32 from_) {
        enum { MODULES = 64 };
        u32 list[MODULES], n = 1;
        list[0] = m0;
        for (u32 k = 0; k < n; k++) {
            for (u32 e = m.trait_head[bucket(list[k], trait, m.trait_buckets)]; e != NONE; e = m.trait_next[e]) if (m.traits[e].module == list[k] && m.traits[e].trait == trait && f->sees(from_, m.traits[e].vis)) return true;
            for (u32 g = list[k] < f->t.scope_count ? f->t.globs[list[k]] : NONE; g != NONE; g = f->t.next[g]) {
                const u32 to = f->module(f->known[g].res[S_TYPE]);
                u32 i = 0;
                if (to == NONE || !f->sees(from_, f->t.entries[g].vis)) continue;
                while (i < n && list[i] != to) i++;
                if (i < n) continue;
                if (n == MODULES) { fail(__LINE__); return false; }
                list[n++] = to;
            }
        }
        return false;
    }
    LX_NOINLINE bool in_scope(u32 i, u32 trait) {
        for (u32 j = f->outer(item); j != NONE; j = f->outer(j)) {
            if (f->is_trait(j) && f->thing_of_item(j) == trait) return true;
            if (f->item_kind(j) == I_IMPL) { u32 type, b; f->impl_parts(j, type, b); if (b != NONE && f->bound_trait(b) == trait) return true; }
        }
        const u32 here = f->around.scope_at(i);
        for (u32 x = here; x != NONE; x = f->t.scopes[x].parent) { if (among(x, trait, here)) return true; if (x == f->t.scopes[here].normal) break; }
        return among(f->t.prelude, trait, here);
    }
    LX u32 key_of(u32 x) const { const Term& p = t[look(x)]; return impl_key(p.kind, p.value, p.count); }
    LX void choice(u32 member, u32 fixed, bool first) { if (choice_count == CHOICES) { fail(__LINE__); return; } choices[choice_count++] = {member, fixed, first}; }
    // All members with this name that a value of one of these types could have
    LX_NOINLINE void find_members(u32 i, u32 name, const u32* steps, u32 n, bool method, u32 trait) {
        const u64 h = f->hash(name);
        choice_count = 0;
        hidden_choice = private_choice = false;
        for (u32 k = m.head[bucket(0, h, m.buckets)]; k != NONE; k = m.next[k]) {
            const Member& x = m.list[k];
            if (x.flags & M_HIDDEN) {
                if (x.name != h || (method && !(x.flags & M_METHOD))) continue;
                if (x.of != NONE) hidden_choice |= in_scope(i, x.of);
                else for (u32 s = 0; s < n; s++) hidden_choice |= key_of(steps[s]) == x.key;
                continue;
            }
            if (x.name != h || (method && !(x.flags & M_METHOD)) || (trait != NONE && x.of != trait)) continue;
            if (x.of == NONE) {
                if (!visible_member(x.thing, i)) { for (u32 s = 0; s < n; s++) private_choice |= key_of(steps[s]) == x.key; continue; }
                for (u32 s = 0; s < n; s++) if (key_of(steps[s]) == x.key) { choice(k, NONE, true); break; }
                continue;
            }
            for (u32 s = 0; s < n && trait == NONE; s++) {
                const u32 y = look(steps[s]), kind = t[y].kind;
                if (kind != TY_DYN && kind != TY_PARAM && kind != TY_RIGID && kind != TY_OPAQUE) continue;
                from = NONE;
                if (kind == TY_DYN) object_bounds(y); else if (kind != TY_PARAM) alias_bounds(y);
                bool has = false;
                for (u32 b = kind == TY_DYN ? env_bounds : 0; b < bound_count; b++) has |= t[r->bounds[b]].value == x.of && (kind == TY_DYN || unify(self_of(r->bounds[b]), y, true));
                forget_bounds();
                if (has) { choice(k, y, true); break; }
            }
            if (trait != NONE || in_scope(i, x.of)) choice(k, NONE, false);
        }
    }
    LX u32 fact_number(u32 thing) const { return thing < w.foreign ? thing : w.fact_at[(thing - w.foreign) / 2]; }
    LX u32 fresh_slice(u32 n) { const u32 s = slice(n); for (u32 k = 0; k < n; k++) { const u32 v = fresh(); a[s + k] = v; } return s; }
    // Makes Self of member x and what its function takes the same as `type`
    LX_NOINLINE bool takes(const Choice& c, u32 params, u32 type, bool method) {
        const Member& x = m.list[c.member];
        if (x.of != NONE && c.fixed != NONE && !unify(a[params], c.fixed)) return false;
        if (!method) return unify(x.of != NONE ? a[params] : read_at(x.self, params), type);
        u32 p = x.place + 1; // in the TY_FN
        from = NONE;
        return unify(read(p, params), type);
    }
    // Whether a member can be used with this type. 0: no, 1: not known, 2: yes
    LX_NOINLINE u32 fits(const Choice& c, u32 type, bool method) {
        const Member& x = m.list[c.member];
        const Fact& y = w.facts[fact_number(x.thing)];
        const Snap s = snap();
        const bool before = unsure;
        unsure = false;
        const u32 params = fresh_slice(y.params);
        u32 result = 0;
        if (takes(c, params, type, method)) {
            if (x.of != NONE) { const u32 n = w.fact(x.of).params, b = term(TY_BOUND, x.of, n); for (u32 i = 0; i < n; i++) a[t[b].first + i] = a[params + i]; from = NONE; goal(b, NONE); }
            else { from = NONE; require(w.facts[y.parent], params, 0, false); }
            const bool part = unsure;
            from = NONE; steps = 0; cand_count = 0; forget_bounds();
            const u32 z = run(s.goals);
            result = z == R_NO ? 0 : part || unsure ? 1 : 2;
        }
        if (over) { over = false; lacked = true; result = 1; }
        from = NONE;
        undo(s); unsure = before;
        return result;
    }
    // Which one it is, in the order of rustc's method/probe.rs. NONE: none, CHOICES: not known. type: what it takes as self then
    LX_NOINLINE u32 choose(const u32* steps, u32 n, bool method, u32& type) {
        for (u32 s = 0; s < n; s++) for (u32 ref = 0; ref < (method ? 4u : 1u); ref++) {
            const u32 x = look(steps[s]);
            if (ref == 3 && t[x].kind != TY_POINTER_MUT) break;
            type = ref == 0 ? x : ref == 3 ? make(TY_POINTER, 0, arg(x, 0)) : make(ref == 1 ? TY_REF : TY_REF_MUT, 0, x);
            for (u32 first = 2; first--;) {
                u32 found = NONE, count = 0;
                bool same = true;
                for (u32 k = 0; k < choice_count; k++) {
                    if (choices[k].first != first) continue;
                    const u32 y = fits(choices[k], type, method);
                    if (!y) continue;
                    if (y == 1 && choice_count > 1) return CHOICES;
                    if (found != NONE) same &= m.list[choices[k].member].of != NONE && m.list[choices[k].member].of == m.list[choices[found].member].of;
                    else found = k;
                    count++;
                }
                if (count) return same ? found : (u32)CHOICES;
            }
        }
        return NONE;
    }
    // The type of the chosen member. Its own parameters can be written at node j between two words.
    LX_NOINLINE u32 member_type(const Choice& c, u32 type, bool method, u32 j, u32 from_, u32 to) {
        const Member& x = m.list[c.member];
        const u32 fact = fact_number(x.thing);
        const Fact& y = w.facts[fact];
        const u32 before = w.facts[y.parent].params, params = slice(y.params), own = written_args(j, from_, to, y.params - before);
        for (u32 k = 0; k < y.params; k++) { const u32 v = k < before ? fresh() : a[own + k - before]; a[params + k] = v; }
        { const Snap s = snap(); const bool was = unsure; if (!takes(c, params, type, method)) { undo(s); unsure = was; return 0; } unsure = was; }
        const u32 z = read_at(x.place, params);
        conditions_of(fact, params);
        was_const = x.flags & M_CONST;
        if (was_const) return z;
        if (t[z].kind != TY_FN) return 0;
        own_type(z);
        return z;
    }
    // Type::name
    LX_NOINLINE u32 of_type(u32 j) {
        const Path q = path_of(j);
        if (!q.count || !q.type) return 0;
        const Shape v = variant_of(q.type, q.name);
        if (v.type) return constructor(v, tuple_like(v.node));
        const u32 x = known(q.type);
        if (q.trait == NONE && unknown(x)) return 0;
        find_members(f->from(j), q.name, &x, 1, false, q.trait);
        u32 type = x, c = q.trait != NONE ? choice_count == 1 ? 0 : NONE : choose(&x, 1, false, type);
        if (c == NONE && q.trait == NONE && !hidden_choice && sure(x) && !open_var(x)) wrong_name(private_choice ? 624 : 599, q.name);
        if (c == NONE || c == CHOICES) return 0;
        return member_type(choices[c], type, false, j, q.name, f->to(j));
    }
    // x.name(..): the function, where its first argument is what it gets as self
    LX_NOINLINE u32 method(u32 j, u32 x) {
        u32 steps_[STEPS], n = 0;
        bool cut = false;
        x = known(x);
        for (;;) {
            if (!x || unknown(x) || open_var(x)) { cut = true; break; }
            if (n + 1 == STEPS) { fail(__LINE__); return 0; }
            steps_[n++] = x;
            const u32 y = deref(x);
            if (y == NONE) break;
            x = y ? known(y) : 0;
        }
        if (!n) return 0;
        if (!cut && t[look(x)].kind == TY_ARRAY) steps_[n++] = make(TY_SLICE, 0, arg(x, 0));
        const u32 c = kids(j), open = f->w[f->to(j) - 1].partner;
        u32 name = after(c) + 1;
        while (invisible(at(name))) name++;
        // Older editions skip these impls.
        const u32 first = look(steps_[0]), edition = f->crates[f->crate_of(name)].edition;
        if (((t[first].kind == TY_ARRAY && edition < 2021) || (t[first].kind == TY_THING && t[first].count && kind_of(arg(first, 0)) == TY_SLICE && edition < 2024)) && f->text(name, "into_iter")) return 0;
        find_members(f->from(j), name, steps_, n, true, NONE);
        u32 type = 0;
        const u32 k = choose(steps_, n, true, type);
        if (k == NONE && !cut && !hidden_choice) {
            bool all = true;
            for (u32 s = 0; s < n; s++) all &= sure(steps_[s]);
            if (all) wrong_name(private_choice ? 624 : 599, name);
        }
        if (k == NONE || k == CHOICES) return 0;
        const u32 z = member_type(choices[k], type, true, j, name, open);
        return z && t[z].count > 1 ? z : 0;
    }
    // For Name { .. }
    LX Shape shape_at(u32 j) {
        const Answer& p = f->answers[j];
        if (p.kind == A_SELF && !p.rest) return shape_of(self_type(p.value));
        if (p.rest == 1 && Types::has_struct(kind(j), p)) { const u32 x = front(j); if (x) return shape_of(known(x)); } // Self::Name { .. }
        if (p.rest == 1) { const Path q = path_of(j); return q.count && q.type ? variant_of(q.type, q.name) : Shape{0, NONE, NONE}; }
        return p.kind == A_THING && !p.rest ? shape(j, p.value) : Shape{0, NONE, NONE};
    }
    LX u64 name_of_field(u32 c) const { const u32 k = f->word_before(c); return at(k) == ':' ? f->hash(k - 1) : f->hash(kind(c) == P_IDENT ? f->name_of(c) : f->from(c)); }
    LX u32 number_of_field(u32 i) const { return number_in(f->w[i].start, f->w[i].end); } // for x.0 and Name { 0: .. }
    LX u32 number_in(u32 from_, u32 to) const {
        u32 v = 0;
        for (u32 p = from_; p < to; p++) { if (f->s[p] < '0' || f->s[p] > '9') return NONE; v = v * 10 + f->s[p] - '0'; }
        return v;
    }

    // --- visiting ---
    LX void enter(u32 node, u32 expect, u32 how) {
        if (depth == DEEP_NODES) { fail(__LINE__); return; }
        frames[depth++] = {node, 0, expect, how, NONE, 0, 0, 0, NONE, 0, 0};
    }
    LX void note(u32 node, u32 type) { if (type_of[node] == NONE) { seen[node] = last_seen; last_seen = node; } type_of[node] = type; }
    LX_NOINLINE void leave(Frame_& g, u32 type) {
        note(g.node, type);
        last_left = g.node;
        const u32 n = kind(g.node), k = kind_of(type);
        // What is not known could be `!`, except for these.
        const bool value = n == E_PATH || n == E_FIELD || n == E_INDEX || n == E_BINARY || n == E_UNARY || n == E_ADDR_OF || n == E_LITERAL || n == E_CAST || n == E_STRUCT || n == E_CLOSURE || n == E_GEN;
        if (is_expr(n)) { if (k == TY_NEVER) g.ends = 2; else if (k == TY_NONE && !g.ends && !value) g.ends = 1; }
        pass(g);
    }
    LX void pass(Frame_& g) { depth--; if (depth && frames[depth - 1].ends < g.ends) frames[depth - 1].ends = g.ends; }
    LX static u32 both(u32 x, u32 y) { return x < y ? x : y; }
    LX static u32 either(u32 x, u32 y) { return x < y ? y : x; }
    LX u32 got(u32 c) const { return type_of[c]; }
    LX u32 plain(u32 c) const { return look(type_of[c]); }
    // This is not checked: what it uses can be anything.
    LX_NOINLINE void ignore(u32 node) {
        for (u32 c = node;;) {
            if (kind(c) == E_PATH && f->answers[c].kind == A_LOCAL && type_of_word[f->answers[c].value] != NONE) spoil(type_of_word[f->answers[c].value]);
            if (kids(c) != NONE) { c = kids(c); continue; }
            while (c != node && tree.next[c] == NONE) { c = up(c); }
            if (c == node) return;
            c = tree.next[c];
        }
    }
    LX u32 up(u32 c) const { c = f->parent[c]; while (c != NONE && f->kind(c) == N_GROUP) c = f->parent[c]; return c; }
    LX u32 after(u32 j) const { u32 k = f->to(j); 
        const Near near = {f->s, f->w, f};
        for (;; k++) {
            if (invisible(at(k))) continue;
            // A macro that is a value can have one at its end, which does not count.
            if (at(k) == ';' && at(k + 1) == G_RESULT + 1 && !made_statements(near, f->w[k + 1].partner)) continue;
            return k;
        }
    }
    struct Near { const u8* s; const Word* w; const LocalFacts* f; LX u32 at(u32 k) const { return f->at(k); } LX bool dots(u32 k) const { return at(k) == '.' && at(k + 1) == '.' && w[k].end == w[k + 1].start; } };
    LX bool pair(u32 k, u32 x, u32 y) const { return at(k) == x && at(k + 1) == y && f->w[k].end == f->w[k + 1].start; }

#define VISIT(node, type, how) do { g.line = __LINE__; enter(node, type, how); return; case __LINE__:; } while (0)
#define PATTERN(node, type, mode) VISIT(node, type, mode)
#define NEXT(c) (c = tree.next[c])

    LX_NOINLINE void step() {
        Frame_& g = frames[depth - 1];
        site = g.node;
        const u32 k = kind(g.node);
        if (is_pattern(k)) { pattern(g, k); return; }
        if (g.how == TAKES) { takes(g, k); return; }
        switch (k) {
        case E_LITERAL: leave(g, literal(f->from(g.node), g.how == NOTHING ? NONE : known(g.expect))); return;
        case E_PATH: { const u32 x = value(g.node); if (unsafe_static(g.node) && !raw_borrow(up_from(g.node))) needs_unsafe(g.node); leave(g, x); return; }
        case E_PAREN: case E_CONST_BLOCK: one(g); return;
        case E_TUPLE: case E_ARRAY: case E_REPEAT: list(g, k); return;
        case E_BINARY: binary(g); return;
        case E_UNARY: unary(g); return;
        case E_ADDR_OF: address(g); return;
        case E_ASSIGN: case E_ASSIGN_OP: assign(g, k); return;
        case E_CALL: case E_METHOD: call(g, k == E_METHOD); return;
        case E_STRUCT: structure(g); return;
        case E_FIELD: select_field(g); return;
        case E_INDEX: index(g); return;
        case E_CAST: cast(g); return;
        case E_RANGE: range(g); return;
        case E_TRY: question(g); return;
        case E_BLOCK: block(g); return;
        case N_BLOCK: statements(g); return;
        case N_LOCAL: local(g); return;
        case E_IF: branch(g); return;
        case E_LET: condition(g); return;
        case E_MATCH: matching(g); return;
        case N_ARM: arm(g); return;
        case E_LOOP: case E_WHILE: case E_FOR: loop(g, k); return;
        case E_RETURN: case E_BREAK: case E_CONTINUE: jump(g, k); return;
        case E_CLOSURE: closure(g); return;
        case E_GEN: async_block(g); return;
        case E_AWAIT: awaited(g); return;
        case E_BUILTIN: case E_MACRO: formatted(g); return;
        }
        ignore(g.node);
        if (g.expect != NONE) spoil(g.expect);
        g.ends = 1;
        leave(g, 0);
    }
    // Something whose type is not found yet, but whose parts are
    LX_NOINLINE void unknown_value(Frame_& g) {
        switch (g.line) {
        case 0:
            for (g.c = kids(g.node); g.c != NONE; NEXT(g.c)) {
                if (!is_expr(kind(g.c))) continue;
                g.x++;
                VISIT(g.c, g.x == 1 ? NONE : 0, g.x == 1 ? NOTHING : HAS);
                spoil(got(g.c));
            }
            if (g.expect != NONE) spoil(g.expect);
            leave(g, 0);
        }
    }
    // What a call of a macro that is built into rustc becomes, or 0
    LX_NOINLINE u32 builtin_type(u32 j) {
        u32 i = f->from(j);
        if (kind(j) == E_BUILTIN) { while (i < f->to(j) && at(i) != '#') i++; i++; }
        else { while (i < f->to(j) && at(i) != '!') i++; i--; while (i > f->from(j) && invisible(at(i))) i--; }
        if (f->text(i, "format_args") || f->text(i, "const_format_args") || f->text(i, "format_args_nl")) return language(L_ARGUMENTS);
        if (f->text(i, "stringify") || f->text(i, "concat") || f->text(i, "env") || f->text(i, "include_str") || f->text(i, "file") || f->text(i, "module_path")) return make(TY_REF, 0, language(L_STR));
        if (f->text(i, "cfg")) return language(L_BOOL);
        if (f->text(i, "line") || f->text(i, "column")) return language(L_U32);
        return 0;
    }
    LX void formatted(Frame_& g) {
        switch (g.line) {
        case 0:
            g.x = builtin_type(g.node);
            if (!g.x && kind(g.node) == E_MACRO) { ignore(g.node); if (g.expect != NONE) spoil(g.expect); g.ends = 1; }
            else for (g.c = kids(g.node); g.c != NONE; NEXT(g.c)) if (is_expr(kind(g.c))) VISIT(g.c, NONE, NOTHING);
            leave(g, g.x);
        }
    }
    LX_NOINLINE void one(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            VISIT(g.c, g.expect, g.how);
            leave(g, got(g.c));
        }
    }

    // --- values ---
    // How many bytes b"..", br".." and the like have
    LX_NOINLINE u32 byte_length(const u8* p, const u8* end) const {
        const bool raw = p[1] == 'r';
        u32 marks = 0, n = 0;
        p += raw ? 2 : 1;
        while (*p == '#') { marks++; p++; }
        p++; end -= marks + 1;
        while (p < end) {
            if (*p == '\r' && p + 1 < end && p[1] == '\n') { p++; continue; }
            if (raw || *p != '\\') { p++; n++; continue; }
            p++;
            if (*p == '\n' || *p == '\r') { while (p < end && (*p == ' ' || *p == '\n' || *p == '\r' || *p == '\t')) p++; continue; }
            p += *p == 'x' ? 3 : 1; n++;
        }
        return n;
    }
    LX bool is_literal(u32 i) const {
        const u8* p = f->s + f->w[i].start;
        return (*p >= '0' && *p <= '9') || *p == '\'' || *p == '"' || (*p == 'b' && (p[1] == '\'' || p[1] == '"'));
    }
    // The type of the literal at word i, where type e is expected, or NONE
    LX_NOINLINE u32 literal(u32 i, u32 e) {
        const u8 *p = f->s + f->w[i].start, *end = f->s + f->w[i].end;
        if (f->text(i, "true") || f->text(i, "false")) return language(L_BOOL);
        const bool digits = *p >= '0' && *p <= '9';
        if (!digits) {
            if (*p == '\'') return language(L_CHAR);
            if (*p == 'b' && p[1] == '\'') return language(L_U8);
            if (*p == '"' || *p == 'r') return make(TY_REF, 0, language(L_STR));
            if (*p == 'c') return make(TY_REF, 0, language(L_CSTR));
            if (*p == 'b') {
                const u32 x = term(TY_ARRAY, 0, 2), u = language(L_U8), n = make(TY_VALUE, byte_length(p, end));
                a[t[x].first] = u; a[t[x].first + 1] = n;
                return make(TY_REF, 0, x);
            }
            return 0;
        }
        // The type after the number
        const bool hex = *p == '0' && end - p > 1 && p[1] == 'x';
        for (const u8* q = p + 1; q < end; q++) {
            if (!(*q == 'u' || *q == 'i' || (*q == 'f' && !hex))) continue;
            static const struct { char name[6]; u8 size, l; } names[] = {{"i8", 2, L_I8}, {"i16", 3, L_I16}, {"i32", 3, L_I32}, {"i64", 3, L_I64}, {"i128", 4, L_I128}, {"isize", 5, L_ISIZE},
                {"u8", 2, L_U8}, {"u16", 3, L_U16}, {"u32", 3, L_U32}, {"u64", 3, L_U64}, {"u128", 4, L_U128}, {"usize", 5, L_USIZE}, {"f16", 3, L_F16}, {"f32", 3, L_F32}, {"f64", 3, L_F64}, {"f128", 4, L_F128}};
            for (const auto& x : names) {
                if (end - q != x.size) continue;
                u32 n = 0;
                while (n < x.size && q[n] == (u8)x.name[n]) n++;
                if (n == x.size) return language(x.l);
            }
        }
        bool is_float = false;
        if (!hex) for (const u8* q = p; q < end; q++) is_float |= *q == '.' || ((*q | 32) == 'e');
        if (e != NONE) {
            if (unknown(e)) return 0;
            const u32 x = flags_of(e), kind = number(e);
            if (is_float) { if (x & W_FLOAT || kind == 2) return e; }
            else {
                if (x & W_INT || kind == 1) return e;
                if (is(e, L_CHAR)) return language(L_U8);
                const u32 k = kind_of(e);
                if (k == TY_POINTER || k == TY_POINTER_MUT || k == TY_FN) return language(L_USIZE);
            }
        }
        return fresh(is_float ? 2 : 1);
    }
    LX_NOINLINE void list(Frame_& g, u32 k) {
        switch (g.line) {
        case 0:
            g.z = g.how == NOTHING ? NONE : known(g.expect);
            if (k == E_TUPLE) {
                for (g.c = kids(g.node); g.c != NONE; NEXT(g.c)) g.x++;
                g.y = term(TY_TUPLE, 0, g.x);
                g.x = 0;
                for (g.c = kids(g.node); g.c != NONE; NEXT(g.c)) {
                    if (g.z != NONE && (unknown(g.z) || (g.how == HAS && t[g.z].kind == TY_TUPLE && g.x < t[g.z].count))) {
                        VISIT(g.c, unknown(g.z) ? 0 : arg(g.z, g.x), HAS);
                        const u32 e = unknown(g.z) ? 0 : arg(g.z, g.x);
                        coerce(got(g.c), e);
                        a[t[g.y].first + g.x++] = e;
                    } else { VISIT(g.c, NONE, NOTHING); a[t[g.y].first + g.x++] = plain(g.c); }
                }
                leave(g, g.y);
                return;
            }
            // The type of the elements
            if (g.z != NONE && unknown(g.z)) { g.y = 0; g.z = HAS; }
            // An open one would become that of the first element, and not what all have in common.
            else if (g.z != NONE && (t[g.z].kind == TY_ARRAY || t[g.z].kind == TY_SLICE) && (k == E_REPEAT || !open_var(arg(g.z, 0)))) { g.y = arg(g.z, 0); g.z = HAS; }
            else { g.y = fresh(); g.z = NOTHING; }
            if (k == E_REPEAT) {
                g.c = kids(g.node);
                VISIT(g.c, g.y, HAS);
                { const u32 e = coerce(plain(g.c), g.y), x = term(TY_ARRAY, 0, 2); a[t[x].first] = e; a[t[x].first + 1] = length(tree.next[g.c]); leave(g, x); }
                return;
            }
            for (g.c = kids(g.node); g.c != NONE; NEXT(g.c)) { VISIT(g.c, g.z == HAS || g.pushed ? g.y : NONE, g.pushed ? (u32)HAS : g.z); merge(g, got(g.c)); g.x++; }
            { const u32 x = term(TY_ARRAY, 0, 2); a[t[x].first] = g.pushed ? g.merged : g.y; a[t[x].first + 1] = make(TY_VALUE, g.x); leave(g, x); }
        }
    }
    LX_NOINLINE u32 length(u32 c) { // or another constant in a type
        // {N} is N
        while (c != NONE && (kind(c) == E_BLOCK || kind(c) == N_BLOCK || kind(c) == E_PAREN) && kids(c) != NONE && tree.next[kids(c)] == NONE) c = kids(c);
        if (c == NONE) return make(TY_CONST);
        if (kind(c) == E_PATH && !f->answers[c].rest && f->answers[c].kind == A_PARAM) { const u32 n = f->l.param_node[f->answers[c].value]; return n == NONE ? make(TY_CONST) : make(TY_PARAM, f->param_number(n)); }
        i64 v;
        if (!f->evaluate(c, v)) return make(TY_CONST);
        return v < 0 ? make(TY_MINUS, 0, make(TY_VALUE, (u32)-v)) : make(TY_VALUE, (u32)v);
    }
    enum Op : u32 { O_ADD, O_SUB, O_MUL, O_DIV, O_REM, O_BIT_XOR, O_BIT_AND, O_BIT_OR, O_SHL, O_SHR, O_LAZY, O_EQUAL, O_ORDER, O_NONE };
    LX_NOINLINE Op op_at(u32 k) const {
        if (pair(k, '<', '<')) return O_SHL;
        if (pair(k, '>', '>')) return O_SHR;
        if (pair(k, '&', '&') || pair(k, '|', '|')) return O_LAZY;
        if (pair(k, '=', '=') || pair(k, '!', '=')) return O_EQUAL;
        switch (at(k)) { case '+': return O_ADD; case '-': return O_SUB; case '*': return O_MUL; case '/': return O_DIV; case '%': return O_REM; case '^': return O_BIT_XOR; case '&': return O_BIT_AND; case '|': return O_BIT_OR; }
        return at(k) == '<' || at(k) == '>' ? O_ORDER : O_NONE;
    }
    LX u32 without_ref(u32 x) const { x = look(x); return is_ref(x) ? look(arg(x, 0)) : x; }
    LX bool whole(u32 x) const { return flags_of(x) & W_INT || number(x) == 1; }
    LX bool floating(u32 x) const { return flags_of(x) & W_FLOAT || number(x) == 2; }
    LX bool scalar(u32 x) const { const u32 k = kind_of(x); return whole(x) || floating(x) || is(x, L_BOOL) || is(x, L_CHAR) || k == TY_POINTER || k == TY_POINTER_MUT || k == TY_FN; }
    LX bool builtin_op(u32 x, u32 y, u32 op) const {
        x = without_ref(x); y = without_ref(y);
        if (op >= O_EQUAL) return scalar(x) && scalar(y);
        if (op == O_SHL || op == O_SHR) return whole(x) && whole(y);
        if (whole(x) && whole(y)) return true;
        return op < O_BIT_XOR ? floating(x) && floating(y) : is(x, L_BOOL) && is(y, L_BOOL);
    }
    LX_NOINLINE void binary(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            g.x = op_at(after(g.c));
            if (g.x == O_NONE) { fail(__LINE__); return; }
            if (g.x == O_LAZY) {
                VISIT(g.c, language(L_BOOL), HAS);
                coerce(got(g.c), language(L_BOOL));
                g.y = g.ends;
                VISIT(tree.next[g.c], language(L_BOOL), HAS);
                coerce(got(tree.next[g.c]), language(L_BOOL));
                g.ends = g.y;
                leave(g, language(L_BOOL));
                return;
            }
            VISIT(g.c, NONE, NOTHING);
            {
                const u32 x = known(plain(g.c));
                g.y = fresh(); // the other side
                if (t[x].kind == TY_NEVER || unknown(x)) { spoil(x); g.z = 0; g.y = 0; }
                else if (lacks(g.x == O_EQUAL ? L_EQ : g.x == O_ORDER ? L_ORD : L_ADD + 2 * g.x, x)) { wrong_name(369, after(g.c)); g.z = 0; g.y = 0; }
                else if (g.x >= O_EQUAL) {
                    const u32 trait = w.lang[g.x == O_EQUAL ? L_EQ : L_ORD], b = term(TY_BOUND, trait, 2);
                    a[t[b].first] = x; a[t[b].first + 1] = g.y;
                    from = NONE; goal(b, NONE);
                    g.z = language(L_BOOL);
                } else g.z = later(L_ADD + 2 * g.x, L_ADD + 2 * g.x + 1, x, g.y);
            }
            VISIT(tree.next[g.c], g.y, HAS);
            {
                const u32 n = tree.next[g.c];
                coerce(plain(n), g.y);
                const u32 x = known(plain(g.c)), y = known(g.y);
                if (unknown(x) || unknown(y)) { spoil(x); spoil(y); spoil(g.z); leave(g, g.x >= O_EQUAL ? language(L_BOOL) : 0); return; }
                if (builtin_op(x, y, g.x)) {
                    const u32 p = without_ref(x), q = without_ref(y);
                    if (g.x != O_SHL && g.x != O_SHR) equal(p, q);
                    if (g.x < O_LAZY) { equal(g.z, p); leave(g, p); return; }
                }
                leave(g, g.x >= O_EQUAL ? language(L_BOOL) : g.z);
            }
        }
    }
    LX_NOINLINE void unary(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            g.x = at(f->from(g.node));
            if (g.x == '*') {
                VISIT(g.c, NONE, NOTHING);
                u32 x = known(plain(g.c));
                const u32 k = t[x].kind;
                x = k == TY_POINTER || k == TY_POINTER_MUT ? look(arg(x, 0)) : deref(x);
                if (x == NONE) x = 0;
                if ((k == TY_POINTER || k == TY_POINTER_MUT) && !raw_borrow(up_from(g.node))) needs_unsafe(g.node);
                if (x == 0 && sure(got(g.c)) && !open_var(got(g.c)) && deref(known(got(g.c))) == NONE) wrong(614, g.node);
                if (!x) spoil(got(g.c));
                leave(g, x);
                return;
            }
            VISIT(g.c, g.expect, g.how);
            {
                const u32 x = known(plain(g.c));
                if (unknown(x) || open_var(x)) { spoil(x); leave(g, 0); }
                else if (t[x].kind != TY_NEVER && sure(x) && (lacks(g.x == '-' ? L_NEG : L_NOT, x))) { wrong(600, g.node); leave(g, 0); }
                else if (whole(x) || (g.x == '-' ? floating(x) : is(x, L_BOOL))) leave(g, x);
                else if (t[x].kind == TY_NEVER) leave(g, x);
                else leave(g, later(g.x == '-' ? L_NEG : L_NOT, g.x == '-' ? L_NEG_OUTPUT : L_NOT_OUTPUT, x));
            }
        }
    }
    LX bool place_expr(u32 c) const { while (kind(c) == E_PAREN) c = kids(c); const u32 k = kind(c); return k == E_PATH || k == E_FIELD || k == E_INDEX || (k == E_UNARY && at(f->from(c)) == '*'); }
    LX static bool no_size(u32 kind) { return kind == TY_SLICE || kind == TY_DYN; }
    LX_NOINLINE void address(Frame_& g) {
        switch (g.line) {
        case 0: {
            g.c = kids(g.node);
            g.x = g.how == NOTHING ? NONE : known(g.expect); g.y = NOTHING;
            if (g.x != NONE) {
                if (unknown(g.x)) g.y = HAS;
                else if (g.how == HAS && is_pointer(t[g.x].kind)) {
                    g.x = look(arg(g.x, 0));
                    g.y = !place_expr(g.c) && unsized_(g.x) ? LIKE : HAS;
                } else g.x = NONE;
            }
            VISIT(g.c, g.x, g.y);
            const u32 i = f->from(g.node) + 1;
            bool raw = false, mut_ = at(i) == K_MUT;
            if (f->text(i, "raw") && (at(i + 1) == K_MUT || at(i + 1) == K_CONST)) { raw = true; mut_ = at(i + 1) == K_MUT; }
            leave(g, make(raw ? mut_ ? TY_POINTER_MUT : TY_POINTER : mut_ ? TY_REF_MUT : TY_REF, 0, plain(g.c)));
        }
        }
    }
    // What is left of = in an assignment, if it is not a place: a pattern made of places, for a value of the expected type
    LX_NOINLINE void takes(Frame_& g, u32 k) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            g.x = known(g.expect);
            if (k == E_UNDERSCORE) { leave(g, g.x); return; }
            if (k != E_TUPLE && k != E_ARRAY && k != E_PAREN) { // the fields of a struct
                ignore(g.node); spoil(g.x);
                leave(g, 0);
                return;
            }
            g.y = NONE; // where .. is
            g.z = 0;
            for (u32 c = g.c; c != NONE; c = tree.next[c], g.z++) if (rest_of(c)) g.y = g.z;
            if (k == E_TUPLE && open_var(g.x) && g.y == NONE) { const u32 x = term(TY_TUPLE, 0, g.z); for (u32 i = 0; i < g.z; i++) { const u32 v = fresh(); a[t[x].first + i] = v; } equal(g.x, x); g.x = x; }
            if (k == E_TUPLE ? t[g.x].kind != TY_TUPLE : k == E_ARRAY && t[g.x].kind != TY_ARRAY && t[g.x].kind != TY_SLICE) { spoil(g.x); g.x = 0; }
            for (; g.c != NONE; NEXT(g.c), g.merged++) {
                if (g.merged == NONE) g.merged = 0;
                if (rest_of(g.c)) continue;
                if (place_expr(g.c)) {
                    VISIT(g.c, NONE, NOTHING);
                    coerce(part_of(g, k), plain(g.c));
                } else VISIT(g.c, part_of(g, k), TAKES);
            }
            leave(g, g.x);
        }
    }
    LX bool rest_of(u32 c) const { return kind(c) == E_RANGE && kids(c) == NONE; }
    LX u32 part_of(const Frame_& g, u32 k) const { return k == E_PAREN ? g.x : !g.x ? 0 : k == E_ARRAY ? arg(g.x, 0) : element(g.x, g.merged, g.y, g.z); }
    LX_NOINLINE void assign(Frame_& g, u32 k) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            g.x = op_at(after(g.c));
            if (k == E_ASSIGN && !place_expr(g.c)) { // (a, b) = c
                VISIT(tree.next[g.c], NONE, NOTHING);
                VISIT(g.c, plain(tree.next[g.c]), TAKES);
                leave(g, term(TY_TUPLE, 0, 0));
                return;
            }
            VISIT(g.c, NONE, NOTHING);
            if (k == E_ASSIGN) {
                VISIT(tree.next[g.c], plain(g.c), HAS);
                coerce(got(tree.next[g.c]), plain(g.c));
            } else {
                {
                    const u32 x = known(plain(g.c));
                    if (unknown(x)) g.y = 0;
                    else {
                        g.y = fresh();
                        if (w.lang[L_ADD_ASSIGN + g.x] != NONE) { const u32 b = term(TY_BOUND, w.lang[L_ADD_ASSIGN + g.x], 2); a[t[b].first] = x; a[t[b].first + 1] = g.y; from = NONE; goal(b, NONE); }
                    }
                }
                VISIT(tree.next[g.c], g.y, HAS);
                coerce(plain(tree.next[g.c]), g.y);
                const u32 x = known(plain(g.c)), y = known(g.y);
                if (unknown(y)) spoil(x);
                if (g.x != O_SHL && g.x != O_SHR && builtin_op(x, y, g.x)) equal(without_ref(x), without_ref(y));
            }
            leave(g, term(TY_TUPLE, 0, 0));
        }
    }
    // What the arguments have to be if the result is what is expected, as new terms at the end of `a`: only a hint, which changes nothing
    LX_NOINLINE u32 expected_args(const Frame_& g, u32 fn, u32 n) {
        if (g.how != HAS || open_var(g.expect)) return NONE;
        if (unknown(g.expect)) return NONE;
        const Snap s = snap();
        const bool before = unsure;
        u32 size = 0, where[32];
        bool ok = n <= 32 && unify(g.expect, arg(fn, n)) && !over;
        for (u32 k = 0; k < n && ok; k++) { where[k] = size; const u32 x = write(arg(fn, k), r->out + size, r->out_room() - size, s.vars); ok = x && !over; size += x; }
        undo(s); unsure = before;
        if (over) { over = false; lacked = true; return NONE; }
        if (!ok) return NONE;
        const u32 list = slice(n);
        const Part* parts = w.parts;
        w.parts = r->out;
        for (u32 k = 0; k < n; k++) { u32 p = where[k]; infer = true; from = NONE; const u32 x = read(p, NONE, true); infer = false; a[list + k] = has_projection(x) ? NONE : x; }
        w.parts = parts;
        return list;
    }
    LX bool has_projection(u32 x) const { return kind_of(x) == TY_PROJECTION || kind_of(x) == TY_RIGID; }
    // The function that a value with n arguments can be called as, or 0
    LX_NOINLINE u32 callable(u32 x, u32 n) {
        for (u32 step = 0; step < STEPS; step++) {
            x = known(x);
            const u32 k = t[x].kind;
            if (k == TY_FN || k == TY_ITEM || k == TY_CLOSURE) return x;
            if (k == TY_NONE || k == TY_VAR) return 0;
            for (u32 l = L_FN + 1; l-- > L_FN_ONCE;) {
                if (w.lang[l] == NONE) return 0;
                const Snap s = snap();
                const bool before = unsure;
                const u32 args = fresh_slice(n), all = tuple(args, n), b = term(TY_BOUND, w.lang[l], 2);
                a[t[b].first] = x; a[t[b].first + 1] = all;
                from = NONE; goal(b, NONE);
                unsure = false; steps = 0; cand_count = 0; forget_bounds();
                const u32 z = run(s.goals);
                const bool part = unsure || over;
                unsure = before; from = NONE;
                if (part) { lacked |= over; over = false; undo(s); return 0; }
                if (z == R_NO) { undo(s); continue; }
                const u32 o = later(L_FN_ONCE, L_OUTPUT, x, all), y = term(TY_FN, 0, n + 1);
                for (u32 i = 0; i < n; i++) a[t[y].first + i] = a[args + i];
                a[t[y].first + n] = o;
                solve();
                return y;
            }
            x = deref(x);
            if (x == NONE) return 0;
        }
        return 0;
    }
    // Also structs with such a last field
    LX_NOINLINE bool unsized_(u32 x) {
        for (u32 k = 0; k < 8; k++) {
            x = look(x);
            if (no_size(t[x].kind) || flags_of(x) & W_STR) return true;
            if (t[x].kind != TY_THING || !(flags_of(x) & W_STRUCT) || !t[x].count) return false;
            const Shape s = shape_of(x);
            const u32 n = field_count(s);
            if (!n) return false;
            x = field(s, n - 1, 0);
            if (!x || x == NONE) return false;
        }
        return false;
    }
    LX u32 argument_how(const Frame_& g) {
        if (g.x && g.z + 1 >= t[g.x].count) return NOTHING;
        return g.x && g.y != NONE && a[g.y + g.z] != NONE && unsized_(a[g.y + g.z]) ? LIKE : HAS;
    }
    LX bool is_closure(u32 c) const { while (kind(c) == E_PAREN) c = kids(c); return kind(c) == E_CLOSURE; }
    LX bool is_argument(u32 j, u32 c) const { return is_expr(kind(c)) && f->from(c) > f->w[f->to(j) - 1].partner; }
    // What argument number z of a call is expected to be
    LX u32 argument(const Frame_& g) {
        if (!g.x) return 0;
        if (g.z + 1 >= t[g.x].count) return NONE;
        const u32 e = g.y != NONE ? a[g.y + g.z] : NONE;
        return e != NONE ? e : known(arg(g.x, g.z));
    }
    LX u32 name_after(u32 c) const { u32 i = after(c) + 1; while (invisible(at(i))) i++; return i; } // of a method or field
    // Whether the function takes more than its parameters, as in C
    LX bool variadic(u32 called, u32 c) const {
        const u32 x = kind_of(called);
        if (x == TY_FN) return t[look(called)].value & 2;
        if (x != TY_ITEM) return false;
        if (t[look(called)].value & TAKES_MORE) return true;
        while (kind(c) == E_PAREN) c = kids(c);
        if (kind(c) != E_PATH) return false;
        const Answer& p = f->answers[c];
        if (p.kind != A_THING || p.rest) return false;
        return p.value < w.foreign && w.facts[p.value].consts; // f::<1>(x) can be f(x, 1) for some functions of core::arch
    }
    // Whether a value of this type cannot be called, nor what is behind it
    LX_NOINLINE bool never_called(u32 x) {
        for (u32 step = 0; step < STEPS; step++) {
            x = known(x);
            const u32 k = t[x].kind;
            if (!sure(x) || open_var(x) || k == TY_FN || k == TY_ITEM || k == TY_CLOSURE || k == TY_NEVER || k == TY_DYN || k == TY_PARAM) return false;
            x = deref(x);
            if (x == NONE) return true;
            if (!x) return false;
        }
        return false;
    }
    LX_NOINLINE void call(Frame_& g, bool has_self) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            VISIT(g.c, NONE, NOTHING);
            { u32 n = 0; for (u32 c = kids(g.node); c != NONE; c = tree.next[c]) n += is_argument(g.node, c); g.x = has_self ? method(g.node, plain(g.c)) : callable(got(g.c), n); }
            if (!g.x && !has_self && never_called(got(g.c))) wrong(618, g.c);
            if (g.x) {
                u32 n = has_self;
                for (u32 c = kids(g.node); c != NONE; c = tree.next[c]) n += is_argument(g.node, c);
                const u32 k = kind_of(got(g.c));
                if (unsafe_call(g.x)) needs_unsafe(g.node);
                if (n != t[g.x].count - 1 && !variadic(g.x, g.c)) {
                    if (has_self) wrong_name(61, name_after(g.c)); else wrong(k == TY_ITEM || k == TY_FN ? 61 : 57, g.c);
                    g.x = 0;
                }
            }
            if (!g.x) { spoil(g.x); spoil(got(g.c)); g.x = 0; if (g.expect != NONE) spoil(g.expect); }
            g.y = NONE; // what is expected of the arguments
            if (g.x && g.how == HAS && unknown(known(g.expect))) spoil(arg(g.x, t[g.x].count - 1)); // what is expected of the arguments depends on it
            if (g.x) g.y = expected_args(g, g.x, t[g.x].count - 1);
            // Closures come last, when more is known of what they get.
            for (g.merged = 0; g.merged < 2; g.merged++) {
                g.z = has_self;
                if (g.merged) { g.pushed = 0; for (u32 c = kids(g.node); c != NONE; c = tree.next[c]) g.pushed |= is_argument(g.node, c) && is_closure(c); if (!g.pushed) break; if (waiting()) solve(); }
                for (g.c = kids(g.node); g.c != NONE; NEXT(g.c)) {
                    if (!is_argument(g.node, g.c)) continue;
                    if (is_closure(g.c) != (g.merged == 1)) { g.z++; continue; }
                    VISIT(g.c, argument(g), argument_how(g));
                    if (g.x && g.z + 1 < t[g.x].count) {
                        const u32 e = g.y != NONE && argument_how(g) == HAS ? a[g.y + g.z] : NONE;
                        const u32 x = e != NONE ? coerce(got(g.c), e) : got(g.c);
                        coerce(x, arg(g.x, g.z));
                    } else if (!g.x) spoil(got(g.c));
                    g.z++;
                }
            }
            leave(g, g.x ? known(arg(g.x, t[g.x].count - 1)) : 0);
        }
    }
    LX_NOINLINE void structure(Frame_& g) {
        switch (g.line) {
        case 0: {
            { const Shape s = shape_at(g.node); g.x = s.type; g.y = s.node; g.z = s.fact; check_fields(g.node, s, false); }
            if (!g.x && g.expect != NONE) spoil(g.expect);
            if (g.x && g.how == HAS) { const u32 e = known(g.expect); if (!open_var(e)) { const u32 kept = has_dyn(e) ? NONE : e; if (kept != NONE) try_unify(g.x, kept); } }
            for (g.c = kids(g.node); g.c != NONE; NEXT(g.c)) {
                if (!is_expr(kind(g.c)) || before_fields(g.c)) continue;
                {
                    const u32 i = f->word_before(g.c);
                    const Shape q = {g.x, g.y, g.z};
                    u32 e;
                    if (at(i) == '.') e = g.x;
                    else { const u32 k = at(i) == ':' ? number_of_field(i - 1) : NONE; e = g.x ? field(q, k, name_of_field(g.c)) : 0; if (e == NONE) e = 0; }
                    g.merged = e;
                }
                VISIT(g.c, g.merged, HAS);
                coerce(got(g.c), g.merged);
            }
            leave(g, g.x);
        }
        }
    }
    LX bool before_fields(u32 c) const { // a constant among the parameters in the path
        for (u32 p = f->parent[c]; p != NONE && f->kind(p) == N_GROUP; p = f->parent[p]) if (f->nodes[p].end == IN_FIELD_VALUES) return false;
        return true;
    }
    LX bool has_dyn(u32 x) {
        u32 stack[128], n = 0;
        for (stack[n++] = x; n;) { x = look(stack[--n]); if (t[x].kind == TY_DYN) return true; if (n + t[x].count > 128) return true; for (u32 k = 0; k < t[x].count; k++) stack[n++] = arg(x, k); }
        return false;
    }
    // Whether the field can be used at node j. Others are not there for it, and there can be one behind a Deref.
    // Fields that a struct value or pattern j has too many, twice or not enough, for local structs
    LX_NOINLINE void check_fields(u32 j, const Shape& s, bool pat) {
        if (!s.type || s.node == NONE || (kind(s.node) == N_ITEM && f->item_kind(s.node) == I_UNION)) return;
        u32 found = 0, end = f->to(j) - 2;
        while (invisible(at(end))) end--;
        bool rest = at(end) == '.' && at(end - 1) == '.'; // { a, .. }
        for (u32 c = kids(j); c != NONE; c = tree.next[c]) {
            if (pat ? !is_pattern(kind(c)) : !is_expr(kind(c)) || before_fields(c)) continue;
            const u32 i = f->word_before(c);
            if (pat ? kind(c) == P_REST : at(i) == '.') { rest = true; continue; }
            const u64 h = name_of_field(c);
            const u32 number_ = at(i) == ':' ? number_of_field(i - 1) : NONE, word = at(i) == ':' ? i - 1 : f->from(c);
            bool have = false;
            u32 n = 0;
            for (u32 d = kids(s.node); d != NONE; d = tree.next[d]) {
                if (kind(d) != N_FIELD) continue;
                const u32 y = field_type(d);
                if (y == NONE) return;
                const u32 colon = f->word_before(y);
                have |= at(colon) == ':' ? f->hash(colon - 1) == h : n == number_;
                n++;
            }
            if (!have) { wrong_name(pat ? 26 : kind(s.node) == N_VARIANT ? 559 : 560, word); rest = true; continue; }
            bool twice = false;
            for (u32 d = kids(j); d != c; d = tree.next[d]) twice |= (pat ? is_pattern(kind(d)) && kind(d) != P_REST : is_expr(kind(d)) && !before_fields(d) && at(f->word_before(d)) != '.') && name_of_field(d) == h;
            if (twice) wrong_name(pat ? 25 : 62, word); else found++;
        }
        if (rest || found >= field_count(s)) return;
        // Private ones have another error.
        if (kind(s.node) == N_ITEM) {
            u32 n = 0;
            for (u32 d = kids(s.node); d != NONE; d = tree.next[d]) {
                if (kind(d) != N_FIELD) continue;
                const u32 colon = f->word_before(field_type(d));
                const u64 h = at(colon) == ':' ? f->hash(colon - 1) : 0;
                const bool seen_ = visible_field(s, n++, h, j);
                if (!pat) { if (!seen_) return; continue; }
                if (!seen_) continue;
                bool named = !h;
                for (u32 c = kids(j); c != NONE; c = tree.next[c]) named |= is_pattern(kind(c)) && name_of_field(c) == h;
                if (!named) { wrong(27, j); return; }
            }
            if (pat && n) return;
        }
        wrong(pat ? 27 : 63, j);
    }
    // Whether word j is where the thing at node `of` can be used, whose `pub` can be at word i
    LX bool visible_at(u32 i, u32 of, u32 word) const {
        while (at(i) == '#' || at(i) == W_DOC) i = at(i) == '#' ? after(i + 1) : i + 1;
        if (at(i) == G_VIS) return true;
        const bool pub = at(i) == K_PUB, in = pub && at(i + 1) == '(';
        if (pub && !(in && (f->text(i + 2, "self") || f->text(i + 2, "super")) && at(i + 3) == ')')) return true;
        u32 m_ = f->t.scopes[f->around.scope_at(f->from(of))].normal;
        if (pub && f->text(i + 2, "super")) { const u32 up_ = f->t.scopes[m_].parent; if (up_ == NONE) return true; m_ = f->t.scopes[up_].normal; }
        return f->inside(f->around.scope_at(word), m_);
    }
    LX bool visible_member(u32 thing, u32 word) const {
        const u32 node = thing < w.foreign ? NONE : f->node_of_thing(thing);
        return node == NONE || visible_at(f->around.items[f->which[node]].start, node, word);
    }
    LX_NOINLINE bool visible_field(const Shape& s, u32 k, u64 name, u32 j) const {
        if (s.node == NONE) return true;
        for (u32 c = kids(s.node), n = 0; c != NONE; c = tree.next[c]) {
            if (kind(c) != N_FIELD) continue;
            const u32 y = field_type(c);
            if (y == NONE) return true;
            const u32 colon = f->word_before(y);
            if (at(colon) == ':' ? f->hash(colon - 1) == name : n == k) {
                return visible_at(f->from(c), s.node, f->from(j));
            }
            n++;
        }
        return true;
    }
    LX_NOINLINE void select_field(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            VISIT(g.c, NONE, NOTHING);
            {
                const u32 i = f->to(g.node) - 1, next = f->to(g.c);
                u32 from_ = f->w[i].start, to = f->w[i].end;
                // In x.0.1, the word is 0.1. The first field ends in front of it.
                const bool first = at(i) == '.', second = kind(g.c) == E_FIELD && at(next - 1) == '.' && next == i;
                if (first) { from_ = f->w[i + 1].start; to = f->w[i + 1].end; }
                if (first || second) { u32 p = from_; while (f->s[p] != '.') p++; if (first) to = p; else from_ = p + 1; }
                const u32 k = number_in(from_, to);
                const u64 name = name_hash(f->s, from_, to);
                u32 x = known(plain(g.c)), steps_[STEPS], count = 0;
                bool all = true, hidden = false;
                for (u32 n = 0; n < 32; n++) {
                    if (unknown(x) || open_var(x)) { all = false; break; }
                    if (count < STEPS) steps_[count++] = x; else all = false;
                    all &= sure(x);
                    if (t[x].kind == TY_TUPLE) { if (k != NONE && k < t[x].count) { leave(g, look(arg(x, k))); return; } break; }
                    const Shape s = shape_of(x);
                    if (has_fields(s) && w.fact(t[x].value).flags & (W_STRUCT | W_UNION)) {
                        const u32 y = field(s, k, name);
                        if (y != NONE && visible_field(s, k, name, g.node)) { if (flags_of(x) & W_UNION && g.how != TAKES && !not_read(g.node)) needs_unsafe(g.node); leave(g, known(y)); return; }
                        hidden |= y != NONE;
                    } else if (has_fields(s)) all = false;
                    x = deref(x);
                    if (x == NONE) break;
                    if (!x) { all = false; break; }
                }
                if (all && count) {
                    const u32 word = first ? i + 1 : i, b = look(steps_[0]);
                    bool method_ = false;
                    if (!hidden && k == NONE) { find_members(f->from(g.node), word, steps_, count, true, NONE); u32 type; method_ = choose(steps_, count, true, type) != NONE; }
                    wrong_name(hidden ? 616 : method_ ? 615 : number(b) || flags_of(b) & (W_INT | W_FLOAT) || is(b, L_BOOL) || is(b, L_CHAR) ? 610 : 609, word);
                }
                spoil(got(g.c));
                leave(g, 0);
            }
        }
    }
    LX_NOINLINE void index(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            VISIT(g.c, NONE, NOTHING);
            VISIT(tree.next[g.c], NONE, NOTHING);
            {
                u32 x = known(plain(g.c));
                const u32 n = tree.next[g.c], i = known(plain(n));
                for (u32 k = 0; k < 32; k++) {
                    if (unknown(x) || open_var(x) || unknown(i) || open_var(i)) break;
                    const u32 kind = t[x].kind;
                    if ((kind == TY_ARRAY || kind == TY_SLICE) && (is(i, L_USIZE) || number(i) == 1)) { equal(i, language(L_USIZE)); leave(g, look(arg(x, 0))); return; }
                    u32 y = associated(L_INDEX, L_INDEX_OUTPUT, x, i);
                    if (y == NONE && kind == TY_ARRAY) y = associated(L_INDEX, L_INDEX_OUTPUT, make(TY_SLICE, 0, arg(x, 0)), i);
                    if (!y) break;
                    if (y != NONE) { leave(g, y); return; }
                    x = deref(x);
                    if (x == NONE) break;
                }
                u32 y = known(plain(g.c));
                for (u32 k = 0; k < 32; k++) {
                    if (!sure(y) || open_var(y) || t[y].kind == TY_ARRAY || t[y].kind == TY_SLICE || t[y].kind == TY_NEVER || !lacks(L_INDEX, y)) break;
                    y = deref(y);
                    if (y == NONE) { wrong(608, g.c); break; }
                    if (!y) break;
                }
                spoil(got(g.c)); spoil(got(n));
                leave(g, 0);
            }
        }
    }
    LX_NOINLINE void cast(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            g.x = written_type(tree.next[g.c]);
            VISIT(g.c, g.x, HINT);
            if (has_vars(g.x)) { if (cast_count + 2 <= KEPT) keep(casts, cast_count, got(g.c)); keep(casts, cast_count, g.x); }
            leave(g, g.x);
        }
    }
    LX_NOINLINE void range(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            g.y = fresh();
            {
                u32 dots = f->from(g.node);
                while (invisible(at(dots))) dots++; // around what a macro got
                const bool start = at(dots) != '.';
                if (start) { dots = after(g.c); while (invisible(at(dots))) dots++; }
                const bool inclusive = at(dots + 2) == '=' && f->w[dots + 1].end == f->w[dots + 2].start;
                const bool end = start ? tree.next[g.c] != NONE : g.c != NONE;
                g.x = start ? end ? inclusive ? L_RANGE_INCLUSIVE : L_RANGE : L_RANGE_FROM : end ? inclusive ? L_RANGE_TO_INCLUSIVE : L_RANGE_TO : L_RANGE_FULL;
            }
            for (; g.c != NONE; NEXT(g.c)) { VISIT(g.c, g.y, HAS); coerce(plain(g.c), g.y); }
            leave(g, w.lang[g.x] == NONE ? 0 : g.x == L_RANGE_FULL ? language(g.x) : make(TY_THING, w.lang[g.x], g.y));
        }
    }
    LX_NOINLINE void question(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            VISIT(g.c, NONE, NOTHING);
            {
                const u32 x = known(plain(g.c));
                if (unknown(x) || open_var(x)) { spoil(x); if (g.expect != NONE) spoil(g.expect); leave(g, 0); return; }
                const u32 y = later(L_TRY, L_TRY_OUTPUT, x);
                if (!g.ends) g.ends = 0;
                leave(g, known(y));
            }
        }
    }

    // --- closures ---
    // What is expected of a closure, as a function, or NONE. 0: not known
    LX_NOINLINE u32 expected_signature(u32 e, u32 how) {
        if (how == NOTHING) return NONE;
        if (waiting()) solve();
        e = look(e);
        const u32 k = t[e].kind;
        if (k == TY_NONE) return 0;
        if (k == TY_FN) return e;
        u32 args = NONE, out = NONE;
        if (k == TY_DYN) for (u32 i = 0; i < t[e].count; i++) {
            const u32 x = look(arg(e, i));
            if (t[x].kind == TY_BOUND && is_fn(t[x].value)) args = look(arg(x, 1));
            if (t[x].kind == TY_BINDING && t[x].value == w.lang[L_OUTPUT]) out = arg(x, 0);
        }
        if (k == TY_VAR) for (u32 i = 0; i < goal_count; i++) {
            const Goal& g = r->goals[i];
            if (g.done) continue;
            const bool result_ = t[g.term].kind == TY_PROJECTION && t[g.term].value == w.lang[L_OUTPUT];
            const u32 b = result_ ? look(arg(g.term, 0)) : g.term;
            if (t[b].kind != TY_BOUND || !is_fn(t[b].value)) continue;
            const Term& s = t[look(arg(b, 0))];
            if (s.kind != TY_VAR || s.value != t[e].value) continue;
            if (out != NONE && !result_) continue;
            args = look(arg(b, 1));
            if (result_) { out = g.target; break; }
        }
        if (args == NONE) return NONE;
        if (t[args].kind != TY_TUPLE) return t[args].kind == TY_NONE ? 0 : NONE;
        const u32 n = t[args].count, x = term(TY_FN, 0, n + 1);
        if (out == NONE) out = fresh();
        for (u32 i = 0; i < n; i++) a[t[x].first + i] = arg(args, i);
        a[t[x].first + n] = out;
        return x;
    }
    LX bool is_coroutine(u32 j) const { for (u32 i = f->from(j); i < f->to(j) && at(i) != '|'; i++) if (at(i) == K_ASYNC || at(i) == K_GEN) return true; return false; }
    LX_NOINLINE u32 closure_type(u32 j, u32 e, u32 how) {
        const u32 expected = expected_signature(e, how);
        u32 n = 0, written = NONE;
        for (u32 c = kids(j); c != NONE; c = tree.next[c]) { n += kind(c) == N_PARAM; if (is_type(kind(c))) written = c; }
        const bool fits_ = expected != NONE && expected && t[expected].count == n + 1;
        const u32 x = term(TY_CLOSURE, own_count++, n + 1);
        u32 k = 0;
        for (u32 c = kids(j); c != NONE; c = tree.next[c]) {
            if (kind(c) != N_PARAM) continue;
            u32 y = NONE;
            for (u32 d = kids(c); d != NONE; d = tree.next[d]) if (is_type(kind(d))) y = written_type(d);
            if (fits_) { const u32 z = arg(expected, k); if (y != NONE) equal(y, z); y = z; }
            if (y == NONE) y = expected ? fresh() : 0;
            a[t[x].first + k++] = y;
        }
        u32 y = written == NONE ? NONE : written_type(written);
        if (fits_) { if (y == NONE) y = arg(expected, n); else equal(y, arg(expected, n)); }
        if (y == NONE) y = expected ? fresh() : 0;
        a[t[x].first + n] = y;
        return x;
    }
    LX_NOINLINE void closure(Frame_& g) {
        switch (g.line) {
        case 0:
            if (is_coroutine(g.node)) { ignore(g.node); if (g.expect != NONE) spoil(g.expect); leave(g, 0); return; }
            g.x = closure_type(g.node, g.expect, g.how);
            g.y = result; g.z = g.ends; g.merged = 0;
            for (g.c = kids(g.node); g.c != NONE; NEXT(g.c)) {
                if (kind(g.c) != N_PARAM) continue;
                PATTERN(kids(g.c), arg(g.x, g.merged), MOVE);
                g.merged++;
            }
            result = arg(g.x, t[g.x].count - 1);
            g.c = kids(g.node);
            while (!is_expr(kind(g.c)) && kind(g.c) != N_BLOCK) NEXT(g.c);
            VISIT(g.c, result, HAS);
            coerce(got(g.c), result);
            result = g.y; g.ends = g.z;
            leave(g, g.x);
        }
    }
    LX_NOINLINE void async_block(Frame_& g) {
        switch (g.line) {
        case 0:
            { bool simple = false; for (u32 i = f->from(g.node); at(i) != '{' && i < f->to(g.node); i++) { simple |= at(i) == K_ASYNC; if (at(i) == K_GEN) { simple = false; break; } }
            if (!simple) { ignore(g.node); if (g.expect != NONE) spoil(g.expect); leave(g, 0); return; } }
            g.y = result; g.z = g.ends;
            { const u32 v = fresh(); g.x = make(TY_ASYNC, own_count++, v); result = v; }
            g.c = kids(g.node);
            VISIT(g.c, result, HAS);
            coerce(got(g.c), result);
            result = g.y; g.ends = g.z;
            leave(g, g.x);
        }
    }
    LX_NOINLINE void awaited(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            VISIT(g.c, NONE, NOTHING);
            {
                const u32 x = known(plain(g.c));
                if (unknown(x) || open_var(x)) { spoil(x); if (g.expect != NONE) spoil(g.expect); leave(g, 0); return; }
                leave(g, known(later(L_INTO_FUTURE, L_INTO_FUTURE_OUTPUT, x)));
            }
        }
    }

    // --- unsafe ---
    // Something at node j that is only allowed where `unsafe` is
    LX_NOINLINE void needs_unsafe(u32 j) {
        if (unsafe_body) return;
        for (u32 p = f->parent[j]; p != NONE && kind(p) != N_ITEM; p = f->parent[p]) {
            if (kind(p) != E_BLOCK) continue;
            for (u32 i = f->from(p); i < f->to(p) && at(i) != '{'; i++) if (at(i) == K_UNSAFE) return;
        }
        wrong(133, j);
    }
    // &raw const x
    LX bool raw_borrow(u32 p) const {
        if (p == NONE || kind(p) != E_ADDR_OF) return false;
        for (u32 i = f->from(p); i < f->from(kids(p)); i++) if (f->text(i, "raw") && (at(i + 1) == K_MUT || at(i + 1) == K_CONST)) return true;
        return false;
    }
    LX u32 up_from(u32 c) const { u32 p = up(c); while (p != NONE && kind(p) == E_PAREN) p = up(p); return p; }
    // Whether j, a field of a union, is only written or only its address is taken
    LX bool not_read(u32 j) const {
        bool raw = true;
        for (u32 c = j, p; ; c = p) {
            p = up(c);
            if (p == NONE) return false;
            if (raw && raw_borrow(p)) return true;
            if (kind(p) == E_ASSIGN) return kids(p) == c;
            if (kind(p) == E_FIELD) raw = raw && flags_of(look(type_of[c] == NONE ? 0 : type_of[c])) & W_UNION;
            else if (kind(p) != E_PAREN) return false;
        }
    }
    LX_NOINLINE bool unsafe_static(u32 j) const {
        const Answer& p = f->answers[j];
        if (kind(j) != E_PATH || p.kind != A_THING || p.rest) return false;
        if (p.value < w.foreign) return w.facts[p.value].flags & W_UNSAFE;
        const u32 node = f->node_of_thing(p.value);
        if ((p.value - w.foreign) & 1 || node == NONE || f->item_kind(node) != I_STATIC) return false;
        const Item& it = f->around.items[f->which[node]];
        bool safe = false;
        for (u32 i = it.start; i < it.name; i++) { if (at(i) == K_MUT) return true; safe |= at(i) == K_SAFE; }
        return !safe && f->owner[node] != NONE && f->item_kind(f->owner[node]) == I_FOREIGN_MOD;
    }
    // Whether calls of a function of this type need `unsafe`
    LX bool unsafe_call(u32 x) const { const u32 k = t[look(x)].kind, v = t[look(x)].value; return k == TY_FN ? v & F_UNSAFE : k == TY_ITEM && v & NEEDS_UNSAFE; }

    // --- control flow ---
    LX bool is_unsafe_or_plain(u32 j) const { const u32 i = f->from(j); return at(i) == '{' || at(i) == K_UNSAFE || (at(i) & 0xFF) == T_LIFETIME || invisible(at(i)); }
    LX_NOINLINE void block(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            if (g.c == NONE || kind(g.c) != N_BLOCK || !is_unsafe_or_plain(g.node)) { ignore(g.node); if (g.expect != NONE) spoil(g.expect); g.ends = 1; leave(g, 0); return; }
            VISIT(g.c, g.expect, g.how);
            leave(g, got(g.c));
        }
    }
    LX bool has_semicolon(u32 c) const { return at(after(c)) == ';'; }
    // Where the error is if block j has no value but needs one: for functions their result
    LX u32 no_value(u32 j) const {
        const u32 p = up(j);
        if (p != NONE && kind(p) == N_ITEM) for (u32 c = tree.head[p]; c != NONE; c = tree.next[c]) if (is_type(kind(c)) && f->after_arrow(c)) return c;
        return j;
    }
    LX_NOINLINE void statements(Frame_& g) {
        switch (g.line) {
        case 0:
            g.y = target(g);
            for (g.c = kids(g.node); g.c != NONE; NEXT(g.c)) {
                if (kind(g.c) == N_LOCAL) { VISIT(g.c, NONE, NOTHING); continue; }
                if (!is_expr(kind(g.c))) { if (kind(g.c) == N_MACRO_STATEMENT && !g.ends) g.ends = 1; continue; }
                if (has_semicolon(g.c)) { VISIT(g.c, NONE, NOTHING); continue; }
                if (tree.next[g.c] == NONE) {
                    VISIT(g.c, g.expect, g.how);
                    merge(g, got(g.c));
                    g.x = 1;
                    continue;
                }
                VISIT(g.c, term(TY_TUPLE, 0, 0), HAS);
                coerce(got(g.c), term(TY_TUPLE, 0, 0));
            }
            {
                u32 x;
                if (!g.x) last_left = no_value(g.node);
                if (!g.x && g.ends == 0) merge(g, term(TY_TUPLE, 0, 0));
                if (g.pushed) x = g.merged;
                else if (g.ends == 2) x = make(TY_NEVER);
                else { spoil(g.y); x = 0; } // it can be () or !
                if (g.z) g.ends = 0;     // `break` goes to the end
                const u32 ends = g.ends;
                note(g.node, x);
                if (kind_of(x) == TY_NEVER) g.ends = 2; else g.ends = ends;
                pass(g);
            }
        }
    }
    LX_NOINLINE void local(Frame_& g) {
        switch (g.line) {
        case 0: {
            g.c = kids(g.node); g.x = g.z = g.y = NONE;
            for (u32 c = tree.next[g.c]; c != NONE; c = tree.next[c]) { if (is_type(kind(c))) g.y = c; else if (g.x == NONE && is_expr(kind(c))) g.x = c; else g.z = c; }
            g.y = g.y == NONE ? fresh() : written_type(g.y);
            if (g.x != NONE) { VISIT(g.x, g.y, HAS); g.y = coerce(got(g.x), g.y); }
            PATTERN(g.c, g.y, MOVE);
            if (g.z != NONE) { g.merged = g.ends; g.ends = 0; VISIT(g.z, make(TY_NEVER), HINT); g.ends = g.merged; }
            note(g.node, 0);
            pass(g);
        }
        }
    }
    LX void condition(Frame_& g) { // let pattern = value
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            g.y = fresh();
            VISIT(tree.next[g.c], g.y, HAS);
            g.y = coerce(plain(tree.next[g.c]), g.y);
            PATTERN(g.c, g.y, MOVE);
            leave(g, language(L_BOOL));
        }
    }
    // Branches do not know of `as` around them, or of a type that is not known yet.
    LX void adjust(Frame_& g) { if (g.how == HINT || (g.how != NOTHING && open_var(known(g.expect)))) g.how = NOTHING; }
    LX_NOINLINE void branch(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            VISIT(g.c, language(L_BOOL), HAS);
            coerce(got(g.c), language(L_BOOL));
            NEXT(g.c);
            g.x = g.ends; g.ends = 0;
            adjust(g);
            if (tree.next[g.c] == NONE) {
                VISIT(g.c, term(TY_TUPLE, 0, 0), HAS);
                coerce(got(g.c), term(TY_TUPLE, 0, 0));
                g.ends = g.x;
                leave(g, term(TY_TUPLE, 0, 0));
                return;
            }
            g.y = target(g);
            VISIT(g.c, g.how ? g.expect : NONE, g.how);
            merge(g, got(g.c));
            g.z = g.ends; g.ends = 0;
            NEXT(g.c);
            VISIT(g.c, g.how ? g.expect : NONE, g.how);
            merge(g, got(g.c));
            g.ends = either(g.x, both(g.z, g.ends));
            finish_branches(g);
        }
    }
    // The type does not tell whether the end is reached, where all branches do not get there but are converted.
    LX void finish_branches(Frame_& g) {
        const u32 ends = g.ends;
        note(g.node, g.merged);
        g.ends = kind_of(g.merged) == TY_NEVER ? 2 : ends;
        pass(g);
    }
    LX_NOINLINE void matching(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            VISIT(g.c, NONE, NOTHING);
            g.x = plain(g.c);
            adjust(g);
            g.y = target(g);
            g.z = g.ends;
            if (tree.next[g.c] == NONE) { g.ends = 2; leave(g, make(TY_NEVER)); return; }
            // All patterns come first.
            for (NEXT(g.c); g.c != NONE; NEXT(g.c)) PATTERN(kids(g.c), g.x, MOVE);
            g.merged = 0;
            g.ends = 2;
            g.x = 2;
            for (g.c = tree.next[kids(g.node)]; g.c != NONE; NEXT(g.c)) {
                g.ends = 0;
                VISIT(g.c, g.how ? g.expect : NONE, g.how);
                merge(g, got(g.c));
                g.x = both(g.x, g.ends);
            }
            g.ends = either(g.z, g.x);
            finish_branches(g);
        }
    }
    LX_NOINLINE void arm(Frame_& g) {
        switch (g.line) {
        case 0:
            g.c = tree.next[kids(g.node)];
            if (tree.next[g.c] != NONE) { // if
                VISIT(g.c, language(L_BOOL), HAS);
                coerce(got(g.c), language(L_BOOL));
                NEXT(g.c);
                g.ends = 0;
            }
            VISIT(g.c, g.expect, g.how);
            note(g.node, got(g.c));
            pass(g);
        }
    }
    LX_NOINLINE void loop(Frame_& g, u32 k) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            g.y = k == E_LOOP ? target(g) : term(TY_TUPLE, 0, 0);
            if (k == E_WHILE) { VISIT(g.c, language(L_BOOL), HAS); coerce(got(g.c), language(L_BOOL)); g.x = g.ends; NEXT(g.c); }
            if (k == E_FOR) {
                VISIT(tree.next[g.c], NONE, NOTHING);
                g.x = g.ends;
                {
                    const u32 x = known(plain(tree.next[g.c]));
                    if (unknown(x) || open_var(x)) { spoil(x); g.merged = 0; }
                    else g.merged = known(later(L_ITERATOR, L_ITERATOR_ITEM, later(L_INTO_ITERATOR, L_INTO_ITER, x)));
                }
                PATTERN(g.c, g.merged, MOVE);
                g.c = tree.next[tree.next[g.c]];
            }
            VISIT(g.c, term(TY_TUPLE, 0, 0), HAS);
            coerce(got(g.c), term(TY_TUPLE, 0, 0));
            if (k != E_LOOP) { g.ends = g.x; leave(g, term(TY_TUPLE, 0, 0)); return; }
            // Only `break` ends it.
            if (g.z == 0) { g.ends = 2; leave(g, make(TY_NEVER)); return; }
            g.ends = 0;
            note(g.node, g.merged);
            pass(g);
        }
    }
    LX_NOINLINE void jump(Frame_& g, u32 k) {
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            while (g.c != NONE && !is_expr(kind(g.c))) NEXT(g.c);
            if (k == E_RETURN) {
                if (g.c != NONE) { VISIT(g.c, result, HAS); coerce(got(g.c), result); }
                else if (sure(result) && !has_vars(result) && !(kind_of(result) == TY_TUPLE && !t[look(result)].count) && kind_of(result) != TY_NEVER) wrong(69, g.node);
            } else if (k == E_BREAK) {
                {
                    const Answer& p = f->answers[g.node];
                    u32 i = depth - 1;
                    while (i--) { const u32 n = frames[i].node, x = kind(n); if (p.kind == A_LABEL ? n == p.value : x == E_LOOP || x == E_WHILE || x == E_FOR) break; }
                    if (i == NONE) { fail(__LINE__); return; }
                    g.x = kind(frames[i].node) == E_BLOCK ? i + 1 : i; // the frame of its statements has what it becomes
                    frames[g.x].z = 1;
                }
                if (g.c != NONE) { VISIT(g.c, frames[g.x].y, HAS); merge(frames[g.x], got(g.c)); }
                else if (kind(frames[g.x].node) == E_LOOP || kind(frames[g.x].node) == N_BLOCK) merge(frames[g.x], term(TY_TUPLE, 0, 0));
            }
            leave(g, make(TY_NEVER));
        }
    }

    // --- patterns ---
    LX u32 peel(Frame_& g) { // references in front of what a pattern is about
        u32 x = known(g.expect);
        for (u32 n = 0; n < 32 && is_ref(x); n++) { g.how = g.how == BY_REF || t[x].kind == TY_REF ? BY_REF : g.how == ANY_MODE ? ANY_MODE : BY_REF_MUT; x = known(arg(x, 0)); }
        if (unknown(x)) g.how = ANY_MODE;
        return x;
    }
    LX_NOINLINE void bind(u32 j, u32 type, u32 mode) {
        u32 i = f->from(j);
        bool mut_ = false;
        while (at(i) == K_MUT || at(i) == K_REF) { if (at(i) == K_REF) mode = at(i + 1) == K_MUT ? BY_REF_MUT : BY_REF; else if (i == f->from(j)) mut_ = true; i++; }
        if (mut_) mode = MOVE;
        if (mode == ANY_MODE) { spoil(type); type = 0; mode = MOVE; }
        const u32 x = mode == MOVE ? type : make(mode == BY_REF ? TY_REF : TY_REF_MUT, 0, type);
        u32& of = type_of_word[f->answers[j].kind == A_LOCAL ? f->answers[j].value : f->name_of(j)];
        if (of == NONE) of = x; else equal(of, x);
        note(j, of);
    }
    // The name of a constant, or of a struct or variant without fields
    LX void constant_pattern(Frame_& g) {
        const u32 v = value(g.node);
        const u32 x = was_const ? known(g.expect) : peel(g); // constants can be references themselves
        if (v) equal(x, v); else spoil(x);
        leave(g, v ? x : 0);
    }
    LX_NOINLINE void pattern(Frame_& g, u32 k) {
        last_left = g.node;
        switch (g.line) {
        case 0:
            g.c = kids(g.node);
            if (k == P_WILD || k == P_REST || k == P_NEVER) { leave(g, g.expect); return; }
            if (k == P_IDENT) {
                if (f->constant[g.node]) { constant_pattern(g); return; }
                bind(g.node, g.expect, g.how);
                if (g.c != NONE) { // name @ pattern
                    if (kind(g.c) == P_REST) { spoil(type_of_word[f->name_of(g.node)]); type_of_word[f->name_of(g.node)] = 0; note(g.node, 0); }
                    else PATTERN(g.c, g.expect, g.how);
                }
                pass(g);
                return;
            }
            if (k == P_PAREN || k == P_OR) {
                for (; g.c != NONE; NEXT(g.c)) PATTERN(g.c, g.expect, g.how);
                leave(g, g.expect);
                return;
            }
            if (k == P_REF) {
                {
                    const u32 x = known(g.expect);
                    const bool mut_ = at(f->from(g.node) + 1) == K_MUT;
                    if (is_ref(x)) g.x = look(arg(x, 0));
                    else if (open_var(x)) { g.x = fresh(); equal(x, make(mut_ ? TY_REF_MUT : TY_REF, 0, g.x)); }
                    else { spoil(x); g.x = 0; }
                }
                PATTERN(g.c, g.x, MOVE);
                leave(g, g.expect);
                return;
            }
            if (k == P_TUPLE) {
                g.x = peel(g);
                g.y = NONE; // where .. is
                g.z = 0;
                for (u32 c = g.c; c != NONE; c = tree.next[c], g.z++) if (kind(c) == P_REST) g.y = g.z;
                if (open_var(g.x) && g.y == NONE) { const u32 x = term(TY_TUPLE, 0, g.z); for (u32 i = 0; i < g.z; i++) { const u32 v = fresh(); a[t[x].first + i] = v; } equal(g.x, x); g.x = x; }
                {
                    const u32 n = g.y == NONE ? g.z : g.z - 1, have = t[g.x].count;
                    if (t[g.x].kind != TY_TUPLE || (g.y == NONE ? n != have : n > have)) { if (!unknown(g.x) && !open_var(g.x)) mismatch(g.x, g.x); spoil(g.x); g.x = 0; }
                }
                for (g.merged = 0; g.c != NONE; NEXT(g.c), g.merged++) {
                    if (kind(g.c) == P_REST) continue;
                    PATTERN(g.c, g.x ? element(g.x, g.merged, g.y, g.z) : 0, g.how);
                }
                leave(g, g.x);
                return;
            }
            if (k == P_PATH) { constant_pattern(g); return; }
            if (k == P_TUPLE_STRUCT) {
                g.x = peel(g);
                {
                    u32 v = value(g.node);
                    if (t[v].kind != TY_ITEM) v = 0;
                    if (!v) spoil(g.x); else equal(g.x, arg(v, t[v].count - 1));
                    g.y = NONE; g.z = 0;
                    while (g.c != NONE && !is_pattern(kind(g.c))) NEXT(g.c);
                    for (u32 c = g.c; c != NONE; c = tree.next[c], g.z++) if (kind(c) == P_REST) g.y = g.z;
                    if (v && (g.y == NONE ? g.z != t[v].count - 1 : g.z > t[v].count)) { wrong(23, g.c == NONE ? g.node : g.c); v = 0; }
                    g.expect = v;
                }
                for (g.merged = 0; g.c != NONE; NEXT(g.c), g.merged++) {
                    if (kind(g.c) == P_REST) continue;
                    PATTERN(g.c, g.expect ? element(g.expect, g.merged, g.y, g.z, 1) : 0, g.how);
                }
                leave(g, g.expect ? look(g.x) : 0);
                return;
            }
            if (k == P_STRUCT) {
                g.x = peel(g);
                {
                    const Shape s = shape_at(g.node);
                    if (s.type) equal(g.x, s.type); else spoil(g.x);
                    check_fields(g.node, s, true);
                    g.expect = s.type; g.y = s.node; g.z = s.fact;
                }
                for (; g.c != NONE; NEXT(g.c)) {
                    if (!is_pattern(kind(g.c)) || kind(g.c) == P_REST) continue;
                    {
                        const Shape s = {g.expect, g.y, g.z};
                        const u32 i = f->word_before(g.c), n = at(i) == ':' ? number_of_field(i - 1) : NONE;
                        u32 e = g.expect ? field(s, n, name_of_field(g.c)) : 0;
                        g.merged = e == NONE ? 0 : e;
                        if (g.expect && flags_of(look(g.expect)) & W_UNION && kind(g.c) != P_WILD && kind(g.c) != P_OR && kind(g.c) != P_PAREN && kind(g.c) != P_MACRO) needs_unsafe(g.c);
                    }
                    PATTERN(g.c, g.merged, g.how);
                }
                leave(g, g.expect ? look(g.x) : 0);
                return;
            }
            if (k == P_SLICE) {
                g.x = peel(g);
                if (t[g.x].kind == TY_ARRAY || t[g.x].kind == TY_SLICE) g.y = arg(g.x, 0);
                else { spoil(g.x); g.y = 0; }
                for (; g.c != NONE; NEXT(g.c)) {
                    if (kind(g.c) == P_REST) { note(g.c, t[g.x].kind == TY_SLICE ? g.x : 0); continue; }
                    if (kind(g.c) == P_IDENT && !f->constant[g.c] && kids(g.c) != NONE && kind(kids(g.c)) == P_REST) { note(kids(g.c), t[g.x].kind == TY_SLICE ? g.x : 0); bind(g.c, t[g.x].kind == TY_SLICE ? g.x : 0, g.how); continue; }
                    PATTERN(g.c, g.y, g.how);
                }
                leave(g, g.x);
                return;
            }
            if (k == P_EXPR || k == P_RANGE) { // constants
                const u8* p = f->s + f->w[f->from(g.node)].start;
                const bool text = *p == '"' || ((*p == 'b' || *p == 'r' || *p == 'c') && (p[1] == '"' || p[1] == '#' || (p[1] == 'r' && (p[2] == '"' || p[2] == '#'))));
                const u32 x = text ? known(g.expect) : peel(g); // texts are references themselves
                if (text && t[x].kind == TY_THING && !is(x, L_STR)) { mismatch(x, x); spoil(x); }
                if (text && is_ref(x) && open_var(arg(x, 0))) equal(literal(f->from(g.node), NONE), x); // what .as_ref() gives
                else if (number(x) || open_var(x)) {
                    bool all = true; // `A..=9` has a constant in it
                    for (u32 i = f->from(g.node); i < f->to(g.node); i++) if (is_literal(i)) equal(literal(i, NONE), x); else all &= at(i) == '-' || at(i) == '.' || at(i) == '=' || invisible(at(i));
                    if (!all) spoil(x);
                } else if (!text && is_literal(f->from(g.node)) && f->to(g.node) == f->from(g.node) + 1 && !unknown(x)) equal(literal(f->from(g.node), NONE), x);
                leave(g, x);
                return;
            }
            spoil(g.expect);
            leave(g, 0);
        }
    }
    // The type for pattern i of n, where `..` at `rest` stands for any number of them
    LX u32 element(u32 x, u32 i, u32 rest, u32 n, u32 more = 0) const {
        const u32 all = t[x].count - more;
        if (rest != NONE && i > rest) i = all + i - n;
        return i < all ? arg(x, i) : 0;
    }
#undef VISIT
#undef PATTERN
#undef NEXT

    // --- whole bodies ---
    // Checks the body of an item. Its nodes are then in the list that starts at last_seen.
    LX_NOINLINE bool body(const World& world, Room* room, u32 j) {
        const u32 k = f->item_kind(j), value = f->body_of(tree, j);
        last_seen = last_left = NONE; lacked = unsafe_body = false; wrong_count = 0;
        if (value == NONE) return false;
        start(world, room);
        environment(f->fact_of(j));
        broken = over ? __LINE__ : 0; item = j; depth = 0; own_count = slot_count = never_count = cast_count = 0;
        u32 p = f->place(j);
        from = NONE;
        const u32 x = read(p, NONE);
        result = x;
        if (k == I_FN) {
            if (t[x].kind != TY_FN) return false;
            unsafe_body = t[x].value & F_UNSAFE || f->marked(f->which[j], "target_feature");
            result = look(arg(x, t[x].count - 1));
            // For `async`, this is what it is in the end.
            if (t[result].kind == TY_OPAQUE && w.fact(t[result].value).flags & W_ASYNC) result = look(arg(result, t[result].count - 1));
            result = reveal(result);
            u32 n = 0;
            for (u32 c = kids(j); c != NONE; c = tree.next[c]) {
                if (kind(c) != N_PARAM) continue;
                const u32 type = n + 1 < t[x].count ? arg(x, n) : 0, s = kids(c);
                n++;
                if (s != NONE && is_pattern(kind(s))) { enter(s, type, MOVE); go(0); }
                else { u32 i = f->from(c); while (i < f->to(c) && at(i) != K_SELF) i++; type_of_word[i] = type; note(c, type); }
            }
        }
        enter(value, result, HAS);
        go(0);
        coerce(type_of[value] == NONE ? 0 : type_of[value], result);
        end();
        only_unsafe();
        return true;
    }
    // What needs `unsafe` is only looked for where everything else is right.
    LX void only_unsafe() {
        u32 n = 0;
        for (u32 k = 0; k < wrong_count; k++) if (wrong_code[k] != 133) { wrong_code[n] = wrong_code[k]; wrong_node[n] = wrong_node[k]; wrong_flags[n++] = wrong_flags[k]; }
        if (n) wrong_count = n;
    }
    // Inside of a function, `impl Trait` in its result stands for what the body returns: something with these traits.
    LX_NOINLINE u32 reveal(u32 x) {
        enum { ROOM = 128, KINDS = 8 };
        struct { u32 slot, x; } stack[ROOM];
        u32 n = 0, found = 0, hidden[KINDS], to[KINDS];
        const u32 root = slice(1);
        stack[n++] = {root, x};
        for (u32 next = 0;;) {
            while (n) {
                const u32 slot = stack[--n].slot, y = look(stack[n].x), count = t[y].count;
                a[slot] = y;
                if (t[y].kind == TY_OPAQUE && t[y].value >= w.foreign) {
                    u32 k = 0;
                    while (k < found && t[hidden[k]].value != t[y].value) k++;
                    if (k == KINDS) return 0;
                    if (k == found) { hidden[k] = y; to[k] = fresh(); found++; }
                    a[slot] = to[k];
                } else if (count) {
                    if (n + count > ROOM) return 0;
                    const u32 z = term(t[y].kind, t[y].value, count);
                    a[slot] = z;
                    for (u32 k = 0; k < count; k++) stack[n++] = {t[z].first + k, arg(y, k)};
                }
            }
            if (next == found) break;
            // Its traits
            alias = t[hidden[next]].value; alias_term = to[next]; next++;
            conditions(w.fact(alias), t[hidden[next - 1]].first, OF_ALIAS, env_bounds);
            const u32 bounds_ = bound_count, equals_ = equal_count, first = slice(bounds_ - env_bounds + 2 * (equals_ - env_equals));
            u32 s = first;
            for (u32 k = env_bounds; k < bounds_; k++) { if (n == ROOM) return 0; const u32 b = r->bounds[k]; stack[n++] = {s, b}; goal_slot(s++, NONE); }
            for (u32 k = env_equals; k < equals_; k++) { if (n + 2 > ROOM) return 0; const u32 e = r->equals[k]; stack[n++] = {s, arg(e, 0)}; stack[n++] = {s + 1, arg(e, 1)}; goal_slot(s, s + 1); s += 2; }
            alias = NONE; forget_bounds();
        }
        for (u32 k = 0; k < slot_count; k++) { from = NONE; goal(a[slots[k][0]], slots[k][1] == NONE ? NONE : a[slots[k][1]]); }
        slot_count = 0;
        return a[root];
    }
    u32 slots[32][2], slot_count;
    LX void goal_slot(u32 x, u32 target_) { if (slot_count == 32) { fail(__LINE__); return; } slots[slot_count][0] = x; slots[slot_count++][1] = target_; }
    LX bool has_opaque(u32 x) {
        u32 stack[128], n = 0;
        for (stack[n++] = x; n;) { x = look(stack[--n]); if (t[x].kind == TY_OPAQUE && t[x].value >= w.foreign) return true; if (n + t[x].count > 128) return true; for (u32 k = 0; k < t[x].count; k++) stack[n++] = arg(x, k); }
        return false;
    }
    LX void go(u32 until) { while (depth > until && !broken && !over) { if (r->late()) over = true; step(); } }
    // Numbers without a type are i32 and f64. Where something is not known that could have given them one, they stay open.
    LX_NOINLINE void end() {
        if (broken || over) { fail(__LINE__); return; }
        unsure = false;
        if (run_all() == R_NO || over) { fail(__LINE__); return; }
        if (unsure) for (u32 k = 0; k < goal_count; k++) if (!r->goals[k].done) { spoil(r->goals[k].term); spoil(r->goals[k].target); }
        // Numbers in what is not fully known could be of any type.
        for (bool more = true; more && !broken;) {
            more = false;
            for (u32 k = 0; k < goal_count; k++) {
                const Goal& g = r->goals[k];
                if (g.done || !(has_unknown(g.term) || (g.target != NONE && has_unknown(g.target)))) continue;
                const u32 n = trail;
                spoil(g.term); spoil(g.target);
                more |= trail != n;
            }
        }
        for (u32 k = 0; k < never_count; k++) if (open_var(nevers[k])) equal(nevers[k], make(TY_NEVER));
        // Before f16 had From<f16> for f32, this was the only choice, and it stays like that.
        for (u32 k = 0; k < goal_count; k++) {
            const Goal& g = r->goals[k];
            if (g.done || t[g.term].kind != TY_BOUND || t[g.term].value != w.lang[L_FROM] || !is(arg(g.term, 0), L_F32) || number(arg(g.term, 1)) != 2) continue;
            equal(arg(g.term, 1), arg(g.term, 0));
        }
        const u32 whole_ = language(L_I32), floating_ = language(L_F64);
        for (u32 v = 0; v < nv; v++) if (r->bind[v] == NONE && r->var_kind[v]) { r->bind[v] = r->var_kind[v] == 1 ? whole_ : floating_; if (trail < r->vars()) r->trail[trail++] = v; }
        if (run_all() == R_NO || over) { fail(__LINE__); return; }
        if (cast_count) {
            for (u32 k = 0; k + 1 < cast_count; k += 2) {
                const u32 x = look(casts[k]), y = look(casts[k + 1]), from_ = t[x].kind, to = t[y].kind;
                if ((from_ == TY_ITEM || from_ == TY_CLOSURE) && to == TY_FN) { coerce(x, y); continue; } // f as fn(_) -> _
                if (!is_pointer(from_) || !is_pointer(to) || !open_var(arg(y, 0))) continue;
                const bool reads = from_ == TY_REF || from_ == TY_POINTER;
                if (!reads || to == TY_POINTER) equal(arg(y, 0), arg(x, 0));
            }
            from = NONE; steps = 0; cand_count = 0;
            if (broken || run() == R_NO || over) { fail(__LINE__); return; }
        }
        for (u32 v = 0; v < nv; v++) if (r->bind[v] == NONE) r->bind[v] = 0;
    }
};
