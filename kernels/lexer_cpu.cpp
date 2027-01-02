#include <cstring>
// The lexer for the CPU, for differential testing.
#include "inputs.h"
#include "checks.h"
#include <algorithm>
#include <vector>

// Reads n bytes, the last of which ends a file. out has room for a token per byte.
extern "C" u32 cpu_lex(const u8* s, u32 n, const u16* page, const u8* flags, Token* out) {
    u32 count = 0;
    Lexer l = {s, 0, {page, flags}};
    while (l.p < n) {
        Token t;
        t.start = l.p;
        t.kind = l.lex(t.suffix);
        out[count++] = t;
    }
    return count;
}

extern "C" void cpu_brackets(const Token* tokens, u32 n, u32* partner, u32* bad) {
    std::vector<u32> open;
    for (u32 i = 0, file = 0; i < n; i++) {
        const u32 kind = tokens[i].kind;
        partner[i] = NONE;
        if (opens(kind)) open.push_back(i);
        else if (closes(kind)) {
            if (open.empty()) { bad[file] = 1; continue; }
            const u32 k = open.back();
            open.pop_back();
            partner[i] = k;
            partner[k] = i;
            if (!fits(tokens[k].kind, kind)) bad[file] = 1;
        } else if (kind == T_END) {
            if (!open.empty()) bad[file] = 1;
            open.clear();
            file++;
        }
    }
}

// words has room for one per token, and items for one per word.
extern "C" u32 cpu_words(const u8* s, const Token* tokens, const u32* partner, u32 n, Word* words) {
    std::vector<u32> at(n);
    u32 count = 0;
    for (u32 i = 0; i < n; i++) { at[i] = count; count += is_word(tokens[i].kind); }
    for (u32 i = 0; i < n; i++) {
        if (!is_word(tokens[i].kind)) continue;
        Word w = {tokens[i].start, i + 1 < n ? tokens[i + 1].start : tokens[i].start + 1, 0, partner[i] == NONE ? NONE : at[partner[i]]};
        w.code = word_code(s, w.start, w.end, tokens[i].kind);
        words[at[i]] = w;
    }
    return count;
}
extern "C" u32 cpu_items(const Word* words, u32 n, Item* items) {
    u32 count = 0;
    for (u32 i = 0; i < n; ) { i = Outline{words, n}.item(i, items[count]); count += items[count].kind != I_NONE; }
    return count;
}

// Parses the insides of all items, and then of the brackets in them, and so on. Writes up to `room` nodes and
// the first node of every group, and returns how many nodes there are. The first groups are the items.
// bad: one per word, not 0 where a group starts that is not for this parser.
extern "C" u32 cpu_syntax(const u8* s, const Word* words, u32 n, const Item* items, u32 item_count, Node* nodes, u32 room, u32* bad,
                          u32* group_nodes, u32* group_total) {
    std::vector<Group> now, later;
    for (u32 i = 0; i < item_count; i++) now.push_back({items[i].start, IN_ITEM, items[i].start, NONE});
    u32 count = 0, before = 0; // groups of earlier levels
    while (!now.empty()) {
        later.clear();
        const u32 next = before + (u32)now.size();
        for (u32 k = 0; k < now.size(); k++) {
            const Group& g = now[k];
            group_nodes[before + k] = count;
            Parser p;
            Parser::Frame stack[MAX_FRAMES];
            p.stack = stack; p.max_frames = MAX_FRAMES;
            p.w = words; p.n = n; p.s = s; p.nodes = nullptr; p.groups = nullptr;
            if (!p.run(g)) { bad[g.open] = 1; continue; }
            const u32 inside = p.group_count, first = (u32)later.size();
            if (count + p.node_count > room) return ~0u;
            later.resize(first + inside);
            p.nodes = nodes + count; p.groups = later.data() + first;
            p.node_base = count; p.group_base = next + first;
            p.run(g);
            count += p.node_count;
        }
        before = next;
        now.swap(later);
    }
    *group_total = before;
    return count;
}

// Replaces comments with documentation. Returns the number of words, which are written if there is room for them.
extern "C" u32 cpu_desugar(const Word* words, u32 n, Word* out, u32 room) {
    std::vector<u32> at(n + 1);
    for (u32 i = 0; i < n; i++) at[i + 1] = at[i] + desugared(words[i].code);
    if (at[n] <= room) for (u32 i = 0; i < n; i++) desugar(words, at.data(), i, out);
    return at[n];
}

