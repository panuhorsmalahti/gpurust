// What the paths inside of items stand for: variables, parameters, labels, and things of modules. Every node of the syntax tree
// gets its own answer, and does not wait for others: each binding is visible in an interval of words, and the one that counts is
// the one that starts last.
#pragma once
#include "resolve.h"

enum AnswerKind : u32 {
    A_NONE,
    A_THING,                // as in resolve.h
    A_LOCAL, A_PARAM,       // the word of its name
    A_SELF, A_SELF_CTOR,    // `Self`, as a type or a constructor: the number of the item that it is about
    A_TYPE_ONLY,            // <T>::name, where only the type of T tells what it is
    A_LABEL,                // the node of the loop or block
    A_STATIC,               // 'static
};
// rest: how many names at the end of the path need the types of those before them
struct Answer { u32 kind, value, rest; };

enum BindingKind : u32 { B_NONE, B_LOCAL = 1, B_TYPE = 2, B_CONST = 4, B_LABEL = 8, B_LIFETIME = 16 };
// Visible from word `from` to before word `to`. item: the node of the item it is in
struct Binding { u64 name; u32 kind, mark, from, to, word, item; };

struct Bodies : Resolver {
    const Node* nodes; u32 node_count;
    const u32* groups; u32 group_count;
    u32 shift;                // what to add to the words of nodes
    const u32* parent;        // for each node, or NONE
    const u32* owner;         // the node of the item around each, or NONE
    const u32* which;         // for nodes of items, their number in `items`
    Around around;
    const Mark* marks;
    const u32* foreign_constant; // for each thing of other crates, whether its name in a pattern is the thing and not a variable
    const u32* constant;      // whether a name in a pattern is a constant or the like
    const Binding* bindings;  // one for each node
    const u32 *binding_head, *binding_next; u32 binding_buckets;

    LX u32 kind(u32 j) const { return nodes[j].kind; }
    LX u32 from(u32 j) const { return nodes[j].start + shift; }
    // For brackets, this is not in the node.
    LX u32 to(u32 j) const { return kind(j) == N_GROUP ? w[from(j)].partner + 1 : nodes[j].end + shift; }
    // The node before the tree of node j
    LX u32 before(u32 j) const { return (kind(j) == N_GROUP ? j : nodes[j].first) - 1; }

    // --- who is around whom ---
    // Tells the nodes directly inside of node j. This is a loop over all of them, but lists are in groups of limited size.
    LX void tell(u32 j, u32* out) const {
        if (kind(j) == N_GROUP) {
            const u32 k = nodes[j].first, first = groups[k], end = k + 1 < group_count ? groups[k + 1] : node_count;
            for (u32 c = end; c > first; c = before(c - 1) + 1) out[c - 1] = j;
        } else for (u32 c = j; c > nodes[j].first; c = before(c - 1) + 1) out[c - 1] = j;
    }
    // The number of the item that starts at word i
    LX u32 item_at(u32 i) const {
        u32 lo = 0, hi = around.count;
        while (lo < hi) { const u32 m = (lo + hi) / 2; if (around.items[m].start < i) lo = m + 1; else hi = m; }
        return lo < around.count && around.items[lo].start == i ? lo : NONE;
    }
    // node_of: the node of each item, or NONE
    LX u32 find_owner(u32 j, const u32* node_of) const {
        for (u32 p = parent[j]; p != NONE; p = parent[p]) if (kind(p) == N_ITEM) return p;
        // What is in modules, impls and traits has its own tree.
        if (kind(j) != N_ITEM || which[j] == NONE) return NONE;
        for (u32 k = around.around[which[j]]; k != NONE && around.items[k].kind != I_MOD; k = around.around[k]) if (node_of[k] != NONE) return node_of[k];
        return NONE;
    }

    // --- things of modules ---
    LX u32 module_at(u32 i) const { return t.scopes[around.scope_at(i)].normal; }
    // Whether a name in a pattern that stands for this is the thing itself
    LX bool is_constant(u32 res) const {
        if (res < t.foreign) return foreign_constant[res];
        const u32 i = (res - t.foreign) / 2;
        // Constructors with fields would be an error.
        return ((res - t.foreign) & 1) || (i && at(i - 1) == K_CONST);
    }

