// Expands calls of macro_rules macros: finds the first rule whose matcher fits, and writes its other side with
// the variables filled in. Works on words (items.h), and has the same results as rustc or none.
#pragma once
#include "syntax.h"

// Macros see comments with documentation as attributes: #[doc = ".."] or #![doc = ".."]. All of those words have the
// place of the comment.
LX u32 desugared(u32 code) { return code == W_DOC ? 6 : code == W_INNER_DOC ? 7 : 1; }
// at: for every word, where it goes
LX void desugar(const Word* w, const u32* at, u32 i, Word* out) {
    const Word x = w[i];
    out += at[i];
    if (x.code != W_DOC && x.code != W_INNER_DOC) { *out = {x.start, x.end, x.code, x.partner == NONE ? NONE : at[x.partner]}; return; }
    const u32 codes[5] = {'[', T_IDENT, '=', T_RAW_STR, ']'};
    *out++ = {x.start, x.end, '#', NONE};
    if (x.code == W_INNER_DOC) *out++ = {x.start, x.end, '!', NONE};
    const u32 open = at[i + 1] - 5;
    for (u32 k = 0; k < 5; k++) out[k] = {x.start, x.end, codes[k], k == 0 ? open + 4 : k == 4 ? open : NONE};
}

// The brackets around the rules of the macro, and around the arguments
// start: the first word, which is only needed for rounds.
struct Call { u32 rules, args, edition, start; };
// Hygiene: the words that a call writes, other than its arguments, have a mark of their own, so that their variables are not those
// of others with the same name. old: the mark of the word in the macro. rules, rules_mark: the start and the mark of the bracket
// around the rules, which tell which macro it was. Every call has MARKS numbers.
struct Mark { u32 old, rules, rules_mark; };
#define MARKS 16u
enum Outcome : u32 { X_GOOD, X_NO_RULE /* an error */, X_LEFT /* not supported here */ };

// What was matched, as a list of these in order
struct Found {
    enum : u32 { VAR, LIST, ROUND, LIST_END };
    u32 kind, word;      // the $ in the matcher
    u32 from, to;        // VAR: words of the arguments
    u32 group;           // VAR: the invisible brackets around it, or 0
    u32 prev, next;      // `next` is only valid for the rule that was chosen. NONE at the ends
    u32 later;           // LIST, ROUND: the next ROUND or the LIST_END of the same list
};
// How much room the list needs, for a call with so many words. What needs more is left to rustc.
LX u32 found_room(u32 words) { return 16 * words + 64; }
#define MAX_THREADS 16u  // possibilities that are followed at the same time
#define MAX_NESTING 8u   // of repetitions
#define MAX_OPEN 64u     // brackets inside of each other in a macro

struct Expander {
    const Word* w; u32 n;
    const u8* s;
    FullParser p;
    Call call;
    Found* found; u32 room, used, head;
    Word* out; u32 out_count; // only counts if null
    u32 base;                 // added to partners
    u32 first_mark, olds[MARKS], old_count; // the marks that words of the macro have
    bool left;
    struct Thread { u32 at, found; };
    Thread now[MAX_THREADS], next[MAX_THREADS];
    u32 now_count, next_count;
    u32 matcher, body; // opening brackets

    LX u32 at(u32 i) const { return i < n ? w[i].code : (u32)T_END; }
    LX bool joined(u32 k) const { return k + 1 < n && w[k].end == w[k + 1].start; }
    LX u32 after(u32 i) const { return opens(at(i)) && w[i].partner != NONE ? w[i].partner + 1 : i + 1; }
    // How many words are one token of rustc
    LX u32 glue(u32 k) const {
        const u32 a = at(k);
        if (a >= 128 || !joined(k)) return 1;
        const u32 b = at(k + 1), c = joined(k + 1) ? at(k + 2) : 0;
        if ((a == '<' || a == '>') && b == a) return c == '=' ? 3 : 2;
        if (a == '.' && b == '.') return c == '.' || c == '=' ? 3 : 2;
        if (a == ':' && b == ':') return 2;
        if ((a == '&' || a == '|') && b == a) return 2;
        if ((a == '-' || a == '=') && b == '>') return 2;
        if (a == '<' && b == '-') return 2;
        return b == '=' && (a == '=' || a == '!' || a == '<' || a == '>' || a == '+' || a == '-' || a == '*' || a == '/' || a == '%' || a == '^' || a == '&' || a == '|') ? 2 : 1;
    }
    LX static bool symbol(u32 c) { return c > ' ' && c < 128; } // and not a kind of token
    LX bool is_doc(u32 k) const { return at(k) == T_IDENT && s[w[k].start] == '/'; } // from a comment
    LX bool same_word(u32 a, u32 b) const {
        if (invisible(at(a)) || invisible(at(b))) return false;
        if (symbol(at(a)) || symbol(at(b))) return at(a) == at(b);
        if (is_doc(a) || is_doc(b)) return (is_doc(a) || text(a, "doc")) && (is_doc(b) || text(b, "doc"));
        const u32 n = w[a].end - w[a].start;
        if (n != w[b].end - w[b].start) return false;
        for (u32 k = 0; k < n; k++) if (s[w[a].start + k] != s[w[b].start + k]) return false;
        return true;
    }
    LX bool same_token(u32 a, u32 b) const {
        const u32 k = glue(a);
        if (at(b) == T_END || k != glue(b)) return false;
        for (u32 j = 0; j < k; j++) if (!same_word(a + j, b + j)) return false;
        return true;
    }
    LX bool text(u32 k, const char* t) const {
        u32 p = w[k].start;
        while (p < w[k].end && *t && s[p] == *t) { p++; t++; }
        return p == w[k].end && !*t;
    }
    LX static bool any_name(u32 c) { return c == T_IDENT || c == T_RAW_IDENT || (c >= 256 && c < G_FIRST); }

