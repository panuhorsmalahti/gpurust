// The outline of a file: its items, and those in modules, traits, implementations and extern blocks, but
// not in function bodies. `item` reads the item that starts at any given place, and tells where the next
// one would be, which for a module is inside it. So a file is one chain of items, like one of tokens.
#pragma once
#include "lexer.h"

// A token that the parser sees: no spaces or ordinary comments. code is the kind, or a keyword.
// mark: which macro wrote it (struct Mark in macros.h), or 0
struct Word { u32 start, end, code, partner, mark; };

enum Keyword : u32 {
    K_USE = 256, K_PUB, K_FN, K_CONST, K_ASYNC, K_UNSAFE, K_SAFE, K_EXTERN, K_STATIC, K_MUT, K_STRUCT, K_UNION, K_ENUM, K_TRAIT,
    K_AUTO, K_IMPL, K_MOD, K_TYPE, K_MACRO, K_MACRO_RULES, K_DEFAULT, K_FINAL, K_CRATE, K_SELF, K_SUPER, K_GEN, K_REUSE, K_IN, K_WHERE,
    K_DYN, K_AS, K_ELSE, K_REF, K_SELF_TYPE, K_UNDERSCORE, K_TRUE, K_FALSE, K_AWAIT, K_RAW, K_PIN, K_FOR,
    // These can only start an expression.
    K_FIRST_EXPR, K_IF = K_FIRST_EXPR, K_MATCH, K_WHILE, K_LOOP, K_LET, K_RETURN, K_BREAK, K_CONTINUE, K_MOVE, K_YIELD, K_BECOME, K_TRY, K_DO, K_LAST_EXPR = K_DO,
};
LX constexpr u64 pack(const char* s) { u64 v = 0; for (u32 i = 0; i < 8 && s[i]; i++) v |= (u64)(u8)s[i] << (8 * i); return v; }
enum { W_DOC = T_LINE_COMMENT, W_INNER_DOC = T_BLOCK_COMMENT }; // codes of both kinds of comments with documentation
LX u32 word_code(const u8* s, u32 start, u32 end, u32 kind) {
    if ((kind & 255) <= T_BLOCK_COMMENT) return kind & DOC_INNER ? W_INNER_DOC : W_DOC;
    kind &= 255;
    const u32 n = end - start;
    if (kind == T_RAW_LIFETIME) return T_LIFETIME;
    if (kind != T_IDENT || n > 11) return kind;
    if (n == 1) return s[start] == '_' ? (u32)K_UNDERSCORE : kind;
    u64 v = 0;
    for (u32 i = 0; i < 8 && i < n; i++) v |= (u64)s[start + i] << (8 * i);
    if (n > 8) return n == 11 && v == pack("macro_ru") && s[start + 8] == 'l' && s[start + 9] == 'e' && s[start + 10] == 's' ? (u32)K_MACRO_RULES : kind;
#define WORD(text, code) case pack(text): return code;
    switch (v) {
    WORD("use", K_USE) WORD("pub", K_PUB) WORD("fn", K_FN) WORD("const", K_CONST) WORD("async", K_ASYNC) WORD("unsafe", K_UNSAFE)
    WORD("safe", K_SAFE) WORD("extern", K_EXTERN) WORD("static", K_STATIC) WORD("mut", K_MUT) WORD("struct", K_STRUCT)
    WORD("union", K_UNION) WORD("enum", K_ENUM) WORD("trait", K_TRAIT) WORD("auto", K_AUTO) WORD("impl", K_IMPL) WORD("mod", K_MOD)
    WORD("type", K_TYPE) WORD("macro", K_MACRO) WORD("default", K_DEFAULT) WORD("final", K_FINAL) WORD("crate", K_CRATE)
    WORD("self", K_SELF) WORD("super", K_SUPER) WORD("gen", K_GEN) WORD("reuse", K_REUSE) WORD("in", K_IN) WORD("where", K_WHERE)
    WORD("dyn", K_DYN) WORD("as", K_AS) WORD("else", K_ELSE) WORD("ref", K_REF) WORD("do", K_DO) WORD("Self", K_SELF_TYPE)
    WORD("true", K_TRUE) WORD("false", K_FALSE) WORD("await", K_AWAIT) WORD("raw", K_RAW) WORD("pin", K_PIN) WORD("for", K_FOR)
    WORD("if", K_IF) WORD("match", K_MATCH) WORD("while", K_WHILE) WORD("loop", K_LOOP) WORD("let", K_LET) WORD("return", K_RETURN)
    WORD("break", K_BREAK) WORD("continue", K_CONTINUE) WORD("move", K_MOVE) WORD("yield", K_YIELD) WORD("become", K_BECOME) WORD("try", K_TRY)
    }
#undef WORD
    return kind;
}
LX bool is_word(u32 kind) {
    kind &= ~DONE;
    return kind != T_SPACE && kind != T_LINE_COMMENT && kind != T_BLOCK_COMMENT;
}

