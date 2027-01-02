// Checks of items that reject invalid code, each with the number of rustc's error. One for each node, so all can run at the same time.
// What is not known is not reported: errors that are missed here are found by rustc, but valid code must never have any.
#pragma once
#include "infer.h"

// In the list of a trait of another crate: three numbers for each of its items, the hash of the name and these
enum TraitItem : u32 { T_FN = 0, T_CONST = 1, T_TYPE = 2, T_KIND = 3, T_DEFAULT = 4, T_SELF = 8, T_PARAMS = 16 /* 8 bits: for types and constants */, T_INPUTS = 1 << 12 };

struct Checks : Flatten {
    enum { MOST = 16 };
    Flat tree, inside; // inside: the items of each impl and trait
    const World* world;
    u32 code[MOST], where[MOST], n; // where: a node

    LX void report(u32 c, u32 node) { if (n < MOST) { code[n] = c; where[n++] = node; } }
    LX u32 name_word(u32 c) const { return which[c] == NONE ? NONE : around.items[which[c]].name; }
    LX const Part* signature_of(u32 c) const { return written + written_at[c]; }
    // For a function, constant or type in a trait or impl. NONE: something else, like a macro that is not expanded
    LX u32 item_flags(u32 c) const {
        const u32 k = item_kind(c);
        if (which[c] == NONE || name_word(c) == NONE || !(k == I_FN || k == I_CONST || k == I_TYPE)) return NONE;
        const u32 params = (own_params(c) & 255) * T_PARAMS;
        if (k == I_TYPE) return T_TYPE | params | (signature_of(c)->kind != TY_NONE ? T_DEFAULT : 0);
        const u32 value = body_of(tree, c) != NONE ? T_DEFAULT : 0;
        if (k == I_CONST) return T_CONST | value | params;
        const u32 count = signature_of(c)->kind == TY_FN ? signature_of(c)->count - 1 : 0;
        return T_FN | value | params | (member_info(c, world->parts, tree.head, tree.next).flags & M_METHOD ? T_SELF : 0) | count * T_INPUTS;
    }
    // The item of a trait with this name, as flags. A name can stand for a type and a value. NONE: there is none
    LX u32 in_trait(u32 thing, u64 h, bool type) const {
        if (thing < t.foreign) {
            const Fact& f = world->facts[thing];
            for (u32 k = 0; k < f.list_count; k++) {
                const u32* x = world->lists + f.list + 3 * k;
                if ((x[0] | (u64)x[1] << 32) == h && ((x[2] & T_KIND) == T_TYPE) == type) return x[2];
            }
            return NONE;
        }
        for (u32 c = inside.head[node_of_thing(thing)]; c != NONE; c = inside.next[c]) {
            if (kind(c) != N_ITEM) continue;
            const u32 x = item_flags(c);
            if (x != NONE && ((x & T_KIND) == T_TYPE) == type && hash(name_word(c)) == h) return x;
        }
        return NONE;
    }
    // Whether all items in an impl or trait are known
    LX bool complete(u32 j) const {
        for (u32 c = inside.head[j]; c != NONE; c = inside.next[c]) if (item_flags(c) == NONE) return false;
        // `reuse` and macros that are not expanded are not nodes.
        const u32 open = around.items[which[j]].body;
        if (open == NONE || w[open].partner == NONE) return false;
        for (u32 k = open + 1; k < w[open].partner; k = after(k)) if ((at(k) == K_REUSE && at(k - 1) != K_FN) || (at(k) == '!' && Parser::path_name(at(k - 1)))) return false;
        return true;
    }
    // Whether an impl of a trait can get items from a more general one in this crate, with specialization. Without it they would overlap.
    LX bool specialized(u32 j, u32 trait) const {
        u32 key = 0;
        for (u32 i = world->trait_head[impl_bucket(trait, 0, world->buckets)]; i != NONE; i = world->trait_next[i]) if (world->impls[i].fact == fact_of(j)) key = world->impls[i].key;
        for (u32 i = world->trait_head[impl_bucket(trait, 0, world->buckets)]; i != NONE; i = world->trait_next[i]) {
            const u32 number = world->impls[i].fact - t.foreign;
            if (world->impls[i].trait != trait || world->impls[i].fact < t.foreign || number >= around.count || l.node_of[number] == j) continue;
            const u32 other = l.node_of[number];
            if (other == NONE || (own_params(other) && (!world->impls[i].key || !key || world->impls[i].key == key))) return true;
        }
        return false;
    }
    LX bool has(u32 j, u64 h, u32 what) const {
        for (u32 c = inside.head[j]; c != NONE; c = inside.next[c]) if (kind(c) == N_ITEM && (item_flags(c) & T_KIND) == what && hash(name_word(c)) == h) return true;
        return false;
    }

