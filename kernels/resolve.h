// Which names each module has, and what the imports in it are. Items become entries: names that are defined in a module, and
// imports. Then all imports are resolved at once, in rounds, with what the last round found, until nothing changes.
#pragma once
#include "macros.h"

enum Space : u32 { S_TYPE, S_VALUE, S_MACRO, SPACES };
#define PUBLIC NONE // as a visibility. Others are the module that can see it, with those inside of it.

// Other crates come first, and have no imports: what they export is known. Then the root of this crate, and its items.
// Blocks with items in them are modules without a name.
// normal: the module itself, or for enums, traits and blocks the one around. thing: its number, see below
struct Scope { u32 parent, normal, thing, vis; };
struct Entry {
    u64 name;
    u32 module, kind, vis;
    // Definitions: what it is, for each space or NONE
    // Imports: the last word of the path or NONE, and how it starts
    u32 a, b, c;
};
enum EntryKind : u32 {
    E_DEFINED, E_IMPORT, E_GLOB,
    E_MODULE_ITSELF, // use a::{self}: only in the space of types
    E_CRATE,         // extern crate: a is its name
};
enum PathStart : u32 { P_ANYWHERE, P_ROOT /* in the 2015 edition */, P_CRATES /* :: */ };
// The module with what #[macro_use] extern crate makes known everywhere has a fixed number.
#define MACRO_PRELUDE 3u
// What an import stands for in each space
struct Meaning { u32 res[SPACES], vis[SPACES]; };
struct Hit { u32 res, vis; };

// Things have numbers: first those of other crates, and then two for every word of this one, by the word of their name.
// The second is for constructors. Crates are their root module.
struct Names {
    const Scope* scopes; u32 scope_count;
    const Entry* entries; u32 count;
    const u32 *head, *next; u32 buckets; // lists of entries by module and name
    const u32 *globs;                    // for each module, the first glob import. next has the others.
    const u32* module_of;                // for each thing of other crates, and then each word: the module that it is, or NONE
    u32 foreign;                         // how many things other crates have, and the root of this one is the last
    // The module of this crate, and those with what is known everywhere: all crates, those of --extern, the prelude, and primitive types
    u32 root, all_crates, extern_prelude, prelude, primitives;
    const u32* macro_word; // for each thing of other crates: if it is a macro whose rules are here, its name
};

// --- items and blocks ---
// Items in modules are a chain, where each ends before the next one (items.h). Those in the bodies of functions and the like
// can only follow a brace or a semicolon. Calls are known there only after they are expanded.
struct Finder : Rounds {
    LX bool starts_item(u32 i, Item& it) const {
        const u32 c = at(i);
        if (!(c == K_USE || c == K_STRUCT || c == K_ENUM || c == K_TRAIT || c == K_IMPL || c == K_MOD || c == K_FN || c == K_STATIC || c == K_CONST || c == K_TYPE || c == K_EXTERN
            || c == K_PUB || c == G_VIS || c == K_UNSAFE || c == K_ASYNC || c == K_UNION || c == K_MACRO_RULES || c == K_MACRO || c == K_AUTO || c == K_DEFAULT || c == K_FINAL
            || c == K_GEN || c == K_SAFE)) return false;
        u32 k = i;
        while (k > 1 && at(k - 1) == ']' && w[k - 1].partner != NONE && w[k - 1].partner && at(w[k - 1].partner - 1) == '#') k = w[k - 1].partner - 1;
        if (!k) return false;
        const u32 b = at(k - 1), kind = b & ~1u;
        const bool inner = b == ']' && w[k - 1].partner != NONE && w[k - 1].partner && at(w[k - 1].partner - 1) == '!'; // #![..]
        if (!(b == '{' || b == '}' || b == ';' || inner || kind == G_RESULT || kind == G_ITEM || kind == G_STMT || b == G_BLOCK + 1)) return false;
        read(i, it);
        return it.kind != I_NONE && it.kind != I_UNKNOWN && it.kind != I_CONST_BLOCK && it.kind != I_MACRO_CALL && it.kind != I_GROUP;
    }
    // The braces around word i, or NONE
    LX u32 braces(u32 i) const {
        while (i--) {
            if (closes(at(i)) && w[i].partner != NONE) i = w[i].partner;
            else if (at(i) == '{') return i;
        }
        return NONE;
    }
    LX Item block(u32 i) const { return {I_BLOCK, i, w[i].partner, NONE, i}; }
};
LX bool holds_items(const Item& x) { return x.body != NONE && x.kind != I_FN; }
LX bool is_scope(u32 kind) { return kind == I_MOD || kind == I_ENUM || kind == I_TRAIT || kind == I_BLOCK; }

