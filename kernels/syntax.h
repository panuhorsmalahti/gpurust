// Parses what is inside of items. Every pair of brackets is parsed on its own, by a thread that knows from
// the one around it what to expect there. Within a pair, others are only single steps, so that little is left
// that is nested. Nodes come after those inside of them, except that what is in brackets has a list of its own.
#pragma once
#include "items.h"
#ifdef __CUDACC__
#define LX_NOINLINE LX __attribute__((noinline))
#else
#define LX_NOINLINE LX
#endif

enum NodeKind : u32 {
    // Expressions
    E_ARRAY = 1, E_CONST_BLOCK, E_CALL, E_METHOD, E_TUPLE, E_BINARY, E_UNARY, E_LITERAL, E_CAST, E_LET, E_IF, E_WHILE, E_FOR, E_LOOP,
    E_MATCH, E_CLOSURE, E_BLOCK, E_GEN, E_AWAIT, E_TRY_BLOCK, E_ASSIGN, E_ASSIGN_OP, E_FIELD, E_INDEX, E_RANGE, E_UNDERSCORE, E_PATH,
    E_ADDR_OF, E_BREAK, E_CONTINUE, E_RETURN, E_MACRO, E_STRUCT, E_REPEAT, E_PAREN, E_TRY, E_YIELD, E_BECOME, E_YEET,
    E_BUILTIN, // builtin # name(..), see builtin.rs. Only those that format have nodes inside: the arguments, without their names.
    // Types
    Y_SLICE = 50, Y_ARRAY, Y_POINTER, Y_REF, Y_FN, Y_NEVER, Y_TUPLE, Y_PATH, Y_OBJECT, Y_IMPL, Y_PAREN, Y_INFER, Y_MACRO, Y_VARIADIC,
    // Patterns
    P_WILD = 70, P_IDENT, P_STRUCT, P_TUPLE_STRUCT, P_OR, P_PATH, P_TUPLE, P_REF, P_EXPR, P_RANGE, P_SLICE, P_REST, P_NEVER, P_PAREN, P_MACRO,
    // Others
    N_BLOCK = 90, N_LOCAL, N_ARM, N_PARAM, N_FIELD, N_VARIANT, N_GENERIC, N_ITEM, N_MACRO_STATEMENT, N_USE,
    N_GROUP, // what is in the brackets that start at word `start`
    N_BOUND, // the path of a trait
    N_LIFETIME, // where it is used
};
// What is in brackets
enum Inside : u32 {
    IN_ITEM, // not brackets, but the item that starts here
    IN_BLOCK, IN_ARGS, IN_PAREN, IN_ARRAY, IN_INDEX, IN_ARMS, IN_FIELD_VALUES, IN_TYPE_PAREN, IN_TYPE_ARRAY, IN_BOUND,
    IN_PAT_PAREN, IN_PATS, IN_PAT_FIELDS, IN_PARAMS, IN_TYPE_PARAMS, IN_FIELDS, IN_TUPLE_FIELDS, IN_VARIANTS, IN_USE, IN_ITEMS,
    IN_STATEMENTS, // part of a block
    IN_INVISIBLE, // brackets, whose code says what is in them
    IN_FORMAT, // arguments of format_args!
    IN_MADE_EXPR, IN_MADE_TYPE, IN_MADE_PAT, IN_MADE_STATEMENTS, // what a macro call became, where such a thing is expected
    IN_MADE_PATH, // $p:path, and $t:ty where a path has to be
    IN_TRAIT,     // $t:ty or what a macro call became, where a trait has to be
};
// Words, and the first node inside of this one. So the nodes from there up to this one are its tree. `end` is the word
// after it, except for x.0 in x.0.1, which ends in the middle of word `end`. For N_GROUP, `end` is what is inside, and `first` the number of the group, which has its own nodes.
struct Node { u32 kind, start, end, first; };
struct Group { u32 open, inside, from, to; }; // the bracket, and the words to parse
// Long lists are first split into parts, as the longest one decides how long all others have to wait on the GPU.
#define LONG 256u         // together with what is inside
#define LONG_WORDS 192u
#define PART_WORDS 64u

// Where an expression is
enum { NO_STRUCT = 1, STATEMENT = 2, CONDITION = 4 /* which can have let */, HAS_LET = 8 };
// How strongly operators bind. Comparisons do not chain.
enum { ANY, ASSIGN, RANGE, OR, AND, COMPARE, BIT_OR, BIT_XOR, BIT_AND, SHIFT, SUM, PRODUCT, CAST, PREFIX };
// How deep things can be nested without brackets. Deeper files are left to rustc. On the GPU, what needs more than FRAMES is
// parsed again by threads that have room for more.
#define FRAMES 64u
#define MAX_FRAMES 256u
#define MAX_CHAIN 64u // of `else if`

// Whether the call that became the result at word k was a statement, like m!(..); and m! {..}
template <class T> LX bool made_statements(const T& p, u32 k) {
    if (p.at(k) != G_RESULT || p.w[k].partner == NONE) return false;
    u32 end = p.w[k].partner;
    const u32 c = p.at(end + 1);
    // The last one of another result can have its semicolon.
    for (u32 x = end + 1; p.at(x) == G_RESULT + 1 || p.at(x) == G_STMT + 1; x++) if (p.at(x + 1) == ';') return true;
    return c == ';' || (p.s[p.w[end].start - 1] == '}' && c != '?' && (c != '.' || p.dots(end + 1)));
}

struct Parser : Outline {
    const u8* s;
    u32 i;
    u32 to; // where the group ends
    bool bad;
    u32 last_kind; // of node
    u32 chain[MAX_CHAIN][2], chained; // where each `if` starts that is not complete
    // Only counts if null. The bases are added to the numbers in nodes.
    Node* nodes; u32 node_count, node_base;
    Group* groups; u32 group_count, group_base;