    LX_NOINLINE void items_of_impl(u32 j, u32 trait) {
        const bool all = complete(j);
        for (u32 c = inside.head[j]; c != NONE; c = inside.next[c]) {
            const u32 x = kind(c) == N_ITEM ? item_flags(c) : NONE;
            if (x == NONE) continue;
            const bool type = (x & T_KIND) == T_TYPE;
            const u64 h = hash(name_word(c));
            if (text(name_word(c), "_")) continue; // there can be any number of `const _`
            for (u32 d = inside.head[j]; d != c; d = inside.next[d]) if (kind(d) == N_ITEM && item_flags(d) != NONE && (item_kind(d) == I_TYPE) == type && hash(name_word(d)) == h) { report(trait == NONE ? 592 : 201, c); break; }
            if (trait == NONE || (trait >= t.foreign && !complete(node_of_thing(trait)))) continue;
            const u32 y = in_trait(trait, h, type);
            if (y == NONE || (x & T_KIND) != (y & T_KIND)) {
                const bool other = y != NONE || in_trait(trait, h, !type) != NONE;
                report(type ? other ? 325 : 437 : (x & T_KIND) == T_CONST ? other ? 323 : 438 : other ? 324 : 407, c);
                continue;
            }
            const u32 params = T_PARAMS * 255;
            if ((x & T_KIND) == T_FN && (x ^ y) & T_SELF) report(x & T_SELF ? 185 : 186, c);
            else if ((x & params) != (y & params)) report(49, c);
            else if ((x & T_KIND) == T_FN && x / T_INPUTS != y / T_INPUTS) report(50, c);
        }
        // A `default impl` and a `reuse impl` can leave out items.
        const u32 start = around.items[which[j]].start;
        if (trait == NONE || !all || at(start) == K_DEFAULT || at(start) == K_REUSE || (start && at(start - 1) == K_REUSE)) return;
        bool missing = false;
        if (trait < t.foreign) {
            const Fact& f = world->facts[trait];
            for (u32 k = 0; k < f.list_count && !missing; k++) {
                const u32* x = world->lists + f.list + 3 * k;
                missing = !(x[2] & T_DEFAULT) && !has(j, x[0] | (u64)x[1] << 32, x[2] & T_KIND);
            }
        } else {
            if (!complete(node_of_thing(trait))) return;
            for (u32 c = inside.head[node_of_thing(trait)]; c != NONE && !missing; c = inside.next[c])
                if (kind(c) == N_ITEM && !(item_flags(c) & T_DEFAULT)) missing = !has(j, hash(name_word(c)), item_flags(c) & T_KIND);
        }
        if (missing && !specialized(j, trait)) report(46, j);
    }