// around: for each item the one that it is in, or NONE
struct Around {
    const Item* items; const u32* around; u32 count;
    const u32* at; // how many scopes are before each item
    u32 root;
    // The closest scope around item i. NONE if there is none, and then the names are in the root, or inside of an impl.
    // Blocks do not see the names in enums and traits.
    LX u32 scope(u32 i, bool& in_impl) const {
        in_impl = false;
        const bool block = items[i].kind == I_BLOCK;
        for (u32 k = around[i]; k != NONE; k = around[k]) {
            const u32 c = items[k].kind;
            if (block ? c == I_MOD || c == I_BLOCK : is_scope(c)) return k;
            if (c == I_IMPL && !block) { in_impl = true; return NONE; }
        }
        return NONE;
    }
    LX u32 number(u32 k) const { return k == NONE ? root : root + 1 + at[k]; }
    LX u32 normal(u32 i) const { u32 k = i; while (k != NONE && items[k].kind != I_MOD) k = around[k]; return number(k); }
    LX Scope make(u32 i, u32 parent, u32 foreign) const { return {parent, normal(i), items[i].kind == I_BLOCK ? NONE : foreign + 2 * items[i].name, items[i].kind == I_BLOCK ? normal(i) : PUBLIC}; }
    // The last item that starts at or before word i
    LX u32 last_at(u32 i) const {
        u32 lo = 0, hi = count; // the first item after it
        while (lo < hi) { const u32 m = (lo + hi) / 2; if (items[m].start <= i) lo = m + 1; else hi = m; }
        return lo ? lo - 1 : NONE;
    }
    // The module or block around word i
    LX u32 scope_at(u32 i) const {
        u32 k = last_at(i);
        while (k != NONE && !(items[k].last >= i && (items[k].kind == I_MOD || items[k].kind == I_BLOCK))) k = around[k];
        return number(k);
    }
};

LX u64 name_hash(const u8* s, u32 from, u32 to) {
    if (to - from > 2 && s[from] == 'r' && s[from + 1] == '#') from += 2;
    u64 h = 0xcbf29ce484222325;
    if (to - from > 3 && s[from] == '\'' && s[from + 1] == 'r' && s[from + 2] == '#') { h = (h ^ '\'') * 0x100000001b3; from += 3; }
    for (; from < to; from++) h = (h ^ s[from]) * 0x100000001b3;
    return h ^ h >> 32;
}
LX u32 bucket(u32 module, u64 name, u32 buckets) { return (u32)((name ^ module * 0x9E3779B97F4A7C15) * 0xff51afd7ed558ccd >> 32) & (buckets - 1); }

struct Resolver : Rounds {
    Names t;
    const Meaning* known; // of the last round
    const Macro* macros; u32 macro_count;
    const u32* crate_root; // for each crate of `crates`, or NONE
    bool left;            // too deep for this

    LX bool inside(u32 m, u32 outer) const {
        for (;; m = t.scopes[m].parent) { if (m == outer) return true; if (m == NONE) return false; }
    }
    LX bool sees(u32 from, u32 vis) const { return vis == PUBLIC || inside(from, vis); }
    LX u32 narrower(u32 a, u32 b) const { return a == PUBLIC ? b : b == PUBLIC || inside(a, b) ? a : b; }
    LX u32 module(u32 res) const {
        return res == NONE ? NONE : res < t.foreign ? t.module_of[res] : (res - t.foreign) & 1 ? NONE : t.module_of[t.foreign + (res - t.foreign) / 2];
    }

