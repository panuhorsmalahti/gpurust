// The tokens of Rust, exactly as rustc_lexer has them. `lex` finds the token that starts at any given
// place, which is all that the CPU and GPU builds share: the first goes from token to token, the second
// runs it for every byte and then finds out which ones are starts.
#pragma once
#ifdef __CUDACC__
#define LX __host__ __device__ inline
#else
#define LX inline
#endif
typedef unsigned char u8; typedef unsigned short u16; typedef unsigned int u32; typedef int i32; typedef unsigned long long u64; typedef long long i64;

// One-symbol tokens have the symbol as their kind.
enum Kind : u32 {
    T_LINE_COMMENT = 0,  // + DOC_*
    T_BLOCK_COMMENT,     // + DOC_* + DONE
    T_SPACE, T_IDENT, T_INVALID_IDENT, T_RAW_IDENT, T_FORCED_KEYWORD, T_UNKNOWN_PREFIX, T_UNKNOWN_PREFIX_LIFETIME,
    T_RAW_LIFETIME, T_GUARDED_PREFIX,
    T_LIFETIME,          // + DONE if it starts with a number
    T_UNKNOWN,
    T_INT, T_FLOAT,      // + base << 16, + DONE without digits (in the exponent)
    T_CHAR, T_BYTE, T_STR, T_BYTE_STR, T_C_STR,         // + DONE
    T_RAW_STR, T_RAW_BYTE_STR, T_RAW_C_STR,             // + DONE + number of # << 16
    T_END = 255,         // between files
    DOC_OUTER = 1 << 8, DOC_INNER = 2 << 8, DONE = 4 << 8,
};
#define END_BYTE 0xFF    // never part of UTF-8

// Unicode properties of characters, in pages of 256 that `page` numbers.
enum { ID_START = 1, ID_CONTINUE = 2, EMOJI = 4 };
struct Tables { const u16* page; const u8* flags; };

// Bytes where a scan stops. All include END_BYTE.
enum Stop : u32 { AT_LINE_END, AT_QUOTE, AT_QUOTE_OR_ESCAPE, AT_STAR_OR_SLASH, NOT_IN_NAME, NOT_SPACE, STOPS };
LX bool stops(u32 which, u8 c) {
    if (c == END_BYTE) return true;
    switch (which) {
    case AT_LINE_END: return c == '\n';
    case AT_QUOTE: return c == '"';
    case AT_QUOTE_OR_ESCAPE: return c == '"' || c == '\\';
    case AT_STAR_OR_SLASH: return c == '*' || c == '/';
    // These two also stop at all other characters that are not ASCII.
    case NOT_IN_NAME: return !((c | 32u) - 'a' < 26 || c - '0' < 10u || c == '_');
    default: return !(c - 9u < 5 || c == ' ');
    }
}

// For the GPU, where a thread would take long to step through a long token. For every kind of stop and 64
// bytes: a bit for each that is one, and the next 64 bytes that have any.
struct Skips { const u64* mask; const u32* next; u32 groups; };

struct Token { u32 start, kind, suffix; }; // where the suffix of a literal starts in it

// Brackets. Each has a partner, or NONE. Files are bad if a bracket in them has none, or one of another shape.
#define NONE ~0u
// Macros put invisible brackets around what a variable stands for, so that it stays one thing, whatever is next to
// it. The codes tell what it is. Each has an odd one for the end.
enum InvisibleGroup : u32 {
    G_FIRST = 400, G_EXPR = G_FIRST, G_EXPR_LITERAL = 402, G_LITERAL = 404, G_BLOCK = 406, G_PATH = 408, G_TYPE = 410, G_TYPE_PATH = 412,
    G_PAT = 414, G_STMT = 416, G_ITEM = 418, G_VIS = 420, G_META = 422,
    G_RESULT = 424, // what a macro call became
    G_LAST = G_RESULT + 1,
};
LX bool invisible(u32 code) { return code >= G_FIRST && code <= G_LAST; }
LX bool opens(u32 kind) { return kind == '(' || kind == '[' || kind == '{' || (invisible(kind) && !(kind & 1)); }
LX bool closes(u32 kind) { return kind == ')' || kind == ']' || kind == '}' || (invisible(kind) && kind & 1); }
LX bool fits(u32 open, u32 close) { return close == (open == '(' ? ')' : open + 2); }

struct Lexer {
    const u8* s;
    u32 p;
    Tables t;
#ifdef __CUDACC__
    Skips skips;
    LX void eat_to(u32 which) {
        const u32 k = which * skips.groups, g = p / 64;
        u64 m = skips.mask[k + g] >> (p & 63);
        if (m) { p += __ffsll(m) - 1; return; }
        const u32 to = skips.next[k + g];
        p = (to - k) * 64 + __ffsll(skips.mask[to]) - 1;
    }
#else
    LX void eat_to(u32 which) { while (!stops(which, s[p])) p++; }
#endif