    // --- who can write an impl ---
    LX static void skip(const Part* p, u32& at) { for (u32 left = 1; left; left--) left += p[at++].count; }
    enum Whose : u32 { OTHERS, OURS, ANYONES /* a parameter */, NOT_KNOWN };
    LX Whose whose(const Part* p, u32 at) const {
        for (;; at++) {
            const Part& x = p[at];
            if (x.kind == TY_REF || x.kind == TY_REF_MUT || (x.kind == TY_THING && x.value < t.foreign && world->facts[x.value].flags & W_FUNDAMENTAL && x.count)) continue;
            if (x.kind == TY_THING) return x.value >= t.foreign ? OURS : OTHERS;
            if (x.kind == TY_PARAM) return ANYONES;
            if (x.kind == TY_DYN) { u32 k = at + 1; for (u32 i = 0; i < x.count; i++) { if (p[k].kind == TY_BOUND && p[k].value >= t.foreign) return OURS; if (p[k].kind == TY_NONE) return NOT_KNOWN; skip(p, k); } return OTHERS; }
            const bool built_in = x.kind == TY_POINTER || x.kind == TY_POINTER_MUT || x.kind == TY_SLICE || x.kind == TY_ARRAY || x.kind == TY_TUPLE || x.kind == TY_NEVER || x.kind == TY_FN;
            return built_in ? OTHERS : NOT_KNOWN;
        }
    }
    LX_NOINLINE void owner_of_impl(u32 j, u32 trait) {
        const Part* p = signature_of(j);
        if (p->kind != TY_IMPL) return;
        if (trait == NONE) {
            const Part& x = p[1];
            if (x.kind == TY_PARAM) report(118, j);
            else if (x.kind == TY_THING && x.value >= t.foreign) return;
            else if (x.kind == TY_THING) report(world->facts[x.value].flags & W_ADT ? 116 : 390, j);
            else if (x.kind == TY_DYN) { if (whose(p, 1) == OTHERS) report(116, j); }
            else if (x.kind == TY_REF || x.kind == TY_REF_MUT || whose(p, 1) == OTHERS) report(390, j);
            return;
        }
        if (trait >= t.foreign) return;
        u32 at = 1;
        skip(p, at); // the type
        if (p[at].kind != TY_BOUND) return;
        const u32 count = p[at++].count;
        for (u32 k = 0; k < count; k++) {
            if (p[at].kind != TY_VALUE && p[at].kind != TY_MINUS && p[at].kind != TY_LITERAL) {
                const Whose x = whose(p, at);
                if (x == OURS || x == NOT_KNOWN) return;
                if (x == ANYONES) { report(210, j); return; }
            }
            skip(p, at);
        }
        report(117, j);
    }

    // --- parameters of impls ---
    // The parameters in a type, without those in associated types of others. all: also those
    LX static u64 params_in(const Part* p, u32& at, bool all, bool& bad) {
        u64 found = 0;
        for (u32 left = 1; left; left--) {
            const Part& x = p[at];
            if (x.kind == TY_NONE || x.kind == TY_INFER) bad = true;
            if ((x.kind == TY_PROJECTION || x.kind == TY_CONST) && !all) { skip(p, at); continue; }
            if (x.kind == TY_PARAM && x.value < 64) found |= 1ull << x.value;
            left += x.count; at++;
        }
        return found;
    }
    LX_NOINLINE void params_of_impl(u32 j) {
        const u32 own = own_params(j);
        if (!own || own > 64) return;
        const Part* p = signature_of(j);
        if (p->kind != TY_IMPL) return;
        bool bad = false;
        u64 fixed = 0;
        u32 at = 1;
        for (u32 k = 0; k < p->count; k++) fixed |= params_in(p, at, false, bad);
        const Fact& f = world->facts[fact_of(j)];
        for (bool more = true; more;) {
            more = false;
            for (u32 k = 0; k < f.cond_count; k++) {
                const Part* c = world->parts + world->lists[f.conds + k];
                if (c->kind != TY_CONDITION) { bad = true; continue; }
                u32 i = 1;
                skip(c, i);
                for (u32 q = 1; q < c->count; q++) {
                    i++;
                    const u64 left_ = params_in(c, i, true, bad), right = params_in(c, i, false, bad);
                    if (!(left_ & ~fixed) && right & ~fixed) { fixed |= right; more = true; }
                }
            }
        }
        if (bad) return;
        for (u32 k = 0; k < own; k++) if (!(fixed >> k & 1)) report(207, l.param_at[l.rank[first(j)] + k]);
    }

