// The lexer for the CPU, for differential testing.
#include "lexer.h"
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
