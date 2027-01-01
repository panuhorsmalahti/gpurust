// The lexer for the CPU, for differential testing.
#include "items.h"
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