// Expands one macro call. Returns the number of words, of which up to `room` are written.
extern "C" u32 cpu_expand(const u8* s, const Word* words, u32 n, const Call* call, Word* out, u32 room, u32* outcome) {
    std::vector<Found> found(found_room(words[call->args].partner - call->args));
    Expander x;
    x.w = words; x.n = n; x.s = s; x.found = found.data(); x.room = (u32)found.size(); x.out = nullptr; x.base = 0; x.first_mark = 0;
    *outcome = x.run(*call);
    if (*outcome != X_GOOD || x.out_count > room) return x.out_count;
    x.out = out;
    x.run(*call);
    return x.out_count;
}

// Replaces the calls from word `from` on, once. Returns the number of words after that, and the calls. known: the rules for each
// word where a call starts, or null to find them by their names. marks: room for those of the calls, which get numbers from first_mark
extern "C" u32 cpu_round(const u8* s, const Word* words, u32 n, u32 from, const Crate* crates, u32 crate_count, const u32* known, Word* out, u32 room, Expansion* calls, u32* call_count,
                         u32 first_mark, Mark* marks) {
    Rounds r;
    r.w = words; r.n = n; r.s = s; r.crates = crates; r.crate_count = crate_count;
    std::vector<Macro> macros;
    std::vector<Expansion> list;
    u32 depth = 0;
    for (u32 i = 0; i < n; i++) {
        if (!depth && r.definition(i)) macros.push_back(r.macro(i));
        depth += r.step(i);
    }
    for (u32 i = 0; i < n; i++) {
        const u32 k = !depth && i >= from ? r.call(i) : NONE;
        if (k != NONE) {
            const u32 rules = known ? known[i] : r.find(i, k, macros.data(), (u32)macros.size());
            if (rules != NONE) list.push_back({i, k + 2, rules, X_GOOD, 0});
        }
        depth += r.step(i);
    }
    *call_count = (u32)list.size();
    std::vector<u32> at(n + 1);
    u32 total = 0;
    for (u32 i = 0, k = 0; i <= n;) {
        at[i] = total;
        if (k == list.size() || list[k].start != i) { total += i < n; i++; continue; }
        Expansion& e = list[k++];
        const Call c = {e.rules, e.args, crates[r.crate_of(e.rules)].edition, e.start};
        e.size = cpu_expand(s, words, n, &c, nullptr, 0, &e.outcome);
        if (e.outcome != X_GOOD) { e.size = 0; total++; i++; continue; }
        total += e.size + 2;
        for (const u32 last = words[e.args].partner; i < last;) at[++i] = total;
        i++;
    }
    if (total > room) return total;
    for (u32 i = 0, k = 0; i < n; i++) {
        if (k == list.size() || list[k].start != i) { out[at[i]] = words[i]; if (words[i].partner != NONE) out[at[i]].partner = at[words[i].partner]; continue; }
        const Expansion& e = list[k];
        calls[k] = e;
        for (u32 m = 0; m < MARKS; m++) marks[k * MARKS + m] = {0, 0, 0};
        k++;
        if (e.outcome != X_GOOD) { out[at[i]] = words[i]; continue; } // the ! follows below
        std::vector<Found> found(found_room(words[e.args].partner - e.args));
        Expander x;
        x.w = words; x.n = n; x.s = s; x.found = found.data(); x.room = (u32)found.size();
        x.out = out + at[i] + 1; x.base = at[i] + 1; x.first_mark = first_mark + (k - 1) * MARKS;
        x.run({e.rules, e.args, crates[r.crate_of(e.rules)].edition, e.start});
        for (u32 m = 0; m < MARKS; m++) marks[(k - 1) * MARKS + m] = x.mark(m);
        const u32 a = words[i].start, last = words[e.args].partner, b = words[last].end;
        out[at[i]] = {a, a, G_RESULT, at[i] + e.size + 1};
        out[at[i] + e.size + 1] = {b, b, G_RESULT + 1, at[i]};
        i = last;
    }
    for (const Expansion& e : list) if (e.outcome != X_GOOD) out[at[e.args - 1]].code = W_LEFT;
    return total;
}