    // --- bindings ---
    LX static bool is_pattern(u32 k) { return k >= P_WILD && k <= P_MACRO; }
    LX u32 name_of(u32 j) const { u32 k = from(j); while (at(k) == K_MUT || at(k) == K_REF) k++; return k; }
    // After the block around node j. Statements can be in parts and results of macros.
    LX u32 block_end(u32 j) const {
        for (u32 p = parent[j]; p != NONE; p = parent[p]) if (kind(p) == N_GROUP && at(from(p)) == '{') return to(p);
        return 0;
    }
    // The < in front of the parameter at word k
    LX u32 generics_of(u32 k) const {
        for (u32 inside = 0; k--;) {
            if (closes(at(k)) && w[k].partner != NONE) k = w[k].partner;
            else if (angle_ends(k)) inside++;
            else if (at(k) == '<' && !inside--) return k;
        }
        return 1;
    }
    // Where the bound or the part of a `where` ends that starts with for<..>, whose < is at `open`
    LX u32 bound_end(u32 open) const {
        const u32 b = open > 1 ? at(open - 2) : 0;
        const bool all = b == K_WHERE || b == ',';
        u32 none, k = skip_angles(open, none);
        for (u32 inside = 0; k < n; k = after(k)) {
            const u32 c = at(k);
            if (c == '<') inside++;
            else if (angle_ends(k)) { if (!inside--) break; }
            else if (!inside && (c == ',' || c == ';' || c == '{' || c == '=' || (c == '+' && !all) || (closes(c) && !invisible(c)))) break;
        }
        return k;
    }
    // The binding that node j makes, if any
    LX Binding binding(u32 j) const {
        Binding b = {0, B_NONE, 0, 0, 0, NONE, NONE};
        const u32 k = kind(j);
        u32 p = parent[j], c = j;
        if (k == P_IDENT && !constant[j]) {
            b.word = name_of(j);
            while (p != NONE && (is_pattern(kind(p)) || kind(p) == N_GROUP)) { c = p; p = parent[p]; }
            if (p == NONE) return b;
            switch (kind(p)) {
            case N_LOCAL: b.from = to(p); b.to = block_end(p); break;
            case N_ARM: b.from = to(c); b.to = to(p); break;
            case E_FOR: b.from = from(p - 1); b.to = to(p); break; // the block is the last one
            case N_PARAM: param(p, b); break;
            case E_LET:
                b.from = to(p);
                // To the end of the block after the condition, or of the arm
                for (c = p, p = parent[p]; p != NONE && (kind(p) == E_BINARY || kind(p) == N_GROUP || kind(p) == E_PAREN); p = parent[p]) c = p;
                if (p == NONE) return b;
                if (kind(p) == N_ARM) b.to = to(p);
                else if ((kind(p) == E_IF || kind(p) == E_WHILE) && w[to(c)].partner != NONE) b.to = w[to(c)].partner;
                break;
            default: return b;
            }
            if (b.to) b.kind = B_LOCAL;
        } else if (k == N_PARAM && at(to(j) - 1) == K_SELF) {
            b.word = to(j) - 1;
            param(j, b);
            if (b.to) b.kind = B_LOCAL;
        } else if (k == N_GENERIC) {
            while (p != NONE && kind(p) == N_GROUP) p = parent[p];
            if (p == NONE) return b;
            b.word = from(j);
            const u32 open = generics_of(b.word);
            if (at(open - 1) != K_FOR || kind(p) == Y_FN || kind(p) == Y_OBJECT || kind(p) == E_CLOSURE) { b.from = from(p); b.to = to(p); }
            else { b.from = open; b.to = bound_end(open); }
            b.kind = at(b.word) == T_LIFETIME ? B_LIFETIME : at(b.word - 1) == K_CONST ? B_CONST : B_TYPE;
        } else if ((k == E_LOOP || k == E_WHILE || k == E_FOR || k == E_BLOCK) && at(from(j)) == T_LIFETIME) {
            b.word = from(j); b.from = from(j); b.to = to(j); b.kind = B_LABEL;
        }
        if (b.kind == B_NONE) return b;
        b.name = hash(b.word);
        b.mark = b.kind == B_LOCAL || b.kind == B_LABEL ? w[b.word].mark : 0;
        b.item = owner[j];
        return b;
    }
    LX void param(u32 p, Binding& b) const {
        b.from = to(p);
        for (p = parent[p]; p != NONE && kind(p) == N_GROUP; p = parent[p]) {}
        // Names in types, and in functions without a body, are for reading.
        if (p != NONE && (kind(p) == E_CLOSURE || (kind(p) == N_ITEM && at(to(p) - 1) != ';'))) b.to = to(p);
    }
    LX u32 binding_bucket(u32 item, u64 name) const { return bucket(item, name, binding_buckets); }