    // What is called this in a module, without its glob imports. except: an import that does not count
    LX Hit direct(u32 m, u64 name, u32 space, u32 except) const {
        for (u32 e = t.head[bucket(m, name, t.buckets)]; e != NONE; e = t.next[e]) {
            const Entry& x = t.entries[e];
            if (x.name != name || x.module != m || e == except) continue;
            if (x.kind != E_DEFINED) {
                if (known[e].res[space] != NONE) return {known[e].res[space], known[e].vis[space]};
            } else {
                const u32 res = space == S_TYPE ? x.a : space == S_VALUE ? x.b : x.c;
                // The constructor can be less visible. It has its own entry then.
                if (res != NONE) return {res, x.vis};
            }
        }
        return {NONE, NONE};
    }
    // Also through glob imports, and what they import. Names that `from` cannot see do not count.
    // several: set if there are different ones
    LX Hit within(u32 m, u64 name, u32 space, u32 except, u32 from, bool& several) {
        enum { ROOM = 48 };
        u32 seen[ROOM], vis[ROOM], above[ROOM], count = 1; // above: the closest module around all those on the way
        seen[0] = m; vis[0] = PUBLIC; above[0] = NONE;
        Hit best = {NONE, NONE};
        for (u32 i = 0; i < count; i++) {
            const Hit h = direct(seen[i], name, space, except);
            if (h.res != NONE) {
                // Every module on the way has to see it.
                if (i && !sees(above[i], h.vis)) continue;
                const Hit found = {h.res, i ? narrower(vis[i], h.vis) : h.vis};
                if (!sees(from, found.vis)) continue;
                if (!i) return found;
                if (best.res == NONE) best = found;
                // The order of imports is not known here, so this takes the one with the smallest number.
                else if (best.res != found.res) { several = true; if (found.res < best.res) best = found; }
                else if (found.vis == PUBLIC || (best.vis != PUBLIC && inside(best.vis, found.vis))) best.vis = found.vis;
                continue;
            }
            for (u32 g = seen[i] < t.scope_count ? t.globs[seen[i]] : NONE; g != NONE; g = t.next[g]) {
                const u32 to = module(known[g].res[S_TYPE]);
                if (to == NONE || (i && !sees(above[i], t.entries[g].vis))) continue;
                const u32 v = i ? narrower(vis[i], t.entries[g].vis) : t.entries[g].vis;
                u32 x = i ? above[i] : m, k = 0;
                while (x != NONE && !inside(seen[i], x)) x = t.scopes[x].parent;
                while (k < count && !(seen[k] == to && vis[k] == v && above[k] == x) && !(k == 0 && to == m)) k++;
                if (k < count) continue;
                if (count == ROOM) { left = true; break; }
                seen[count] = to; vis[count] = v; above[count++] = x;
            }
        }
        return best;
    }
    // A crate that --extern or `extern crate` in the root makes known in all modules
    LX Hit crate_named(u64 name, u32 except) const {
        for (u32 e = t.head[bucket(t.root, name, t.buckets)]; e != NONE; e = t.next[e]) {
            const Entry& x = t.entries[e];
            if (x.kind == E_CRATE && x.name == name && x.module == t.root && e != except && known[e].res[S_TYPE] != NONE) return {known[e].res[S_TYPE], PUBLIC};
        }
        return direct(t.extern_prelude, name, S_TYPE, NONE);
    }
    // A name without a path before it, at word i
    LX Hit anywhere(u32 i, u32 m, u64 name, u32 space, u32 except) {
        bool several = false;
        if (space == S_MACRO) {
            for (u32 j = macro_count; j--;) if (macros[j].from < i && i < macros[j].to && same(macros[j].name, i)) return {t.foreign + 2 * macros[j].name, macros[j].exported ? PUBLIC : t.root};
        }
        Hit h;
        for (u32 x = m;; x = t.scopes[x].parent) {
            h = within(x, name, space, except, m, several);
            if (h.res != NONE) return h;
            if (x == t.scopes[m].normal || x == NONE) break; // blocks are in others, but modules do not see those around
        }
        if (space == S_MACRO) {
            h = within(MACRO_PRELUDE, name, space, NONE, m, several);
            if (h.res != NONE) return h;
        }
        if (space == S_TYPE) {
            h = crate_named(name, except);
            if (h.res != NONE) return h;
        }
        h = within(t.prelude, name, space, NONE, m, several);
        return h.res != NONE || space != S_TYPE ? h : direct(t.primitives, name, space, NONE);
    }
    LX u64 hash(u32 i) const { return name_hash(s, w[i].start, w[i].end); }