    // --- what is at a place of a matcher or body ---
    LX bool is_operator(u32 k) const { return (at(k) == '*' || at(k) == '+' || at(k) == '?') && glue(k) == 1; }
    LX bool is_list(u32 k) const { return at(k) == '$' && at(k + 1) == '('; }
    // Of the $( at k: the operator, and the separator or NONE
    LX u32 operation(u32 k, u32& separator) const {
        const u32 q = w[k + 1].partner + 1;
        separator = NONE;
        if (is_operator(q)) return q;
        separator = q;
        return q + glue(q);
    }
    LX bool ends_list(u32 k) const { return at(k) == ')' && at(w[k].partner - 1) == '$'; }

    // --- matching ---
    LX u32 add(u32 kind, u32 word, u32 from, u32 to, u32 prev) {
        if (used == room) { left = true; return NONE; }
        found[used] = {kind, word, from, to, 0, prev, NONE, NONE};
        return used++;
    }
    LX void go(u32 at, u32 f) { if (now_count == MAX_THREADS) left = true; else now[now_count++] = {at, f}; }
    LX void wait(u32 at, u32 f) { if (next_count == MAX_THREADS) left = true; else next[next_count++] = {at, f}; }

    LX bool starts_type(u32 i) const {
        const u32 k = at(i);
        return Parser::path_name(k) || k == K_UNDERSCORE || k == K_FOR || k == K_IMPL || k == K_FN || k == K_UNSAFE || k == K_EXTERN || k == K_DYN || k == '(' || k == '[' || k == '!'
            || k == '*' || k == '&' || k == '?' || k == T_LIFETIME || k == '<' || k == G_TYPE || Parser::path_group(k) || (k == ':' && glue(i) == 2);
    }
    LX bool starts_pattern(u32 i) const {
        const u32 k = at(i);
        return any_name(k) || Parser::literal(k) || Parser::value_group(k) || Parser::path_group(k) || k == G_META || k == G_PAT || k == G_TYPE || k == '(' || k == '[' || k == '&' || k == '-' || k == '<' || k == '!' || (k == '.' && glue(i) > 1) || (k == ':' && glue(i) == 2);
    }
    enum Fragment : u32 { F_BAD, F_EXPR, F_EXPR_2021, F_TY, F_PAT, F_PAT_PARAM, F_STMT, F_BLOCK, F_ITEM, F_PATH, F_TT, F_IDENT, F_LIFETIME, F_LITERAL, F_VIS, F_META };
    LX u32 fragment(u32 k) const {
        if (text(k, "expr")) return call.edition < 2024 ? F_EXPR_2021 : F_EXPR;
        if (text(k, "expr_2021")) return F_EXPR_2021;
        if (text(k, "ty")) return F_TY;
        if (text(k, "pat")) return call.edition < 2021 ? F_PAT_PARAM : F_PAT;
        if (text(k, "pat_param")) return F_PAT_PARAM;
        if (text(k, "stmt")) return F_STMT;
        if (text(k, "block")) return F_BLOCK;
        if (text(k, "item")) return F_ITEM;
        if (text(k, "path")) return F_PATH;
        if (text(k, "tt")) return F_TT;
        if (text(k, "ident")) return F_IDENT;
        if (text(k, "lifetime")) return F_LIFETIME;
        if (text(k, "literal")) return F_LITERAL;
        if (text(k, "vis")) return F_VIS;
        return text(k, "meta") ? F_META : F_BAD;
    }
    LX bool can_start(u32 f, u32 i) {
        const u32 k = at(i);
        if (k == T_END || (closes(k) && f != F_VIS)) return false;
        p.i = i;
        switch (f) {
        case F_EXPR: return p.starts_expr(0) && k != K_LET;
        case F_EXPR_2021: return p.starts_expr(0) && k != K_LET && k != K_CONST && k != K_UNDERSCORE;
        case F_TY: return starts_type(i);
        case F_PAT: return starts_pattern(i) || k == '|';
        case F_PAT_PARAM: return starts_pattern(i);
        case F_BLOCK: return k == '{' || k == G_BLOCK || k == G_STMT || Parser::value_group(k);
        case F_PATH: case F_META: return any_name(k) || (invisible(k) && k != G_ITEM && k != G_BLOCK && k != G_VIS) || (k == ':' && glue(i) == 2);
        case F_IDENT: return any_name(k) && k != K_UNDERSCORE;
        case F_LIFETIME: return k == T_LIFETIME;
        case F_LITERAL: return Parser::literal(k) || k == '-' || k == G_LITERAL || k == G_EXPR_LITERAL;
        case F_VIS: return k == ',' || any_name(k) || invisible(k) || starts_type(i);
        }
        return true;
    }
    // Where the fragment at i ends, or NONE
    LX u32 parse(u32 f, u32 i, u32 to) {
        p.begin(i);
        p.to = to;
        const u32 k = at(i);
        switch (f) {
        case F_TT: return opens(k) ? w[i].partner + 1 : i + glue(i);
        case F_IDENT: case F_LIFETIME: return i + 1;
        case F_EXPR: case F_EXPR_2021: p.expr(ANY, 0); break;
        case F_TY: p.type(true); break;
        case F_PAT: p.pattern(); break;
        case F_PAT_PARAM: p.run_routine(Parser::R_ONE_PATTERN, 0); break;
        case F_PATH: p.run_routine(Parser::R_PATH, 1); break;
        case F_LITERAL: p.eat('-'); p.literal_expr(); break;
        case F_BLOCK: if (k == T_LIFETIME) { p.i++; p.expect(':'); } p.block(); break;
        case F_VIS:
            if (k == G_VIS) return w[i].partner + 1;
            if (k != K_PUB) return i;
            p.i++;
            if (p.is('(')) { const u32 d = at(i + 2); if (d == K_IN || ((d == K_CRATE || d == K_SELF || d == K_SUPER) && at(i + 3) == ')')) p.skip_group(); }
            break;
        case F_META:
            if (k == G_META) return w[i].partner + 1;
            if (k == K_UNSAFE) return opens(at(i + 1)) ? w[i + 1].partner + 1 : NONE;
            p.run_routine(Parser::R_PATH, 0);
            if (opens(p.c())) p.skip_group();
            else if (p.is('=') && glue(p.i) == 1) { p.i++; p.expr(ANY, 0); }
            break;
        case F_ITEM: case F_STMT: {
            Item it;
            p.read(i, it);
            if (it.kind != I_UNKNOWN && it.kind != I_NONE && !(f == F_STMT && (it.kind == I_MACRO_CALL || it.kind == I_CONST_BLOCK))) return it.last + 1;
            if (f == F_ITEM) return NONE;
            if (k == G_STMT) return w[i].partner + 1;
            p.skip_attributes();
            if (p.is(K_LET)) { p.let_statement(); break; }
            p.i = i;
            p.expr(ANY, STATEMENT);
            break;
        }
        default: return NONE;
        }
        return p.bad ? NONE : p.i;
    }