    // The one for a name at word i that is visible at word k. kinds: some of BindingKind. j: a node in the same item as the word
    LX u32 visible(u32 i, u32 mark, u32 k, u32 j, u32 kinds) const {
        const u64 name = hash(i);
        for (u32 item = kind(j) == N_ITEM ? j : owner[j]; item != NONE; item = owner[item]) {
            u32 best = NONE;
            for (u32 b = binding_head[binding_bucket(item, name)]; b != NONE; b = binding_next[b]) {
                const Binding& x = bindings[b];
                if (x.name != name || x.item != item || !(x.kind & kinds) || x.mark != mark || k < x.from || k >= x.to) continue;
                // Both sides of | have the same variables. The first one counts.
                if (best == NONE || x.from > bindings[best].from || (x.from == bindings[best].from && x.word < bindings[best].word)) best = b;
            }
            if (best != NONE) return best;
        }
        return NONE;
    }
    LX bool wrote(const Macro& x, const Mark& mark, u32 k) const {
        return x.rules != NONE && w[x.rules].start == mark.rules && w[x.rules].mark == mark.rules_mark && x.from <= k && k < x.to;
    }
    // For variables and labels: names that a macro wrote are those of the same expansion, or else what the macro sees where it is defined.
    LX u32 hygienic(u32 i, u32 k, u32 j, u32 kinds) const {
        for (u32 mark = w[i].mark;; mark = marks[mark].old) {
            const u32 b = visible(i, mark, k, j, kinds);
            if (b != NONE || !mark) return b;
            // Only macros of this crate can see variables.
            u32 m = macro_count;
            while (m && macros[m - 1].name >= shift && !wrote(macros[m - 1], marks[mark], k)) m--;
            if (!m || macros[m - 1].name < shift) return NONE;
            k = macros[m - 1].name;
        }
    }

