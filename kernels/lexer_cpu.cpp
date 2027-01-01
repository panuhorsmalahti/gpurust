// The lexer for the CPU, for differential testing.
#include "lexer.h"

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
