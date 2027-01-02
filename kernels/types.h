// The types in signatures: of fields, functions, constants, aliases, impls and the bounds of parameters, without lifetimes.
// Every node of the syntax tree makes its own terms and does not wait for others. So a term can name what other nodes make, and
// replacing parameters (`TY_WITH`) is a term of its own. After that, each signature is written out without these by its own thread.
#pragma once
#include "bodies.h"

enum TermKind : u32 {
    TY_NONE,                       // not known here
    TY_THING,                      // value: as in resolve.h. Structs, enums, unions, primitive types. args: what its parameters are
    TY_PARAM,                      // value: its number in the item, after those of the impl or trait around it. `Self` of traits is 0.
    TY_REF, TY_REF_MUT, TY_POINTER, TY_POINTER_MUT, TY_SLICE, TY_ARRAY, TY_TUPLE, TY_NEVER,
    TY_FN,                         // value: F_ below. args: parameters, and then the result
    TY_DYN,                        // args: TY_BOUND and TY_BINDING
    TY_BOUND,                      // value: the trait. args: `Self` and the parameters of the trait
    TY_BINDING,                    // value: the associated type. args: what it is
    TY_OPAQUE,                     // impl Trait as a result. value: a thing of its own. args: all parameters of the item, and then for `async fn` what it returns
    TY_INFER,
    TY_VALUE, TY_LITERAL, TY_MINUS, // constants: a small number, the word of another literal, a negative one
    TY_CONST,                      // that has to be evaluated
    TY_PROJECTION,                 // value: the associated type. args: TY_BOUND, and the parameters of its own
    TY_IMPL,                       // args: the type, and the trait
    TY_VARIADIC,
    TY_CONDITION,                  // what a bound says. value: 1 for ?Trait, 4 if everything with this trait fulfills it as well. args: TY_BOUND, and TY_EQUAL for its associated types
    TY_EQUAL,                      // args: TY_PROJECTION, and what it is
    TY_PATTERN,                    // a type that leaves out some values. value: a hash of which. args: the type. Only in other crates
    // Not in the results:
    TY_SAME,                       // args: what it is
    TY_WITH,                       // args: a term, and one whose args are its parameters
};
enum { F_UNSAFE = 1, F_VARIADIC = 2, F_ABI = 4 /* times a hash of its name, or 0 for Rust */ };
#define NO_VALUE 2u // of TY_NONE: an associated type of a trait
struct Term { u32 kind, value, first, count; };
// Of a thing of another crate. params: where its defaults are, a term or NONE each. body: for aliases. parent: the trait of an associated type.
// supers: the traits that a trait needs, as TY_BOUND, and TY_BINDING for their associated types
enum InfoKind : u32 { INFO_TYPE, INFO_ALIAS, INFO_TRAIT, INFO_ASSOCIATED, INFO_OTHER, INFO_CONST /* body: its value */, INFO_SIZE_OF };
struct Info { u32 kind, params, param_count, body, parent, supers, super_count; };
struct Part { u32 kind, value, count; };

#define MAX_ARGS 64u
#define MAX_SUPERS 16u

// What the lists below are made of, one for each node
struct TypeLists {
    const u32 *rank, *param_at;      // how many parameters for types and constants are before each node, and their nodes
    const u32 *made_head, *made_next; // for functions: the `impl Trait` of their parameters, which are parameters as well
    const u32 *bound_head, *bound_next; // for parameters, traits, and impls: N_BOUND that are about them
    const u32* node_of;              // of items
    const u32* param_node;           // of the words of parameters
    const Info* info; const u32 *defaults, *supers;
    u32 first_node, first_extra;     // numbers of terms. Those before are of other crates.
};

struct Types : Bodies {
    const Answer* answers;
    TypeLists l;
    // Without them, this only counts.
    Term* terms; u32* args;
    const Term* foreign_terms;
    u32 made, used, next_term, next_arg;
    u32 self_node;

    // --- making terms ---
    LX void put(u32 at_term, u32 kind, u32 value, const u32* a, u32 count) {
        if (terms) { terms[at_term] = {kind, value, next_arg + used, count}; for (u32 k = 0; k < count; k++) args[next_arg + used + k] = a[k]; }
        used += count;
    }
    LX u32 make(u32 kind, u32 value, const u32* a, u32 count) { const u32 t = next_term + made++; put(t, kind, value, a, count); return t; }
    LX u32 make(u32 kind, u32 value = 0) { return make(kind, value, nullptr, 0); }
    LX u32 make(u32 kind, u32 value, u32 a) { return make(kind, value, &a, 1); }
    LX u32 with(u32 body, u32 params) { const u32 a[2] = {body, params}; return make(TY_WITH, 0, a, 2); }
    LX u32 term(u32 j) const { return l.first_node + j; }
    LX void main(u32 kind, u32 value = 0) { put(term(self_node), kind, value, nullptr, 0); }
    LX void main(u32 kind, u32 value, u32 a) { put(term(self_node), kind, value, &a, 1); }
    LX void main(u32 kind, u32 value, const u32* a, u32 count) { put(term(self_node), kind, value, a, count); }
    LX void same(u32 t) { main(TY_SAME, 0, t); }

    // --- the tree ---
    LX u32 first(u32 j) const { return nodes[j].first; }
    LX u32 group_end(u32 g) const { return g + 1 < group_count ? groups[g + 1] : node_count; }
    // Nodes from lo to hi that are not inside of each other, in the order of the source
    LX u32 list(u32 lo, u32 hi, u32* out) {
        u32 count = 0;
        for (u32 c = hi; c > lo; c = before(c - 1) + 1) count++;
        if (count > MAX_ARGS) { left = true; return 0; }
        u32 k = count;
        for (u32 c = hi; c > lo; c = before(c - 1) + 1) out[--k] = c - 1;
        return count;
    }
    LX u32 children(u32 j, u32* out) { return kind(j) == N_GROUP ? list(groups[first(j)], group_end(first(j)), out) : list(first(j), j, out); }
    // For brackets, what they are
    LX u32 peel(u32 j) const { while (kind(j) == N_GROUP) { const u32 g = first(j), end = group_end(g); if (end == groups[g]) return NONE; j = end - 1; } return j; }
    LX u32 item_around(u32 j) const { u32 p = parent[j]; while (p != NONE && kind(p) != N_ITEM) p = parent[p]; return p; }
    LX u32 above(u32 j) const { u32 p = parent[j]; while (p != NONE && kind(p) == N_GROUP) p = parent[p]; return p; }
    LX u32 word_before(u32 j) const { u32 k = from(j) - 1; while (invisible(at(k)) && !closes(at(k))) k--; return k; }
    LX bool after_arrow(u32 j) const { const u32 k = word_before(j); return at(k) == '>' && at(k - 1) == '-' && w[k - 1].end == w[k].start; }
    LX static bool is_type(u32 k) { return (k >= Y_SLICE && k <= Y_VARIADIC) || k == N_GROUP; }