    // --- basics ---
    LX u32 c() const { return at(i); }
    LX bool is(u32 k) const { return at(i) == k; }
    LX bool eat(u32 k) { if (at(i) != k) return false; i++; return true; }
    LX void fail() { bad = true; }
    LX void expect(u32 k) { if (!eat(k)) fail(); }
    // Symbols of several characters
    LX bool joined(u32 k) const { return k + 1 < n && w[k].end == w[k + 1].start; }
    LX bool two(u32 k, u32 a, u32 b) const { return at(k) == a && at(k + 1) == b && joined(k); }
    LX u32 start() const { return i; }
    LX u32 end() const { return i; }
    LX void node(u32 kind, u32 from, u32 to, u32 first) {
        if (nodes) nodes[node_count] = {kind, from, to, first + (kind == N_GROUP ? group_base : node_base)};
        node_count++;
        last_kind = kind;
    }
    LX void done(u32 kind, u32 from, u32 first) { node(kind, from, end(), first); }
    LX bool lifetime() { if (!is(T_LIFETIME)) return false; i++; done(N_LIFETIME, i - 1, node_count); return true; }
    // Steps over the brackets at i.
    LX void group(u32 inside) {
        if (!opens(c()) || w[i].partner == NONE) { fail(); return; }
        const u32 to = w[i].partner;
        if (to - i > LONG_WORDS && (inside == IN_BLOCK || inside == IN_ARRAY || inside == IN_ARGS || inside == IN_ARMS || inside == IN_FIELDS)) inside |= LONG;
        part(i, inside, i + 1, to);
        i = to + 1;
    }
    LX void part(u32 open, u32 inside, u32 from, u32 to) {
        node(N_GROUP, open, inside, group_count);
        if (groups) groups[group_count] = {open, inside, from, to};
        group_count++;
    }
    // Whether a part of the list surely ends after word k. `safe`: whether no generic arguments or closure can be open.
    LX bool ends_part(u32 kind, u32 k, bool& safe) const {
        const u32 a = at(k), b = at(k + 1);
        if (a == '<' || a == '|') safe = false;
        switch (kind) {
        // Keywords that can only start a statement there. Statements check that the one before is complete.
        case IN_BLOCK: return a == ';' || (a == '}' && (b == K_LET || b == K_IF || b == K_MATCH || b == K_WHILE || b == K_LOOP || b == K_RETURN));
        case IN_ARMS:
            if (two(k, '=', '>')) safe = true;
            if (a != '}' || b == ',' || !two(w[k].partner - 2, '=', '>')) return a == ',' && (safe || (at(k - 1) == '}' && two(w[k - 1].partner - 2, '=', '>')));
            return true;
        case IN_FIELDS: return a == ',' && (b == K_PUB || b == '#' || b == W_DOC || (name(b) && at(k + 2) == ':' && !path_sep(k + 2)));
        default: return a == ',' && safe;
        }
    }
    // Whether the list could be split
    LX bool split(const Group& g) {
        const u32 kind = g.inside & ~LONG;
        bool safe = true;
        u32 from = i, parts = kind;
        if (kind == IN_ARRAY) parts = IN_ARGS;
        for (; i < g.to; i = after(i)) {
            if (kind == IN_ARRAY && is(';')) return false;
            const u32 last = after(i) - 1; // word of a list
            if (last + 1 < g.to && (!ends_part(kind, last, safe) || last + 1 - from < PART_WORDS)) continue;
            part(g.open, parts, from, last + 1);
            from = last + 1;
            if (kind == IN_BLOCK) parts = IN_STATEMENTS;
        }
        if (kind == IN_ARRAY) node(E_ARRAY, g.open, g.to + 1, 0);
        return true;
    }
    LX void skip_group() { if (!opens(c()) || w[i].partner == NONE) fail(); else i = w[i].partner + 1; }
    LX void skip_attributes() { i = attributes(i); }
    LX void inner_attributes() {
        for (;;) {
            if (is(W_INNER_DOC)) i++;
            else if (is('#') && at(i + 1) == '!' && at(i + 2) == '[') i = after(i + 2);
            else return;
        }
    }
    // Also fails if nothing follows
    LX bool ends_after_attributes() {
        const u32 k = i;
        skip_attributes();
        if (i < to) return bad;
        if (i != k) fail();
        return true;
    }

    LX static bool path_name(u32 c) { return (name(c) && c != K_UNDERSCORE) || c == K_SELF || c == K_SUPER || c == K_CRATE || c == K_SELF_TYPE; }
    LX static bool literal(u32 c) { return (c >= T_INT && c <= T_RAW_C_STR) || c == K_TRUE || c == K_FALSE; }
    LX bool path_start(u32 k) const { return path_name(at(k)) || path_sep(k) || at(k) == '<' || at(k) == G_PATH; }
    LX static bool path_group(u32 c) { return c == G_PATH || c == G_TYPE_PATH; }
    LX static bool value_group(u32 c) { return c == G_EXPR || c == G_EXPR_LITERAL || c == G_LITERAL; }
    // What r_value parses, except for paths
    LX bool value(u32 k) const { const u32 c = at(k); return literal(c) || value_group(c) || c == '-' || c == '{' || c == G_BLOCK || (c == K_CONST && at(k + 1) == '{'); }

    // --- routines ---
    // GPUs have little room for recursion, or none. So routines that use each other are written like functions,
    // but keep what they need in a Frame: RUN starts another one, and continues on the same line after it ends.
    enum Routine : u32 { R_TYPE, R_BOUNDS, R_GENERICS, R_ARGS, R_PATH, R_PATTERN, R_ONE_PATTERN, R_VALUE, R_EXPR, R_PREFIX, R_OPERAND, R_POSTFIX, R_SMALLEST, R_IF, R_CLOSURE };
    struct Frame { u16 routine, line; u32 flags, from, first, k, x; };
    Frame* stack; u32 max_frames;
    bool deep; // whether there was no room for more
    u32 frames;
    bool lazy;  // whether its last operator is && or ||
    bool let;   // whether it has a let, outside of brackets
    bool whole; // whether the last expression is like a block, after which a statement can end without a semicolon

    LX void push(u32 routine, u32 flags) {
        if (frames == max_frames) { deep = true; fail(); return; }
        stack[frames++] = {(u16)routine, 0, flags, start(), node_count, 0, 0};
    }
    // Goes on as another routine, from here.
    LX static void become(Frame& f, u32 routine) { f.routine = (u16)routine; f.line = 0; }
#define RUN(routine, flags) do { f.line = __LINE__; push(routine, flags); return; case __LINE__:; } while (0)
#define END do { frames--; return; } while (0)
    LX_NOINLINE void run_routine(u32 routine, u32 flags) {
        if (bad) return;
        frames = 0;
        push(routine, flags);
        while (!bad && frames) {
            Frame& f = stack[frames - 1];
            switch (f.routine) {
            case R_TYPE: r_type(f); break;
            case R_BOUNDS: r_bounds(f); break;
            case R_GENERICS: r_generics(f); break;
            case R_ARGS: r_args(f); break;
            case R_PATH: r_path(f); break;
            case R_PATTERN: r_pattern(f); break;
            case R_ONE_PATTERN: r_one_pattern(f); break;
            case R_VALUE: r_value(f); break;
            case R_EXPR: r_expr(f); break;
            case R_PREFIX: r_prefix(f); break;
            case R_OPERAND: r_operand(f); break;
            case R_POSTFIX: r_postfix(f); break;
            case R_SMALLEST: r_smallest(f); break;
            case R_IF: r_if(f); break;
            case R_CLOSURE: r_closure(f); break;
            }
        }
    }
    LX void type(bool plus) { run_routine(R_TYPE, plus); }
    LX void bounds() { run_routine(R_BOUNDS, 0); }
    LX void generics() { run_routine(R_GENERICS, 0); }
    LX void pattern() { run_routine(R_PATTERN, 0); }
    // Leaves a node for the whole expression last.
    LX bool expr(u32 least, u32 flags) { run_routine(R_EXPR, least << 8 | flags); return whole; }