    // --- types ---
    // How many types and constants are written for a thing. Lifetimes are not counted yet.
    LX_NOINLINE void arguments_of(u32 j) {
        const Answer a = answers[j];
        if (a.kind != A_THING || a.rest) return;
        const u32 k = kind_of(a.value);
        if (kind(j) == N_BOUND ? k != INFO_TRAIT : k != INFO_TYPE && k != INFO_ALIAS) return;
        const u32 self = k == INFO_TRAIT; // the first parameter of a trait, which is not written
        if (a.value >= t.foreign && node_of_thing(a.value) == NONE) return;
        const u32 open = last_open(j), need = param_count(a.value) - self;
        if (need > 32 || (open != NONE && at(open) != '<')) return;
        u32 x[MAX_ARGS], count = 0, least = 0;
        const u32 found = open == NONE ? 0 : arguments(j, open, x);
        if (open != NONE) for (u32 i = open + 1; i + 3 < to(j); i++) if (at(i) == '(' && at(i + 1) == '.' && at(i + 2) == '.' && at(i + 3) == ')') return; // Trait<f(..): Send>
        for (u32 i = 0; i < found; i++) if (kind(x[i]) != N_LIFETIME && kind(x[i]) != N_BOUND && at(word_before(x[i])) != '=') count++;
        for (u32 i = 0; i < need; i++) least += default_of(a.value, i + self) == NONE;
        if (!left && (count > need || count < least)) report(107, j);
    }
    LX_NOINLINE void fields_of(u32 j) {
        for (u32 c = tree.head[j]; c != NONE; c = tree.next[c]) {
            const u32 a = field_name(c);
            if (a == NONE) continue;
            for (u32 d = tree.head[j]; d != c; d = tree.next[d]) { const u32 b = field_name(d); if (b != NONE && hash(a) == hash(b)) { report(124, c); break; } }
        }
    }
    LX u32 field_name(u32 c) const {
        if (kind(c) != N_FIELD) return NONE;
        u32 y = NONE;
        for (u32 x = tree.head[c]; x != NONE && y == NONE; x = tree.next[x]) if (is_type(kind(x))) y = x;
        if (y == NONE) return NONE;
        u32 i = word_before(y);
        if (at(i) != ':') return NONE;
        for (i--; invisible(at(i)); i--) {}
        return Parser::path_name(at(i)) && !w[i].mark ? i : NONE; // names from a `macro` can be different ones
    }