    // --- items and parameters ---
    LX u32 item_kind(u32 j) const { return j == NONE || kind(j) != N_ITEM || which[j] == NONE ? (u32)I_NONE : around.items[which[j]].kind; }
    LX bool is_trait(u32 j) const { const u32 k = item_kind(j); return k == I_TRAIT || k == I_TRAIT_ALIAS; }
    // The impl or trait directly around an item
    LX u32 outer(u32 j) const { const u32 p = owner[j], k = item_kind(p); return k == I_IMPL || k == I_TRAIT ? p : NONE; }
    LX bool is_param(u32 j) const {
        if (kind(j) != N_GENERIC || at(from(j)) == T_LIFETIME || parent[j] == NONE || kind(parent[j]) != N_ITEM) return false;
        return at(generics_of(from(j)) - 1) != K_FOR;
    }
    LX u32 own_params(u32 item) const { return l.rank[item] - l.rank[first(item)]; }
    LX u32 params_before(u32 item) const {
        if (is_trait(item)) return 1;
        const u32 p = outer(item);
        return p == NONE ? 0 : (is_trait(p)) + own_params(p);
    }
    LX u32 param_number(u32 j) const { const u32 item = parent[j]; return params_before(item) + l.rank[j] - l.rank[first(item)]; }
    // The function for which this `impl Trait` is a parameter, or NONE
    LX u32 made_for(u32 j) const {
        if (kind(j) != Y_IMPL) return NONE;
        u32 c = j, p = parent[j];
        bool in_param = false;
        for (; p != NONE && kind(p) != N_ITEM; c = p, p = parent[p]) { if (kind(p) != N_GROUP) in_param = kind(p) == N_PARAM; }
        return p != NONE && in_param && item_kind(p) == I_FN ? p : NONE;
    }
    LX u32 made_number(u32 j, u32 item) const {
        u32 k = params_before(item) + own_params(item);
        for (u32 x = l.made_head[item]; x != NONE; x = l.made_next[x]) k += to(x) < to(j); // those inside of others come first
        return k;
    }
    // The type and the trait of an impl, where the trait can be NONE
    LX void impl_parts(u32 item, u32& type, u32& trait) const {
        type = trait = NONE;
        u32 a = NONE, b = NONE; // the first two after the parameters
        for (u32 c = item; c > first(item); c = before(c - 1) + 1) if (kind(c - 1) != N_GENERIC) { b = a; a = c - 1; }
        if (a == NONE) return;
        if (kind(a) == N_BOUND || (kind(a) == N_GROUP && nodes[a].end == IN_TRAIT)) { trait = peel(a); type = b; }
        else type = a;
    }
    // What a bound is about: a parameter, a trait or other item, an `impl Trait` or an object, or a type
    LX u32 subject(u32 j) const {
        u32 c = j, p = parent[j];
        while (p != NONE && kind(p) == N_GROUP && nodes[p].end != IN_TRAIT) { c = p; p = parent[p]; }
        if (p != NONE && kind(p) == N_GROUP) { c = p; p = parent[p]; }
        if (p == NONE || kind(p) != N_ITEM) return p;
        if (item_kind(p) == I_IMPL) { u32 type, trait; impl_parts(p, type, trait); if (trait == peel(c)) return type; }
        // where T: ..
        for (u32 x = c; x > first(p); x = before(x - 1) + 1) {
            const u32 s = x - 1;
            if (s != c && is_type(kind(s)) && at(to(s)) == ':' && !path_sep(to(s))) return s;
        }
        return p;
    }
    // What a bound has to be listed for, so that T::Name finds it
    LX u32 bound_key(u32 j) const {
        if (kind(j) != N_BOUND) return NONE;
        const u32 p = above(j);
        if (item_kind(p) == I_IMPL) { u32 type, trait; impl_parts(p, type, trait); if (trait == j) return NONE; } // this is not a condition
        const u32 s = subject(j);
        if (s == NONE) return NONE;
        if (kind(s) == N_GENERIC) return is_param(s) ? s : NONE;
        if (kind(s) == N_ITEM) return is_trait(s) ? s : NONE;
        const u32 t = is_type(kind(s)) ? peel(s) : NONE;
        return t == NONE || kind(t) != Y_PATH ? NONE : key_of(t);
    }
    // The parameter or trait that a path is about
    LX u32 key_of(u32 j) const {
        const Answer a = answers[j];
        if (a.rest) return NONE;
        if (a.kind == A_PARAM) return l.param_node[a.value];
        if (a.kind == A_SELF) return l.node_of[a.value];
        return NONE;
    }

    // --- things ---
    LX u32 node_of_thing(u32 thing) const {
        if (thing < t.foreign || ((thing - t.foreign) & 1)) return NONE;
        const u32 word = (thing - t.foreign) / 2, k = around.last_at(word);
        return k == NONE || around.items[k].name != word ? NONE : l.node_of[k];
    }
    LX u32 thing_of_item(u32 j) const { return t.foreign + 2 * around.items[which[j]].name; }
    LX u32 kind_of(u32 thing) const {
        if (thing < t.foreign) return l.info[thing].kind;
        const u32 j = node_of_thing(thing), k = item_kind(j);
        if (is_trait(j)) return INFO_TRAIT;
        if (k == I_TYPE) return outer(j) != NONE ? INFO_ASSOCIATED : owner[j] != NONE && item_kind(owner[j]) == I_FOREIGN_MOD ? INFO_TYPE : INFO_ALIAS;
        return k == I_STRUCT || k == I_ENUM || k == I_UNION ? INFO_TYPE : INFO_OTHER;
    }
    LX u32 param_count(u32 thing) const {
        if (thing < t.foreign) return l.info[thing].param_count;
        const u32 j = node_of_thing(thing);
        return j == NONE ? 0 : own_params(j) + (is_trait(j));
    }
    LX u32 body_of(u32 thing) const { const u32 j = thing < t.foreign ? NONE : node_of_thing(thing); return thing < t.foreign ? l.info[thing].body : j == NONE ? NONE : term(j); }
    LX u32 trait_of(u32 thing) const { if (thing < t.foreign) return l.info[thing].parent; const u32 p = outer(node_of_thing(thing)); return is_trait(p) ? thing_of_item(p) : NONE; }
    // The term for what a parameter is if it is not written, or NONE
    LX u32 default_of(u32 thing, u32 number) const {
        if (thing < t.foreign) return l.defaults[l.info[thing].params + number];
        const u32 j = node_of_thing(thing);
        if (is_trait(j) && !number--) return NONE;
        const u32 p = l.param_at[l.rank[first(j)] + number];
        for (u32 c = p; c > first(p); c = before(c - 1) + 1) if (at(word_before(c - 1)) == '=') return term(c - 1);
        return NONE;
    }