    // --- paths and generics ---
    // flags: whether this is in a type, where arguments need no ::, and can be like those of Fn
    LX void r_path(Frame& f) {
        switch (f.line) {
        case 0:
            if (path_group(c())) { group(IN_MADE_PATH); END; }
            if (is('<')) { // <T as Trait>::name
                i++;
                RUN(R_TYPE, 1);
                if (eat(K_AS)) {
                    if (path_sep(i)) i += 2;
                    if (!path_name(c())) fail();
                    RUN(R_PATH, 1);
                }
                expect('>');
                if (!path_sep(i)) { fail(); return; }
                i += 2;
            } else if (path_sep(i)) i += 2;
            for (;;) {
                if (!path_name(c())) { fail(); return; }
                i++;
                if (f.flags && is('<') && !two(i, '<', '=')) { RUN(R_ARGS, 0); }
                else if (path_sep(i) && at(i + 2) == '<') { i += 2; RUN(R_ARGS, 0); }
                else if ((f.flags && is('(')) || (path_sep(i) && at(i + 2) == '(')) {
                    if (!is('(')) i += 2;
                    group(IN_TYPE_PARAMS);
                    if (two(i, '-', '>')) { i += 2; RUN(R_TYPE, 0); }
                }
                if (bad || !path_sep(i) || !path_name(at(i + 2))) END;
                i += 2;
            }
        }
    }
    LX void r_args(Frame& f) {
        switch (f.line) {
        case 0:
            expect('<');
            while (!bad && !is('>')) {
                skip_attributes();
                if (lifetime()) {}
                else if (value(i)) { RUN(R_VALUE, 0); }
                else {
                    // name = type, name: bounds, or name<..> with either
                    {
                        const u32 k = path_name(c()) ? after_args(i + 1) : i;
                        f.k = k > i && (at(k) == '=' || (at(k) == ':' && !path_sep(k)));
                    }
                    if (f.k) {
                        i++;
                        if (is('<')) { RUN(R_ARGS, 0); }
                        else if (is('(')) group(IN_TYPE_PARAMS);
                        if (eat(':')) { RUN(R_BOUNDS, 0); }
                        else {
                            expect('=');
                            if (value(i)) { RUN(R_VALUE, 0); }
                            else { RUN(R_TYPE, 1); }
                        }
                    } else { RUN(R_TYPE, 1); }
                }
                if (!eat(',')) break;
            }
            expect('>');
            END;
        }
    }
    // Where the arguments end that may start at k, without parsing them
    LX u32 after_args(u32 k) const {
        if (at(k) == '(') {
            if (w[k].partner == NONE) return k;
            k = w[k].partner + 1;
            return two(k, '-', '>') ? NONE : k; // (A) -> B is a type
        }
        if (at(k) != '<') return k;
        for (u32 open = 0; k < n && at(k) != T_END; k++) {
            const u32 x = at(k);
            if (opens(x)) { if (w[k].partner == NONE) return k; k = w[k].partner; }
            else if (x == '<') open++;
            else if (x == '>' && !two(k - 1, '-', '>') && --open == 0) return k + 1;
            else if (closes(x) || x == ';') return k;
        }
        return k;
    }
    LX bool starts_bound() const {
        const u32 k = c();
        return k == T_LIFETIME || k == '?' || k == '~' || k == '!' || k == '(' || k == K_FOR || k == K_CONST || k == K_ASYNC || k == K_USE || k == '[' || path_start(i);
    }
    // flags: whether it is only one
    LX void r_bounds(Frame& f) {
        switch (f.line) {
        case 0:
            while (starts_bound()) {
                if (lifetime()) {}
                else if (is(K_USE)) { i++; expect('<'); while (!bad && !is('>')) { if (lifetime()) {} else if (path_name(c())) i++; else fail(); if (!eat(',')) break; } expect('>'); }
                else if (is('(')) group(IN_BOUND);
                else {
                    if (is(K_FOR)) { i++; RUN(R_GENERICS, 0); }
                    if (is('~')) { i++; expect(K_CONST); }
                    else if (is('[')) skip_group(); // [const]
                    else if (is(K_CONST)) i++;
                    if (is(K_ASYNC)) i++;
                    if (is('?') || is('!')) i++;
                    if (is(K_FOR)) { i++; RUN(R_GENERICS, 0); }
                    f.k = i; f.x = node_count;
                    RUN(R_PATH, 1);
                    done(N_BOUND, f.k, f.x);
                }
                if (bad || f.flags || !is('+') || two(i, '+', '=')) break;
                i++;
            }
            END;
        }
    }
    LX void r_generics(Frame& f) {
        switch (f.line) {
        case 0:
            expect('<');
            while (!bad && !is('>')) {
                skip_attributes();
                if (is('>')) break;
                f.first = node_count;
                f.k = i;
                if (is(T_LIFETIME)) { i++; if (eat(':')) RUN(R_BOUNDS, 0); }
                else if (is(K_CONST)) {
                    f.k = ++i;
                    if (!name(c())) fail();
                    i++;
                    expect(':');
                    RUN(R_TYPE, 1);
                    if (eat('=')) RUN(R_VALUE, 0);
                } else if (name(c())) {
                    i++;
                    if (eat(':')) RUN(R_BOUNDS, 0);
                    if (eat('=')) RUN(R_TYPE, 1);
                } else fail();
                if (!bad) node(N_GENERIC, f.k, f.k + 1, f.first);
                if (!eat(',')) break;
            }
            expect('>');
            END;
        }
    }
    // A constant without operators: in arguments, and at the ends of ranges in patterns
    LX void r_value(Frame& f) {
        switch (f.line) {
        case 0:
            if (is('{') || is(G_BLOCK)) block_expr(f.from, f.first);
            else if (value_group(c())) group(IN_INVISIBLE);
            else if (is(G_RESULT)) group(IN_MADE_EXPR);
            else if (builtin()) builtin_call(f.from, f.first);
            else if (eat('-')) { literal_expr(); done(E_UNARY, f.from, f.first); }
            else if (literal(c())) literal_expr();
            else if (is(K_CONST)) { i++; block_expr(start(), node_count); done(E_CONST_BLOCK, f.from, f.first); }
            else { RUN(R_PATH, 0); done(E_PATH, f.from, f.first); }
            END;
        }
    }
    LX void where() {
        if (!eat(K_WHERE)) return;
        while (!bad) {
            skip_attributes();
            if (lifetime()) { expect(':'); bounds(); }
            else if (is('{') || is(';') || is('=') || is(T_END) || closes(c())) return;
            else { if (is(K_FOR) && at(i + 1) == '<') { i++; generics(); } type(true); expect(':'); bounds(); }
            if (!eat(',')) return;
        }
    }