    LX bool eof() const { return s[p] == END_BYTE; }
    // The character at i, and how many bytes it has
    LX u32 at(u32 i, u32& n) const {
        const u32 a = s[i];
        if (a < 0x80) { n = 1; return a; }
        if (a == END_BYTE) { n = 0; return 0; }
        if (a < 0xE0) { n = 2; return (a & 31) << 6 | (s[i + 1] & 63); }
        if (a < 0xF0) { n = 3; return (a & 15) << 12 | (s[i + 1] & 63) << 6 | (s[i + 2] & 63); }
        n = 4;
        return (a & 7) << 18 | (s[i + 1] & 63) << 12 | (s[i + 2] & 63) << 6 | (s[i + 3] & 63);
    }
    LX u32 first() const { u32 n; return at(p, n); }
    LX u32 second() const { u32 n, m; at(p, n); return at(p + n, m); }
    LX u32 third() const { u32 n, m, k; at(p, n); at(p + n, m); return at(p + n + m, k); }
    LX void bump() { u32 n; at(p, n); p += n; }

    LX u32 flags(u32 c) const {
        if (c < 0x80) {
            if ((c | 32) - 'a' < 26 || c == '_') return ID_START | ID_CONTINUE;
            return c - '0' < 10 ? ID_CONTINUE : 0;
        }
        return c < 0x110000 ? t.flags[t.page[c >> 8] << 8 | (c & 255)] : 0;
    }
    LX bool starts_id(u32 c) const { return flags(c) & ID_START; }
    LX bool emoji(u32 c) const { return flags(c) & EMOJI; }
    LX static bool digit(u32 c) { return c - '0' < 10; }
    LX static bool space(u32 c) {
        return c - 9 < 5 || c == ' ' || c == 0x85 || c == 0x200E || c == 0x200F || c == 0x2028 || c == 0x2029;
    }

    // Only for names: which includes ID_CONTINUE.
    LX void eat_flags(u32 which) {
        for (;;) {
            eat_to(NOT_IN_NAME);
            if (s[p] < 0x80) return;
            u32 n;
            if (!(flags(at(p, n)) & which)) return;
            p += n;
        }
    }
    LX void eat_identifier() { if (starts_id(first())) eat_flags(ID_CONTINUE); }