enum ItemKind : u32 {
    I_NONE, // the end of a module or file
    I_UNKNOWN, I_EXTERN_CRATE, I_USE, I_STATIC, I_CONST, I_CONST_BLOCK, I_FN, I_MOD, I_FOREIGN_MOD, I_TYPE, I_ENUM, I_STRUCT, I_UNION,
    I_TRAIT, I_TRAIT_ALIAS, I_IMPL, I_MACRO_CALL, I_MACRO_DEF,
    I_GROUP, // an item from a variable of a macro
    I_BLOCK, // not an item, but braces with items in them, like the body of a function (resolve.h)
};
// Words: start and last are of the item without attributes, body is the { of a container or function. name
// and body can be NONE.
struct Item { u32 kind, start, last, name, body; };

struct Outline {
    const Word* w;
    u32 n;

    LX u32 at(u32 i) const { return i < n ? w[i].code : (u32)T_END; }
    LX static bool ident(u32 c) { return c == T_IDENT || c == T_RAW_IDENT; }
    // Words that are only keywords in some places
    LX static bool name(u32 c) { return ident(c) || c == K_SAFE || c == K_UNION || c == K_AUTO || c == K_MACRO_RULES || c == K_DEFAULT || c == K_REUSE || c == K_GEN || c == K_ASYNC
        || c == K_DYN || c == K_TRY || c == K_RAW || c == K_PIN || c == K_UNDERSCORE || c == K_AWAIT; }
    LX static bool string(u32 c) { return c == T_STR || c == T_RAW_STR; }
    LX bool path_sep(u32 i) const { return at(i) == ':' && at(i + 1) == ':' && w[i].end == w[i + 1].start; }
    LX u32 after(u32 i) const { return opens(at(i)) && w[i].partner != NONE ? w[i].partner + 1 : i + 1; }

    // The next ; or, outside of <>, {. NONE if everything ends before.
    LX u32 until(u32 i, bool brace) const {
        for (u32 angles = 0; ; i = after(i)) {
            const u32 c = at(i);
            if (c == ';' || (brace && (c == '{' || c == G_BLOCK) && !angles)) return i;
            if (c == T_END || closes(c)) return NONE;
            if (c == '<') angles++;
            else if (c == '>' && angles && !(at(i - 1) == '-' && w[i - 1].end == w[i].start)) angles--;
        }
    }
    LX u32 attributes(u32 i) const {
        for (;;) {
            const u32 c = at(i);
            if (c == W_DOC || c == W_INNER_DOC) { i++; continue; }
            if (c != '#') return i;
            const u32 k = i + 1 + (at(i + 1) == '!');
            if (at(k) != '[') return i;
            i = after(k);
        }
    }