    // The brackets around a fragment that was just parsed. Those that it has already are not repeated.
    LX u32 group_of(u32 f, u32 from, u32 to) const {
        const u32 k = at(from);
        u32 g = 0;
        switch (f) {
        case F_EXPR: case F_EXPR_2021:
            g = p.last_kind == E_LITERAL || (k == '-' && to - from == 2) || (to - from > 1 && w[from].partner == to - 1 && (k == G_LITERAL || k == G_EXPR_LITERAL)) ? G_EXPR_LITERAL : G_EXPR;
            break;
        case F_TY: g = Parser::path_group(k) || (p.last_kind == Y_PATH && k != '<') ? G_TYPE_PATH : G_TYPE; break;
        case F_PAT: case F_PAT_PARAM: g = G_PAT; break;
        case F_STMT: g = G_STMT; break;
        case F_BLOCK: g = G_BLOCK; break;
        case F_ITEM: g = G_ITEM; break;
        case F_PATH: g = G_PATH; break;
        case F_LITERAL: g = G_LITERAL; break;
        case F_VIS: g = G_VIS; break;
        case F_META: g = G_META; break;
        default: return 0;
        }
        return g == k && w[from].partner == to - 1 ? 0 : g;
    }

    // One step of all threads, like `parse_tt_inner` in rustc_expand/src/mbe/macro_parser.rs. They all are before
    // word i of the arguments. Returns whether the rule can still fit. `ends`: whether it does.
    LX bool match(u32& i, bool& ends) {
        const u32 to = w[call.args].partner, end = w[matcher].partner;
        ends = false;
        u32 variable = NONE, var_found = NONE;
        bool complete = false;
        next_count = 0;
        while (now_count && !left) {
            const Thread t = now[--now_count];
            const u32 k = t.at;
            if (k == end) { if (i == to) { if (complete || variable != NONE) left = true; complete = true; head = t.found; } continue; }
            if (is_list(k)) {
                u32 separator;
                const u32 op = operation(k, separator), f = add(Found::LIST, k, 0, 0, t.found);
                if (!is_operator(op)) left = true;
                if (left) break;
                if (at(op) != '+') go(op + 1, add(Found::LIST_END, k, 0, 0, f));
                go(k + 2, add(Found::ROUND, k, 0, 0, f));
                continue;
            }
            if (ends_list(k)) {
                const u32 list = w[k].partner - 1;
                u32 separator;
                const u32 op = operation(list, separator);
                go(op + 1, add(Found::LIST_END, list, 0, 0, t.found));
                if (separator != NONE) { if (i < to && same_token(separator, i)) wait(list + 2, add(Found::ROUND, list, 0, 0, t.found)); }
                else if (at(op) != '?') go(list + 2, add(Found::ROUND, list, 0, 0, t.found));
                continue;
            }
            if (at(k) == '$' && any_name(at(k + 1)) && at(k + 2) == ':') {
                const u32 f = fragment(k + 3);
                if (f == F_BAD) { left = true; break; }
                if (i >= to || !can_start(f, i)) continue;
                if (variable != NONE || complete) { left = true; break; } // ambiguous
                variable = k;
                var_found = t.found;
                continue;
            }
            if (at(k) == '$' && !closes(at(k + 1))) { left = true; break; }
            // rustc ignores documentation in matchers.
            if (at(k) == '#' && w[k].end - w[k].start > 1) { go(after(k + 1 + (at(k + 1) == '!')), t.found); continue; }
            if (i < to && same_token(k, i)) wait(k + glue(k), t.found);
        }
        if (left) return false;
        if (complete) { if (next_count) left = true; ends = true; return true; }
        if (variable != NONE) {
            if (next_count) { left = true; return false; }
            const u32 after = parse(fragment(variable + 3), i, to);
            // rustc ends with an error, and does not try other rules.
            if (after == NONE) { left = true; return false; }
            const u32 f = add(Found::VAR, variable, i, after, var_found);
            if (left) return false;
            found[f].group = group_of(fragment(variable + 3), i, after);
            go(variable + 4, f);
            i = after;
            return true;
        }
        if (!next_count) return false; // does not fit
        for (u32 k = 0; k < next_count; k++) now[k] = next[k];
        now_count = next_count;
        // All of them stand before the same token.
        i = opens(at(i)) || closes(at(i)) ? i + 1 : i + glue(i);
        return true;
    }