    // --- types ---
    // flags: whether + can follow
    LX void r_type(Frame& f) {
        switch (f.line) {
        case 0:
            f.k = c();
            if (f.k == G_RESULT) { group(IN_MADE_TYPE); END; }
            if (f.k == '(') { group(IN_TYPE_PAREN); if (f.flags && is('+')) fail(); }
            else if (f.k == G_TYPE || f.k == G_TYPE_PATH) group(IN_INVISIBLE);
            else if (f.k == '!') { i++; done(Y_NEVER, f.from, f.first); }
            else if (f.k == '*') { i++; if (!eat(K_CONST)) expect(K_MUT); RUN(R_TYPE, 0); done(Y_POINTER, f.from, f.first); }
            else if (f.k == '[') group(IN_TYPE_ARRAY);
            else if (f.k == '&') { i++; lifetime(); eat(K_MUT); RUN(R_TYPE, 0); done(Y_REF, f.from, f.first); }
            else if (f.k == K_UNDERSCORE) { i++; done(Y_INFER, f.from, f.first); }
            else if (f.k == K_IMPL) { i++; RUN(R_BOUNDS, !f.flags); if (!f.flags && is('+')) fail(); done(Y_IMPL, f.from, f.first); }
            else if (f.k == K_DYN) {
                i++;
                if (!starts_bound() || is(K_USE) || is('<')) fail(); // a name in old editions
                RUN(R_BOUNDS, !f.flags);
                if (!f.flags && is('+')) fail();
                done(Y_OBJECT, f.from, f.first);
            } else if (f.k == T_LIFETIME || f.k == '?') { RUN(R_BOUNDS, 0); done(Y_OBJECT, f.from, f.first); }
            else {
                if (f.k == K_FOR) { i++; RUN(R_GENERICS, 0); }
                {
                    u32 k = i;
                    while (at(k) == K_UNSAFE || at(k) == K_SAFE) k++;
                    if (at(k) == K_EXTERN) k = abi(k + 1);
                    if (at(k) == K_FN) { i = k + 1; f.x = 1; }
                }
                if (f.x) {
                    group(IN_TYPE_PARAMS);
                    if (two(i, '-', '>')) { i += 2; RUN(R_TYPE, 0); }
                    done(Y_FN, f.from, f.first);
                } else {
                    f.k = f.k == K_FOR; f.x = i; f.flags |= node_count << 1;
                    RUN(R_PATH, 1);
                    if (is('!') && opens(at(i + 1))) { i++; skip_group(); done(Y_MACRO, f.from, f.first); }
                    else if (f.k || ((f.flags & 1) && is('+') && !two(i, '+', '='))) {
                        done(N_BOUND, f.x, f.flags >> 1);
                        if ((f.flags & 1) && eat('+')) RUN(R_BOUNDS, 0);
                        done(Y_OBJECT, f.from, f.first);
                    } else done(Y_PATH, f.from, f.first);
                }
            }
            END;
        }
    }

    // --- patterns ---
    LX bool range_end(u32 k) const { return path_start(k) || literal(at(k)) || value_group(at(k)) || at(k) == '-' || at(k) == '('; }
    LX bool dots(u32 k) const { return two(k, '.', '.'); }
    LX bool three_dots() const { return two(i, '.', '.') && two(i + 1, '.', '.'); }
    LX void eat_dots() { i += 2; if (joined(i - 1) && (is('=') || is('.'))) i++; }
    LX void r_pattern(Frame& f) {
        switch (f.line) {
        case 0:
            f.k = is('|') && !two(i, '|', '|');
            i += f.k;
            for (;;) {
                RUN(R_ONE_PATTERN, 0);
                if (!is('|') || two(i, '|', '|') || two(i, '|', '=')) break;
                i++;
                f.k = 1;
            }
            if (f.k) done(P_OR, f.from, f.first);
            END;
        }
    }
    // flags: whether a range is ambiguous
    LX void r_one_pattern(Frame& f) {
        switch (f.line) {
        case 0:
            skip_attributes();
            f.from = start();
            f.k = c();
            if (f.k == '&') { i++; eat(K_MUT); RUN(R_ONE_PATTERN, 1); done(P_REF, f.from, f.first); }
            else if (f.k == G_PAT) group(IN_INVISIBLE);
            else if (f.k == G_RESULT) group(IN_MADE_PAT);
            else if (f.k == '(') group(IN_PAT_PAREN);
            else if (f.k == '[') { group(IN_PATS); done(P_SLICE, f.from, f.first); }
            else if (f.k == K_UNDERSCORE) { i++; done(P_WILD, f.from, f.first); }
            else if (f.k == '!') { i++; done(P_NEVER, f.from, f.first); }
            else if (dots(i)) {
                eat_dots();
                if (range_end(i)) { RUN(R_VALUE, 0); if (f.flags) fail(); done(P_RANGE, f.from, f.first); } else done(P_REST, f.from, f.first);
            } else if (f.k == K_MUT || f.k == K_REF || (name(f.k) && !builtin() && !path_sep(i + 1) && at(i + 1) != '(' && at(i + 1) != '{' && at(i + 1) != '!' && !dots(i + 1))) {
                eat(K_MUT);
                if (eat(K_REF)) eat(K_MUT);
                if (!name(c()) && !is(K_SELF)) fail();
                i++;
                if (eat('@')) RUN(R_ONE_PATTERN, 0);
                done(P_IDENT, f.from, f.first);
            } else if (literal(f.k) || value_group(f.k) || builtin() || f.k == '-' || (f.k == K_CONST && at(i + 1) == '{')) {
                RUN(R_VALUE, 0);
                if (dots(i)) {
                    eat_dots();
                    if (range_end(i)) { RUN(R_VALUE, 0); } else if (at(i - 1) != '.') fail();
                    if (f.flags) fail(); done(P_RANGE, f.from, f.first);
                } else done(P_EXPR, f.from, f.first);
            } else if (path_start(i)) {
                RUN(R_PATH, 0);
                if (is('!') && opens(at(i + 1))) { i++; skip_group(); done(P_MACRO, f.from, f.first); }
                else if (is('(')) { group(IN_PATS); done(P_TUPLE_STRUCT, f.from, f.first); }
                else if (is('{')) { group(IN_PAT_FIELDS); done(P_STRUCT, f.from, f.first); }
                else if (dots(i)) {
                    done(E_PATH, f.from, f.first);
                    eat_dots();
                    if (range_end(i)) { RUN(R_VALUE, 0); } else if (at(i - 1) != '.') fail();
                    if (f.flags) fail(); done(P_RANGE, f.from, f.first);
                } else done(P_PATH, f.from, f.first);
            } else fail();
            END;
        }
    }

