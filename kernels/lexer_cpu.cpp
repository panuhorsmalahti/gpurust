// The lexer for the CPU, for differential testing.
#include "macros.h"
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
    x.w = words; x.n = n; x.s = s; x.found = found.data(); x.room = (u32)found.size(); x.out = nullptr; x.base = 0;
    *outcome = x.run(*call);
    if (*outcome != X_GOOD || x.out_count > room) return x.out_count;
    x.out = out;
    x.run(*call);
    return x.out_count;
}

// Replaces the calls from word `from` on, once. Returns the number of words after that, and the calls.
extern "C" u32 cpu_round(const u8* s, const Word* words, u32 n, u32 from, const Crate* crates, u32 crate_count, Word* out, u32 room, Expansion* calls, u32* call_count) {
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
            const u32 rules = r.find(i, k, macros.data(), (u32)macros.size());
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
        calls[k++] = e;
        if (e.outcome != X_GOOD) { out[at[i]] = words[i]; continue; } // the ! follows below
        std::vector<Found> found(found_room(words[e.args].partner - e.args));
        Expander x;
        x.w = words; x.n = n; x.s = s; x.found = found.data(); x.room = (u32)found.size();
        x.out = out + at[i] + 1; x.base = at[i] + 1;
        x.run({e.rules, e.args, crates[r.crate_of(e.rules)].edition, e.start});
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