    // --- paths ---
    // The closest item around node j that gives `Self` a meaning
    LX Answer self_type(u32 j, bool constructor) const {
        for (u32 item = kind(j) == N_ITEM ? j : owner[j]; item != NONE; item = owner[item]) {
            const u32 k = which[item] == NONE ? (u32)I_NONE : around.items[which[item]].kind;
            if (k == I_IMPL) return {constructor ? A_SELF_CTOR : A_SELF, which[item], 0};
            if (!constructor && (k == I_TRAIT || k == I_TRAIT_ALIAS || k == I_STRUCT || k == I_ENUM || k == I_UNION)) return {A_SELF, which[item], 0};
        }
        return {A_NONE, 0, 0};
    }
    // A name at word i without a path before it. bound: whether variables and parameters count
    LX Answer single(u32 i, u32 j, u32 space, bool bound) {
        if (at(i) == K_SELF_TYPE) return self_type(j, space == S_VALUE);
        u32 b = NONE;
        if (bound) {
            b = visible(i, 0, i, j, space == S_VALUE ? B_CONST : B_TYPE);
            const u32 l = space == S_VALUE ? hygienic(i, i, j, B_LOCAL) : NONE;
            if (l != NONE && (b == NONE || bindings[l].from > bindings[b].from)) b = l;
        }
        const Answer found = b == NONE ? Answer{A_NONE, 0, 0} : Answer{bindings[b].kind == B_LOCAL ? A_LOCAL : A_PARAM, bindings[b].word, 0};
        // Items in blocks hide what is outside of the block.
        bool several = false;
        const u64 name = hash(i);
        const u32 m = around.scope_at(i);
        u32 k = around.last_at(i);
        for (; k != NONE && !(around.items[k].kind == I_MOD && around.items[k].last >= i); k = around.around[k]) {
            if (around.items[k].kind != I_BLOCK || around.items[k].last < i) continue;
            if (b != NONE && bindings[b].from > around.items[k].start) return found;
            const Hit h = within(around.number(k), name, space, NONE, m, several);
            if (h.res != NONE) return {A_THING, h.res, 0};
        }
        if (b != NONE || at(i) == K_SELF) return found;
        const Hit h = anywhere(i, t.scopes[m].normal, name, space, NONE);
        return h.res == NONE ? found : Answer{A_THING, h.res, 0};
    }
    // start: as for imports
    LX Answer path(const u32* p, u32 count, u32 start, u32 j, u32 space) {
        Answer a = path_from(NONE, p, count, start, j, space);
        // &str, where a module has that name as well
        if (a.kind == A_THING && !a.rest) {
            const u32 m = module(a.value);
            if (m != NONE && t.scopes[m].normal == m) { const Answer b = primitive(p, count); if (b.kind != A_NONE) return b; }
        }
        // alloc is part of core here, and its macros can mean either.
        if (a.kind == A_NONE && !start && at(p[0]) == K_CRATE && s[w[p[0]].start] == '$' && crate_of(p[0]) == CORE)
            a = path_from(module(direct(t.all_crates, name_of_alloc(), S_TYPE, NONE).res), p, count, start, j, space);
        return a;
    }
    LX u64 name_of_alloc() const { const u8 name[] = {'a', 'l', 'l', 'o', 'c'}; u64 h = 0xcbf29ce484222325; for (u32 k = 0; k < 5; k++) h = (h ^ name[k]) * 0x100000001b3; return h ^ h >> 32; }
    // root: what `crate` means, or NONE
    LX Answer path_from(u32 root, const u32* p, u32 count, u32 start, u32 j, u32 space) {
        bool several = false;
        const u32 m = around.scope_at(p[0]), c = at(p[0]);
        u32 k = 1, res, place;
        if (!start && (c == K_CRATE || c == K_SUPER || (c == K_SELF && count > 1))) {
            place = root != NONE ? root : start_of(p[0], m);
            for (; place != NONE && k < count && (at(p[k]) == K_SUPER || at(p[k]) == K_SELF); k++) if (at(p[k]) == K_SUPER) {
                place = t.scopes[place].parent;
                if (place != NONE) place = t.scopes[place].normal;
            }
            if (place == NONE) return {A_NONE, 0, 0};
            res = t.scopes[place].thing;
        } else {
            const u32 first = count == 1 ? space : (u32)S_TYPE;
            if (!start) {
                Answer a = single(p[0], j, first, true);
                // An argument of something generic can be a constant.
                if (a.kind == A_NONE && count == 1 && space == S_TYPE) return single(p[0], j, S_VALUE, true);
                a.rest = count - 1;
                if (a.kind == A_NONE && count > 1) return primitive(p, count);
                if (a.kind != A_THING || count == 1) return a;
                res = a.value;
            } else {
                Hit h = {NONE, NONE};
                if (start == P_ROOT) h = within(t.root, hash(p[0]), first, NONE, m, several);
                if (h.res == NONE && first == S_TYPE) h = crate_named(hash(p[0]), NONE);
                if (h.res == NONE) return {A_NONE, 0, 0};
                res = h.res;
            }
            place = module(res);
        }
        for (; k < count; k++) {
            if (place == NONE) return {A_THING, res, count - k};
            const Hit h = within(place, hash(p[k]), k + 1 == count ? space : (u32)S_TYPE, NONE, m, several);
            if (h.res == NONE) return t.scopes[place].normal != place ? Answer{A_THING, res, count - k} : start ? Answer{A_NONE, 0, 0} : primitive(p, count);
            res = h.res;
            place = module(res);
        }
        return {A_THING, res, 0};
    }
    // u8::MAX, where a module u8 is known as well
    LX Answer primitive(const u32* p, u32 count) const {
        const Hit h = direct(t.primitives, hash(p[0]), S_TYPE, NONE);
        return h.res == NONE ? Answer{A_NONE, 0, 0} : Answer{A_THING, h.res, count - 1};
    }
    LX bool angle_ends(u32 k) const { return at(k) == '>' && !(at(k - 1) == '-' && w[k - 1].end == w[k].start); }
    // After the arguments at k. as: where `as` is directly in them, or NONE
    LX u32 skip_angles(u32 k, u32& as) const {
        as = NONE;
        for (u32 open = 0; k < n; k = after(k)) {
            if (at(k) == '<') open++;
            else if (angle_ends(k)) { if (!--open) return k + 1; }
            else if (at(k) == K_AS && open == 1) as = k;
        }
        return k;
    }
    // Reads names from word k on. Returns where they end.
    LX u32 names(u32 k, u32* p, u32& count, u32& start, bool& too_long) const {
        u32 none;
        while (invisible(at(k))) k++;
        if (path_sep(k)) { start = crates[crate_of(k)].edition < 2018 ? P_ROOT : P_CRATES; k += 2; }
        for (;;) {
            while (invisible(at(k))) k++;
            if (!Parser::path_name(at(k))) return k;
            if (count == 32) { too_long = true; return k; }
            p[count++] = k++;
            while (invisible(at(k))) k++;
            if (path_sep(k) && at(k + 2) == '<') k += 2;
            if (at(k) == '<') k = skip_angles(k, none);
            else if (at(k) == '(' && w[k].partner != NONE && path_sep(w[k].partner + 1)) k = w[k].partner + 1;
            while (invisible(at(k))) k++;
            if (!path_sep(k)) return k;
            k += 2;
        }
    }
    LX Answer path_at(u32 k, u32 j, u32 space) {
        u32 p[32], count = 0, start = P_ANYWHERE, traits = 0, none = P_ANYWHERE;
        bool too_long = false;
        while (invisible(at(k))) k++;
        const bool typed = at(k) == '<';
        if (typed) {
            u32 as;
            const u32 end = skip_angles(k, as);
            if (as != NONE) names(as + 1, p, count, start, too_long);
            traits = count;
            names(end + 2, p, count, none, too_long);
        } else names(k, p, count, start, too_long);
        if (too_long || !count) { left |= too_long; return {A_NONE, 0, 0}; }
        if (typed && !traits) return {A_TYPE_ONLY, 0, count};
        const u32 known = typed ? traits + 1 : count;
        Answer a = path(p, known, start, j, known == count ? space : (u32)S_TYPE);
        if (a.kind != A_NONE) a.rest += count - known;
        return a;
    }