    // --- expressions ---
    LX void literal_expr() { if (is(G_LITERAL) || is(G_EXPR_LITERAL)) { group(IN_INVISIBLE); return; } if (!literal(c())) { fail(); return; } const u32 from = start(); i++; done(E_LITERAL, from, node_count); }
    LX void block() { block_from(start()); }
    LX void block_from(u32 from) {
        const u32 first = node_count;
        u32 around = 0; // of variables
        while (is(G_BLOCK)) { i++; around++; }
        if (!is('{')) { fail(); return; }
        group(IN_BLOCK);
        for (; around; around--) expect(G_BLOCK + 1);
        done(N_BLOCK, from, first);
    }
    LX void block_expr(u32 from, u32 first) { block(); done(E_BLOCK, from, first); }
    LX bool starts_expr(u32 flags) const {
        const u32 k = c();
        if (k == '{') return !(flags & NO_STRUCT);
        return k == '(' || k == '[' || k == '!' || k == '-' || k == '*' || k == '|' || k == '&' || k == '<' || k == '#' || k == T_LIFETIME || dots(i) || path_sep(i)
            || literal(k) || value_group(k) || k == G_BLOCK || k == G_PATH || k == G_RESULT || path_name(k) || k == K_UNDERSCORE || (k >= K_FIRST_EXPR && k <= K_LAST_EXPR) || k == K_ASYNC || k == K_CONST || k == K_UNSAFE || k == K_STATIC || k == K_FOR;
    }
    // The operator at i: how strongly it binds, its kind of node, and its length
    LX u32 operation(u32& kind, u32& words) const {
        const u32 a = c(), b = joined(i) ? at(i + 1) : 0, d = b && joined(i + 1) ? at(i + 2) : 0;
        kind = E_BINARY; words = 1;
        switch (a) {
        case K_AS: kind = E_CAST; return CAST;
        case '=':
            if (b == '=') { words = 2; return COMPARE; }
            if (b == '>') return ANY;
            kind = E_ASSIGN; return ASSIGN;
        case '!': if (b == '=') { words = 2; return COMPARE; } return ANY;
        case '<': case '>':
            if (b == a) { words = 2; if (d == '=') { words = 3; kind = E_ASSIGN_OP; return ASSIGN; } return SHIFT; }
            if (b == '=') words = 2;
            return COMPARE;
        case '.': if (b == '.') { kind = E_RANGE; words = d == '=' ? 3 : 2; return RANGE; } return ANY;
        case '|': if (b == '|') { words = 2; return OR; } break;
        case '&': if (b == '&') { words = 2; return AND; } break;
        case '+': case '-': case '*': case '/': case '%': case '^': break;
        default: return ANY;
        }
        if (b == '=') { words = 2; kind = E_ASSIGN_OP; return ASSIGN; }
        return a == '|' ? BIT_OR : a == '&' ? BIT_AND : a == '^' ? BIT_XOR : a == '+' || a == '-' ? SUM : PRODUCT;
    }
    // flags: also the least strength of operators, from bit 8
    LX void r_expr(Frame& f) {
        switch (f.line) {
        case 0:
            f.k = i;
            skip_attributes();
            if (dots(i)) {
                if (f.k != i || three_dots()) fail();
                eat_dots();
                if (starts_expr(f.flags)) { RUN(R_EXPR, (RANGE + 1) << 8 | (f.flags & (NO_STRUCT | STATEMENT))); } else if (at(i - 1) != '.') fail();
                done(E_RANGE, f.from, f.first);
                whole = lazy = let = false;
                END;
            }
            RUN(R_PREFIX, f.flags & 7);
            lazy = false;
            if (whole && f.flags & STATEMENT) END;
            if (let) f.flags |= HAS_LET;
            f.k = 0;
            for (;;) {
                {
                    u32 kind, words;
                    const u32 binds = operation(kind, words);
                    if (binds == ANY || binds < f.flags >> 8) break;
                    i += words;
                    if (binds == COMPARE && f.k == COMPARE) fail();
                    if (binds != AND && f.flags & HAS_LET) fail();
                    f.k = binds;
                    f.x = kind;
                }
                if (f.x == E_CAST) { RUN(R_TYPE, 0); }
                else if (f.x == E_RANGE) {
                    if (starts_expr(f.flags)) { RUN(R_EXPR, (RANGE + 1) << 8 | (f.flags & (NO_STRUCT | STATEMENT))); } else if (at(i - 1) != '.') fail();
                } else RUN(R_EXPR, (f.k == ASSIGN ? (u32)ASSIGN : f.k + 1) << 8 | (f.flags & (f.k == AND ? NO_STRUCT | CONDITION : NO_STRUCT)));
                if (let && f.k == AND) f.flags |= HAS_LET;
                done(f.x, f.from, f.first);
                if (f.x == E_RANGE) break;
            }
            if (f.k) whole = false;
            lazy = f.k == AND || f.k == OR;
            let = f.flags & HAS_LET;
            END;
        }
    }
    LX void r_prefix(Frame& f) {
        switch (f.line) {
        case 0:
            f.k = c();
            if (f.k == '!' || f.k == '-' || f.k == '*' || f.k == '&') {
                i++;
                if (f.k == '&') { if (is(K_RAW) && (at(i + 1) == K_CONST || at(i + 1) == K_MUT)) i += 2; else eat(K_MUT); }
                RUN(R_OPERAND, f.flags & (NO_STRUCT | STATEMENT));
                done(f.k == '&' ? E_ADDR_OF : E_UNARY, f.from, f.first);
                whole = let = false;
                END;
            }
            become(f, R_POSTFIX);
        }
    }
    LX void r_operand(Frame& f) {
        skip_attributes();
        f.from = start();
        if (dots(i)) f.flags |= RANGE << 8;
        become(f, dots(i) ? R_EXPR : R_PREFIX);
    }
    // k: whether it is whole
    LX void r_postfix(Frame& f) {
        switch (f.line) {
        case 0:
            RUN(R_SMALLEST, f.flags);
            f.k = whole;
            while (!bad) {
                if (is('?')) { i++; done(E_TRY, f.from, f.first); f.k = false; }
                else if (is('.') && !dots(i)) {
                    i++;
                    f.k = false;
                    if (is(K_AWAIT)) { i++; done(E_AWAIT, f.from, f.first); }
                    else if (is(T_INT)) { i++; done(E_FIELD, f.from, f.first); }
                    else if (is(T_FLOAT)) { // x.0.1
                        const u32 point = find_point(i);
                        if (point == 0) { fail(); break; }
                        i++;
                        node(E_FIELD, f.from, i - 1, f.first);
                        if (point + 1 == w[i - 1].end) { if (is(T_INT)) i++; else fail(); } // x.0. 1
                        done(E_FIELD, f.from, f.first);
                    } else if (name(c())) {
                        i++;
                        f.x = path_sep(i) && at(i + 2) == '<';
                        if (f.x) { i += 2; RUN(R_ARGS, 0); }
                        if (is('(')) { group(IN_ARGS); done(E_METHOD, f.from, f.first); }
                        else if (f.x) fail();
                        else done(E_FIELD, f.from, f.first);
                    } else fail();
                } else if (f.k && f.flags & STATEMENT) break;
                else if (is('(')) { group(IN_ARGS); done(E_CALL, f.from, f.first); f.k = false; }
                else if (is('[')) { group(IN_INDEX); done(E_INDEX, f.from, f.first); f.k = false; }
                else break;
            }
            whole = f.k;
            let = last_kind == E_LET;
            END;
        }
    }
    LX u32 find_point(u32 k) const { for (u32 p = w[k].start; p < w[k].end; p++) if (s[p] == '.') return p; return 0; }