// Removes what has a false condition, from word `from` on. Returns the number of words after that, and in `left` how many
// conditions are not supported.
extern "C" u32 cpu_cfg(const u8* s, const Word* words, u32 n, u32 from, const u8* set, u32 set_size, Word* out, u32* left) {
    std::vector<u32> covered(n + 2), at(n + 1);
    Conditions c;
    c.w = words; c.n = n; c.s = s; c.set = set; c.set_size = set_size;
    c.p.w = words; c.p.n = n; c.p.s = s; c.p.nodes = nullptr; c.p.groups = nullptr;
    u32 depth = 0;
    *left = 0;
    for (u32 i = 0; i < n; i++) {
        u32 a, b, e;
        if (!depth && i >= from) {
            if (c.removes(i, a, b, e)) { covered[a]++; covered[b]--; if (e != NONE) { covered[e]++; covered[e + 1]--; } }
            *left += c.left;
        }
        depth += c.step(i);
    }
    u32 total = 0;
    for (u32 i = 0, k = 0; i < n; i++) { k += covered[i]; at[i] = total; total += !k; covered[i] = k; }
    for (u32 i = 0; i < n; i++) if (!covered[i]) { Word x = words[i]; if (x.partner != NONE) x.partner = at[x.partner]; out[at[i]] = x; }
    return total;
}

