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
    x.w = words; x.n = n; x.s = s; x.found = found.data(); x.room = (u32)found.size(); x.out = nullptr;
    *outcome = x.run(*call);
    if (*outcome != X_GOOD || x.out_count > room) return x.out_count;
    x.out = out;
    x.run(*call);
    return x.out_count;
}