    // --- paths ---
    struct Segment { u32 word, open; }; // open: the < or ( of its arguments, or NONE
    LX u32 segments(u32 k, Segment* p, u32& count) {
        u32 none;
        while (invisible(at(k))) k++;
        if (path_sep(k)) k += 2;
        for (;;) {
            while (invisible(at(k))) k++;
            if (!Parser::path_name(at(k))) return k;
            if (count == 32) { left = true; return k; }
            p[count++] = {k++, NONE};
            while (invisible(at(k))) k++;
            if (path_sep(k) && (at(k + 2) == '<' || at(k + 2) == '(')) k += 2;
            if (at(k) == '<') { p[count - 1].open = k; k = skip_angles(k, none); }
            else if (at(k) == '(' && w[k].partner != NONE) { p[count - 1].open = k; k = w[k].partner + 1; }
            while (invisible(at(k))) k++;
            if (!path_sep(k)) return k;
            k += 2;
        }
    }
    // The nodes of the arguments at `open` in node j
    LX u32 arguments(u32 j, u32 open, u32* out) {
        u32 lo = first(j), hi = j, none;
        // The path can come from a macro.
        for (bool again = true; again;) {
            again = false;
            for (u32 c = hi; c > lo; c = before(c - 1) + 1) {
                const u32 x = c - 1;
                if (kind(x) != N_GROUP || nodes[x].end != IN_MADE_PATH || open <= from(x) || open >= to(x)) continue;
                lo = groups[first(x)]; hi = group_end(first(x)); again = true;
                break;
            }
        }
        u32 count = 0;
        const u32 end = at(open) == '<' ? skip_angles(open, none) : NONE;
        for (u32 pass = 0; pass < 2; pass++) {
            u32 k = count;
            for (u32 c = hi; c > lo; c = before(c - 1) + 1) {
                const u32 x = c - 1, i = from(x);
                if (end != NONE ? i <= open || i >= end : i != open) continue;
                if (pass) out[--k] = x; else count++;
            }
            if (count > MAX_ARGS) { left = true; return 0; }
        }
        if (end == NONE) return count;
        // Not those of Name in `Name<A> = B`, and for<'a>
        u32 direct = 0, depth = 0, k = open + 1;
        for (u32 x = 0; x < count; x++) {
            for (; k < from(out[x]); k = after(k)) { if (at(k) == '<') depth++; else if (angle_ends(k)) depth--; }
            if (!depth) out[direct++] = out[x];
        }
        return direct;
    }
    // Appends what the parameters of a thing are. own: the term that gets them
    LX void fill(u32 j, u32 open, u32 thing, u32 self_term, u32 own, u32* out, u32& count) {
        u32 x[MAX_ARGS];
        const u32 need = param_count(thing), start = count;
        if (need > MAX_ARGS - count) { left = true; return; }
        if (kind_of(thing) == INFO_TRAIT) out[count++] = self_term;
        const u32 found = open == NONE ? 0 : arguments(j, open, x);
        if (found && at(open) == '(') { // Fn(A, B) -> C
            u32 types[MAX_ARGS];
            const u32 params = children(x[0], types);
            for (u32 k = 0; k < params; k++) types[k] = term(types[k]);
            if (count - start < need) out[count++] = make(TY_TUPLE, 0, types, params);
        } else for (u32 k = 0; k < found; k++) {
            if (kind(x[k]) == N_LIFETIME || kind(x[k]) == N_BOUND || at(word_before(x[k])) == '=') continue;
            if (count - start < need) out[count++] = term(x[k]);
        }
        while (count - start < need) { const u32 d = default_of(thing, count - start); out[count++] = d == NONE ? make(TY_INFER) : with(d, own); }
    }
    LX u32 self_term(u32 item) {
        const u32 k = item_kind(item);
        if (k == I_IMPL) { u32 type, trait; impl_parts(item, type, trait); return type == NONE ? make(TY_NONE) : term(type); }
        if (is_trait(item)) return make(TY_PARAM, 0);
        return item == NONE ? make(TY_NONE) : term(item);
    }

