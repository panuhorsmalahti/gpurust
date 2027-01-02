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

    LX_NOINLINE void check(u32 j) {
        n = 0; left = false;
        const u32 k = kind(j);
        if (k == Y_PATH || k == N_BOUND) { arguments_of(j); return; }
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