// --- names ---
// Adds the items in bodies to those in modules, and the blocks with such items. Returns how many there are then.
extern "C" u32 cpu_all_items(const u8* s, const Word* words, u32 n, u32 from, const Item* items, u32 count, Item* out) {
    Finder f;
    f.w = words; f.n = n; f.s = s;
    enum : u8 { NOTHING, IN_MODULE, IN_BODY, BLOCK };
    std::vector<u8> mark(n + 1), body(n + 1);
    for (u32 i = 0; i < count; i++) { mark[items[i].start] = IN_MODULE; if (holds_items(items[i])) body[items[i].body] = 1; }
    u32 depth = 0;
    for (u32 i = 0; i < n; i++) {
        Item it;
        if (!depth && i >= from && !mark[i] && f.starts_item(i, it)) { mark[i] = IN_BODY; if (holds_items(it)) body[it.body] = 1; }
        depth += f.step(i);
    }
    for (u32 i = from; i < n; i++) {
        const u32 b = mark[i] == IN_BODY ? f.braces(i) : NONE;
        if (b != NONE && !body[b] && !mark[b]) mark[b] = BLOCK;
    }
    count = 0;
    for (u32 i = from; i < n; i++) if (mark[i]) { if (mark[i] == BLOCK) out[count++] = f.block(i); else f.item(i, out[count++]); }
    return count;
}
// items: of this crate, in order. scopes: those of other crates, the root of this one, and room for each item that is one.
// module_of: for things of other crates, and then room for each word. Returns how many entries there are.
extern "C" u32 cpu_scopes(const u8* s, const Word* words, u32 n, const Item* items, u32 count, const Crate* crates, u32 crate_count, u32 foreign, u32 root,
                          Scope* scopes, u32* module_of, u32* around, u32* scope_at, u32* item_scope, u32* own_scope, Entry* entries, u32* before, u32 room) {
    std::vector<u32> open; // items around this one
    const Around a = {items, around, count, scope_at, root};
    scope_at[0] = 0;
    for (u32 i = 0; i < count; i++) {
        while (!open.empty() && items[open.back()].last < items[i].start) open.pop_back();
        around[i] = open.empty() ? NONE : open.back();
        bool in_impl;
        a.scope(i, in_impl);
        scope_at[i + 1] = scope_at[i] + (is_scope(items[i].kind) && !in_impl);
        if (holds_items(items[i])) open.push_back(i);
    }
    for (u32 i = 0; i < count; i++) {
        bool in_impl;
        const u32 k = a.scope(i, in_impl);
        item_scope[i] = in_impl ? NONE : a.number(k);
        own_scope[i] = NONE;
        if (scope_at[i] == scope_at[i + 1]) continue;
        const u32 own = own_scope[i] = a.number(i);
        scopes[own] = a.make(i, item_scope[i], foreign);
        if (items[i].name != NONE) module_of[foreign + items[i].name] = own;
    }
    Collector c;
    c.w = words; c.n = n; c.s = s; c.crates = crates; c.crate_count = crate_count;
    c.scopes = scopes; c.root = root; c.foreign = foreign; c.entries = nullptr; c.before = nullptr; c.left = false; c.count = 0;
    for (u32 i = 0; i < count; i++) if (own_scope[i] != NONE) scopes[own_scope[i]].vis = c.scope_vis(items[i], item_scope[i], own_scope[i]);
    for (u32 i = 0; i < count; i++) if (item_scope[i] != NONE) c.collect(items[i], item_scope[i], own_scope[i]);
    if (c.left) return NONE;
    if (c.count > room) return c.count;
    c.entries = entries; c.before = before; c.count = 0;
    for (u32 i = 0; i < count; i++) if (item_scope[i] != NONE) c.collect(items[i], item_scope[i], own_scope[i]);
    return c.count;
}
extern "C" void cpu_lists(Names* t, u32* head, u32* next, u32* globs) {
    for (u32 i = 0; i < t->buckets; i++) head[i] = NONE;
    for (u32 i = 0; i < t->scope_count; i++) globs[i] = NONE;
    for (u32 e = 0; e < t->count; e++) {
        const Entry& x = t->entries[e];
        u32& list = x.kind == E_GLOB ? globs[x.module] : head[bucket(x.module, x.name, t->buckets)];
        next[e] = list; list = e;
    }
}
struct Query { u64 name; u32 module, pad; };
// Returns the number of rounds, or 0 if this is for rustc. meanings: of each entry. Then answers the questions, and finds the rules
// of the macro for each word from `from` on where a call starts that does not wait for others.
extern "C" u32 cpu_resolve(const u8* s, const Word* words, u32 n, const Crate* crates, u32 crate_count, const u32* crate_root, const Names* t, const u32* before,
                           Meaning* meanings, const Query* queries, u32 query_count, Meaning* answers, u32* several, const Around* around, u32 from, u32* rules) {
    Resolver r;
    r.w = words; r.n = n; r.s = s; r.crates = crates; r.crate_count = crate_count; r.t = *t; r.crate_root = crate_root; r.left = false;
    std::vector<Macro> macros;
    u32 depth = 0;
    for (u32 i = 0; i < n; i++) { if (!depth && r.definition(i)) macros.push_back(r.macro(i)); depth += r.step(i); }
    r.macros = macros.data(); r.macro_count = (u32)macros.size();
    std::vector<Meaning> now(t->count, Meaning{{NONE, NONE, NONE}, {NONE, NONE, NONE}}), then = now;
    u32 rounds = 0;
    for (bool changed = true; changed; rounds++) {
        if (rounds == 100) return 0;
        r.known = now.data();
        for (u32 e = 0; e < t->count; e++) if (t->entries[e].kind != E_DEFINED) then[e] = r.resolve(e, before);
        changed = memcmp(now.data(), then.data(), now.size() * sizeof(Meaning)) != 0;
        now.swap(then);
    }
    r.known = now.data();
    memcpy(meanings, now.data(), now.size() * sizeof(Meaning));
    for (u32 q = 0; q < query_count; q++) {
        several[q] = 0;
        for (u32 k = 0; k < SPACES; k++) {
            bool two = false;
            const Hit h = r.within(queries[q].module, queries[q].name, k, NONE, queries[q].module, two);
            answers[q].res[k] = h.res; answers[q].vis[k] = h.vis;
            several[q] |= two << k;
        }
    }
    for (u32 i = 0; i < n; i++) {
        const u32 k = !depth && i >= from ? r.call(i) : NONE;
        rules[i] = k != NONE ? r.rules(i, k, around->scope_at(i)) : NONE;
        depth += r.step(i);
    }
    return r.left ? 0 : rounds;
}