    // Reads the item at i, and returns where the next one starts.
    LX u32 item(u32 i, Item& out) const {
        const u32 next = read(i, out);
        if (out.kind == I_UNKNOWN) { out.last = out.start; out.name = out.body = NONE; }
        return next;
    }
    // After the string that can follow extern
    LX u32 abi(u32 i) const { return string(at(i)) ? i + 1 : at(i) == G_LITERAL || at(i) == G_EXPR_LITERAL ? after(i) : i; }
    LX u32 read(u32 i, Item& out) const {
        const u32 before = i;
        i = attributes(i);
        out.start = i; out.last = i; out.name = NONE; out.body = NONE;
        if (at(i) == T_END || at(i) == '}' || at(i) == G_ITEM + 1 || at(i) == G_RESULT + 1) {
            // Attributes that belong to nothing are an error.
            out.kind = I_NONE;
            for (u32 k = before; k < i; k = after(k)) if (at(k) == W_DOC || (at(k) == '#' && at(k + 1) == '[')) out.kind = I_UNKNOWN;
            return i + 1 + (at(i) == G_RESULT + 1 && at(i + 1) == ';'); // after m!(..);
        }
        const u32 start = i;
        out.kind = I_UNKNOWN;
        if ((at(i) == G_ITEM || at(i) == G_RESULT) && w[i].partner != NONE) { out.kind = I_GROUP; out.last = w[i].partner; out.body = i; return i + 1; }
        if (at(i) == T_IDENT && at(i + 1) == '#' && name(at(i + 2)) && at(i + 3) == '(' && w[i + 3].partner != NONE) { // builtin # global_asm(..)
            out.kind = I_MACRO_CALL;
            out.last = w[i + 3].partner;
            return out.last + 1;
        }
        if (at(i) == G_VIS) i = after(i);
        else if (at(i) == K_PUB) { i++; if (at(i) == '(') i = after(i); }
        if (at(i) == K_DEFAULT || at(i) == K_FINAL) {
            const u32 c = at(i + 1);
            if (c == K_FN || c == K_CONST || c == K_UNSAFE || c == K_SAFE || c == K_ASYNC || c == K_GEN || c == K_EXTERN || c == K_TYPE || c == K_IMPL) i++;
        }
        bool container = false, brace = false;
        u32 kind = I_UNKNOWN, from = i;  // where to look for the end
        u32 f = i;
        for (;;) {
            const u32 c = at(f);
            if (c == K_CONST || c == K_ASYNC || c == K_GEN || c == K_UNSAFE || c == K_SAFE) f++;
            else if (c == K_EXTERN) f = abi(f + 1);
            else break;
        }
        // Without const and unsafe, and where a trait says who can implement it
        u32 t = i;
        if (at(t) == K_IMPL && at(t + 1) == '(') {
            const u32 k = after(t + 1), c = at(k), d = at(k + 1);
            if (c == K_TRAIT || ((c == K_CONST || c == K_UNSAFE || c == K_AUTO) && (d == K_TRAIT || d == K_UNSAFE || d == K_AUTO))) t = k;
        }
        if (at(t) == K_CONST) t++;
        if (at(t) == K_UNSAFE) t++;
        const u32 u = at(i) == K_UNSAFE || at(i) == K_SAFE ? i + 1 : i;
        const u32 c = at(i), d = at(i + 1);
        if (c == K_USE) kind = I_USE;
        else if (at(f) == K_FN && name(at(f + 1))) { kind = I_FN; out.name = f + 1; from = f + 2; brace = true; }
        else if (c == K_EXTERN && d == K_CRATE) kind = I_EXTERN_CRATE;
        else if (at(u) == K_EXTERN && at(abi(u + 1)) == '{') { kind = I_FOREIGN_MOD; from = u + 1; brace = container = true; }
        else if (at(u) == K_STATIC) { kind = I_STATIC; out.name = from = u + 1 + (at(u + 1) == K_MUT); }
        else if (at(t) == K_TRAIT || (at(t) == K_AUTO && at(t + 1) == K_TRAIT)) { kind = I_TRAIT; out.name = from = t + 1 + (at(t) == K_AUTO); brace = container = true; }
        else if (at(t) == K_IMPL) { kind = I_IMPL; from = t + 1; brace = container = true; }
        else if (c == K_CONST && d == '{') { kind = I_CONST_BLOCK; from = i + 1; brace = true; }
        else if (c == K_CONST) { kind = I_CONST; out.name = from = i + 1; }
        else if (c == K_MOD || (c == K_UNSAFE && d == K_MOD)) { kind = I_MOD; out.name = from = i + 1 + (c == K_UNSAFE); brace = container = true; }
        else if (c == K_TYPE) { kind = I_TYPE; out.name = from = i + 1; }
        else if (c == K_ENUM) { kind = I_ENUM; out.name = from = i + 1; brace = true; }
        else if (c == K_STRUCT) { kind = I_STRUCT; out.name = from = i + 1; brace = true; }
        else if (c == K_UNION && name(d)) { kind = I_UNION; out.name = from = i + 1; brace = true; }
        else if (c == K_MACRO && name(d)) {
            kind = I_MACRO_DEF; out.name = i + 1; from = i + 2; brace = true;
            if (at(from) == '(') from = after(from);
            if (at(from) != '{') return start + 1;
        } else {
            // A macro
            if (c == K_MACRO_RULES && d == '!' && name(at(i + 2))) { kind = I_MACRO_DEF; out.name = i + 2; from = i + 3; }
            else {
                if (path_sep(i)) i += 2;
                if (at(i) == G_PATH) i = after(i) - 1;
                else while (path_sep(i + 1)) { if (!name(at(i)) && !(at(i) >= K_CRATE && at(i) <= K_SUPER)) return start + 1; i += 3; }
                if (!(name(at(i)) || at(i) == G_PATH + 1) || at(i + 1) != '!') return start + 1;
                kind = I_MACRO_CALL; from = i + 2;
            }
            if (!opens(at(from)) || w[from].partner == NONE) return start + 1;
            const u32 last = w[from].partner;
            out.last = at(from) == '{' ? last : last + 1;
            if (at(out.last) != (at(from) == '{' ? '}' : ';')) { out.last = start; return start + 1; }
            out.kind = kind;
            return out.last + 1;
        }
        if (out.name != NONE && !name(at(out.name))) return start + 1;
        const u32 end = until(from, brace);
        if (end == NONE) return start + 1;
        out.last = end;
        if (at(end) == '{' || at(end) == G_BLOCK) {
            if (w[end].partner == NONE) return start + 1;
            out.last = w[end].partner;
            if (container || kind == I_FN) out.body = end;
        } else if (kind == I_TRAIT) kind = I_TRAIT_ALIAS;
        else if (kind == I_IMPL || kind == I_ENUM || kind == I_UNION || kind == I_CONST_BLOCK) return start + 1;
        if (kind == I_EXTERN_CRATE) out.name = end - 1;
        out.kind = kind;
        return (container && out.body != NONE ? out.body : out.last) + 1;
    }
};