    // --- names that are there twice ---
    // The pattern that node j is in: the outermost node of it
    LX u32 whole_pattern(u32 j) const {
        for (u32 p = parent[j]; p != NONE && (is_pattern(kind(p)) || kind(p) == N_GROUP); p = parent[p]) if (kind(p) != N_GROUP) j = p;
        return j;
    }
    LX bool around_node(u32 p, u32 j) const { while (j != NONE && j != p) j = parent[j]; return j != NONE; }
    // Whether two nodes are on different sides of a |
    LX bool sides(u32 a, u32 b) const {
        for (u32 p = parent[a]; p != NONE; p = parent[p]) if (around_node(p, b)) return kind(p) == P_OR || (kind(p) == N_GROUP && parent[p] != NONE && kind(parent[p]) == P_OR);
        return true;
    }
    LX_NOINLINE void twice(u32 j) {
        const Binding& x = bindings[j];
        if (x.kind == B_NONE || x.kind == B_LABEL || text(x.word, "_")) return;
        const bool local = x.kind == B_LOCAL;
        const u32 whole = local ? whole_pattern(j) : NONE, p = local ? up(whole) : up(j);
        if (p == NONE || (local && kind(j) != P_IDENT)) return;
        for (u32 b = binding_head[binding_bucket(x.item, x.name)]; b != NONE; b = binding_next[b]) {
            const Binding& y = bindings[b];
            if (b == j || y.name != x.name || y.item != x.item || y.word >= x.word || w[y.word].mark != w[x.word].mark) continue;
            if (!local) {
                const bool lifetime = x.kind == B_LIFETIME;
                if (kind(j) == N_GENERIC && kind(b) == N_GENERIC && y.kind != B_LOCAL && y.kind != B_LABEL && lifetime == (y.kind == B_LIFETIME) && up(b) == p && generics_of(x.word) == generics_of(y.word)) { report(403, j); return; }
                continue;
            }
            if (y.kind != B_LOCAL || kind(b) != P_IDENT) continue;
            const u32 other = whole_pattern(b);
            if (other == whole) { if (!sides(j, b)) { report(kind(p) == N_PARAM ? 415 : 416, j); return; } }
            else if (kind(p) == N_PARAM && up(other) != NONE && kind(up(other)) == N_PARAM && up(up(other)) == up(p)) { report(415, j); return; }
        }
        // Those of a method and those of its impl or trait
        if (x.kind != B_TYPE && x.kind != B_CONST) return;
        const u32 out = kind(p) == N_ITEM ? outer(p) : NONE;
        if (out == NONE || kind(j) != N_GENERIC) return;
        for (u32 b = binding_head[binding_bucket(out, x.name)]; b != NONE; b = binding_next[b]) {
            const Binding& y = bindings[b];
            if (kind(b) == N_GENERIC && y.name == x.name && y.item == out && up(b) == out && (y.kind == B_TYPE || y.kind == B_CONST) && w[y.word].mark == w[x.word].mark) { report(403, j); return; }
        }
    }
    // A parameter of a type that is in none of its fields. One in a bound of another can be in the associated types of that one.
    LX_NOINLINE void unused(u32 j) {
        const u32 p = up(j);
        if (p == NONE || kind(p) != N_ITEM || !(bindings[j].kind == B_TYPE || bindings[j].kind == B_LIFETIME)) return;
        const u32 i = item_kind(p);
        if (i != I_STRUCT && i != I_ENUM && i != I_UNION) return;
        if (at(generics_of(bindings[j].word) - 1) == K_FOR) return;
        for (u32 k = from(p); k < to(p); k++) if (at(k) == '!' || at(k) == K_SELF_TYPE || (k != bindings[j].word && (Parser::path_name(at(k)) || (at(k) & 0xFF) == T_LIFETIME || (at(k) & 0xFF) == T_RAW_LIFETIME) && hash(k) == bindings[j].name && (at(k + 1) != ':' || path_sep(k + 1)))) return;
        report(392, j);
    }