    // Whether the name in this pattern is a constant
    LX u32 find_constant(u32 j) {
        // Not with mut, ref or @
        if (kind(j) != P_IDENT || name_of(j) != from(j) || to(j) != from(j) + 1) return 0;
        const Answer a = single(from(j), j, S_VALUE, false);
        return a.kind == A_SELF_CTOR || (a.kind == A_THING && is_constant(a.value));
    }
    LX Answer answer(u32 j) {
        switch (kind(j)) {
        case E_PATH: case P_PATH: case P_TUPLE_STRUCT: return path_at(from(j), j, S_VALUE);
        case N_LIFETIME: {
            const u32 i = from(j);
            if (text(i, "'static")) return {A_STATIC, 0, 0};
            const u32 b = visible(i, 0, i, j, B_LIFETIME);
            return b == NONE ? Answer{A_NONE, 0, 0} : Answer{A_PARAM, bindings[b].word, 0};
        }
        case Y_PATH: case N_BOUND: case E_STRUCT: case P_STRUCT: return path_at(from(j), j, S_TYPE);
        case P_IDENT: {
            if (constant[j]) return single(from(j), j, S_VALUE, false);
            if (bindings[j].kind == B_NONE) return {A_NONE, 0, 0};
            const u32 b = visible(bindings[j].word, bindings[j].mark, bindings[j].from, j, B_LOCAL);
            return {A_LOCAL, bindings[b == NONE ? j : b].word, 0};
        }
        case E_BREAK: case E_CONTINUE: {
            if (at(from(j) + 1) != T_LIFETIME) return {A_NONE, 0, 0};
            const u32 b = hygienic(from(j) + 1, from(j), j, B_LABEL);
            return b == NONE ? Answer{A_NONE, 0, 0} : Answer{A_LABEL, b, 0};
        }
        }
        return {A_NONE, 0, 0};
    }
};