    // --- writing ---
    LX void word(const Word& x) { if (out) out[out_count] = x; out_count++; }
    // A word of the macro
    LX void own(Word x) {
        u32 k = 0;
        while (k < old_count && olds[k] != x.mark) k++;
        if (k == old_count) { if (k == MARKS) { left = true; return; } olds[old_count++] = x.mark; }
        x.mark = first_mark + k;
        word(x);
    }
    LX Mark mark(u32 k) const { return k < old_count ? Mark{olds[k], w[call.rules].start, w[call.rules].mark} : Mark{0, 0, 0}; }
    // Words with all of their brackets. Partners are numbers of words of the result.
    LX void copy(u32 from, u32 to) {
        const u32 here = out_count;
        for (u32 k = from; k < to; k++) { Word x = w[k]; if (x.partner != NONE) x.partner = x.partner - from + here + base; word(x); }
    }

    // Links what was found in the order of the arguments, and the rounds of lists
    LX void link() {
        u32 after = NONE, open[MAX_NESTING + 1], depth = 0;
        for (u32 f = head; f != NONE; f = found[f].prev) {
            found[f].next = after;
            after = f;
            if (found[f].kind == Found::LIST_END) { if (depth > MAX_NESTING) { left = true; return; } open[depth++] = f; }
            else if (found[f].kind == Found::ROUND) { found[f].later = open[depth - 1]; open[depth - 1] = f; }
            else if (found[f].kind == Found::LIST) found[f].later = open[--depth];
        }
        head = after;
    }
    // Two macros can have put the same name into the macro that they wrote.
    LX bool same_variable(u32 a, u32 b) const { return w[a].mark == w[b].mark && same_word(a, b); }
    // Whether the matcher has the variable of word k between from and to
    LX bool declares(u32 from, u32 to, u32 k) const {
        for (u32 j = from; j < to; j++) if (at(j) == '$' && any_name(at(j + 1)) && at(j + 2) == ':' && same_variable(j + 1, k)) return true;
        return false;
    }
    u32 round[MAX_NESTING], rounds; // of the repetitions around this place of the body
    // The variable of word k: what it stands for here, or the LIST that it repeats in, or NONE
    LX u32 look_up(u32 k) const {
        u32 level = 0, f = head;
        while (f != NONE) {
            const Found& x = found[f];
            if (x.kind == Found::VAR) { if (same_variable(x.word + 1, k)) return f; f = x.next; }
            else if (x.kind == Found::LIST) {
                if (!declares(x.word + 2, w[x.word + 1].partner, k)) { while (found[f].kind != Found::LIST_END) f = found[f].later; f = found[f].next; continue; }
                if (level == rounds) return f;
                f = x.later;
                for (u32 r = 0; r < round[level]; r++) { if (found[f].kind == Found::LIST_END) return NONE; f = found[f].later; }
                if (found[f].kind == Found::LIST_END) return NONE;
                level++;
                f = found[f].next;
            } else return NONE;
        }
        return NONE;
    }
    // How often the $( at k repeats, or NONE if that is not clear
    LX u32 count_rounds(u32 k) const {
        u32 all = NONE;
        for (u32 j = k + 2; j < w[k + 1].partner; j++) {
            if (at(j) != '$' || !any_name(at(j + 1))) continue;
            u32 f = look_up(j + 1);
            if (f == NONE || found[f].kind != Found::LIST) continue;
            u32 count = 0;
            for (f = found[f].later; found[f].kind != Found::LIST_END; f = found[f].later) count++;
            if (all != NONE && all != count) return NONE;
            all = count;
        }
        return all;
    }
    LX void write() {
        rounds = 0;
        u32 total[MAX_NESTING], list[MAX_NESTING];
        const u32 end = w[body].partner;
        u32 open[MAX_OPEN], opened = 0; // brackets of the body, in the result
        for (u32 k = body + 1; !left;) {
            if (rounds && k == w[list[rounds - 1] + 1].partner) {
                u32 separator;
                const u32 op = operation(list[rounds - 1], separator);
                if (++round[rounds - 1] < total[rounds - 1]) {
                    if (separator != NONE) for (u32 j = separator; j < op; j++) own(w[j]);
                    k = list[rounds - 1] + 2;
                } else { rounds--; k = op + 1; }
                continue;
            }
            if (k >= end) break;
            if (is_list(k)) {
                u32 separator;
                const u32 op = operation(k, separator), count = count_rounds(k);
                if (count == NONE || rounds == MAX_NESTING || !is_operator(op) || (at(op) == '+' && !count) || (at(op) == '?' && count > 1)) { left = true; return; }
                if (!count) { k = op + 1; continue; }
                list[rounds] = k; total[rounds] = count; round[rounds] = 0;
                rounds++;
                k += 2;
                continue;
            }
            if (at(k) == '$' && !closes(at(k + 1))) {
                if (!any_name(at(k + 1))) { left = true; return; } // ${..} and $$
                const u32 f = at(k + 1) == K_CRATE ? NONE : look_up(k + 1);
                if (f != NONE) {
                    const Found& x = found[f];
                    if (x.kind != Found::VAR) { left = true; return; } // still repeating
                    const u32 here = out_count, a = w[x.from].start, b = x.to > x.from ? w[x.to - 1].end : a, size = x.to - x.from;
                    if (x.group) word({a, a, x.group, here + size + 1 + base});
                    copy(x.from, x.to);
                    if (x.group) word({b, b, x.group + 1, here + base});
                    k += 2;
                    continue;
                }
                // $crate is a word, like for rustc.
                if (at(k + 1) == K_CRATE) word({w[k].start, w[k + 1].end, K_CRATE, NONE});
                else { own(w[k]); own(w[k + 1]); }
                k += 2;
                continue;
            }
            Word x = w[k++];
            if (opens(x.code)) { if (opened == MAX_OPEN) { left = true; return; } open[opened++] = out_count; }
            else if (closes(x.code)) { const u32 o = open[--opened]; x.partner = o + base; if (out) out[o].partner = out_count + base; }
            own(x);
        }
    }