    LX bool builtin() const { return is(T_IDENT) && at(i + 1) == '#' && name(at(i + 2)) && at(i + 3) == '('; }
    LX void builtin_call(u32 from, u32 first) { i += 3; if (formats(i - 1)) group(IN_FORMAT); else skip_group(); done(E_BUILTIN, from, first); }
    // Whether this is format_args, format_args_nl or const_format_args
    LX bool formats(u32 k) const {
        const char* word = "format_args";
        u32 p = w[k].start;
        if (s[p] == 'c') p += 6;
        for (u32 c = 0; word[c]; c++) if (p + c >= w[k].end || s[p + c] != (u8)word[c]) return false;
        return true;
    }
    LX bool starts_closure(u32 k) const { return k == '|' || k == K_MOVE || k == K_STATIC || k == K_ASYNC || k == K_CONST || k == K_FOR || (k == K_USE && at(i + 1) == '|'); }
    // Blocks of async and gen: where the block starts, or 0
    LX u32 coroutine() const {
        u32 k = i;
        if (at(k) == K_ASYNC) k++;
        if (at(k) == K_GEN && (at(k + 1) == '{' || at(k + 1) == K_MOVE)) k++;
        if (k == i) return 0;
        if ((at(k) == K_MOVE || at(k) == K_USE) && at(k + 1) == '{') k++;
        return at(k) == '{' ? k : 0;
    }
    LX void r_smallest(Frame& f) {
        switch (f.line) {
        case 0:
            f.k = c();
            f.x = f.flags & CONDITION;
            f.flags &= NO_STRUCT;
            whole = false;
            if (literal(f.k)) { literal_expr(); END; }
            if (value_group(f.k)) { group(IN_INVISIBLE); END; }
            if (f.k == G_RESULT) { group(IN_MADE_EXPR); whole = false; END; }
            if (builtin()) { builtin_call(f.from, f.first); END; }
            if (f.k == G_BLOCK) f.k = '{';
            if (f.k == '(') { group(IN_PAREN); END; }
            if (f.k == '[') { group(IN_ARRAY); END; }
            if (f.k == T_LIFETIME) { i++; expect(':'); f.k = c(); if (f.k != '{' && f.k != K_LOOP && f.k != K_WHILE && f.k != K_FOR) fail(); }
            if (f.k == K_UNSAFE) { i++; f.k = '{'; }
            if (f.k == '{') { block_from(f.from); done(E_BLOCK, f.from, f.first); whole = true; END; }
            if (f.k == K_LOOP) { i++; block(); done(E_LOOP, f.from, f.first); whole = true; END; }
            if (f.k == K_WHILE) { i++; RUN(R_EXPR, NO_STRUCT | CONDITION); block(); done(E_WHILE, f.from, f.first); whole = true; END; }
            if (f.k == K_FOR && at(i + 1) != '<') {
                i++;
                eat(K_AWAIT);
                RUN(R_PATTERN, 0);
                expect(K_IN);
                RUN(R_EXPR, NO_STRUCT);
                block();
                done(E_FOR, f.from, f.first);
                whole = true;
                END;
            }
            if (f.k == K_IF) { become(f, R_IF); return; }
            if (f.k == K_MATCH) { i++; RUN(R_EXPR, NO_STRUCT); group(IN_ARMS); done(E_MATCH, f.from, f.first); whole = true; END; }
            if (f.k == K_CONST && at(i + 1) == '{') { i++; block_expr(start(), node_count); done(E_CONST_BLOCK, f.from, f.first); whole = true; END; }
            if (f.k == K_TRY && at(i + 1) == '{') { i++; block(); done(E_TRY_BLOCK, f.from, f.first); whole = true; END; }
            if (f.k == K_RETURN || f.k == K_BREAK || f.k == K_YIELD || f.k == K_BECOME || (f.k == K_DO && at(i + 1) == T_IDENT)) {
                i += f.k == K_DO ? 2 : 1; // do yeet
                if (f.k == K_BREAK && is(T_LIFETIME) && at(i + 1) != ':') i++;
                if (starts_expr(f.k == K_BREAK ? f.flags : 0)) { RUN(R_EXPR, 0); } else if (f.k == K_BECOME) fail();
                done(f.k == K_RETURN ? E_RETURN : f.k == K_BREAK ? E_BREAK : f.k == K_YIELD ? E_YIELD : f.k == K_DO ? E_YEET : E_BECOME, f.from, f.first);
                whole = false;
                END;
            }
            if (f.k == K_CONTINUE) { i++; if (is(T_LIFETIME)) i++; done(E_CONTINUE, f.from, f.first); END; }
            if (f.k == K_LET) {
                if (!f.x) fail();
                i++;
                RUN(R_PATTERN, 0);
                if (!is('=') || two(i, '=', '=')) fail();
                i++;
                RUN(R_EXPR, (AND + 1) << 8 | f.flags);
                done(E_LET, f.from, f.first);
                whole = false;
                END;
            }
            if (f.k == K_UNDERSCORE) { i++; done(E_UNDERSCORE, f.from, f.first); END; }
            if (coroutine()) { i = coroutine(); block(); done(E_GEN, f.from, f.first); END; }
            if (starts_closure(f.k)) { become(f, R_CLOSURE); return; }
            if (!path_start(i)) { fail(); return; }
            RUN(R_PATH, 0);
            whole = false;
            if (is('!') && opens(at(i + 1))) { if (at(i - 1) == '>') fail(); i++; skip_group(); done(E_MACRO, f.from, f.first); }
            else if (is('{') && !f.flags) { group(IN_FIELD_VALUES); done(E_STRUCT, f.from, f.first); }
            else done(E_PATH, f.from, f.first);
            END;
        }
    }
    // k: how many ifs around this one are not complete
    LX void r_if(Frame& f) {
        switch (f.line) {
        case 0:
            f.k = chained;
            for (;;) {
                if (chained == MAX_CHAIN) { fail(); return; }
                chain[chained][0] = start();
                chain[chained][1] = node_count;
                chained++;
                expect(K_IF);
                RUN(R_EXPR, NO_STRUCT | CONDITION);
                block();
                if (bad || !eat(K_ELSE)) break;
                if (is(K_IF)) continue;
                block_expr(start(), node_count);
                break;
            }
            while (!bad && chained > f.k) { chained--; done(E_IF, chain[chained][0], chain[chained][1]); }
            whole = true;
            END;
        }
    }
    LX void r_closure(Frame& f) {
        switch (f.line) {
        case 0:
            if (is(K_FOR)) { i++; RUN(R_GENERICS, 0); }
            eat(K_CONST); eat(K_STATIC); eat(K_ASYNC); eat(K_GEN);
            if (!eat(K_MOVE)) eat(K_USE);
            expect('|');
            while (!bad && !is('|')) {
                f.k = start();
                f.x = node_count;
                skip_attributes();
                RUN(R_ONE_PATTERN, 0);
                if (eat(':')) RUN(R_TYPE, 1);
                done(N_PARAM, f.k, f.x);
                if (!eat(',')) break;
            }
            expect('|');
            if (two(i, '-', '>')) { i += 2; RUN(R_TYPE, 1); block_expr(start(), node_count); }
            else RUN(R_EXPR, f.flags & NO_STRUCT);
            done(E_CLOSURE, f.from, f.first);
            whole = false;
            END;
        }
    }
#undef RUN
#undef END

    // --- what is in brackets ---
    LX bool at_end() const { return bad || i >= to; }
    LX void statements() {
        while (!at_end()) {
            if (eat(';')) continue;
            const u32 outer = i;
            if (ends_after_attributes()) break;
            const u32 from = start(), first = node_count;
            if (is(G_STMT)) { group(IN_INVISIBLE); eat(';'); continue; }
            if (is(K_LET) || (is(K_SUPER) && at(i + 1) == K_LET)) {
                if (is(K_SUPER)) i++;
                let_statement();
                expect(';');
                done(N_LOCAL, from, first);
                continue;
            }
            if (made_statements(*this, i)) { group(IN_MADE_STATEMENTS); eat(';'); continue; }
            Item it;
            if (is(G_RESULT)) it.kind = I_NONE; else read(i, it);
            if (it.kind != I_UNKNOWN && it.kind != I_NONE && it.kind != I_CONST_BLOCK && it.kind != I_MACRO_CALL) { item_inside(it, true); continue; }
            bool whole;
            // A macro can be a statement.
            u32 k = i;
            if (path_sep(k)) k += 2;
            while (path_name(at(k)) && path_sep(k + 1)) k += 3;
            if (path_name(at(k)) && at(k + 1) == '!' && opens(at(k + 2)) && w[k + 2].partner != NONE) {
                const bool brace = at(k + 2) == '{';
                i = w[k + 2].partner + 1;
                if ((brace && !is('?') && !(is('.') && !dots(i))) || is(';')) { done(N_MACRO_STATEMENT, from, first); eat(';'); continue; }
            }
            i = outer; // operators include the attributes
            whole = expr(ANY, STATEMENT);
            if (eat(';')) continue;
            if (!whole && (!at_end() || !closes(at(to)))) fail(); // the end can also be that of a part
        }
    }