    // --- associated types ---
    // Looks for the associated type with this name in the traits that are known for a parameter or trait, or in `start`, and those
    // that they need. user: the node that asks. Bounds in a `where` of one method do not count for others. Returns it, and in chain the bounds on the way to its trait, as terms.
    struct Level { u32 node, foreign, end; }; // the next bound: a node, or one of a list
    LX bool counts(u32 b, u32 user) const {
        for (u32 i = owner[user]; i != NONE; i = owner[i]) if (i == owner[b]) return true;
        return false;
    }
    // The next bound in a list that the trait itself has, and not one of its methods
    LX u32 of_trait(u32 b, u32 trait) const { while (b != NONE && owner[b] != trait) b = l.bound_next[b]; return b; }
    LX u32 bound_trait(u32 j) const { return answers[j].kind == A_THING && !answers[j].rest ? answers[j].value : NONE; }
    LX u32 associated(u32 trait, u64 name) const {
        const u32 m = module(trait);
        if (m == NONE) return NONE;
        const u32 res = direct(m, name, S_TYPE, NONE).res;
        return res != NONE && kind_of(res) == INFO_ASSOCIATED ? res : NONE;
    }
    LX Level supers(u32 trait) const {
        if (trait < t.foreign) { const Info& x = l.info[trait]; return {NONE, x.supers, x.supers + x.super_count}; }
        const u32 j = node_of_thing(trait);
        return {j == NONE ? NONE : of_trait(l.bound_head[j], j), 0, 0};
    }
    LX u32 search(u32 trait, u32 start, u32 bounds, u32 user, u64 name, u32* chain, u32& depth) {
        Level stack[MAX_SUPERS];
        u32 seen[64], known = 0;
        depth = 0;
        if (trait != NONE) {
            chain[0] = start; depth = 1;
            const u32 a = associated(trait, name);
            if (a != NONE) return a;
            seen[known++] = trait;
        }
        const u32 base = depth;
        stack[depth] = trait != NONE && bounds == NONE ? supers(trait) : Level{bounds, 0, 0};
        for (;;) {
            Level& x = stack[depth];
            u32 t_bound, next;
            if (x.node != NONE) {
                const u32 b = x.node;
                x.node = l.bound_next[b];
                if (depth != base || bounds == NONE) x.node = of_trait(x.node, owner[b]);
                else if (!counts(b, user)) continue;
                next = bound_trait(b); t_bound = term(b);
            }
            else if (x.foreign < x.end) { t_bound = l.supers[x.foreign++]; if (foreign_terms[t_bound].kind != TY_BOUND) continue; next = foreign_terms[t_bound].value; }
            else if (depth == base) return NONE;
            else { depth--; continue; }
            if (next == NONE) continue;
            bool again = false;
            for (u32 k = 0; k < known; k++) again |= seen[k] == next;
            if (again) continue;
            if (known == 64) { left = true; return NONE; }
            seen[known++] = next;
            chain[depth++] = t_bound;
            const u32 a = associated(next, name);
            if (a != NONE) return a;
            if (depth == MAX_SUPERS) { left = true; return NONE; }
            stack[depth] = supers(next);
        }
    }
    LX u32 chained(const u32* chain, u32 depth) { u32 x = chain[0]; for (u32 k = 1; k < depth; k++) x = with(chain[k], x); return x; }
    // T::Name or Self::Name, where a says what comes before
    LX void relative(u32 j, const Answer& a, const Segment& name) {
        u32 chain[MAX_SUPERS], depth = 0, found = NONE;
        const u64 h = hash(name.word);
        if (a.kind == A_PARAM) {
            const u32 p = l.param_node[a.value];
            if (p != NONE) found = search(NONE, 0, l.bound_head[p], j, h, chain, depth);
        } else if (a.kind == A_SELF) {
            const u32 item = l.node_of[a.value], k = item_kind(item);
            if (is_trait(item)) found = search(thing_of_item(item), term(item), l.bound_head[item], j, h, chain, depth);
            else if (k == I_IMPL) {
                u32 type, trait;
                impl_parts(item, type, trait);
                if (trait != NONE && bound_trait(trait) != NONE) found = search(bound_trait(trait), term(trait), NONE, NONE, h, chain, depth);
            }
        }
        if (found == NONE) { main(TY_NONE); return; }
        projection(j, found, chained(chain, depth), name.open);
    }
    LX void projection(u32 j, u32 thing, u32 trait, u32 open) {
        u32 out[MAX_ARGS], count = 0;
        out[count++] = trait;
        fill(j, open, thing, NONE, term(j), out, count);
        main(TY_PROJECTION, thing, out, count);
    }
    // drop: how many names at the end are left out
    LX void path(u32 j, u32 drop = 0) {
        Answer a = answers[j];
        Segment p[32];
        u32 count = 0, traits = 0, k = from(j), as = NONE;
        while (invisible(at(k))) k++;
        const bool typed = at(k) == '<';
        u32 qself = NONE;
        if (typed) {
            const u32 end = skip_angles(k, as);
            if (as != NONE) segments(as + 1, p, count);
            traits = count;
            segments(end + 2, p, count);
            for (u32 c = j; c > first(j); c = before(c - 1) + 1) qself = c - 1;
            if (qself != NONE && kind(qself) == N_GROUP && nodes[qself].end == IN_MADE_PATH) { u32 x[MAX_ARGS]; qself = children(qself, x) ? x[0] : NONE; }
        } else segments(k, p, count);
        if (count <= drop || left) { main(TY_NONE); return; }
        count -= drop; a.rest -= drop;
        const Segment& last = p[count - 1];
        if (a.kind == A_TYPE_ONLY && qself != NONE && a.rest == 1) { // <T>::Name
            const u32 q = peel(qself);
            if (q == NONE || kind(q) != Y_PATH || answers[q].rest) { main(TY_NONE); return; }
            relative(j, answers[q], last);
            return;
        }
        if (a.kind == A_PARAM || a.kind == A_SELF) {
            if (a.rest > 1) main(TY_NONE);
            else if (a.rest) relative(j, a, last);
            else if (a.kind == A_SELF) same(self_term(l.node_of[a.value]));
            else if (l.param_node[a.value] == NONE) main(TY_NONE);
            else same(term(l.param_node[a.value]));
            return;
        }
        if (a.kind != A_THING || a.rest) { main(TY_NONE); return; }
        u32 out[MAX_ARGS], n_out = 0;
        switch (kind_of(a.value)) {
        case INFO_TYPE: fill(j, last.open, a.value, NONE, term(j), out, n_out); main(TY_THING, a.value, out, n_out); return;
        case INFO_ALIAS: {
            // This term has the parameters, and the other one is what it stands for.
            if (body_of(a.value) == NONE) { main(TY_NONE); return; }
            const u32 holder = next_term + made++;
            fill(j, last.open, a.value, NONE, holder, out, n_out);
            put(holder, TY_THING, a.value, out, n_out);
            const u32 both[2] = {body_of(a.value), holder};
            main(TY_WITH, 0, both, 2);
            return;
        }
        case INFO_TRAIT: if (last.open != NONE && at(last.open) == '(') { main(TY_NONE); return; } same(make(TY_DYN, 0, bound(j, a.value, last.open, make(TY_INFER)))); return; // without `dyn`
        case INFO_ASSOCIATED: {
            const u32 trait = trait_of(a.value);
            if (!traits || qself == NONE || trait == NONE) { main(TY_NONE); return; }
            projection(j, a.value, bound(j, trait, p[traits - 1].open, term(qself)), last.open);
            return;
        }
        }
        i64 v;
        if (constant_of(a.value, v)) number(v); else main(TY_CONST);
    }
    LX u32 bound(u32 j, u32 trait, u32 open, u32 self_term) {
        u32 out[MAX_ARGS], count = 0;
        const u32 t_bound = next_term + made++;
        fill(j, open, trait, self_term, t_bound, out, count);
        put(t_bound, TY_BOUND, trait, out, count);
        return t_bound;
    }
    LX u32 last_open(u32 j) { Segment p[32]; u32 count = 0; segments(from(j), p, count); return count ? p[count - 1].open : NONE; }
    // The name in front of the : before a bound in `Trait<Name: Bound>`
    LX u32 constrained(u32 j) const {
        u32 k = from(j) - 1;
        for (u32 open = 0; k; k--) {
            if (closes(at(k)) && w[k].partner != NONE) { k = w[k].partner; continue; }
            if (angle_ends(k)) open++;
            else if (at(k) == '<') { if (!open--) return NONE; }
            else if (at(k) == ':' && !open) { if (path_sep(k - 1)) k--; else break; }
        }
        for (k--; invisible(at(k)); k--) {}
        return k;
    }
    // The associated type `name` of bound b, as a term
    LX u32 projected(u32 b, u64 h, u32 open) {
        u32 chain[MAX_SUPERS], depth, out[MAX_ARGS], count = 0;
        const u32 found = search(bound_trait(b), term(b), NONE, NONE, h, chain, depth);
        if (found == NONE) return make(TY_NONE);
        out[count++] = chained(chain, depth);
        const u32 own = next_term + made++;
        fill(b, open, found, NONE, own, out, count);
        put(own, TY_PROJECTION, found, out, count);
        return own;
    }
    LX void condition(u32 j, u32 place) {
        u32 out[MAX_ARGS], count = 0, a[MAX_ARGS];
        out[count++] = term(j);
        const u32 open = last_open(j);
        if (open != NONE && at(open) == '(') {
            const u32 result = arrow(j, open);
            const u8 name[] = {'O', 'u', 't', 'p', 'u', 't'};
            const u32 both[2] = {projected(j, name_hash(name, 0, 6), NONE), result == NONE ? make(TY_TUPLE) : term(result)};
            out[count++] = make(TY_EQUAL, 0, both, 2);
        } else if (open != NONE) {
            const u32 found = arguments(j, open, a);
            for (u32 i = 0; i < found; i++) {
                const u32 eq = word_before(a[i]);
                if (at(eq) != '=') continue;
                const u32 name = name_before(eq);
                const u32 both[2] = {projected(j, hash(name), at(name + 1) == '<' ? name + 1 : NONE), term(a[i])};
                if (count < MAX_ARGS) out[count++] = make(TY_EQUAL, 0, both, 2); else left = true;
            }
        }
        u32 k = from(j) - 1;
        while (invisible(at(k))) k--;
        put(place, TY_CONDITION, (at(k) == '?') | (implied(j) ? 4u : 0u), out, count);
    }
    // Whether this is in a bound about `Self` of a trait, as in `trait A: Iterator<Item: Copy>`
    LX bool implied(u32 j) const {
        u32 s = subject(j);
        if (s == NONE || kind(s) != N_BOUND) return false;
        while (s != NONE && kind(s) == N_BOUND) s = subject(s);
        if (s == NONE || kind(s) == N_ITEM) return is_trait(s);
        const u32 p = is_type(kind(s)) ? peel(s) : NONE;
        return p != NONE && kind(p) == Y_PATH && is_trait(key_of(p));
    }
    // The name that the = at word k is for, as in `Name<'a> = T`
    LX u32 name_before(u32 k) const {
        for (k--; invisible(at(k)); k--) {}
        if (!angle_ends(k)) return k;
        for (u32 open = 0; k; k--) { if (angle_ends(k)) open++; else if (at(k) == '<' && !--open) break; }
        return k - 1;
    }
    LX void trait_bound(u32 j) {
        const u32 trait = bound_trait(j), place = next_term + made++; // has_signature needs it to be the first one
        if (trait == NONE) { put(place, TY_NONE, 0, nullptr, 0); main(TY_NONE); return; }
        const u32 s = subject(j), k = s == NONE ? NONE : kind(s);
        condition(j, place);
        u32 self;
        if (k == N_BOUND) {
            const u32 name = constrained(j);
            self = name == NONE || bound_trait(s) == NONE ? make(TY_NONE) : projected(s, hash(name), NONE);
        } else if (k == N_GENERIC || (s != NONE && is_type(k) && !((k == Y_PATH || k == Y_OBJECT) && s == above(j)))) self = term(s);
        else if (k == N_ITEM && is_trait(s)) self = make(TY_PARAM, 0);
        else if (k == N_ITEM && item_kind(s) == I_TYPE && is_trait(outer(s))) { // type Name: Bound
            u32 x[MAX_ARGS];
            const u32 own = own_params(s);
            if (own + 1 > MAX_ARGS) { left = true; return; }
            x[0] = term(outer(s));
            for (u32 i = 0; i < own; i++) x[i + 1] = term(l.param_at[l.rank[first(s)] + i]);
            self = make(TY_PROJECTION, thing_of_item(s), x, own + 1);
        }
        else self = make(TY_INFER);
        u32 out[MAX_ARGS], count = 0;
        fill(j, last_open(j), trait, self, term(j), out, count);
        main(TY_BOUND, trait, out, count);
    }
    // dyn A<B = C> + D
    // The types that the program gives to associated types count before those that the traits give.
    u32 bound_things[MAX_ARGS], bound_count;
    LX bool is_bound(u32 thing) { for (u32 k = 0; k < bound_count; k++) if (bound_things[k] == thing) return true; if (bound_count < MAX_ARGS) bound_things[bound_count++] = thing; return false; }
    LX void object(u32 j) {
        bound_count = 0;
        u32 x[MAX_ARGS], out[MAX_ARGS], n_out = 0;
        const u32 count = children(j, x);
        for (u32 k = 0; k < count; k++) {
            const u32 b = peel(x[k]);
            if (b == NONE || kind(b) != N_BOUND) continue;
            if (n_out < MAX_ARGS) out[n_out++] = term(b);
            if (bound_trait(b) != NONE) bindings_of(b, NONE, out, n_out);
        }
        for (u32 k = 0; k < count; k++) {
            const u32 b = peel(x[k]);
            if (b != NONE && kind(b) == N_BOUND && bound_trait(b) != NONE) inherited(bound_trait(b), term(b), out, n_out);
        }
        main(TY_DYN, 0, out, n_out);
    }
    // The types that bound b gives to associated types. params: the term with the parameters that they can use, or NONE
    LX void bindings_of(u32 b, u32 params, u32* out, u32& n_out) {
        const u32 open = last_open(b), trait = bound_trait(b);
        if (open == NONE) return;
        u32 a[MAX_ARGS], chain[MAX_SUPERS], depth;
        if (at(open) == '(') {
            const u32 result = arrow(b, open);
            const u8 name[] = {'O', 'u', 't', 'p', 'u', 't'};
            add_binding(search(trait, 0, NONE, NONE, name_hash(name, 0, 6), chain, depth), result == NONE ? make(TY_TUPLE) : term(result), params, out, n_out);
            return;
        }
        const u32 found = arguments(b, open, a);
        for (u32 i = 0; i < found; i++) {
            const u32 eq = word_before(a[i]);
            if (at(eq) != '=') continue;
            add_binding(search(trait, 0, NONE, NONE, hash(name_before(eq)), chain, depth), term(a[i]), params, out, n_out);
        }
    }
    LX void add_binding(u32 thing, u32 type, u32 params, u32* out, u32& n_out) {
        if (n_out == MAX_ARGS) { left = true; return; }
        if (thing == NONE) { out[n_out++] = make(TY_NONE); return; } // such as a constant
        if (is_bound(thing)) return;
        if (params != NONE) type = with(type, params);
        out[n_out++] = make(TY_BINDING, thing, type);
    }
    // The same for the traits that this one needs
    LX void inherited(u32 trait, u32 start, u32* out, u32& n_out) {
        Level stack[MAX_SUPERS];
        u32 params[MAX_SUPERS], seen[64], known = 1, depth = 0;
        seen[0] = trait; stack[0] = supers(trait); params[0] = start;
        for (;;) {
            Level& x = stack[depth];
            u32 b, next;
            if (x.node != NONE) {
                next = bound_trait(x.node); b = term(x.node);
                if (next != NONE) bindings_of(x.node, params[depth], out, n_out);
                x.node = of_trait(l.bound_next[x.node], owner[x.node]);
            } else if (x.foreign < x.end) {
                b = l.supers[x.foreign++]; next = foreign_terms[b].value;
                if (foreign_terms[b].kind == TY_BINDING) { if (is_bound(next)) continue; if (n_out == MAX_ARGS) left = true; else out[n_out++] = with(b, params[depth]); continue; }
            } else if (!depth) return;
            else { depth--; continue; }
            bool again = next == NONE;
            for (u32 k = 0; k < known; k++) again |= seen[k] == next;
            if (again) continue;
            if (known == 64 || depth + 1 == MAX_SUPERS) { left = true; return; }
            seen[known++] = next;
            params[depth + 1] = with(b, params[depth]);
            stack[++depth] = supers(next);
        }
    }
    // The type after the -> that follows the parentheses at `open`
    LX u32 arrow(u32 j, u32 open) const {
        const u32 k = w[open].partner + 1;
        for (u32 c = j; c > first(j); c = before(c - 1) + 1) if (from(c - 1) >= k && after_arrow(c - 1)) return c - 1;
        return NONE;
    }