struct BodiesInput { const Node* nodes; const u32* groups; u32 node_count, group_count, shift, pad; const Mark* marks; const u32* foreign_constant; };
// What each node of the syntax tree stands for. The bindings are for the GPU to compare.
// What cpu_bodies makes of types. Both lists start with those of other crates.
// solve.h: the world of other crates, and questions about the types of this one
struct Asked {
    const Part* parts; const Fact* facts; const u32* lists; const Impl* impls; const u32* lang; const Question* questions; u32 part_count, list_count, impl_count, question_count;
    const Member* members; u64 member_count;
    void *typed_to, *typed_parts_to; // of nodes in bodies
    void* found_to;                  // errors: a node, and the code as part
    void *to, *parts_to; void (*keep)(void* to, const Checked* c, u32 count); void (*keep_parts)(void* to, const Part* p, u32 count);
};
// Checks what s_check left. used: how many parts there are already
extern "C" void cpu_check(const World* world, const Question* questions, u32 question_count, Checked* list, u32 count, u32 used, void* parts_to, void (*keep_parts)(void* to, const Part* p, u32 count)) {
    std::vector<u32> memory(Room::words(BIG_ROOM));
    Room room;
    room.place(memory.data(), BIG_ROOM);
    Checker x;
    u32 last = NONE;
    for (u32 i = 0; i < count; i++) {
        Checked& c = list[i];
        if (!(c.flags & 8)) continue;
        const u32 env = c.bits[0], type = c.types;
        if (env != last || !i) { x.start(*world, &room); x.environment(env); x.no_environment = x.over; last = env; }
        c.type_count = x.check(type, questions, question_count, c, room.out, room.out_room());
        c.types = used; used += c.type_count;
        keep_parts(parts_to, room.out, c.type_count);
    }
}
// The types of everything in bodies
using Keep = void (*)(void*, const Checked*, u32);
using KeepParts = void (*)(void*, const Part*, u32);
static void check_bodies(Infer& x, const Flatten& r, const World& world, const u32* jobs, u32 count, Keep keep, void* to, KeepParts keep_parts, void* parts_to) {
    enum { SIZE = 128 };
    std::vector<u32> memory(Room::words(SIZE)), type_of(r.node_count, NONE), seen(r.node_count, NONE), type_of_word(r.n, NONE);
    Room room;
    room.place(memory.data(), SIZE);
    x.f = &r; x.type_of = type_of.data(); x.seen = seen.data(); x.type_of_word = type_of_word.data();
    u32 all = 0;
    for (u32 k = 0; k < count; k++) {
        if (!x.body(world, &room, jobs[k])) continue;
        for (u32 c = 0; c < x.wrong_count; c++) { const Checked y = {x.wrong_node[c], x.wrong_code[c], x.wrong_flags[c], {}, all, 0}; keep(to, &y, 1); }
        for (u32 c = x.last_seen; c != NONE; c = seen[c]) {
            Checked y = {c, x.broken, 0, {}, all, 0};
            if (!x.broken) y.type_count = x.write(x.look(type_of[c]), room.out, room.out_room());
            all += y.type_count;
            keep(to, &y, 1); keep_parts(parts_to, room.out, y.type_count);
        }
    }
}
static void infer_types(const LocalFacts& facts, const World& world, const Asked& o, u32 impl_count) {
    Flatten r;
    (LocalFacts&)r = facts;
    const u32 nodes = r.node_count;
    std::vector<u32> up(nodes), order, head(nodes, NONE), next(nodes, NONE), named(r.n, NONE);
    for (u32 j = 0; j < nodes; j++) {
        up[j] = r.up(j);
        if (up[j] != NONE) order.push_back(j);
        const u32 i = r.variant_name(j);
        if (i != NONE) named[i] = j;
    }
    // In the order of the source. Backwards, as each goes in front
    std::sort(order.begin(), order.end(), [&](u32 a, u32 b) { return r.from(a) != r.from(b) ? r.from(a) > r.from(b) : a > b; });
    for (u32 j : order) { next[j] = head[up[j]]; head[up[j]] = j; }
    std::vector<Member> members(o.members, o.members + o.member_count);
    for (u32 j = 0; j < nodes; j++) if (r.is_member(j)) members.push_back(r.member_info(j, world.parts, head.data(), next.data()));
    u32 buckets = 1, trait_buckets = 1;
    while (buckets < members.size()) buckets *= 2;
    std::vector<u32> member_head(buckets, NONE), member_next(members.size());
    for (u32 i = (u32)members.size(); i--;) { u32& h = member_head[bucket(0, members[i].name, buckets)]; member_next[i] = h; h = i; }
    std::vector<TraitName> traits;
    for (u32 e = 0; e < r.t.count; e++) { TraitName y; if (r.trait_name(world, e, y)) traits.push_back(y); }
    while (trait_buckets < traits.size()) trait_buckets *= 2;
    std::vector<u32> trait_head(trait_buckets, NONE), trait_next(traits.size());
    for (u32 i = (u32)traits.size(); i--;) { u32& h = trait_head[bucket(traits[i].module, traits[i].trait, trait_buckets)]; trait_next[i] = h; h = i; }
    Infer x;
    x.m = {members.data(), member_head.data(), member_next.data(), buckets, traits.data(), trait_head.data(), trait_next.data(), trait_buckets};
    x.tree = {head.data(), next.data(), named.data()};
    Checks c;
    (Flatten&)c = r;
    c.tree = x.tree; c.world = &world;
    std::vector<u32> items, item_head(nodes, NONE), item_next(nodes, NONE);
    for (u32 j = 0; j < nodes; j++) if (r.outer_of(j) != NONE) items.push_back(j);
    std::sort(items.begin(), items.end(), [&](u32 a, u32 b) { return r.from(a) != r.from(b) ? r.from(a) > r.from(b) : a > b; });
    for (u32 j : items) { u32& h = item_head[r.outer_of(j)]; item_next[j] = h; h = j; }
    c.inside = {item_head.data(), item_next.data(), nullptr};
    for (u32 j = 0; j < nodes; j++) { c.check(j); for (u32 k = 0; k < c.n; k++) { const Checked y = {c.where[k], c.code[k], 0, {}, 0, 0}; o.keep(o.found_to, &y, 1); } }
    std::vector<u32> memory(Room::words(SMALL_ROOM));
    Room room;
    room.place(memory.data(), SMALL_ROOM); // as on the GPU, so that both find the same
    Overlaps q;
    q.f = &r; q.m = &x.m; q.first_impl = o.impl_count; q.impl_count = impl_count; q.member_count = (u32)members.size();
    for (u32 j = 0; j < q.jobs(); j++) { q.job(world, &room, j); if (q.code) { const Checked y = {q.node, q.code, q.word, {}, 0, 0}; o.keep(o.found_to, &y, 1); } }
    std::vector<u32> jobs;
    for (u32 j = 0; j < nodes; j++) if (r.body_of(x.tree, j) != NONE) jobs.push_back(j);
    check_bodies(x, r, world, jobs.data(), (u32)jobs.size(), o.keep, o.typed_to, o.keep_parts, o.typed_parts_to);
}
// For the bodies that the GPU leaves, with what it has made
extern "C" void cpu_infer(const on_gpu::Input* in, const Meaning* known, const on_gpu::BodiesInput* b, const on_gpu::TypesInput* x, const on_gpu::SolveInput* s, const on_gpu::InferInput* o, const u32* jobs, u32 count,
                          Keep keep, void* to, KeepParts keep_parts, void* parts_to) {
    const Flatten r = on_gpu::flatten(*in, known, *b, *x, *s);
    Infer c;
    c.m = o->m; c.tree = o->tree;
    check_bodies(c, r, s->world, jobs, count, keep, to, keep_parts, parts_to);
}
static void check_types(const Types& types, const std::vector<Part>& written, const u32* written_at, const Asked& o) {
    LocalFacts r;
    (Types&)r = types;
    const u32 foreign = r.t.foreign, nodes = r.node_count;
    std::vector<u32> hidden_at(nodes);
    u32 items = r.items = r.around.count;
    for (u32 j = 0; j < nodes; j++) { hidden_at[j] = items - r.items; items += r.hides(j); }
    r.hidden_at = hidden_at.data();
    std::vector<Part> parts(o.parts, o.parts + o.part_count); parts.insert(parts.end(), written.begin(), written.end());
    std::vector<Fact> facts(o.facts, o.facts + foreign); facts.resize(foreign + items);
    std::vector<u32> lists(o.lists, o.lists + o.list_count), fact_at(r.n, NONE);
    std::vector<Impl> impls(o.impls, o.impls + o.impl_count);
    r.written = written.data(); r.written_at = written_at; r.first_part = o.part_count; r.foreign_facts = o.facts;
    std::vector<std::vector<u32>> conds(items), members(items);
    for (u32 j = 0; j < nodes; j++) {
        const u32 c = r.condition_of(j), m = r.member_of(j);
        if (c != NONE) conds[c].push_back(r.place(j));
        if (m != NONE) { u32 x[2]; r.member(j, x); members[m].insert(members[m].end(), x, x + r.member_size(j)); }
        if (r.hides(j)) { const u32 i = foreign + r.items + hidden_at[j]; facts[i] = r.hidden_fact(j); fact_at[r.hidden_word(j)] = i; }
        if (r.kind(j) != N_ITEM || r.which[j] == NONE) continue;
        const u32 i = r.which[j];
        facts[foreign + i] = r.fact(j);
        if (r.around.items[i].name != NONE) fact_at[r.around.items[i].name] = foreign + i;
        const u32 more = r.impls_of(j, nullptr);
        impls.resize(impls.size() + more);
        r.impls_of(j, impls.data() + impls.size() - more);
    }
    for (u32 i = 0; i < items; i++) {
        Fact& f = facts[foreign + i];
        f.conds = (u32)lists.size(); f.cond_count = (u32)conds[i].size(); lists.insert(lists.end(), conds[i].begin(), conds[i].end());
        f.list = (u32)lists.size(); f.list_count = (u32)members[i].size(); lists.insert(lists.end(), members[i].begin(), members[i].end());
    }
    for (u32 i = 0; i < items; i++) if (!(facts[foreign + i].flags & W_ADT)) facts[foreign + i].list_count /= 2;
    u32 buckets = 1;
    while (buckets < impls.size()) buckets *= 2;
    std::vector<u32> head(buckets, NONE), next(impls.size()), trait_head(buckets, NONE), trait_next(impls.size());
    for (u32 i = (u32)impls.size(); i--;) {
        u32 &a = head[impl_bucket(impls[i].trait, impls[i].key, buckets)], &b = trait_head[impl_bucket(impls[i].trait, 0, buckets)];
        next[i] = a; a = i; trait_next[i] = b; b = i;
    }
    const World world = {parts.data(), facts.data(), fact_at.data(), foreign, lists.data(), impls.data(), head.data(), next.data(), trait_head.data(), trait_next.data(), buckets, o.lang};
    std::vector<u32> memory(Room::words(BIG_ROOM));
    Room room;
    room.place(memory.data(), BIG_ROOM);
    Checker x;
    u32 all = 0;
    for (u32 j = 0; j < nodes; j++) {
        const u32 count = r.checked_parts(j);
        if (!count) continue;
        x.start(world, &room);
        x.environment(r.fact_of(r.kind(j) == N_ITEM ? j : r.owner[j]));
        x.no_environment = x.over;
        for (u32 k = 0; k < count; k++) {
            Checked c = {j, k, 0, {}, all, 0};
            u32 at;
            x.parts_of(r.place(j), k, at, r.item_kind(j) == I_FN);
            c.type_count = x.check(at, o.questions, o.question_count, c, room.out, room.out_room());
            all += c.type_count;
            o.keep(o.to, &c, 1); o.keep_parts(o.parts_to, room.out, c.type_count);
        }
    }
    infer_types(r, world, o, (u32)impls.size());
}
struct Lowered { const Asked* asked; const Info* info; const u32 *defaults, *supers; const Term* terms; u32 term_count, arg_count; const u32* args; u32* at; void* to; void (*keep)(void* to, const Part* out, u32 count); };
static bool lower_types(const Bodies& b, const Answer* answers, const u32* node_of, const Lowered& o) {
    const u32 count = b.node_count;
    Types r;
    (Bodies&)r = b;
    r.answers = answers; r.foreign_terms = o.terms;
    std::vector<u32> rank(count + 1), param_at, made_head(count, NONE), made_next(count, NONE), bound_head(count, NONE), bound_next(count, NONE), param_node(b.n, NONE);
    for (u32 j = 0; j < count; j++) { rank[j] = (u32)param_at.size(); if (r.is_param(j)) { param_at.push_back(j); param_node[r.from(j)] = j; } }
    rank[count] = (u32)param_at.size();
    r.l = {rank.data(), param_at.data(), made_head.data(), made_next.data(), bound_head.data(), bound_next.data(), node_of, param_node.data(), o.info, o.defaults, o.supers, o.term_count, o.term_count + count};
    for (u32 j = 0; j < count; j++) { const u32 f = r.made_for(j); if (f != NONE) { made_next[j] = made_head[f]; made_head[f] = j; } }
    for (u32 j = count; j--;) { const u32 k = r.bound_key(j); if (k != NONE) { bound_next[j] = bound_head[k]; bound_head[k] = j; } }
    std::vector<u32> term_at(count + 1), arg_at(count + 1);
    r.terms = nullptr; r.args = nullptr; r.next_term = r.next_arg = 0;
    u32 extra = o.term_count + count, args = o.arg_count;
    for (u32 j = 0; j < count; j++) { term_at[j] = extra; arg_at[j] = args; r.lower(j); extra += r.made; args += r.used; }
    std::vector<Term> terms(o.terms, o.terms + o.term_count); terms.resize(extra);
    std::vector<u32> all_args(o.args, o.args + o.arg_count); all_args.resize(args);
    std::vector<Part> out;
    r.terms = terms.data(); r.args = all_args.data();
    for (u32 j = 0; j < count; j++) { r.next_term = term_at[j]; r.next_arg = arg_at[j]; r.lower(j); }
    Writer x;
    x.terms = r.terms; x.args = r.args;
    for (u32 pass = 0; pass < 2; pass++) {
        u32 at = 0;
        for (u32 j = 0; j < count; j++) { o.at[j] = at; if (Types::has_signature(r.kind(j), r.answers[j])) at += x.write(Types::signature(r.kind(j), r.term(j), term_at[j]), pass ? out.data() + at : nullptr, pass ? o.at[j + 1] - at : 0); }
        o.at[count] = at;
        out.resize(at);
    }
    o.keep(o.to, out.data(), (u32)out.size());
    if (o.asked && !r.left) check_types(r, out, o.at, *o.asked);
    return r.left;
}
extern "C" void cpu_bodies(const u8* s, const Word* words, u32 n, const Crate* crates, u32 crate_count, const u32* crate_root, const Names* t, const Meaning* known, const Around* around,
                           const BodiesInput* in, u32* constant, Binding* bindings, Answer* answers, u32* left, Lowered* types) {
    const u32 count = in->node_count;
    std::vector<Macro> macros;
    Bodies r;
    r.w = words; r.n = n; r.s = s; r.crates = crates; r.crate_count = crate_count; r.t = *t; r.crate_root = crate_root; r.left = false; r.known = known;
    u32 depth = 0;
    for (u32 i = 0; i < n; i++) { if (!depth && r.definition(i)) macros.push_back(r.macro(i)); depth += r.step(i); }
    r.macros = macros.data(); r.macro_count = (u32)macros.size();
    std::vector<u32> parent(count, NONE), owner(count, NONE), which(count, NONE), node_of(around->count, NONE), next(count, NONE);
    u32 buckets = 1;
    while (buckets < count) buckets *= 2;
    std::vector<u32> head(buckets, NONE);
    r.nodes = in->nodes; r.node_count = count; r.groups = in->groups; r.group_count = in->group_count; r.shift = in->shift; r.marks = in->marks; r.foreign_constant = in->foreign_constant;
    r.parent = parent.data(); r.owner = owner.data(); r.which = which.data(); r.around = *around; r.constant = constant;
    r.bindings = bindings; r.binding_head = head.data(); r.binding_next = next.data(); r.binding_buckets = buckets;
    for (u32 j = 0; j < count; j++) {
        r.tell(j, parent.data());
        if (r.kind(j) == N_ITEM) { which[j] = r.item_at(r.from(j)); if (which[j] != NONE) node_of[which[j]] = j; }
    }
    for (u32 j = 0; j < count; j++) owner[j] = r.find_owner(j, node_of.data());
    for (u32 j = 0; j < count; j++) constant[j] = r.find_constant(j);
    for (u32 j = 0; j < count; j++) {
        bindings[j] = r.binding(j);
        if (bindings[j].kind == B_NONE) continue;
        u32& list = head[r.binding_bucket(bindings[j].item, bindings[j].name)];
        next[j] = list; list = j;
    }
    for (u32 j = 0; j < count; j++) answers[j] = r.answer(j);
    *left = r.left;
    if (types) *left |= lower_types(r, answers, node_of.data(), *types);
}