    LX Outcome run(const Call& c) {
        call = c;
        p.w = w; p.n = n; p.s = s; p.nodes = nullptr; p.groups = nullptr;
        out_count = old_count = 0;
        left = false;
        const bool only = at(c.rules) == '(' && c.rules >= 2 && at(c.rules - 2) == K_MACRO; // macro name(..) {..}
        const u32 last = only ? c.rules + 1 : w[c.rules].partner;
        for (u32 k = only ? c.rules : c.rules + 1; k < last;) {
            matcher = k;
            if (!opens(at(k)) || !(only || (at(w[k].partner + 1) == '=' && at(w[k].partner + 2) == '>'))) return X_LEFT;
            body = w[k].partner + (only ? 1 : 3);
            if (!opens(at(body))) return X_LEFT;
            used = 0;
            now[0] = {matcher + 1, NONE};
            now_count = 1;
            u32 i = c.args + 1;
            bool ends = false;
            while (match(i, ends) && !ends) {}
            if (left) return X_LEFT;
            if (ends) {
                link();
                write();
                return left ? X_LEFT : X_GOOD;
            }
            k = w[body].partner + 1;
            if (at(k) == ';' || at(k) == ',') k++;
        }
        return X_NO_RULE;
    }
};

// --- rounds ---
// A round replaces all calls that are not inside of other calls and whose macro is known. Everything stays in the
// order of the source, so scopes are ranges of words, also for macros that other macros define.
#define W_LEFT 450u // instead of the ! of calls that cannot be expanded here

// The brackets with the rules, its name, and where it is known. Of kernels/builtin.rs, also the editions: 1 before 2021, 2 since 2021
struct Macro { u32 rules, name, from, to, exported, editions; };
struct Expansion { u32 start, args, rules, outcome, size; };

// Where its text starts, which is with its name, and whether it uses core instead of std
struct Crate { u32 start, edition, name_size, no_std; };
enum : u32 { CORE, STD }; // the first crates. alloc is part of core here.

struct Rounds : Outline {
    const u8* s;
    const Crate* crates; u32 crate_count; // the last is the one that is expanded