    // --- functions ---
    LX u32 abi_of(u32 k) const { // after `extern`
        while (invisible(at(k))) k++;
        u32 a = w[k].start, b = w[k].end;
        if (s[a] != '"') return F_ABI * (abi_hash("C", 1));
        return F_ABI * abi_hash((const char*)s + a + 1, b - a - 2);
    }
    LX static u32 abi_hash(const char* p, u32 size) { const u32 h = (u32)name_hash((const u8*)p, 0, size) & 0xFFFFFFF; return size == 4 && p[0] == 'R' && p[1] == 'u' && p[2] == 's' && p[3] == 't' ? 0 : h; }
    LX u32 header(u32 k, u32 end) const { // the words before `fn`
        u32 flags = 0;
        for (; k < end && at(k) != K_FN; k++) { if (at(k) == K_UNSAFE) flags |= F_UNSAFE; if (at(k) == K_EXTERN) flags |= abi_of(k + 1); }
        return flags;
    }
    LX void function(u32 j, u32 params, u32 result, u32 flags, bool opaque) {
        u32 x[MAX_ARGS + 1];
        u32 count = params == NONE ? 0 : children(params, x);
        if (count && kind(x[count - 1]) == N_PARAM) {
            const u32 last = x[count - 1];
            if (last > first(last) && kind(last - 1) == Y_VARIADIC) { flags |= F_VARIADIC; count--; }
        }
        for (u32 k = 0; k < count; k++) x[k] = term(x[k]);
        x[count++] = opaque ? hidden(j, around.items[which[j]].name - 1, result == NONE ? make(TY_TUPLE) : term(result)) : result == NONE ? make(TY_TUPLE) : term(result);
        main(TY_FN, flags, x, count);
    }
    // The `impl Trait` or `async fn` at this word of an item
    LX u32 all_params(u32 item) const { u32 n = params_before(item) + own_params(item); for (u32 x = l.made_head[item]; x != NONE; x = l.made_next[x]) n++; return n; }
    LX u32 hidden(u32 item, u32 word, u32 result) {
        u32 x[MAX_ARGS];
        const u32 n = all_params(item);
        if (n + 1 > MAX_ARGS) { left = true; return term(item); }
        for (u32 k = 0; k < n; k++) x[k] = make(TY_PARAM, k);
        x[n] = result;
        return make(TY_OPAQUE, t.foreign + 2 * word, x, n + (result != NONE));
    }
    LX bool is_async(u32 j) const { // a function
        const Item& it = around.items[which[j]];
        for (u32 i = it.start; i < it.name; i++) if (at(i) == K_ASYNC) return true;
        return false;
    }
    LX void item(u32 j) {
        const u32 k = item_kind(j);
        if (k == I_NONE) { main(TY_NONE); return; }
        const Item& it = around.items[which[j]];
        switch (k) {
        case I_FN: {
            u32 params = NONE, result = NONE, flags = header(it.start, it.name);
            for (u32 c = j; c > first(j); c = before(c - 1) + 1) {
                if (kind(c - 1) == N_GROUP && nodes[c - 1].end == IN_PARAMS) params = c - 1;
                else if (is_type(kind(c - 1)) && after_arrow(c - 1)) result = c - 1;
            }
            bool safe = false;
            const bool async = is_async(j);
            for (u32 i = it.start; i < it.name; i++) safe |= at(i) == K_SAFE;
            const u32 mod = owner[j];
            if (item_kind(mod) == I_FOREIGN_MOD) {
                const u32 start = around.items[which[mod]].start;
                flags = (safe ? 0u : (u32)F_UNSAFE) | abi_of((at(start) == K_UNSAFE ? start + 1 : start) + 1);
            }
            function(j, params, result, flags, async);
            return;
        }
        case I_CONST: case I_STATIC:
            for (u32 c = j; c > first(j); c = before(c - 1) + 1) if (is_type(kind(c - 1)) && at(word_before(c - 1)) == ':') { same(term(c - 1)); return; }
            break;
        case I_TYPE:
            for (u32 c = j; c > first(j); c = before(c - 1) + 1) if (is_type(kind(c - 1)) && at(word_before(c - 1)) == '=') { same(term(c - 1)); return; }
            main(TY_NONE, NO_VALUE);
            return;
        case I_STRUCT: case I_ENUM: case I_UNION: case I_TRAIT: case I_TRAIT_ALIAS: {
            u32 x[MAX_ARGS];
            const u32 own = own_params(j), self = is_trait(j);
            if (own + self > MAX_ARGS) { left = true; return; }
            if (self) x[0] = make(TY_PARAM, 0);
            for (u32 i = 0; i < own; i++) x[self + i] = term(l.param_at[l.rank[first(j)] + i]);
            main(self ? TY_BOUND : TY_THING, thing_of_item(j), x, own + self);
            return;
        }
        case I_IMPL: {
            u32 type, trait;
            impl_parts(j, type, trait);
            if (type == NONE) break;
            const u32 both[2] = {term(type), trait == NONE ? NONE : term(trait)};
            main(TY_IMPL, 0, both, trait == NONE ? 1 : 2);
            return;
        }
        }
        main(TY_NONE);
    }
    LX static u32 digit(u8 c) { return c >= '0' && c <= '9' ? c - '0' : (c | 32) >= 'a' && (c | 32) <= 'f' ? (c | 32) - 'a' + 10 : 99; }
    // The character at p, in quotes
    LX static u32 character(const u8* p) {
        if (*p == '\\') {
            p++;
            if (*p == 'x') return digit(p[1]) * 16 + digit(p[2]);
            if (*p == 'u') { u32 v = 0; for (p += 2; *p != '}'; p++) if (*p != '_') v = v * 16 + digit(*p); return v; }
            return *p == 'n' ? '\n' : *p == 't' ? '\t' : *p == 'r' ? '\r' : *p == '0' ? 0 : *p;
        }
        const u32 more = *p < 0xC0 ? 0 : *p < 0xE0 ? 1 : *p < 0xF0 ? 2 : 3;
        u32 v = more ? *p & (0x3F >> more) : *p;
        for (u32 k = 1; k <= more; k++) v = v << 6 | (p[k] & 0x3F);
        return v;
    }
    LX void literal(u32 j) { u32 v; const u32 k = literal_of(j, v); main(k, v); }
    // TY_VALUE or TY_LITERAL, and its value
    LX u32 literal_of(u32 j, u32& value) const {
        const u32 i = from(j);
        const u8 *p = s + w[i].start, *end = s + w[i].end;
        if (text(i, "true") || text(i, "false")) { value = *p == 't'; return TY_VALUE; }
        if (*p == '\'') { value = character(p + 1); return TY_VALUE; }
        if (*p == 'b' && p[1] == '\'') { value = character(p + 2); return TY_VALUE; }
        u32 base = 10;
        if (*p == '0' && end - p > 2) { base = p[1] == 'x' ? 16 : p[1] == 'o' ? 8 : p[1] == 'b' ? 2 : 10; if (base != 10) p += 2; }
        if (*p < '0' || (*p > '9' && base != 16)) { value = i; return TY_LITERAL; }
        u64 v = 0;
        for (; p < end; p++) {
            if (*p == '_') continue;
            const u32 d = digit(*p);
            if (d >= (base == 16 ? 16 : 10)) break;
            v = v * base + d;
            if (v >> 32) { value = i; return TY_LITERAL; }
        }
        if (p < end && *p != 'u' && *p != 'i') { value = i; return TY_LITERAL; }
        value = (u32)v;
        return TY_VALUE;
    }
    LX void number(i64 v) { if (v < 0) main(TY_MINUS, 0, make(TY_VALUE, (u32)-v)); else main(TY_VALUE, (u32)v); }
    // The value of a constant without parameters, if it is a number that fits
    LX bool constant_of(u32 thing, i64& v) const {
        if (thing < t.foreign) { v = l.info[thing].body; return l.info[thing].kind == INFO_CONST; }
        const u32 e = constant_node(thing);
        return e != NONE && evaluate(e, v);
    }
    LX u32 constant_node(u32 thing) const {
        const u32 j = node_of_thing(thing);
        if (j == NONE || item_kind(j) != I_CONST || outer(j) != NONE || j == first(j)) return NONE;
        const u32 e = peel(j - 1);
        return e != NONE && (kind(e) < Y_SLICE || kind(e) == N_BLOCK) ? e : NONE;
    }
    // The type that an impl is for, if it has a name
    LX u32 impl_thing(u32 item) const {
        u32 type, trait;
        impl_parts(item, type, trait);
        type = type == NONE ? NONE : peel(type);
        return type == NONE || kind(type) != Y_PATH || answers[type].kind != A_THING || answers[type].rest ? NONE : answers[type].value;
    }
    // The value of Type::NAME or Self::NAME, where one impl of this crate has it. Impls without a trait come first.
    LX u32 associated_constant(u32 j, const Answer& a) const {
        u32 k = from(j), name = NONE, here = NONE;
        while (invisible(at(k))) k++;
        if (at(k) == '<') return NONE;
        for (k = to(j); k-- > from(j);) if (Parser::path_name(at(k))) { name = k; break; } else if (!invisible(at(k))) return NONE;
        if (name == NONE) return NONE;
        u32 thing = a.value;
        if (a.kind == A_SELF) { here = l.node_of[a.value]; if (item_kind(here) != I_IMPL) return NONE; thing = impl_thing(here); }
        else if (a.kind != A_THING || kind_of(thing) != INFO_TYPE) return NONE;
        if (thing == NONE) return NONE;
        const u64 h = hash(name);
        u32 found[2] = {NONE, NONE}, count[2] = {0, 0}; // without a trait, with one
        for (u32 i = 0; i < around.count; i++) {
            const u32 x = l.node_of[i];
            if (x == NONE || around.items[i].kind != I_CONST || around.items[i].name == NONE || hash(around.items[i].name) != h) continue;
            const u32 in = outer(x);
            if (in == NONE || item_kind(in) != I_IMPL || impl_thing(in) != thing) continue;
            u32 type, trait;
            impl_parts(in, type, trait);
            if (in == here && trait == NONE) { found[0] = x; count[0] = 1; break; }
            const u32 s = trait != NONE;
            found[s] = x; count[s]++;
        }
        const u32 s = count[0] ? 0 : 1;
        if (count[s] != 1) return NONE;
        const u32 x = found[s];
        if (x == first(x)) return NONE;
        const u32 e = peel(x - 1);
        return e != NONE && (kind(e) < Y_SLICE || kind(e) == N_BLOCK) ? e : NONE;
    }
    // Arithmetic in the lengths of arrays and the like. Without calls and names of associated constants.
    LX bool evaluate(u32 j, i64& result) const {
        struct Step { u32 node, stage; i64 left; } stack[24];
        const i64 limit = (i64)1 << 62;
        u32 depth = 0;
        i64 v = 0;
        stack[depth++] = {j, 0, 0};
        for (u32 n = 0; depth; n++) {
            if (n == 256) return false;
            Step& x = stack[depth - 1];
            const u32 e = peel(x.node);
            if (e == NONE) return false;
            const u32 k = kind(e);
            u32 next = NONE;
            switch (k) {
            case E_PAREN: case E_BLOCK: case N_BLOCK: case E_CONST_BLOCK:
                if (x.stage) break;
                if (e == first(e) || before(e - 1) + 1 != first(e)) return false;
                next = e - 1;
                break;
            case E_LITERAL: { u32 y; if (literal_of(e, y) != TY_VALUE) return false; v = y; break; }
            case E_UNARY:
                if (at(from(e)) != '-' || e == first(e)) return false;
                if (x.stage) v = -v; else next = e - 1;
                break;
            case E_CAST: {
                if (e == first(e)) return false;
                if (!x.stage) { const u32 c = before(e - 1); if (c + 1 <= first(e)) return false; next = c; break; }
                const u32 y = peel(e - 1);
                if (y == NONE || kind(y) != Y_PATH || to(y) != from(y) + 1) return false;
                const u32 i = from(y);
                const i64 end = text(i, "usize") || text(i, "u64") ? limit : text(i, "u32") ? (i64)1 << 32 : text(i, "u16") ? 1 << 16 : text(i, "u8") ? 1 << 8 : 0;
                if (v < 0 || v >= end) return false;
                break;
            }
            case E_BINARY: {
                const u32 b = e - 1, a = before(b);
                if (e == first(e) || a + 1 <= first(e) || a == NONE) return false;
                if (x.stage == 0) { next = a; break; }
                if (x.stage == 1) { x.left = v; next = b; break; }
                u32 i = to(a);
                while (invisible(at(i))) i++;
                const u32 op = at(i);
                const i64 p = x.left, size = p < 0 ? -p : p, other = v < 0 ? -v : v;
                if (at(i + 1) == op ? op != '<' && op != '>' : op == '<' || op == '>') return false; // && and comparisons
                if (op == '+') v = p + v;
                else if (op == '-') v = p - v;
                else if (op == '*') { if (size >> 31 && other >> 31) return false; if (size >> 31 ? other && size > limit / other : size && other > limit / size) return false; v = p * v; }
                else if (op == '/' || op == '%') { if (!v) return false; v = op == '/' ? p / v : p % v; }
                else if (p < 0 || v < 0) return false;
                else if (op == '&') v = p & v;
                else if (op == '|') v = p | v;
                else if (op == '^') v = p ^ v;
                else if (op == '>') v = v > 62 ? 0 : p >> v;
                else if (op == '<') { if (v > 62 || p > limit >> v) return false; v = p << v; }
                else return false;
                break;
            }
            case E_PATH: {
                if (x.stage) break;
                const Answer a = answers[e];
                if (a.rest == 1) next = associated_constant(e, a);
                else if (a.kind != A_THING || a.rest) return false;
                else if (a.value < t.foreign) { if (!constant_of(a.value, v)) return false; break; }
                else next = constant_node(a.value);
                if (next == NONE) return false;
                break;
            }
            case E_CALL: { // size_of::<T>()
                if (e == first(e)) return false;
                u32 c = e - 1;
                while (before(c) + 1 != first(e)) c = before(c);
                const u32 p = peel(c);
                if (p == NONE || kind(p) != E_PATH || answers[p].kind != A_THING || answers[p].rest || kind_of(answers[p].value) != INFO_SIZE_OF || p == first(p)) return false;
                const u32 y = peel(p - 1);
                if (y == NONE || kind(y) != Y_PATH || answers[y].kind != A_THING || answers[y].rest || answers[y].value >= t.foreign) return false;
                u32 x = answers[y].value;
                for (u32 n = 0; n < 8 && l.info[x].kind == INFO_ALIAS && !l.info[x].param_count && foreign_terms[l.info[x].body].kind == TY_THING; n++) x = foreign_terms[l.info[x].body].value;
                if (l.info[x].kind != INFO_TYPE || l.info[x].body == NONE) return false;
                v = l.info[x].body;
                break;
            }
            default: return false;
            }
            if (v >= limit || v <= -limit) return false;
            if (next == NONE) { depth--; continue; }
            x.stage++;
            if (depth == 24) return false;
            stack[depth++] = {next, 0, 0};
        }
        result = v;
        return v < (i64)1 << 32 && v > -((i64)1 << 32);
    }
    // Whether an expression is in a type, or a default of a parameter
    LX bool used_in_type(u32 j) const { while (above(j) != NONE && (kind(above(j)) == E_BLOCK || kind(above(j)) == N_BLOCK || kind(above(j)) == E_CONST_BLOCK)) j = above(j); return in_type(j); }
    LX bool in_type(u32 j) const { const u32 p = above(j), k = p == NONE ? (u32)N_ITEM : kind(p); return (k >= Y_SLICE && k <= Y_VARIADIC) || k == N_BOUND || k == N_GENERIC; }