    // A statement without its semicolon
    LX void statement_in_group() {
        const u32 from = start(), first = node_count;
        skip_attributes();
        if (made_statements(*this, i)) { group(IN_MADE_STATEMENTS); return; }
        if (is(K_LET)) { let_statement(); done(N_LOCAL, from, first); return; }
        Item it;
        read(i, it);
        if (!is(G_RESULT) && it.kind != I_UNKNOWN && it.kind != I_NONE && it.kind != I_CONST_BLOCK && it.kind != I_MACRO_CALL) item_inside(it, true);
        else expr(ANY, STATEMENT);
    }
    // Without the semicolon
    LX void let_statement() {
        i++;
        pattern();
        if (eat(':')) type(true);
        if (is('=')) { i++; expr(ANY, 0); if (is(K_ELSE)) { if (at(i - 1) == '}' || lazy) fail(); i++; block(); } }
    }

    LX void field(bool named) {
        skip_attributes();
        const u32 from = start(), first = node_count;
        if (is(G_VIS)) skip_group();
        else if (eat(K_PUB) && is('(')) { const u32 d = at(i + 1); if (named || ((d == K_CRATE || d == K_SELF || d == K_SUPER) && at(i + 2) == ')') || d == K_IN) skip_group(); }
        if (named) { eat(K_UNSAFE); if (!name(c())) fail(); i++; expect(':'); }
        type(true);
        if (!named) done(N_FIELD, from, first);
        if (eat('=')) expr(ANY, 0);
        if (named) done(N_FIELD, from, first);
    }
    LX void use_tree() {
        const u32 from = start(), first = node_count;
        if (path_sep(i)) i += 2;
        if (is(G_PATH)) { skip_group(); if (!path_sep(i)) { if (eat(K_AS)) { if (!name(c())) fail(); i++; } done(N_USE, from, first); return; } i += 2; }
        for (;;) {
            if (is('*')) { i++; break; }
            if (is('{')) { group(IN_USE); break; }
            if (!path_name(c())) { fail(); return; }
            i++;
            if (path_sep(i)) { i += 2; continue; }
            if (eat(K_AS)) { if (!name(c())) fail(); i++; }
            break;
        }
        done(N_USE, from, first);
    }
    LX void params() {
        const u32 whole = start();
        skip_attributes();
        u32 from = start(); const u32 first = node_count;
        // self
        u32 k = i;
        if (at(k) == '&') { k++; if (at(k) == T_LIFETIME) k++; if (at(k) == K_PIN) k += 1; }
        if (at(k) == K_MUT || (at(k) == K_CONST && at(k - 1) == K_PIN)) k++;
        if (at(k) == K_SELF && !path_sep(k + 1)) {
            for (u32 j = i; j < k; j++) if (at(j) == T_LIFETIME) node(N_LIFETIME, j, j + 1, node_count);
            i = k + 1;
            const u32 to = end();
            if (eat(':')) type(true);
            node(N_PARAM, from, to, first);
            return;
        }
        const u32 type_from = from;
        from = whole;
        if (three_dots()) { i += 3; done(Y_VARIADIC, type_from, first); done(N_PARAM, from, first); return; }
        run_routine(R_ONE_PATTERN, 0);
        expect(':');
        if (three_dots()) { const u32 here = start(); i += 3; done(Y_VARIADIC, here, node_count); } else type(true);
        done(N_PARAM, from, first);
    }
    // Everything in the brackets at `open`, where i is after it.
    LX void contents(u32 inside) {
        const u32 open = i - 1, from = open; // only for whole groups
        u32 count = 0;
        bool comma = true;
        switch (inside) {
        case IN_BLOCK: inner_attributes(); statements(); return;
        case IN_STATEMENTS: case IN_MADE_STATEMENTS: statements(); return;
        case IN_MADE_EXPR: expr(ANY, 0); eat(';'); return;
        case IN_MADE_TYPE: type(true); return;
        case IN_TRAIT: type(true); make_trait(); return;
        case IN_MADE_PATH: run_routine(R_PATH, 1); return;
        case IN_MADE_PAT: pattern(); return;
        case IN_ITEMS:
            while (!at_end()) { Item it; read(i, it); if (it.kind == I_NONE) { inner_attributes(); break; } if (it.kind == I_UNKNOWN) { fail(); break; } item_inside(it, true); }
            return;
        case IN_INVISIBLE:
            switch (at(open)) {
            case G_EXPR: case G_EXPR_LITERAL: expr(ANY, 0); break;
            case G_LITERAL: if (eat('-')) { literal_expr(); done(E_UNARY, open + 1, 0); } else literal_expr(); break;
            case G_TYPE: case G_TYPE_PATH: type(true); break;
            case G_PAT: pattern(); break;
            case G_STMT: statement_in_group(); break;
            default: fail();
            }
            return;
        case IN_INDEX: expr(ANY, 0); return;
        case IN_BOUND: run_routine(R_BOUNDS, 1); return;
        case IN_ARRAY:
            if (!ends_after_attributes()) { i = open + 1; expr(ANY, 0); if (eat(';')) { expr(ANY, 0); node(E_REPEAT, from, i + 1, 0); return; } eat(','); }
            while (!at_end()) { expr(ANY, 0); if (!eat(',')) break; }
            node(E_ARRAY, from, i + 1, 0);
            return;
        case IN_TYPE_ARRAY:
            type(true);
            if (eat(';')) { expr(ANY, 0); node(Y_ARRAY, from, i + 1, 0); } else node(Y_SLICE, from, i + 1, 0);
            return;
        }
        while (!at_end()) {
            const u32 before = i;
            switch (inside) {
            case IN_ARGS: case IN_PAREN: if (ends_after_attributes()) return; i = before; expr(ANY, 0); break;
            case IN_FORMAT: if (name(c()) && at(i + 1) == '=' && !two(i + 1, '=', '=')) i += 2; expr(ANY, 0); break;
            case IN_TYPE_PAREN: type(true); break;
            case IN_PAT_PAREN: case IN_PATS: pattern(); break;
            case IN_PARAMS: params(); break;
            case IN_TYPE_PARAMS: {
                const u32 from = start(), first = node_count;
                skip_attributes();
                if (two(i, '.', '.') && closes(at(i + 2))) { i += 2; return; } // method(..): Trait
                if (three_dots()) { const u32 v = start(); i += 3; done(Y_VARIADIC, v, first); done(N_PARAM, from, first); break; }
                if ((name(c()) || is(K_SELF)) && at(i + 1) == ':' && !path_sep(i + 1)) { const u32 p = start(); i++; done(is_underscore(i - 1) ? P_WILD : P_IDENT, p, first); i++; if (three_dots()) { const u32 v = start(); i += 3; done(Y_VARIADIC, v, node_count); done(N_PARAM, from, first); break; } }
                type(true);
                done(N_PARAM, from, first);
                break;
            }
            case IN_FIELDS: field(true); break;
            case IN_TUPLE_FIELDS: field(false); break;
            case IN_USE: use_tree(); break;
            case IN_VARIANTS: {
                if (ends_after_attributes()) return;
                const u32 from = start(), first = node_count;
                if (is(G_VIS)) skip_group();
                else if (eat(K_PUB) && is('(')) skip_group();
                if (!name(c())) { fail(); return; }
                i++;
                if (is('(')) group(IN_TUPLE_FIELDS); else if (is('{')) group(IN_FIELDS);
                if (eat('=')) expr(ANY, 0);
                done(N_VARIANT, from, first);
                break;
            }
            case IN_FIELD_VALUES:
                if (ends_after_attributes()) return;
                if (dots(i)) { i += 2; if (!at_end()) expr(ANY, 0); return; }
                if (at(i + 1) == ':' ) { if (!name(c()) && !is(T_INT)) fail(); i += 2; expr(ANY, 0); }
                else { const u32 p = start(); if (!name(c())) fail(); i++; done(E_PATH, p, node_count); }
                break;
            case IN_PAT_FIELDS: {
                if (ends_after_attributes()) return;
                if (dots(i)) { i += 2; return; }
                if (at(i + 1) == ':' && !path_sep(i + 1)) { if (!name(c()) && !is(T_INT)) fail(); i += 2; pattern(); break; }
                const u32 p = start(), first = node_count;
                eat(K_MUT);
                if (eat(K_REF)) eat(K_MUT);
                if (!name(c())) fail();
                i++;
                done(P_IDENT, p, first);
                break;
            }
            case IN_ARMS: {
                if (ends_after_attributes()) return;
                const u32 from = start(), first = node_count;
                pattern();
                if (eat(K_IF)) expr(ANY, CONDITION);
                if (!two(i, '=', '>')) { fail(); return; }
                i += 2;
                const bool whole = expr(ANY, STATEMENT);
                done(N_ARM, from, first);
                if (!eat(',') && !whole && !at_end()) fail();
                continue;
            }
            default: fail();
            }
            count++;
            comma = eat(',');
            if (!comma) break;
        }
        const bool one = count == 1 && !comma;
        if (bad) return;
        if (inside == IN_PAREN) node(one ? E_PAREN : E_TUPLE, from, i + 1, 0);
        if (inside == IN_TYPE_PAREN) node(one ? Y_PAREN : Y_TUPLE, from, i + 1, 0);
        if (inside == IN_PAT_PAREN) node(one && last_kind != P_REST ? P_PAREN : P_TUPLE, from, i + 1, 0);
    }
    LX bool is_underscore(u32 k) const { return at(k) == K_UNDERSCORE; }