    // Where the path of an import starts: the word is a name, or one of these. Counts from module m.
    LX u32 start_of(u32 i, u32 m) const {
        const u32 c = at(i);
        if (c == K_CRATE) return s[w[i].start] == '$' ? crate_root[crate_of(i)] : t.root;
        if (c == K_SELF) return t.scopes[m].normal;
        if (c == K_SUPER) { const u32 up = t.scopes[t.scopes[m].normal].parent; return up == NONE ? NONE : t.scopes[up].normal; }
        return NONE;
    }

    // One round of import e. Paths are chains of words: path(k) is the one before.
    LX Meaning resolve(u32 e, const u32* before) {
        const Entry& x = t.entries[e];
        Meaning out = {{NONE, NONE, NONE}, {NONE, NONE, NONE}};
        if (x.kind == E_CRATE) {
            const u32 res = at(x.a) == K_SELF ? t.scopes[t.root].thing : direct(t.all_crates, hash(x.a), S_TYPE, NONE).res;
            out.res[S_TYPE] = res; out.vis[S_TYPE] = x.vis;
            return out;
        }
        // The path, backwards
        u32 path[32], count = 0;
        for (u32 k = x.a; k != NONE; k = before[k]) { if (count == 32) { left = true; return out; } path[count++] = k; }
        if (!count) { // use ::*;
            if (x.kind == E_GLOB && x.b == P_ROOT) { out.res[S_TYPE] = t.scopes[t.root].thing; out.vis[S_TYPE] = x.vis; }
            return out;
        }
        return follow(path, count, x.module, x.b, x.vis, x.kind == E_IMPORT, S_TYPE, e);
    }
    // What a path stands for, with its last word first: in `only`, or in all spaces
    LX Meaning follow(const u32* path, u32 count, u32 m, u32 start_at, u32 vis, bool all, u32 only, u32 e) {
        Meaning out = {{NONE, NONE, NONE}, {NONE, NONE, NONE}};
        u32 place = NONE; // the module where the next name is, or NONE for the first one
        bool several = false;
        const u32 words = count;
        for (; count; count--) {
            const u32 i = path[count - 1];
            const bool last = count == 1;
            u32 next = NONE;
            if (at(i) == K_CRATE || at(i) == K_SELF || at(i) == K_SUPER) {
                next = count == words ? start_of(i, m) : at(i) == K_SELF ? place : place != NONE ? t.scopes[place].parent : NONE;
                if (next != NONE && at(i) == K_SUPER && count != words) next = t.scopes[next].normal;
                if (next == NONE) return out;
                if (last) { out.res[S_TYPE] = t.scopes[next].thing; out.vis[S_TYPE] = vis; return out; }
                place = next;
                continue;
            }
            const u64 name = hash(i);
            const u32 start = count == words ? start_at : (u32)P_ANYWHERE;
            for (u32 space = 0; space < SPACES; space++) {
                if (last ? !all && space != only : space != S_TYPE) continue;
                Hit h = {NONE, NONE};
                if (start == P_ROOT) h = within(t.root, name, space, e, m, several);
                else if (!start) h = place == NONE ? anywhere(i, m, name, space, e) : within(place, name, space, e, m, several);
                if (start && h.res == NONE && space == S_TYPE) h = crate_named(name, e);
                if (last) { out.res[space] = h.res; out.vis[space] = h.res == NONE ? NONE : narrower(h.vis, vis); }
                else next = module(h.res);
            }
            if (last) return out;
            if (next == NONE) return out;
            place = next;
        }
        return out;
    }