    // Whether an expression can be T::Name::value, where T::Name is needed as a type
    LX static bool has_front(const Answer& a) { return ((a.kind == A_PARAM || a.kind == A_SELF) && a.rest == 2) || (a.kind == A_THING && a.rest == 1); }
    // Self::Name { .. }, where Self::Name can be an associated type
    LX static bool has_struct(u32 k, const Answer& a) { return (k == E_STRUCT || k == P_STRUCT) && (a.kind == A_SELF || a.kind == A_PARAM) && a.rest == 1; }
    // Also the types in bodies, see infer.h
    LX static bool has_signature(u32 k, const Answer& a) { return (k == E_PATH && has_front(a)) || has_struct(k, a) || k == N_ITEM || k == N_FIELD || k == N_BOUND || (k >= Y_SLICE && k <= Y_VARIADIC); }
    // extra: the first of its other terms
    LX static u32 signature(u32 k, u32 main, u32 extra) { return k == N_BOUND ? extra : main; }
    // The terms of node j: its main one, and as many others as it needs
    LX void lower(u32 j) {
        self_node = j; made = used = 0;
        u32 x[MAX_ARGS];
        switch (kind(j)) {
        case N_GROUP: {
            const u32 p = peel(j);
            if (p == NONE) main(TY_NONE); else same(term(p));
            return;
        }
        case Y_PAREN: case Y_SLICE: case Y_REF: case Y_POINTER: {
            const u32 count = children(j, x);
            if (!count) break;
            const u32 inside = term(x[count - 1]);
            if (kind(j) == Y_PAREN) same(inside);
            else if (kind(j) == Y_SLICE) main(TY_SLICE, 0, inside);
            else {
                // The word before the type, or before the brackets around it
                const bool mut_ = at(word_before(x[count - 1])) == K_MUT;
                main(kind(j) == Y_REF ? mut_ ? TY_REF_MUT : TY_REF : mut_ ? TY_POINTER_MUT : TY_POINTER, 0, inside);
            }
            return;
        }
        case Y_ARRAY: case Y_TUPLE: {
            const u32 count = children(j, x);
            for (u32 k = 0; k < count; k++) x[k] = term(x[k]);
            main(kind(j) == Y_ARRAY ? TY_ARRAY : TY_TUPLE, 0, x, count);
            return;
        }
        case Y_FN: {
            u32 params = NONE, result = NONE;
            for (u32 c = j; c > first(j); c = before(c - 1) + 1) { if (kind(c - 1) == N_GROUP && at(from(c - 1)) == '(' && nodes[c - 1].end == IN_TYPE_PARAMS) params = c - 1; else if (after_arrow(c - 1)) result = c - 1; }
            function(j, params, result, header(from(j), to(j)), false);
            return;
        }
        case Y_NEVER: main(TY_NEVER); return;
        case Y_INFER: main(TY_INFER); return;
        case Y_VARIADIC: main(TY_VARIADIC); return;
        case Y_PATH: {
            const u32 open = last_open(j);
            if (open != NONE && at(open) == '(' && at(open + 1) == '.') { main(TY_NONE); return; } // T::f(..)
            path(j);
            return;
        }
        case Y_OBJECT: object(j); return;
        case Y_IMPL: { const u32 f = made_for(j); if (f == NONE) { const u32 o = item_around(j); if (o == NONE) main(TY_OPAQUE, NONE); else same(hidden(o, from(j), NONE)); } else main(TY_PARAM, made_number(j, f)); return; }
        case N_BOUND: trait_bound(j); return;
        case N_GENERIC: if (is_param(j)) { main(TY_PARAM, param_number(j)); return; } break;
        case N_ITEM: item(j); return;
        case N_FIELD:
            x[0] = NONE; // the first type. Values come after it.
            for (u32 c = j; c > first(j); c = before(c - 1) + 1) if (is_type(kind(c - 1))) x[0] = c - 1;
            if (x[0] == NONE) break;
            same(term(x[0]));
            return;
        case N_PARAM: {
            if (j > first(j) && is_type(kind(j - 1))) { same(term(j - 1)); return; }
            if (at(to(j) - 1) != K_SELF) break;
            const u32 p = above(j);
            const u32 self = p == NONE || kind(p) != N_ITEM ? make(TY_NONE) : self_term(outer(p));
            if (at(from(j)) == '&') main(at(to(j) - 2) == K_MUT ? TY_REF_MUT : TY_REF, 0, self); else same(self);
            return;
        }
        // Constants
        case E_LITERAL: literal(j); return;
        case E_UNARY: if (at(from(j)) == '-' && j > first(j)) { main(TY_MINUS, 0, term(j - 1)); return; } break;
        case E_STRUCT: case P_STRUCT: if (has_struct(kind(j), answers[j])) path(j); else main(TY_CONST); return;
        case E_PATH: {
            const Answer a = answers[j];
            if (has_front(a) && !used_in_type(j)) { if (a.kind != A_THING || kind_of(a.value) == INFO_ASSOCIATED) path(j, 1); else main(TY_NONE); return; }
            if (a.kind == A_PARAM && !a.rest && l.param_node[a.value] != NONE) same(term(l.param_node[a.value])); else lower_constant(j);
            return;
        }
        case E_BLOCK: case N_BLOCK: { // {N}
            const u32 p = only(j);
            if (p != NONE && (kind(p) == E_PATH || kind(p) == E_LITERAL || kind(p) == E_UNARY)) same(term(p)); else lower_constant(j);
            return;
        }
        }
        if (kind(j) < Y_SLICE) lower_constant(j); else main(TY_NONE);
    }
    LX void lower_constant(u32 j) { i64 v; if (used_in_type(j) && evaluate(j, v)) number(v); else main(TY_CONST); }
    // The only thing in these blocks and brackets, or NONE
    LX u32 only(u32 j) const {
        while (kind(j) == N_GROUP || kind(j) == E_BLOCK || kind(j) == N_BLOCK) {
            const u32 lo = kind(j) == N_GROUP ? groups[first(j)] : first(j), hi = kind(j) == N_GROUP ? group_end(first(j)) : j;
            if (hi == lo || before(hi - 1) + 1 != lo) return NONE;
            j = hi - 1;
        }
        return j;
    }
};