    // --- names that stand for nothing ---
    // Names with other letters can be written in several ways.
    LX bool ascii(u32 i) const { for (u32 k = w[i].start; k < w[i].end; k++) if (s[k] >= 128) return false; return true; }
    // Whether a `macro` wrote word i. Its names count from where it is, which is not known here.
    LX bool from_macro(u32 i) const {
        for (u32 m = w[i].mark; m; m = marks[m].old) {
            u32 k = marks[m].rules;
            while (k && s[k - 1] <= ' ') k--;
            while (k && (s[k - 1] >= 128 || s[k - 1] == '_' || s[k - 1] == '#' || (s[k - 1] >= '0' && s[k - 1] <= '9') || ((s[k - 1] | 32) >= 'a' && (s[k - 1] | 32) <= 'z'))) k--;
            while (k && s[k - 1] <= ' ') k--;
            if (!k || s[k - 1] != '!') return true;
        }
        return false;
    }
    LX bool private_(u32 place, u32 i, u32 space) const { return place != NONE && direct(place, hash(i), space, NONE).res != NONE; }
    // Whether a `pub use` of something private makes this name. That one has the error, if there is one.
    LX bool reexported(u32 place, u32 i, u32 space) const {
        if (place == NONE) return false;
        const u64 h = hash(i);
        for (u32 e = t.head[bucket(place, h, t.buckets)]; e != NONE; e = t.next[e]) {
            const Entry& x = t.entries[e];
            if (x.name == h && x.module == place && x.kind == E_IMPORT && x.vis == PUBLIC && known[e].res[space] != NONE && known[e].vis[space] != PUBLIC) return true;
        }
        return false;
    }
    LX_NOINLINE void unresolved(u32 j) {
        const u32 k = kind(j);
        const Answer a = answers[j];
        if (k == N_LIFETIME) { if (a.kind == A_NONE && !text(from(j), "'_") && !text(from(j), "'r#static") && ascii(from(j))) report(261, j); return; }
        if (a.kind != A_NONE) {
            // Names of something else
            if (k == N_BOUND && !a.rest && (a.kind == A_PARAM || a.kind == A_SELF || (a.kind == A_THING && kind_of(a.value) != INFO_TRAIT && kind_of(a.value) != INFO_OTHER))) report(404, j); // those can be aliases of traits
            return;
        }
        u32 p[32], count = 0, start = P_ANYWHERE, i = from(j);
        bool too_long = false;
        while (invisible(at(i))) i++;
        if (at(i) == '<') return;
        names(i, p, count, start, too_long);
        if (!count || too_long || failed_import(around.scope_at(p[0]), p[0])) return;
        for (u32 q = 0; q < count; q++) if (!ascii(p[q]) || from_macro(p[q])) return;
        if (k == N_BOUND && from(j) && text(word_before(j), "async")) return; // a module `async` of the edition 2015
        const bool value = k == E_PATH || k == P_PATH || k == P_TUPLE_STRUCT;
        const u32 space = value ? S_VALUE : S_TYPE, other = value ? S_TYPE : S_VALUE;
        const u32 nothing = k == N_BOUND ? 405 : k == E_STRUCT || k == P_STRUCT ? 422 : k == P_PATH || k == P_TUPLE_STRUCT ? 531 : 425;
        const u32 wrong = k == N_BOUND ? 404 : k == E_STRUCT || k == P_STRUCT ? 574 : k == P_PATH || k == P_TUPLE_STRUCT ? 532 : value ? 423 : 573;
        u32 place = NONE;
        if (count > 1) {
            const Answer m = Bodies::path(p, count - 1, start, j, S_TYPE);
            if (m.kind == A_NONE || at(p[count - 1]) == K_SELF || at(p[count - 1]) == K_SUPER || at(p[count - 1]) == K_CRATE) {
                for (u32 q = 1; q + 1 < count; q++) {
                    const Answer x = Bodies::path(p, q, start, j, S_TYPE);
                    if (x.kind == A_THING && !x.rest && private_(module(x.value), p[q], S_TYPE) && Bodies::path(p, q + 1, start, j, S_TYPE).kind == A_NONE) { report(603, j); return; }
                }
                report(433, j);
                return;
            }
            if (m.kind != A_THING || m.rest) return;
            place = module(m.value);
            if (reexported(place, p[count - 1], space)) return;
            if (private_(place, p[count - 1], space)) { report(603, j); return; }
        }
        report(Bodies::path(p, count, start, j, other).kind != A_NONE ? wrong : nothing, j);
    }

    LX_NOINLINE void check(u32 j) {
        n = 0; left = false;
        const u32 k = kind(j);
        if (k == E_PATH || k == P_PATH || k == P_TUPLE_STRUCT || k == Y_PATH || k == N_BOUND || k == E_STRUCT || k == P_STRUCT || k == N_LIFETIME) unresolved(j);
        if (k == Y_PATH || k == N_BOUND) { arguments_of(j); return; }
        if (k == P_IDENT || k == N_GENERIC) twice(j);
        if (k == N_GENERIC) unused(j);
        if (k == N_VARIANT) { fields_of(j); return; }
        if (k != N_ITEM || which[j] == NONE) return;
        const u32 i = item_kind(j);
        if (has_fields(i)) fields_of(j);
        if (i != I_IMPL) return;
        u32 type, trait;
        impl_parts(j, type, trait);
        params_of_impl(j);
        if (trait != NONE) {
            if (bound_trait(trait) == NONE) return;
            owner_of_impl(j, bound_trait(trait));
            if (at(word_before(trait)) == '!') return;
        } else owner_of_impl(j, NONE);
        items_of_impl(j, trait == NONE ? NONE : bound_trait(trait));
    }
};

// Two impls that could be for the same type: of one trait, or without a trait and with functions of the same name.
// The solver says when they cannot, so what it does not know is not an error.
struct Overlaps : Solver {
    Flatten* f; const Members* m; u32 first_impl, impl_count, member_count;
    u32 code, node; // what was found. code: or 0
    bool word; // whether node is a word