    // What the call name!(..) at i stands for if it comes from a #[macro_export(local_inner_macros)], where it means $crate::name!(..)
    LX u32 inner_macro(u32 i) const {
        const u32 from = crate_of(i) < crate_count ? crate_root[crate_of(i)] : NONE;
        for (u32 j = 0; j < macro_count && from != NONE; j++) {
            const Macro& x = macros[j];
            if (!x.exported || x.rules == NONE || w[x.rules].start > w[i].start || w[w[x.rules].partner].start < w[i].start) continue;
            const u32 a = attribute_at(x.name - 2, "macro_export");
            return a != NONE && at(a + 1) == '(' && text(a + 2, "local_inner_macros") ? direct(from, hash(i), S_MACRO, NONE).res : NONE;
        }
        return NONE;
    }
    // The rules for the call at i, whose name is at k, or NONE if that is not known (yet). m: the module or block around it
    LX u32 rules(u32 i, u32 k, u32 m) {
        // The metadata of other crates does not tell what is public in core for macros of alloc, which is part of it here.
        if (at(i) == K_CRATE && crate_of(i) <= STD) return find(i, k, macros, macro_count);
        u32 path[32], count = (k - (path_sep(i) ? i + 2 : i)) / 3 + 1;
        if (count > 32) return NONE;
        for (u32 j = 0; j < count; j++) path[j] = k - 3 * j;
        const u32 start = !path_sep(i) ? P_ANYWHERE : crates[crate_of(k)].edition < 2018 ? P_ROOT : P_CRATES;
        u32 res = k == i ? inner_macro(i) : NONE;
        if (res == NONE) res = follow(path, count, m, start, PUBLIC, false, S_MACRO, NONE).res[S_MACRO];
        if (res == NONE) return NONE;
        const u32 word = res < t.foreign ? t.macro_word[res] : (res - t.foreign) / 2;
        if (word == NONE) return NONE;
        const u32 c = crate_of(word);
        if (c > STD) return word + 1;
        // What panic! and others are depends on the edition.
        for (u32 j = macro_count; j--;) {
            const Macro& x = macros[j];
            if (x.editions && crate_of(x.name) == c && same(x.name, word) && (x.editions == 2) == (panic_edition(i, k) >= 2021)) return x.rules;
        }
        return word + 1;
    }
};

// Finds the entries of one item. Without room for them, it only counts.
struct Collector : Rounds {
    const Scope* scopes;
    u32 root, foreign;
    Entry* entries; u32 count;
    u32* before; // for the words of paths: the word before it in the path, or NONE
    bool left;

    LX u64 hash(u32 i) const { return name_hash(s, w[i].start, w[i].end); }
    LX u32 thing(u32 word) const { return foreign + 2 * word; }
    LX void add(u32 name, u32 m, u32 kind, u32 vis, u32 a, u32 b, u32 c) {
        if (entries) entries[count] = {name == NONE ? 0 : hash(name), m, kind, vis, a, b, c};
        count++;
    }