// Writes out terms without TY_SAME and TY_WITH: every one before those in it
struct Writer {
    const Term* terms; const u32* args;
    enum { DEEP = 96, ROOM = 256, LONGEST = 4096 };
    struct Frame { u32 first, count, env, top; };
    struct Env { u32 term, up; };
    Env envs[ROOM]; u32 env_count;
    bool bad;

    LX u32 env(u32 term, u32 up) { if (env_count == ROOM) { bad = true; return NONE; } envs[env_count] = {term, up}; return env_count++; }
    LX void resolve(u32& t, u32& e) {
        for (u32 steps = 0; !bad; steps++) {
            if (steps == 1000) { bad = true; return; }
            const Term& x = terms[t];
            if (x.kind == TY_SAME) t = args[x.first];
            else if (x.kind == TY_WITH) { e = env(args[x.first + 1], e); t = args[x.first]; }
            else if (x.kind == TY_PARAM && e != NONE) {
                const u32 number = x.value;
                t = envs[e].term; e = envs[e].up;
                // The term with the parameters can have others around it.
                for (; !bad && steps < 1000; steps++) {
                    const Term& y = terms[t];
                    if (y.kind == TY_SAME) t = args[y.first];
                    else if (y.kind == TY_WITH) { e = env(args[y.first + 1], e); t = args[y.first]; }
                    else break;
                }
                const Term& y = terms[t];
                if (number >= y.count) { bad = true; return; }
                t = args[y.first + number];
            } else return;
        }
    }
    // Returns the size. out can be null. A type that is too long is TY_NONE, so there can be less room than parts that are looked at.
    LX u32 write(u32 root, Part* out, u32 room) {
        Frame stack[DEEP];
        u32 depth = 0, size = 0;
        env_count = 0; bad = false;
        u32 t = root, e = NONE;
        for (;;) {
            resolve(t, e);
            if (bad || size == LONGEST || depth == DEEP) break;
            const Term& x = terms[t];
            if (out && size < room) out[size] = {x.kind, x.value, x.count};
            size++;
            stack[depth++] = {x.first, x.count, e, env_count};
            while (depth && !stack[depth - 1].count) depth--;
            if (!depth) return size;
            Frame& f = stack[depth - 1];
            t = args[f.first++]; f.count--; e = f.env;
            env_count = f.top; // what the last one needed is free again
        }
        if (out) out[0] = {TY_NONE, 1, 0};
        return 1;
    }
};