    LX u32 line_comment() {
        p++;
        const u32 doc = s[p] == '!' ? DOC_INNER : s[p] == '/' && s[p + 1] != '/' ? DOC_OUTER : 0;
        eat_to(AT_LINE_END);
        return T_LINE_COMMENT | doc;
    }
    LX u32 block_comment() {
        p++;
        const u32 doc = s[p] == '!' ? DOC_INNER : s[p] == '*' && s[p + 1] != '*' && s[p + 1] != '/' ? DOC_OUTER : 0;
        for (u32 depth = 1; eat_to(AT_STAR_OR_SLASH), !eof(); ) {
            const u8 c = s[p++];
            if (c == '/' && s[p] == '*') { p++; depth++; }
            else if (c == '*' && s[p] == '/') { p++; if (!--depth) return T_BLOCK_COMMENT | doc | DONE; }
        }
        return T_BLOCK_COMMENT | doc;
    }
    LX u32 invalid_ident() { eat_flags(ID_CONTINUE | EMOJI); return T_INVALID_IDENT; }
    LX u32 ident() {
        eat_flags(ID_CONTINUE);
        const u32 c = first();
        if (c == '#' || c == '"' || c == '\'') return T_UNKNOWN_PREFIX;
        return emoji(c) ? invalid_ident() : (u32)T_IDENT;
    }
    LX bool single_quoted() {
        if (second() == '\'' && first() != '\\') { bump(); bump(); return true; }
        while (!eof()) {
            const u8 c = s[p];
            if (c == '\'') { p++; return true; }
            if (c == '/' || (c == '\n' && s[p + 1] != '\'')) return false;
            if (c == '\\') p++;
            bump();
        }
        return false;
    }
    LX bool double_quoted() {
        while (eat_to(AT_QUOTE_OR_ESCAPE), !eof()) {
            const u8 c = s[p++];
            if (c == '"') return true;
            if (c == '\\' && (s[p] == '\\' || s[p] == '"')) p++;
        }
        return false;
    }
    // After the r. Gives what to add to the kind.
    LX u32 raw_string() {
        u32 hashes = 0;
        while (s[p] == '#') { p++; hashes++; }
        if (s[p] != '"') { bump(); return 0; }
        p++;
        for (;;) {
            eat_to(AT_QUOTE);
            if (eof()) return 0;
            p++;
            u32 n = 0;
            while (n < hashes && s[p] == '#') { p++; n++; }
            if (n == hashes) return hashes < 256 ? DONE | hashes << 16 : 0;
        }
    }
    LX u32 literal(u32 kind, bool done, u32 from, u32& suffix) {
        suffix = p - from;
        if (done) eat_identifier();
        return kind | (done ? DONE : 0);
    }
    LX u32 raw_literal(u32 kind, u32 from, u32& suffix) {
        const u32 more = raw_string();
        return literal(kind, more != 0, from, suffix) | more;
    }
    LX bool decimal_digits() { bool any = false; for (;; p++) { if (digit(s[p])) any = true; else if (s[p] != '_') return any; } }
    LX bool hex_digits() { bool any = false; for (;; p++) { if (digit(s[p]) || (s[p] | 32u) - 'a' < 6) any = true; else if (s[p] != '_') return any; } }
    LX u32 exponent() { p++; if (s[p] == '-' || s[p] == '+') p++; return decimal_digits() ? 0 : DONE; }
    LX u32 number(u32 digit0) {
        u32 base = 10;
        if (digit0 == '0') {
            const u8 c = s[p];
            if (c == 'b' || c == 'o' || c == 'x') {
                base = c == 'b' ? 2 : c == 'o' ? 8 : 16;
                p++;
                if (!(c == 'x' ? hex_digits() : decimal_digits())) return T_INT | base << 16 | DONE;
            } else if (digit(c) || c == '_') decimal_digits();
            else if (c != '.' && c != 'e' && c != 'E') return T_INT | base << 16;
        } else decimal_digits();
        if (s[p] == '.' && s[p + 1] != '.' && !starts_id(second())) {
            p++;
            u32 empty = 0;
            if (digit(s[p])) { decimal_digits(); if ((s[p] | 32) == 'e') empty = exponent(); }
            return T_FLOAT | base << 16 | empty;
        }
        if ((s[p] | 32) == 'e') { const u32 empty = exponent(); return T_FLOAT | base << 16 | empty; }
        return T_INT | base << 16;
    }
    LX u32 quote(u32 from, u32& suffix) {
        const u32 c = first(), next = second();
        bool invalid = digit(c) || emoji(c);
        if (next == '\'' || !(starts_id(c) || invalid)) { const bool done = single_quoted(); return literal(T_CHAR, done, from, suffix); }
        if (c == 'r' && next == '#' && starts_id(third())) { p += 2; eat_flags(ID_CONTINUE); return T_RAW_LIFETIME; }
        bump();
        invalid |= ident() == T_INVALID_IDENT;
        if (s[p] == '\'') { p++; suffix = p - from; return T_CHAR | DONE; }
        if (s[p] == '#' && !digit(c)) return T_UNKNOWN_PREFIX_LIFETIME;
        return T_LIFETIME | (invalid ? DONE : 0);
    }

    // Reads the token at p, and leaves p after it.
    LX u32 lex(u32& suffix) {
        const u32 from = p;
        suffix = 0;
        u32 n;
        const u32 c = at(p, n);
        if (n == 0) { p++; return T_END; }
        p += n;
        const u8 a = s[p];
        switch (c) {
        case '/': return a == '/' ? line_comment() : a == '*' ? block_comment() : c;
        case 'r':
            if (a == '#' && starts_id(second())) { p++; eat_identifier(); return T_RAW_IDENT; }
            return a == '#' || a == '"' ? raw_literal(T_RAW_STR, from, suffix) : ident();
        case 'k':
            if (a == '#' && starts_id(second())) { p++; eat_identifier(); return T_FORCED_KEYWORD; }
            return ident();
        case 'b': case 'c':
            if (c == 'b' && a == '\'') { p++; const bool done = single_quoted(); return literal(T_BYTE, done, from, suffix); }
            if (a == '"') { p++; const bool done = double_quoted(); return literal(c == 'b' ? T_BYTE_STR : T_C_STR, done, from, suffix); }
            if (a == 'r' && (s[p + 1] == '"' || s[p + 1] == '#')) { p++; return raw_literal(c == 'b' ? T_RAW_BYTE_STR : T_RAW_C_STR, from, suffix); }
            return ident();
        case '#': if (a == '"' || a == '#') { p++; return T_GUARDED_PREFIX; } return c;
        case '\'': return quote(from, suffix);
        case '"': { const bool done = double_quoted(); return literal(T_STR, done, from, suffix); }
        case ';': case ',': case '.': case '(': case ')': case '{': case '}': case '[': case ']': case '@': case '~': case '?':
        case ':': case '$': case '=': case '!': case '<': case '>': case '-': case '&': case '|': case '+': case '*': case '^':
        case '%': return c;
        }
        if (space(c)) { while (eat_to(NOT_SPACE), space(at(p, n))) p += n; return T_SPACE; }
        if (starts_id(c)) return ident();
        if (digit(c)) { const u32 kind = number(c); suffix = p - from; eat_identifier(); return kind; }
        return emoji(c) ? invalid_ident() : (u32)T_UNKNOWN;
    }
};