    // The attributes of an item have this word in them.
    LX bool marked(u32 item, const char* name) const {
        for (u32 i = f->around.items[item].start; i > 2;) {
            const u32 c = f->at(i - 1);
            if (c == W_DOC || c == G_ITEM) { i--; continue; }
            const u32 open = c == ']' ? f->w[i - 1].partner : NONE;
            if (open == NONE || !open || f->at(open - 1) != '#') return false;
            for (u32 k = open + 1; k < i - 1; k++) if (f->text(k, name)) return true;
            i = open - 1;
        }
        return false;
    }
    // With specialization some impls can overlap.
    LX static bool has_feature(const Flatten& f) {
        for (u32 k = f.shift; k + 2 < f.n; k++) {
            if (f.at(k) == W_DOC || invisible(f.at(k))) continue;
            if (f.at(k) != '#' || f.at(k + 1) != '!' || f.w[k + 2].partner == NONE) return false;
            const u32 end = f.w[k + 2].partner;
            for (k += 3; k < end; k++) if (f.text(k, "specialization") || f.text(k, "min_specialization") || f.text(k, "with_negative_coherence") || f.text(k, "generic_const_exprs")) return true;
        }
        return false;
    }
    // Functions and objects can be about any lifetime, or about one. Those are different types, and lifetimes are not known here.
    LX bool has_binder(u32 at) const {
        if (at == NONE) return false;
        for (u32 left = 1; left; left--, at++) {
            const Part& p = w.parts[at];
            if ((p.kind == TY_FN && p.count > 1) || p.kind == TY_DYN) return true;
            left += p.count;
        }
        return false;
    }
    LX bool possible() { return run() != R_NO && !over && !unsure; }
    LX_NOINLINE bool both(const Impl& x, const Impl& y) {
        u32 p, q;
        start(w, r); coherence = true;
        const u32 a_ = impl_header(x, p), b_ = impl_header(y, q);
        if (!unify(a_, b_) || over || unsure) return false;
        require(w.facts[x.fact], p, a_, x.bound == NONE);
        require(w.facts[y.fact], q, b_, y.bound == NONE);
        supertraits(0);
        return possible();
    }
    LX u32 impl_of(const Member& x) const { return f->outer(f->node_of_thing(x.thing)); }
    LX_NOINLINE bool both(const Member& x, const Member& y) {
        u32 p[2], self[2];
        const Member* z[2] = {&x, &y};
        start(w, r); coherence = true;
        for (u32 i = 0; i < 2; i++) {
            const Fact& c = w.facts[f->fact_of(impl_of(*z[i]))];
            p[i] = slice(c.params);
            for (u32 k = 0; k < c.params; k++) { const u32 v = fresh(); a[p[i] + k] = v; }
            u32 at = z[i]->self;
            self[i] = read(at, p[i]);
        }
        if (!unify(self[0], self[1]) || over || unsure) return false;
        for (u32 i = 0; i < 2; i++) require(w.facts[f->fact_of(impl_of(*z[i]))], p[i], NONE, false);
        supertraits(0);
        return possible();
    }
    LX u32 jobs() const { return impl_count - first_impl + member_count + f->t.count; }
    LX_NOINLINE void job(const World& world, Room* room, u32 j) {
        code = 0; word = false;
        w = world; r = room;
        if (j < impl_count - first_impl) { trait_impl(first_impl + j); return; }
        j -= impl_count - first_impl;
        if (j < member_count) member(j); else import(j - member_count);
    }
    // An import that stands for nothing in any space
    LX_NOINLINE void import(u32 e) {
        const Entry& x = f->t.entries[e];
        const Meaning& y = f->known[e];
        if (!(x.kind == E_IMPORT || x.kind == E_MODULE_ITSELF || x.kind == E_GLOB) || x.a == NONE || y.res[0] != NONE || y.res[1] != NONE || y.res[2] != NONE) return;
        code = 432; node = x.a; word = true;
        // Its path, backwards, also in a::{b, c}
        u32 path[32], count = 0;
        for (u32 k = x.a; count < 32;) {
            path[count++] = k;
            while (k && invisible(f->at(k - 1))) k--;
            if (k >= 3 && f->path_sep(k - 2)) { if (!Parser::path_name(f->at(k - 3))) break; k -= 3; continue; }
            u32 b = k - 1;
            while (b && (f->at(b) == ',' || f->at(b) == '*' || f->at(b) == ':' || f->at(b) == K_AS || Parser::path_name(f->at(b)) || f->at(b) == K_UNDERSCORE || f->at(b) == '}' || invisible(f->at(b)))) b = f->at(b) == '}' && f->w[b].partner != NONE && f->w[b].partner ? f->w[b].partner - 1 : b - 1;
            if (f->at(b) != '{' || b < 3 || !f->path_sep(b - 2) || !Parser::path_name(f->at(b - 3))) break;
            k = b - 3;
        }
        if (count == 32) return;
        u32 place = NONE;
        for (u32 n = 1; n <= count; n++) {
            const Meaning z = f->follow(path + count - n, n, x.module, x.b, PUBLIC, n == count, S_TYPE, e);
            if (n < count && z.res[S_TYPE] != NONE) { place = f->module(z.res[S_TYPE]); if (place == NONE) return; continue; }
            const u32 i = path[count - n];
            if (n == 1 && f->failed_import(x.module, i, e)) { code = 0; return; }
            for (u32 space = 0; space < SPACES && place != NONE; space++) if ((n == count || space == S_TYPE) && f->direct(place, f->hash(i), space, NONE).res != NONE) { code = 603; node = i; }
            return;
        }
    }
    // Whether a condition of a local impl is about all lifetimes, which are not known here
    LX bool about_lifetimes(u32 fact) const {
        if (fact < f->t.foreign) return false;
        const u32 j = f->l.node_of[fact - f->t.foreign];
        for (u32 k = f->from(j); k < f->to(j) && f->at(k) != '{'; k++) if (f->at(k) == K_FOR && f->at(k + 1) == '<') return true;
        return false;
    }
    LX_NOINLINE void trait_impl(u32 i) {
        const Impl x = w.impls[i];
        if (x.trait == NONE || has_binder(x.bound) || (x.trait < f->t.foreign && !x.key)) return; // the last one is E0210
        const u32 number = x.fact - f->t.foreign;
        for (u32 k = w.trait_head[impl_bucket(x.trait, 0, w.buckets)]; k != NONE; k = w.trait_next[k]) {
            const Impl& y = w.impls[k];
            if (k == i || y.trait != x.trait || (x.key && y.key && x.key != y.key) || (x.negative && y.negative)) continue;
            // The later one has the error.
            if (y.fact >= f->t.foreign && (y.fact > x.fact || (y.fact == x.fact && k > i))) continue;
            if ((y.negative && y.fact < f->t.foreign) || has_binder(y.bound) || about_lifetimes(x.fact) || about_lifetimes(y.fact) || !both(x, y)) continue;
            const u32 trait = x.trait >= f->t.foreign ? f->node_of_thing(x.trait) : NONE;
            if ((trait != NONE && marked(f->which[trait], "marker")) || has_feature(*f)) return;
            code = x.negative != y.negative ? 751 : 119; node = f->l.node_of[number];
            return;
        }
    }
    LX_NOINLINE void member(u32 i) {
        const Member& x = m->list[i];
        if (x.thing < f->t.foreign || x.of != NONE || has_binder(x.self)) return;
        const u32 in = impl_of(x), here = f->node_of_thing(x.thing);
        for (u32 k = m->head[bucket(0, x.name, m->buckets)]; k != NONE; k = m->next[k]) {
            const Member& y = m->list[k];
            if (k == i || y.name != x.name || y.of != NONE || y.thing < f->t.foreign || (x.key && y.key && x.key != y.key)) continue;
            // The first one has the error.
            const u32 name = f->around.items[f->which[here]].name, other = f->around.items[f->which[f->node_of_thing(y.thing)]].name;
            if (impl_of(y) == in || f->w[name].mark != f->w[other].mark || f->from(f->node_of_thing(y.thing)) < f->from(here) || has_binder(y.self) || f->text(name, "_") || !both(x, y)) continue;
            code = 592; node = here;
            return;
        }
    }
};
