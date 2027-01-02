// What the kernels for names, types and bodies get, and how that becomes the structures with the code. The CPU gets the same for what
// the GPU leaves to it, see cpu_infer.
#pragma once
#include "infer.h"

namespace on_gpu {
struct Input { const u8* s; const Word* w; const Crate* crates; const u32* crate_root; const Macro* macros; Names t; u32 n, crate_count, macro_count, pad; };
LX static Resolver resolver(const Input& in, const Meaning* known) {
    Resolver r;
    r.w = in.w; r.n = in.n; r.s = in.s; r.crates = in.crates; r.crate_count = in.crate_count; r.t = in.t; r.crate_root = in.crate_root;
    r.macros = in.macros; r.macro_count = in.macro_count; r.known = known; r.left = false;
    return r;
}
struct BodiesInput {
    const Node* nodes; const u32* groups; u32 node_count, group_count, shift, pad; const Mark* marks; const u32* foreign_constant;
    const u32 *parent, *owner, *which, *constant; const Binding* bindings; const u32 *head, *next; u32 buckets, pad2;
    Around around;
};
LX static Bodies bodies(const Input& in, const Meaning* known, const BodiesInput& b) {
    Bodies r;
    (Resolver&)r = resolver(in, known);
    r.nodes = b.nodes; r.node_count = b.node_count; r.groups = b.groups; r.group_count = b.group_count; r.shift = b.shift; r.marks = b.marks; r.foreign_constant = b.foreign_constant;
    r.parent = b.parent; r.owner = b.owner; r.which = b.which; r.around = b.around; r.constant = b.constant;
    r.bindings = b.bindings; r.binding_head = b.head; r.binding_next = b.next; r.binding_buckets = b.buckets;
    return r;
}
struct TypesInput { TypeLists l; const Answer* answers; const Term* foreign_terms; };
LX static Types types(const Input& in, const Meaning* known, const BodiesInput& b, const TypesInput& x) {
    Types r;
    (Bodies&)r = bodies(in, known, b);
    r.l = x.l; r.answers = x.answers; r.foreign_terms = x.foreign_terms;
    r.terms = nullptr; r.args = nullptr; r.next_term = r.next_arg = 0;
    return r;
}
struct SolveInput { World world; const Part* written; const u32* written_at; u32 first_part, first_list, first_impl, items; const u32* hidden_at; u32 lists, pad; }; // lists: how many facts have some
LX static LocalFacts local_facts(const Input& in, const Meaning* known, const BodiesInput& b, const TypesInput& x, const SolveInput& s) {
    LocalFacts r;
    (Types&)r = types(in, known, b, x);
    r.written = s.written; r.written_at = s.written_at; r.first_part = s.first_part; r.foreign_facts = s.world.facts; r.hidden_at = s.hidden_at; r.items = s.items;
    return r;
}
struct InferInput { Members m; Flat tree; u32 *type_of, *seen, *type_of_word; };
LX static Flatten flatten(const Input& in, const Meaning* known, const BodiesInput& b, const TypesInput& x, const SolveInput& s) {
    Flatten r;
    (LocalFacts&)r = local_facts(in, known, b, x, s);
    return r;
}
}