    LX static bool bracket(u32 c) { return c == '(' || c == '[' || c == '{'; }
    // If a call starts at i: where the name of the macro is, which is the last part of a path, or NONE.
    LX u32 call(u32 i) const {
        if ((i >= 2 && path_sep(i - 2)) || (i && path_sep(i) && Parser::path_name(at(i - 1)))) return NONE;
        u32 k = path_sep(i) ? i + 2 : i;
        while (Parser::path_name(at(k)) && path_sep(k + 1)) k += 3;
        return name(at(k)) && at(k + 1) == '!' && bracket(at(k + 2)) && w[k + 2].partner != NONE ? k : NONE;
    }
    // macro_rules! name {..}, or macro name {..}, or macro name(..) {..}
    LX bool definition(u32 i) const {
        const u32 k = i + 2 + (at(i) == K_MACRO_RULES);
        return ((at(i) == K_MACRO_RULES && at(i + 1) == '!') || at(i) == K_MACRO) && name(at(k - 1)) && bracket(at(k)) && w[k].partner != NONE;
    }
    // Whether the calls in the brackets at k have to wait: those in arguments, and in macros.
    LX bool waits(u32 k) const {
        if (k < 2 || !bracket(at(k))) return false;
        const u32 a = at(k - 1), b = at(k - 2);
        if ((a == '!' || a == W_LEFT) && name(b)) return true;
        if (name(a) && ((b == '!' && k > 2 && at(k - 3) == K_MACRO_RULES) || b == K_MACRO)) return true;
        const u32 p = a == ')' ? w[k - 1].partner : 0; // macro name(..) {..}
        return p != NONE && p >= 2 && name(at(p - 1)) && at(p - 2) == K_MACRO;
    }
    LX u32 step(u32 k) const {
        if (w[k].partner == NONE) return 0;
        return opens(at(k)) ? waits(k) : closes(at(k)) && waits(w[k].partner) ? ~0u : 0u;
    }
    LX bool text(u32 k, const char* t) const {
        u32 p = w[k].start;
        while (p < w[k].end && *t && s[p] == *t) { p++; t++; }
        return p == w[k].end && !*t;
    }
    // Where the name of an attribute before word i is, or NONE
    LX u32 attribute_at(u32 i, const char* t) const {
        while (i && at(i - 1) == G_ITEM) i--; // #[a] $item
        while (i > 2 && at(i - 1) == ']' && w[i - 1].partner != NONE) {
            const u32 open = w[i - 1].partner;
            if (open < 1 || at(open - 1) != '#') return NONE;
            // cfg_attr can leave several in the same brackets.
            for (u32 k = open; k < i - 1; k = after(k + (k == open))) if ((k == open || at(k) == ',') && text(k + 1, t)) return k + 1;
            i = open - 1;
        }
        return NONE;
    }
    LX bool attribute(u32 i, const char* t) const { return attribute_at(i, t) != NONE; }
    // Where the scope around word k ends
    LX u32 scope(u32 k) const {
        for (;;) {
            while (k < n && at(k) != T_END && !(closes(at(k)) && !invisible(at(k)))) k = after(k);
            if (at(k) != '}' || w[k].partner == NONE) return k;
            // #[macro_use] mod name { .. }
            u32 m = w[k].partner;
            if (m < 2 || at(m - 2) != K_MOD) return k;
            m -= 2;
            if (m && at(m - 1) == K_PUB) m--;
            else if (m && at(m - 1) == ')' && w[m - 1].partner != NONE && w[m - 1].partner && at(w[m - 1].partner - 1) == K_PUB) m = w[m - 1].partner - 1;
            if (!attribute(m, "macro_use")) return k;
            k++;
        }
    }
    LX Macro macro(u32 i) const {
        if (at(i) == K_MACRO) { // has no scope, but is an item like a function
            u32 k = i; // before pub
            if (k && at(k - 1) == ')' && w[k - 1].partner != NONE) k = w[k - 1].partner;
            const bool pub = k && at(k - 1) == K_PUB;
            return {attribute(pub ? k - 1 : i, "rustc_builtin_macro") ? NONE : i + 2, i + 1, 0, 0, pub, 0};
        }
        const u32 last = w[i + 3].partner;
        if (attribute(i, "rustc_builtin_macro")) return {NONE, i + 2, 0, 0, attribute(i, "macro_export"), 0};
        const u32 editions = attribute(i, "before_2021") ? 1 : attribute(i, "since_2021") ? 2 : 0;
        return {i + 3, i + 2, last, scope(last + 1), attribute(i, "macro_export"), editions};
    }
    LX u32 name_start(u32 k) const { const u32 p = w[k].start; return p + (s[p] == 'r' && s[p + 1] == '#' ? 2 : 0); } // r#try is try
    LX bool same(u32 a, u32 b) const {
        const u32 from = name_start(a), to = name_start(b), size = w[a].end - from;
        if (size != w[b].end - to) return false;
        for (u32 k = 0; k < size; k++) if (s[from + k] != s[to + k]) return false;
        return true;
    }
    // The crate that word k comes from. $crate means this one.
    LX u32 crate_of(u32 k) const { return crate_at(w[k].start); }
    // The edition that decides what panic!, unreachable! and assert! at i are. Those that debug_assert! and assert! make follow
    // the call of these.
    LX u32 panic_edition(u32 i, u32 k) const {
        u32 c = crate_of(i);
        const bool inner = k == i ? text(k, "panic") : text(k, "assert");
        for (u32 j = i; inner && c <= STD && j;) {
            j--;
            if (closes(at(j)) && w[j].partner != NONE) j = w[j].partner;
            else if (at(j) == G_RESULT) c = crate_of(j); // has the start of the call
        }
        return crates[c].edition;
    }
    LX u32 crate_at(u32 start) const {
        u32 lo = 0, hi = crate_count;
        while (hi - lo > 1) { const u32 m = (lo + hi) / 2; if (crates[m].start <= start) lo = m; else hi = m; }
        return lo;
    }
    // The crate that a path starts with whose first word is k, or NONE if that is something else
    LX u32 crate_named(u32 k) const {
        if (at(k) == K_CRATE) return crate_of(k);
        if (text(k, "core") || text(k, "alloc")) return CORE;
        if (text(k, "std")) return STD;
        const u32 size = w[k].end - w[k].start;
        for (u32 c = crate_count; --c > STD;) {
            if (crates[c].name_size != size) continue;
            u32 j = 0;
            while (j < size && s[crates[c].start + j] == s[w[k].start + j]) j++;
            if (j == size) return c;
        }
        return NONE;
    }
    // The rules for the call at i, whose name is at k, or NONE. Macros of the same scope hide earlier ones. Without any, this
    // should follow paths and imports. Instead, it takes the macro of that name that the crate itself has, or else the one of
    // the standard library, or else of another crate. None if there are several.
    LX u32 find(u32 i, u32 k, const Macro* macros, u32 count) const {
        const u32 own = crate_count - 1, want = k == i ? NONE : crate_named(path_sep(i) ? i + 2 : i);
        u32 best = 0, best_rules = NONE;
        for (u32 j = count; j--;) {
            const Macro& m = macros[j];
            if (!same(m.name, k)) continue;
            if (k == i && m.from < i && i < m.to) return m.rules;
            if (m.editions && (m.editions == 2) != (panic_edition(i, k) >= 2021)) continue;
            const u32 c = crate_of(m.name);
            if (c == own ? want != NONE && want != own : !m.exported) continue;
            const u32 rank = c == want ? 5 : c == own ? 4 : c > STD ? 1 : (c == CORE) == !!crates[own].no_std ? 3 : 2;
            if (rank > best) { best = rank; best_rules = m.rules; }
            else if (rank == best && c > STD) best_rules = NONE;
        }
        return best_rules;
    }
};