    // --- items ---
    LX bool generics_follow() const { // and not <T as Trait>::name
        if (!is('<')) return false;
        const u32 a = at(i + 1), b = at(i + 2);
        return a == '#' || a == '>' || a == K_CONST || ((a == T_LIFETIME || name(a)) && (b == '>' || b == ',' || b == '=' || (b == ':' && !path_sep(i + 2))));
    }
    // nested: what is in modules and the like is not parsed as items of their own.
    // The last type is the trait.
    LX void make_trait() {
        if (bad || !nodes) return;
        Node& x = nodes[node_count - 1];
        if (x.kind == N_GROUP) { x.end = IN_TRAIT; if (groups) groups[group_count - 1].inside = IN_TRAIT; }
        else if (x.kind == Y_PATH) x.kind = N_BOUND;
    }
    LX void item_inside(const Item& it, bool nested) {
        const u32 from = it.start, first = node_count, last = it.last + 1;
        if (it.name != NONE) i = it.name + 1;
        switch (it.kind) {
        case I_USE: i = it.start; while (!is(K_USE)) i = after(i); i++; use_tree(); expect(';'); break;
        case I_CONST_BLOCK: i = it.start; while (!is(K_CONST)) i = after(i); i++; block(); break;
        case I_FN:
            if (is('<')) generics();
            group(IN_PARAMS);
            if (two(i, '-', '>')) { i += 2; type(true); }
            where();
            if (!eat(';')) block();
            break;
        case I_STATIC: case I_CONST:
            if (is('<')) generics();
            expect(':');
            type(true);
            where();
            if (eat('=')) expr(ANY, 0);
            where();
            expect(';');
            break;
        case I_TYPE:
            if (is('<')) generics();
            if (eat(':')) bounds();
            where();
            if (eat('=')) type(true);
            where();
            expect(';');
            break;
        case I_ENUM: if (is('<')) generics(); where(); group(IN_VARIANTS); break;
        case I_STRUCT: case I_UNION:
            if (is('<')) generics();
            where();
            if (eat(';')) break;
            if (is('{')) { group(IN_FIELDS); break; }
            group(IN_TUPLE_FIELDS);
            where();
            expect(';');
            break;
        case I_TRAIT: case I_TRAIT_ALIAS:
            if (is('<')) generics();
            if (eat(':')) bounds();
            if (eat('=')) bounds();
            where();
            if (it.kind == I_TRAIT_ALIAS) { expect(';'); break; }
            if (nested) group(IN_ITEMS); else i = last;
            break;
        case I_IMPL: {
            i = it.start;
            while (!is(K_IMPL)) i = after(i);
            i++;
            if (generics_follow()) generics();
            eat(K_CONST);
            if (is('!') && at(i + 1) != '{' && at(i + 1) != K_WHERE && at(i + 1) != K_FOR) i++;
            const u32 k = i;
            type(true);
            // The trait is not a type.
            if (eat(K_FOR)) { if (k == i - 1) fail(); make_trait(); type(true); }
            where();
            if (nested) group(IN_ITEMS); else i = last;
            break;
        }
        case I_GROUP: if (nested) { i = it.body; group(IN_ITEMS); eat(';'); } return; // not a thing of its own
        case I_MOD: case I_FOREIGN_MOD:
            if (it.body != NONE && nested) { i = it.body; group(IN_ITEMS); } else i = last;
            break;
        default: i = last;
        }
        if (i != last) fail();
        if (!bad) node(N_ITEM, from, it.last + 1, first);
    }

    LX void begin(u32 at_word) { i = at_word; bad = deep = false; node_count = group_count = 0; last_kind = chained = 0; }
    // Parses one group. False if this is not for this parser.
    LX bool run(const Group& g) {
        if (g.inside == IN_ITEM) {
            begin(g.open);
            Item it;
            read(i, it);
            if (it.kind == I_UNKNOWN) return false;
            item_inside(it, false);
            return !bad;
        }
        begin(g.from);
        to = g.to;
        if (g.inside & LONG) {
            if (split(g)) return !bad;
            begin(g.from);
        }
        contents(g.inside & ~LONG);
        return !bad && i == to;
    }
};

// With room for what is nested
struct FullParser : Parser {
    Frame own[FRAMES];
    LX void begin(u32 i) { stack = own; max_frames = FRAMES; Parser::begin(i); }
};