    // The visibility that starts at word i, which becomes the word after it. none: what it is without any
    LX u32 visibility(u32& i, u32 m, u32 none) const {
        u32 k = i, vis = none;
        while (at(k) == G_VIS) k++;
        if (at(k) == K_PUB) {
            vis = PUBLIC;
            k++;
            const u32 c = at(k + 1);
            // Others in brackets are the type of a field.
            if (at(k) == '(' && (c == K_IN || ((c == K_CRATE || c == K_SELF || c == K_SUPER) && at(k + 2) == ')'))) { vis = restricted(k, m); k = after(k); }
        }
        i = at(i) == G_VIS ? after(i) : k;
        return vis;
    }
    LX u32 scope_vis(const Item& it, u32 m, u32 own) const {
        u32 k = it.start;
        return it.kind == I_BLOCK ? scopes[own].normal : visibility(k, m, scopes[m].normal == m ? m : scopes[m].vis);
    }
    LX u32 depth(u32 m) const { u32 d = 0; for (; m != root && m != NONE; m = scopes[m].parent) d++; return d; }
    // (crate), (self), (super) or (in path). Only modules around this one can be in the path, so its length tells which one.
    LX u32 restricted(u32 open, u32 m) const {
        m = scopes[m].normal;
        u32 from = 0, names = 0; // how deep the start of the path is
        for (u32 k = open + 1; k < w[open].partner; k++) {
            const u32 c = at(k);
            if (c == K_SELF) from = depth(m);
            else if (c == K_SUPER) { if (!from) from = depth(m); from -= from > 0; }
            else if (c != ':' && c != K_IN && c != K_CRATE && !invisible(c)) names++;
        }
        for (u32 d = depth(m); d > from + names; d--) m = scopes[m].parent;
        return m;
    }
    LX bool inside(u32 m, u32 outer) const {
        for (;; m = scopes[m].parent) { if (m == outer) return true; if (m == NONE) return false; }
    }
    // Skips a type in a list with commas.
    LX u32 after_comma(u32 k, u32 end) const {
        for (u32 angles = 0; k < end; k = after(k)) {
            if (at(k) == ',' && !angles) return k + 1;
            if (at(k) == '<') angles++;
            else if (at(k) == '>' && angles && !(at(k - 1) == '-' && w[k - 1].end == w[k].start)) angles--;
        }
        return end;
    }
    // A tuple can only be made where all its fields are visible.
    LX u32 fields_vis(u32 open, u32 m, u32 vis) const {
        for (u32 k = attributes(open + 1), end = w[open].partner; k < end; k = attributes(after_comma(k, end))) {
            const u32 v = visibility(k, m, scopes[m].normal);
            if (v != PUBLIC && (vis == PUBLIC || inside(v, vis))) vis = v;
        }
        return vis;
    }
    LX void variants(u32 open, u32 m) {
        for (u32 k = attributes(open + 1), end = w[open].partner; k < end; k = attributes(k + 1)) {
            while (invisible(at(k)) && at(k) != G_VIS) k++;
            const u32 first = k, vis = visibility(k, m, scopes[m].vis);
            const u32 x = k;
            while (k < end && at(k) != ',') k = after(k);
            if (!name(at(x))) continue;
            const u32 ctor = at(x + 1) == '{' ? NONE : thing(x) + 1;
            const bool closed = vis == PUBLIC && attribute(first, "non_exhaustive");
            add(x, m, E_DEFINED, vis, thing(x), closed ? NONE : ctor, NONE);
            if (closed && ctor != NONE) add(x, m, E_DEFINED, root, NONE, ctor, NONE);
        }
    }