// --- conditional compilation ---
// Every #[cfg(..)] that is false removes what it belongs to. Those in arguments of calls and in macros wait, like calls.
#define MAX_CONDITIONS 32u // inside of each other

struct Conditions : Rounds {
    FullParser p;
    const u8* set; u32 set_size; // what is set: name or name=value, each with a 0 after it
    bool left;                   // not supported here

    // Whether the name at word k is set, with the string at word v, or without one if NONE
    LX bool is_set(u32 k, u32 v) const {
        for (u32 i = 0; i < set_size; i++) {
            bool same = true;
            for (u32 c = w[k].start; c < w[k].end; c++, i++) if (set[i] != s[c]) { same = false; break; }
            if (same && v != NONE) {
                if (set[i] == '=') {
                    i++;
                    for (u32 c = w[v].start + 1; c + 1 < w[v].end; c++, i++) if (set[i] != s[c]) { same = false; break; }
                } else same = false;
            }
            if (same && !set[i]) return true;
            while (set[i]) i++;
        }
        return false;
    }
    // The condition at k, which is all there is up to word `end`, except for a comma. Or only as far as one goes, if `rest`
    // is not null: then that is where it ends.
    LX bool holds(u32 k, u32 end, u32* rest = nullptr) {
        struct { u32 kind, last; bool result; } open[MAX_CONDITIONS];
        u32 depth = 0;
        for (;;) {
            bool value = false;
            while (invisible(at(k))) k++; // from variables
            if (k >= end) { left = true; return true; }
            if (at(k + 1) == '(' && w[k + 1].partner != NONE) {
                const u32 kind = text(k, "all") ? 0 : text(k, "any") ? 1 : text(k, "not") ? 2 : 3;
                if (kind == 3 || depth == MAX_CONDITIONS) { left = true; return true; }
                const u32 last = w[k + 1].partner;
                if (k + 2 < last) { open[depth++] = {kind, last, kind != 1}; k += 2; continue; }
                if (kind == 2) { left = true; return true; }
                value = kind == 0;
                k = last + 1;
            } else if (at(k) == K_TRUE || at(k) == K_FALSE) value = at(k++) == K_TRUE;
            else if (!name(at(k))) { left = true; return true; }
            else if (at(k + 1) == '=') {
                u32 v = k + 2;
                while (invisible(at(v))) v++;
                if (at(v) != T_STR) { left = true; return true; }
                for (u32 c = w[v].start; c < w[v].end; c++) if (s[c] == '\\') { left = true; return true; }
                value = is_set(k, v);
                k = v + 1;
            } else { value = is_set(k, NONE); k++; }
            // value is that of the condition before k.
            for (;;) {
                while (at(k) == ',' || (invisible(at(k)) && closes(at(k)))) k++;
                if (!depth) { if (rest) *rest = k; else if (k != end) left = true; return value; }
                auto& o = open[depth - 1];
                if (o.kind == 0) o.result = o.result && value;
                else if (o.kind == 1) o.result = o.result || value;
                else { if (k != o.last) { left = true; return true; } o.result = !value; }
                if (k != o.last) break;
                value = o.result;
                depth--;
                k++;
            }
        }
    }
    // Where the thing that starts at k, without its attributes, ends: after its comma or semicolon. NONE if that is not clear.
    LX u32 end_of(u32 k) {
        Item it;
        p.read(k, it);
        if (it.kind == I_MACRO_CALL) { if (at(it.last) == ';' || (at(it.last + 1) != '.' && at(it.last + 1) != '?')) return it.last + 1; }
        else if (it.kind != I_UNKNOWN && it.kind != I_NONE) return it.last + 1;
        if (closes(at(k)) || at(k) == T_END) return NONE;
        p.begin(k);
        p.to = n;
        if (at(k) == K_LET) { p.let_statement(); return p.bad ? NONE : p.i + (at(p.i) == ';'); }
        // An arm of a match
        for (u32 j = k; j < n && at(j) != ',' && at(j) != ';' && at(j) != T_END && !closes(at(j)); j = after(j)) {
            if (!p.two(j, '=', '>')) continue;
            p.i = j + 2;
            p.expr(ANY, STATEMENT);
            return p.bad ? NONE : p.i + (at(p.i) == ',');
        }
        // A field, parameter or the like
        const bool pub = at(k) == K_PUB || at(k) == G_VIS;
        if (pub) { k = after(k); if (at(k - 1) == K_PUB && at(k) == '(') k = after(k); }
        const u32 colon = k + (at(k) == K_MUT) + 1;
        const bool named = name(at(colon - 1)) && at(colon) == ':' && !path_sep(colon);
        if (pub || named) {
            p.i = named ? colon + 1 : k;
            p.type(true);
            if (!p.bad && (at(p.i) == ',' || at(p.i) == '>' || closes(at(p.i)))) return p.i + (at(p.i) == ',');
            k = named ? colon + 1 : k;
            p.begin(k);
        }
        // The type of a field without a name can look like a comparison: A<B, C>
        if (p.path_start(k)) { p.type(true); if (!p.bad && (at(p.i) == ',' || closes(at(p.i)))) return p.i + (at(p.i) == ','); p.begin(k); }
        p.expr(ANY, STATEMENT);
        return p.bad ? NONE : p.i + (at(p.i) == ',' || at(p.i) == ';');
    }
    // If word i starts a cfg that is false: what it removes. Tests are removed in the same way. Of a cfg_attr, either the
    // attribute is removed, or only what is around its contents: then last is the bracket at the end, which also goes.
    LX u32 first_attribute(u32 i) const {
        while (i && at(i - 1) == ']' && w[i - 1].partner != NONE && w[i - 1].partner && at(w[i - 1].partner - 1) == '#') i = w[i - 1].partner - 1;
        return i;
    }
    LX bool removes(u32 i, u32& from, u32& to, u32& last) {
        left = false;
        last = NONE;
        if (at(i) != '#') return false;
        const bool inner = at(i + 1) == '!';
        u32 k = i + 1 + inner;
        if (at(k) != '[') return false;
        k++;
        if (at(k) == G_META) k++;
        from = i;
        if (text(k, "cfg_attr") && at(k + 1) == '(' && w[k + 1].partner != NONE) {
            const u32 end = w[k + 1].partner;
            const bool value = holds(k + 2, end, &to);
            if (left) return false;
            if (!value || to >= end) to = w[i + 1 + inner].partner + 1;
            else { from = k; last = end; }
            return true;
        }
        const bool test = !inner && at(k + 1) == ']' && text(k, "test");
        if (test ? is_set(k, NONE) : !text(k, "cfg") || at(k + 1) != '(' || w[k + 1].partner == NONE) return false;
        if ((!test && holds(k + 2, w[k + 1].partner)) || left) return false;
        if (inner) {
            to = i;
            while (at(to) != T_END && !closes(at(to))) to = after(to);
            const u32 open = at(to) == '}' ? w[to].partner : NONE;
            if (open == NONE || open < 2 || at(open - 2) != K_MOD) return true;
            // Without the module itself too
            to++;
            from = open - 2;
            if (from && at(from - 1) == K_UNSAFE) from--;
            if (from && closes(at(from - 1)) && at(from - 1) != '}' && at(from - 1) != ']' && w[from - 1].partner != NONE && (at(from - 1) == G_VIS + 1 || (w[from - 1].partner && at(w[from - 1].partner - 1) == K_PUB))) from = w[from - 1].partner;
            if (from && at(from - 1) == K_PUB) from--;
            from = first_attribute(from);
            return true;
        }
        // The attributes before it belong to the same.
        from = first_attribute(from);
        to = end_of(attributes(i));
        left = to == NONE;
        return !left;
    }
};