    struct Path { u32 last, start; bool empty; };
    LX void imports(u32 from, u32 end, u32 m, u32 vis) {
        enum { DEEP = 12 };
        Path around[DEEP], path = {NONE, P_ANYWHERE, true};
        around[0] = path;
        u32 depth = 0;
        for (u32 k = from; k < end;) {
            const u32 c = at(k);
            if (invisible(c)) { k++; continue; }
            if (c == '{') { if (++depth == DEEP) { left = true; return; } around[depth] = path; k++; continue; }
            if (c == '}') { depth--; k++; continue; }
            if (c == ',') { path = around[depth]; k++; continue; }
            const bool old = path.empty && c != K_CRATE && c != K_SELF && c != K_SUPER && crates[crate_of(k)].edition < 2018;
            if (path.empty && (old || path_sep(k))) path.start = old ? P_ROOT : P_CRATES;
            path.empty = false;
            if (path_sep(k)) { k += 2; continue; }
            if (c == '*') { add(NONE, m, E_GLOB, vis, path.last, path.start, NONE); k++; continue; }
            u32 j = k + 1;
            while (invisible(at(j)) && j < end) j++;
            const bool itself = c == K_SELF && path.last != NONE;
            if (!itself && before) before[k] = path.last;
            if (!itself) path.last = k;
            if (path_sep(j)) { k = j; continue; }
            u32 called = path.last;
            if (at(j) == K_AS) { called = j + 1; while (invisible(at(called))) called++; j = called + 1; }
            // `_` as well: the methods of a trait can be used then.
            add(called, m, itself ? E_MODULE_ITSELF : E_IMPORT, vis, path.last, path.start, NONE);
            k = j;
        }
    }

    // The names that an item adds to module m. own: the module that it is
    LX void collect(const Item& it, u32 m, u32 own) {
        u32 k = it.start;
        const u32 vis = visibility(k, m, scopes[m].normal == m ? m : scopes[m].vis), x = it.name;
        if (it.kind == I_USE) { if (!attribute(it.start, "prelude_import")) imports(k + 1, it.last, m, vis); return; }
        if (x == NONE || at(x) == K_UNDERSCORE) return;
        switch (it.kind) {
        case I_EXTERN_CRATE:
            add(x, m, E_CRATE, vis, k + 2, P_ANYWHERE, NONE);
            if (m == root && attribute(it.start, "macro_use")) { if (before) before[k + 2] = NONE; add(NONE, MACRO_PRELUDE, E_GLOB, PUBLIC, k + 2, P_CRATES, NONE); }
            return;
        case I_FN: {
            add(x, m, E_DEFINED, vis, NONE, thing(x), NONE);
            // Proc macros
            const u32 derive = attribute_at(it.start, "proc_macro_derive");
            if (derive != NONE && at(derive + 1) == '(') add(derive + 2, root, E_DEFINED, PUBLIC, NONE, NONE, thing(x));
            else if (attribute(it.start, "proc_macro") || attribute(it.start, "proc_macro_attribute")) add(x, root, E_DEFINED, PUBLIC, NONE, NONE, thing(x));
            return;
        }
        case I_STATIC: case I_CONST: add(x, m, E_DEFINED, vis, NONE, thing(x), NONE); return;
        case I_MOD: case I_TYPE: case I_UNION: case I_TRAIT: case I_TRAIT_ALIAS: case I_ENUM: case I_STRUCT: add(x, m, E_DEFINED, vis, thing(x), NONE, NONE); break;
        case I_MACRO_DEF:
            if (at(x - 1) == K_MACRO) add(x, m, E_DEFINED, vis, NONE, NONE, thing(x));
            else if (attribute(it.start, "macro_export")) add(x, root, E_DEFINED, PUBLIC, NONE, NONE, thing(x));
            return;
        default: return;
        }
        if (it.kind == I_ENUM && at(it.last) == '}') variants(w[it.last].partner, own);
        if (it.kind == I_STRUCT && at(it.last) != '}') {
            u32 f = x + 1, angles = 0;
            for (; f < it.last && (angles || (at(f) != '(' && at(f) != K_WHERE)); f = after(f)) {
                if (at(f) == '<') angles++;
                else if (at(f) == '>' && !(at(f - 1) == '-' && w[f - 1].end == w[f].start)) angles--;
            }
            u32 v = vis == PUBLIC && attribute(it.start, "non_exhaustive") ? root : vis;
            if (at(f) == '(') v = fields_vis(f, m, v);
            add(x, m, E_DEFINED, v, NONE, thing(x) + 1, NONE);
        }
    }
};
