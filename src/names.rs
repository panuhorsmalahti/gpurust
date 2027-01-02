//! Resolves the imports of a crate (`kernels/resolve.h`).
use std::collections::HashMap;
use crate::cuda::{Gpu, Program, R, SCAN};
use crate::{lexer::*, macros::*};


pub const NONE: u32 = u32::MAX;
pub const PUBLIC: u32 = NONE;

/// A module, enum or trait
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Scope { pub parent: u32, pub normal: u32, pub thing: u32, pub vis: u32 }
/// A name in a module, or an import. what: for definitions, the thing in each space
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Entry { pub name: u64, pub module: u32, pub kind: u32, pub vis: u32, pub what: [u32; 3] }
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Meaning { pub res: [u32; 3], pub vis: [u32; 3] }
#[repr(C)]
#[derive(Copy, Clone, Debug)]
pub struct Query { pub name: u64, pub module: u32, pub pad: u32 }
#[repr(C)]
#[derive(Copy, Clone)]
struct Names {
    scopes: *const Scope, scope_count: u32,
    entries: *const Entry, count: u32,
    head: *const u32, next: *const u32, buckets: u32,
    globs: *const u32,
    module_of: *const u32,
    foreign: u32,
    places: Places,
    macro_word: *const u32,
}
/// The modules that have a meaning of their own, see `Names` in `kernels/resolve.h`
#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
pub struct Places { pub root: u32, pub all_crates: u32, pub extern_prelude: u32, pub prelude: u32, pub primitives: u32 }

unsafe extern "C" {
    fn cpu_check(world: *const SolveInput, questions: *const Question, question_count: u32, list: *mut Checked, count: u32, used: u32, parts_to: *mut std::ffi::c_void, keep_parts: extern "C" fn(*mut std::ffi::c_void, *const Part, u32));
    fn cpu_infer(input: *const Input, known: *const Meaning, b: *const GpuBodiesInput, x: *const GpuTypes, s: *const SolveInput, o: *const InferInput, jobs: *const u32, count: u32,
        keep: extern "C" fn(*mut std::ffi::c_void, *const Checked, u32), to: *mut std::ffi::c_void, keep_parts: extern "C" fn(*mut std::ffi::c_void, *const Part, u32), parts_to: *mut std::ffi::c_void);
    fn cpu_items(words: *const Word, n: u32, items: *mut Item) -> u32;
    fn cpu_all_items(s: *const u8, words: *const Word, n: u32, from: u32, items: *const Item, count: u32, out: *mut Item) -> u32;
    fn cpu_scopes(s: *const u8, words: *const Word, n: u32, items: *const Item, count: u32, crates: *const Crate, crate_count: u32, foreign: u32, root: u32,
        scopes: *mut Scope, module_of: *mut u32, around: *mut u32, scope_at: *mut u32, item_scope: *mut u32, own_scope: *mut u32, entries: *mut Entry, before: *mut u32, room: u32) -> u32;
    fn cpu_lists(t: *const Names, head: *mut u32, next: *mut u32, globs: *mut u32);
    fn cpu_resolve(s: *const u8, words: *const Word, n: u32, crates: *const Crate, crate_count: u32, crate_root: *const u32, t: *const Names, before: *const u32,
        meanings: *mut Meaning, queries: *const Query, query_count: u32, answers: *mut Meaning, several: *mut u32, around: *const Around, from: u32, rules: *mut u32) -> u32;
    fn cpu_bodies(s: *const u8, words: *const Word, n: u32, crates: *const Crate, crate_count: u32, crate_root: *const u32, t: *const Names, known: *const Meaning, around: *const Around,
        input: *const BodiesInput, constant: *mut u32, bindings: *mut Binding, answers: *mut Answer, left: *mut u32, types: *const Lowered);
}

/// What a node of the syntax tree stands for, see `kernels/bodies.h`
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Answer { pub kind: u32, pub value: u32, pub rest: u32 }
/// A variable, parameter or label, and the words from which it is visible
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Binding { pub name: u64, pub kind: u32, pub mark: u32, pub from: u32, pub to: u32, pub word: u32, pub item: u32 }
#[repr(C)]
#[derive(Copy, Clone)]
struct BodiesInput { nodes: *const Node, groups: *const u32, node_count: u32, group_count: u32, shift: u32, pad: u32, marks: *const Mark, constant: *const u32 }
/// The same in `kernels/names.cu`
#[repr(C)]
#[derive(Copy, Clone)]
struct GpuBodiesInput { input: BodiesInput, parent: u64, owner: u64, which: u64, constant: u64, bindings: u64, head: u64, next: u64, buckets: u32, pad: u32, around: Around }
/// The syntax tree of a crate, as if its words were the first, and what macros wrote
pub struct Bodies<'a> { pub syntax: &'a Syntax, pub marks: &'a [Mark], pub types: Option<&'a ForeignTypes> }

/// As in `kernels/types.h`
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Term { pub kind: u32, pub value: u32, pub first: u32, pub count: u32 }
#[repr(C)]
#[derive(Copy, Clone, Debug)]
pub struct Info { pub kind: u32, pub params: u32, pub param_count: u32, pub body: u32, pub parent: u32, pub supers: u32, pub super_count: u32 }
/// A part of a type, in front of those in it
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Part { pub kind: u32, pub value: u32, pub count: u32 }
/// What is known of a thing, as in `kernels/solve.h`
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Fact { pub flags: u32, pub params: u32, pub consts: u32, pub parent: u32, pub conds: u32, pub cond_count: u32, pub list: u32, pub list_count: u32, pub value: u32 }
impl Default for Fact { fn default() -> Fact { Fact { flags: 0, params: 0, consts: 0, parent: NONE, conds: 0, cond_count: 0, list: 0, list_count: 0, value: NONE } } }
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Impl { pub fact: u32, pub of: u32, pub bound: u32, pub key: u32, pub negative: u32 }
/// A function or constant of a trait or an impl, as in `kernels/infer.h`
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Member { pub name: u64, pub thing: u32, pub of: u32, pub self_type: u32, pub key: u32, pub place: u32, pub flags: u32 }
/// Whether all types in signatures have this trait, or what their associated type is
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Question { pub of: u32, pub assoc: u32 }
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Checked { pub node: u32, pub part: u32, pub flags: u32, pub bits: [u32; 4], pub types: u32, pub type_count: u32 }
/// The traits, impls and others of other crates, and questions about the types of this one
#[derive(Clone, Default)]
pub struct ForeignWorld { pub parts: Vec<Part>, pub facts: Vec<Fact>, pub lists: Vec<u32>, pub impls: Vec<Impl>, pub lang: Vec<u32>, pub questions: Vec<Question>, pub members: Vec<Member> }
#[repr(C)]
struct Asked { parts: *const Part, facts: *const Fact, lists: *const u32, impls: *const Impl, lang: *const u32, questions: *const Question, part_count: u32, list_count: u32, impl_count: u32, question_count: u32,
    members: *const Member, member_count: u64, typed_to: *mut std::ffi::c_void, typed_parts_to: *mut std::ffi::c_void, found_to: *mut std::ffi::c_void, to: *mut std::ffi::c_void, parts_to: *mut std::ffi::c_void, keep: extern "C" fn(*mut std::ffi::c_void, *const Checked, u32), keep_parts: extern "C" fn(*mut std::ffi::c_void, *const Part, u32) }
extern "C" fn keep_checked(to: *mut std::ffi::c_void, c: *const Checked, count: u32) { unsafe { (*to.cast::<Vec<Checked>>()).extend_from_slice(std::slice::from_raw_parts(c, count as usize)) } }

/// What the types in signatures need from other crates. info: for each thing
#[derive(Clone, Default)]
pub struct ForeignTypes { pub info: Vec<Info>, pub defaults: Vec<u32>, pub supers: Vec<u32>, pub terms: Vec<Term>, pub args: Vec<u32>, pub world: ForeignWorld }
#[repr(C)]
struct Lowered { asked: *const Asked, info: *const Info, defaults: *const u32, supers: *const u32, terms: *const Term, term_count: u32, arg_count: u32, args: *const u32, at: *mut u32, to: *mut std::ffi::c_void, keep: extern "C" fn(*mut std::ffi::c_void, *const Part, u32) }
extern "C" fn keep(to: *mut std::ffi::c_void, parts: *const Part, count: u32) { if count > 0 { unsafe { (*to.cast::<Vec<Part>>()).extend_from_slice(std::slice::from_raw_parts(parts, count as usize)) } } }
#[repr(C)]
#[derive(Copy, Clone)]
struct GpuTypes { rank: u64, param_at: u64, made_head: u64, made_next: u64, bound_head: u64, bound_next: u64, node_of: u64, param_node: u64, info: u64, defaults: u64, supers: u64, first_node: u32, first_extra: u32, answers: u64, terms: u64 }

/// The same in `kernels/names.cu`
#[repr(C)]
#[derive(Copy, Clone)]
struct SolveInput { parts: u64, facts: u64, fact_at: u64, foreign: u32, pad: u32, lists: u64, impls: u64, head: u64, next: u64, trait_head: u64, trait_next: u64, buckets: u32, pad2: u32, lang: u64, written: u64, written_at: u64, first_part: u32, first_list: u32, first_impl: u32, items: u32, hidden_at: u64, lists_count: u32, pad3: u32 }
/// `Room::words`, in bytes: what one thread needs to solve
const fn check_room(size: usize) -> usize { 4 * ((768 * 4 + 1024 + 256 * 3 + 64 * 5 + 32 * 3 + 32 * 2 + 256 * 3) * size + 16 * 12) }

#[repr(C)]
#[derive(Copy, Clone)]
struct InferInput { members: u64, member_head: u64, member_next: u64, member_buckets: u32, pad: u32, traits: u64, trait_head: u64, trait_next: u64, trait_buckets: u32, pad2: u32, head: u64, next: u64, named: u64, type_of: u64, seen: u64, type_of_word: u64 }
#[repr(C)]
#[derive(Copy, Clone)]
struct Work { end: u32, size: u32, cycles: u32, workers: u32, out_room: u32, parts_room: u32, stride: u32, pad: u32 }
/// In bytes, how much `Infer` takes
const INFER: usize = 16384;
const INFER_ROOM: usize = 8;

#[repr(C)]
#[derive(Copy, Clone)]
struct Around { items: *const Item, around: *const u32, count: u32, at: *const u32, root: u32 }

/// As in `kernels/resolve.h`
/// Errors in bodies come between the types of their nodes, marked as in kernels/infer.h
fn take_errors(items: &[Item], typed: &mut Vec<Checked>, found: &mut Vec<Checked>) {
    found.extend(typed.iter().filter(|c| c.flags & 16 != 0).map(|c| Checked { flags: c.flags / 32, types: 0, ..*c }));
    typed.retain(|c| c.flags & 16 == 0);
    // A macro that is not expanded can make any name and any impl.
    const MACRO_CALL: u32 = 17;
    if items.iter().any(|i| i.kind == MACRO_CALL) { found.retain(|c| !matches!(c.part, 271 | 277 | 599 | 404 | 405 | 422 | 423 | 425 | 432 | 433 | 531 | 532 | 573 | 574)) }
}

pub fn name_hash(name: &str) -> u64 {
    let raw = name.strip_prefix("'r#").filter(|n| !n.is_empty()).map(|n| format!("'{n}"));
    let h = raw.as_deref().unwrap_or(name.strip_prefix("r#").unwrap_or(name)).bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    h ^ h >> 32
}

/// What other crates have: modules, their names, and which module each thing is, or NONE. The last thing is the root of this crate.
/// constant: whether the name of a thing in a pattern is the thing, and not a new variable.
/// macro_word: for things that are macros, the word of their name in front of the rules, or NONE. Module 3 is `MACRO_PRELUDE`.
#[derive(Clone, Default)]
pub struct Foreign { pub scopes: Vec<Scope>, pub entries: Vec<Entry>, pub module_of: Vec<u32>, pub crate_root: Vec<u32>, pub places: Places, pub macro_word: Vec<u32>, pub constant: Vec<u32> }

#[derive(PartialEq)]
/// The names of a crate. The entries of other crates come first, like their scopes.
/// rules: for every word where a macro call starts that can be expanded, the rules of the macro.
pub struct Resolved {
    pub rules: Vec<u32>,
    pub items: Vec<Item>, pub item_scope: Vec<u32>, pub own_scope: Vec<u32>,
    pub scopes: Vec<Scope>, modules: std::collections::HashMap<u32, u32>, pub entries: Vec<Entry>, pub meanings: Vec<Meaning>,
    pub answers: Vec<(Meaning, u32)>, pub rounds: u32,
    pub bindings: Vec<Binding>, pub bodies: Vec<Answer>,
    /// The signatures of items and fields, and where that of each node starts
    pub signatures: Vec<Part>, pub signature_at: Vec<u32>,
    /// The answers to the questions of `ForeignWorld`
    pub checked: Vec<Checked>, pub checked_parts: Vec<Part>,
    /// The types of expressions and patterns in bodies. part: where in infer.h the body was given up, or 0
    pub typed: Vec<Checked>, pub typed_parts: Vec<Part>,
    /// Errors: the node, and the number of the error as `part`
    pub found: Vec<Checked>,
}

impl Resolved {
    /// The module that a thing is, or NONE
    pub fn module_of(&self, thing: u32, foreign: &Foreign) -> u32 {
        let things = foreign.module_of.len() as u32;
        if thing + 1 == things { return foreign.scopes.len() as u32 }
        if thing < things { return foreign.module_of[thing as usize] }
        self.modules.get(&thing).copied().unwrap_or(NONE)
    }
}

/// Resolves all imports of the crate that starts at word `from`, and then the paths in bodies, and answers queries. None if this is for rustc
pub fn resolve_cpu(text: &Text, words: &[Word], from: usize, crates: &[Crate], foreign: &Foreign, bodies: Option<&Bodies>, queries: &mut dyn FnMut(&Resolved) -> Vec<Query>) -> Option<Resolved> {
    let n = words.len() as u32;
    let mut items = vec![Item::default(); words.len() + 1];
    let count = unsafe { cpu_items(words.as_ptr(), n, items.as_mut_ptr()) } as usize;
    items.truncate(count);
    items.retain(|i| i.start as usize >= from);
    let mut all = vec![Item::default(); words.len() + 1];
    let count = unsafe { cpu_all_items(text.bytes.as_ptr(), words.as_ptr(), n, from as u32, items.as_ptr(), items.len() as u32, all.as_mut_ptr()) } as usize;
    all.truncate(count);
    let items = all;
    let (mut around, mut scope_at) = (vec![NONE; items.len()], vec![0; items.len() + 1]);
    let (mut scopes, mut module_of) = (foreign.scopes.clone(), foreign.module_of.clone());
    let (things, root) = (module_of.len() as u32, scopes.len() as u32);
    module_of[things as usize - 1] = root;
    module_of.resize(module_of.len() + words.len(), NONE);
    scopes.push(Scope { parent: NONE, normal: root, thing: things - 1, vis: PUBLIC });
    scopes.resize(scopes.len() + items.len(), Scope { parent: NONE, normal: NONE, thing: NONE, vis: PUBLIC });
    let (mut item_scope, mut own_scope) = (vec![NONE; items.len()], vec![NONE; items.len()]);
    let (mut entries, mut before) = (vec![], vec![NONE; words.len()]);
    loop {
        let (c, k) = (crates.as_ptr(), crates.len() as u32);
        let count = unsafe {
            cpu_scopes(text.bytes.as_ptr(), words.as_ptr(), n, items.as_ptr(), items.len() as u32, c, k, things, root, scopes.as_mut_ptr(), module_of.as_mut_ptr(),
                around.as_mut_ptr(), scope_at.as_mut_ptr(), item_scope.as_mut_ptr(), own_scope.as_mut_ptr(), entries.as_mut_ptr(), before.as_mut_ptr(), entries.len() as u32)
        };
        if count == NONE { return None }
        if count as usize <= entries.len() { entries.truncate(count as usize); break }
        entries = vec![Entry::default(); count as usize];
    }
    scopes.truncate(root as usize + 1 + own_scope.iter().filter(|s| **s != NONE).count());
    let entries = [&foreign.entries[..], &entries].concat();
    let buckets = (2 * entries.len()).next_power_of_two() as u32;
    let (mut head, mut next, mut globs) = (vec![NONE; buckets as usize], vec![NONE; entries.len()], vec![NONE; scopes.len()]);
    let names = Names { scopes: scopes.as_ptr(), scope_count: scopes.len() as u32, entries: entries.as_ptr(), count: entries.len() as u32, head: head.as_ptr(), next: next.as_ptr(), buckets,
        globs: globs.as_ptr(), module_of: module_of.as_ptr(), foreign: things, places: Places { root, ..foreign.places }, macro_word: foreign.macro_word.as_ptr() };
    unsafe { cpu_lists(&names, head.as_mut_ptr(), next.as_mut_ptr(), globs.as_mut_ptr()) }
    let none = Meaning { res: [NONE; 3], vis: [NONE; 3] };
    let modules = scopes.iter().enumerate().skip(root as usize).filter(|s| s.1.thing != NONE).map(|(i, s)| (s.thing, i as u32)).collect();
    let mut out = Resolved { modules, items, item_scope, own_scope, scopes, meanings: vec![none; entries.len()], entries, answers: vec![], rounds: 0, rules: vec![NONE; words.len()], bindings: vec![], bodies: vec![], signatures: vec![], signature_at: vec![], checked: vec![], checked_parts: vec![], typed: vec![], typed_parts: vec![], found: vec![] };
    let inside = Around { items: out.items.as_ptr(), around: around.as_ptr(), count: out.items.len() as u32, at: scope_at.as_ptr(), root };
    let run = |queries: &[Query], meanings: &mut [Meaning], rules: &mut [u32]| {
        let (mut answers, mut several) = (vec![none; queries.len()], vec![0; queries.len()]);
        let mut roots = foreign.crate_root.clone();
        roots.push(root);
        let rounds = unsafe {
            cpu_resolve(text.bytes.as_ptr(), words.as_ptr(), n, crates.as_ptr(), crates.len() as u32, roots.as_ptr(), &names, before.as_ptr(), meanings.as_mut_ptr(),
                queries.as_ptr(), queries.len() as u32, answers.as_mut_ptr(), several.as_mut_ptr(), &inside, from as u32, rules.as_mut_ptr())
        };
        (rounds, answers.into_iter().zip(several).collect())
    };
    let (mut meanings, mut rules) = (std::mem::take(&mut out.meanings), std::mem::take(&mut out.rules));
    let first = run(&[], &mut meanings, &mut rules);
    out.meanings = meanings.clone();
    out.rounds = first.0;
    out.rules = rules.clone();
    if let Some(Bodies { syntax, marks, types }) = bodies {
        let count = syntax.nodes.len();
        let input = BodiesInput { nodes: syntax.nodes.as_ptr(), groups: syntax.groups.as_ptr(), node_count: count as u32, group_count: syntax.groups.len() as u32, shift: from as u32, pad: 0,
            marks: marks.as_ptr(), constant: foreign.constant.as_ptr() };
        let (mut constant, mut left) = (vec![0; count], 0);
        (out.bindings, out.bodies) = (vec![Binding::default(); count], vec![Answer::default(); count]);
        let roots = [&foreign.crate_root[..], &[root]].concat();
        out.signature_at = vec![0; count + 1];
        let asked = types.filter(|t| !t.world.questions.is_empty()).map(|t| &t.world).map(|w| Asked { parts: w.parts.as_ptr(), facts: w.facts.as_ptr(), lists: w.lists.as_ptr(), impls: w.impls.as_ptr(), lang: w.lang.as_ptr(), questions: w.questions.as_ptr(),
            part_count: w.parts.len() as u32, list_count: w.lists.len() as u32, impl_count: w.impls.len() as u32, question_count: w.questions.len() as u32,
            members: w.members.as_ptr(), member_count: w.members.len() as u64, typed_to: (&raw mut out.typed).cast(), typed_parts_to: (&raw mut out.typed_parts).cast(), found_to: (&raw mut out.found).cast(), to: (&raw mut out.checked).cast(), parts_to: (&raw mut out.checked_parts).cast(), keep: keep_checked, keep_parts: keep });
        let types = types.map(|t| Lowered { asked: asked.as_ref().map_or(std::ptr::null(), |a| a), info: t.info.as_ptr(), defaults: t.defaults.as_ptr(), supers: t.supers.as_ptr(), terms: t.terms.as_ptr(), term_count: t.terms.len() as u32,
            arg_count: t.args.len() as u32, args: t.args.as_ptr(), at: out.signature_at.as_mut_ptr(), to: (&raw mut out.signatures).cast(), keep });
        unsafe {
            cpu_bodies(text.bytes.as_ptr(), words.as_ptr(), n, crates.as_ptr(), crates.len() as u32, roots.as_ptr(), &names, out.meanings.as_ptr(), &inside, &input,
                constant.as_mut_ptr(), out.bindings.as_mut_ptr(), out.bodies.as_mut_ptr(), &mut left, types.as_ref().map_or(std::ptr::null(), |t| t))
        }
        if left != 0 { return None }
        take_errors(&out.items, &mut out.typed, &mut out.found);
    }
    let asked = queries(&out);
    if !asked.is_empty() { (out.rounds, out.answers) = run(&asked, &mut meanings, &mut rules) }
    (out.rounds > 0).then_some(out)
}

static NAMES: Program = Program {
    name: "names",
    source: include_str!("../kernels/names.cu"),
    headers: &[("lexer.h", include_str!("../kernels/lexer.h")), ("items.h", include_str!("../kernels/items.h")), ("syntax.h", include_str!("../kernels/syntax.h")),
        ("macros.h", include_str!("../kernels/macros.h")), ("resolve.h", include_str!("../kernels/resolve.h")), ("bodies.h", include_str!("../kernels/bodies.h")), ("types.h", include_str!("../kernels/types.h")), ("solve.h", include_str!("../kernels/solve.h")), ("infer.h", include_str!("../kernels/infer.h")), ("checks.h", include_str!("../kernels/checks.h")), ("inputs.h", include_str!("../kernels/inputs.h")), ("chain.h", include_str!("../kernels/chain.h")), SCAN],
    kernels: &["l_exits", "l_files", "l_roots", "l_places", "l_follow", "l_entries", "l_starts", "l_list", "i_next", "i_real", "i_items",
        "n_steps", "n_in_modules", "n_in_bodies", "n_blocks", "n_is_item", "n_items", "n_ends", "n_largest", "n_around", "n_is_scope", "n_scopes", "n_visible", "n_collect", "n_lists", "n_definitions", "n_macros", "n_resolve", "n_answer", "n_calls", "b_parents", "b_owners", "b_constants", "b_bindings", "b_answers", "t_is_param", "t_params", "t_bounds", "t_order", "t_lower", "t_write", "s_hides", "s_count", "s_fill", "s_sort", "s_tables", "s_check",
        "i_sizes", "i_group", "i_link", "i_tree", "i_count", "i_fill", "i_traits", "i_member_group", "i_trait_group", "i_check", "c_outer", "c_check", "c_overlaps",
        "k_scan_reduce", "k_scan_totals", "k_scan_apply"],
};

pub struct GpuNames(Gpu);

/// `Input` in `kernels/names.cu`
#[repr(C)]
#[derive(Copy, Clone)]
struct Input { s: u64, w: u64, crates: u64, crate_root: u64, macros: u64, names: Names, n: u32, crate_count: u32, macro_count: u32, pad: u32 }

impl GpuNames {
    pub fn new() -> R<GpuNames> { Ok(GpuNames(Gpu::new(&NAMES)?)) }

    /// Same as `resolve_cpu`
    pub fn resolve(&self, text: &Text, words: &[Word], from: usize, crates: &[Crate], foreign: &Foreign, bodies: Option<&Bodies>, queries: &[Query]) -> R<Option<Resolved>> {
        let g = &self.0;
        g.start()?;
        fn put<T: Copy>(g: &Gpu, v: &[T]) -> R<u64> { let p = g.alloc(size_of_val(v).max(1))?; g.upload(p, v)?; Ok(p) }
        let n = words.len();
        let (len, sum, crate_count) = (n as u64, g.alloc(4)?, crates.len() as u64);
        let total = |v, n: usize| -> R<usize> { g.scan(v, n + 1, sum)?; Ok(g.download::<u32>(sum, 1)?[0] as usize) };
        let (s, w, c) = (put(g, &text.bytes)?, put(g, words)?, put(g, crates)?);

        // Items, and which ones are around others
        let (next, starts) = (g.alloc(4 * n)?, put(g, &[from as u32])?);
        g.run("i_next", n, &[w, len, next])?;
        let (list, count) = chain(g, next, n, starts, 1, n, |start| g.run("i_real", n, &[w, len, start]))?;
        let (items, k) = (g.alloc(size_of::<Item>() * count.max(1))?, count as u64);
        g.run("i_items", count, &[w, len, list, k, items])?;
        let (depth, mark, body, is) = (g.zeros(n + 1)?, g.zeros(n + 1)?, g.zeros(n + 1)?, g.zeros(n + 1)?);
        g.run("n_steps", n, &[s, w, len, depth])?;
        g.scan(depth, n + 1, sum)?;
        g.run("n_in_modules", count, &[items, k, mark, body])?;
        g.run("n_in_bodies", n, &[s, w, len, from as u64, depth, mark, body])?;
        g.run("n_blocks", n, &[s, w, len, body, mark])?;
        g.run("n_is_item", n, &[mark, len, is])?;
        let count = total(is, n)?;
        let (items, k) = (g.alloc(size_of::<Item>() * count.max(1))?, count as u64);
        g.run("n_items", n, &[s, w, len, mark, is, items])?;
        let (mut level, mut size) = (vec![0u32, count as u32], count as u32);
        while size > 16 { size = size.div_ceil(16); level.push(level.last().unwrap() + size) }
        let (tree, levels) = (g.alloc(4 * (*level.last().unwrap()).max(1) as usize)?, put(g, &level)?);
        g.run("n_ends", count, &[items, k, tree])?;
        for l in level.windows(3) { g.run("n_largest", (l[2] - l[1]) as usize, &[tree + 4 * l[0] as u64, (l[1] - l[0]) as u64, tree + 4 * l[1] as u64])? }
        let around = g.alloc(4 * count.max(1))?;
        g.run("n_around", count, &[items, k, levels, tree, level.len() as u64 - 1, around])?;

        // Modules
        let is = g.zeros(count + 1)?;
        g.run("n_is_scope", count, &[items, k, around, is])?;
        let scope_at = is;
        let (things, root) = (foreign.module_of.len(), foreign.scopes.len());
        let scope_count = root + 1 + total(is, count)?;
        let scopes = g.alloc(size_of::<Scope>() * scope_count)?;
        g.upload(scopes, &foreign.scopes)?;
        g.upload(scopes + (root * size_of::<Scope>()) as u64, &[Scope { parent: NONE, normal: root as u32, thing: things as u32 - 1, vis: PUBLIC }])?;
        let module_of = g.alloc(4 * (things + n))?;
        g.fill(module_of, NONE, things + n)?;
        g.upload(module_of, &foreign.module_of)?;
        g.upload(module_of + 4 * (things as u64 - 1), &[root as u32])?;
        let (item_scope, own_scope) = (g.alloc(4 * count.max(1))?, g.alloc(4 * count.max(1))?);
        g.run("n_scopes", count, &[items, k, around, is, things as u64, root as u64, scopes, module_of, item_scope, own_scope])?;
        g.run("n_visible", count, &[s, w, len, c, crate_count, scopes, root as u64, things as u64, items, k, item_scope, own_scope])?;

        // Names and imports
        let (at, before, left) = (g.zeros(count + 1)?, g.alloc(4 * n)?, g.zeros(1)?);
        g.fill(before, NONE, n)?;
        let collect = |entries| g.run("n_collect", count, &[s, w, len, c, crate_count, scopes, root as u64, things as u64, items, k, item_scope, own_scope, at, entries, before, left]);
        collect(0)?;
        let new = total(at, count)?;
        if g.download::<u32>(left, 1)?[0] != 0 { return Ok(None) }
        let all = foreign.entries.len() + new;
        let entries = g.alloc(size_of::<Entry>() * all.max(1))?;
        g.upload(entries, &foreign.entries)?;
        if new > 0 { collect(entries + size_of_val(&foreign.entries[..]) as u64)? }
        let buckets = (2 * all).next_power_of_two();
        let (head, next, globs) = (g.alloc(4 * buckets)?, g.alloc(4 * all.max(1))?, g.alloc(4 * scope_count)?);
        g.fill(head, NONE, buckets)?;
        g.fill(globs, NONE, scope_count)?;
        let names = Names { scopes: scopes as _, scope_count: scope_count as u32, entries: entries as _, count: all as u32, head: head as _, next: next as _, buckets: buckets as u32,
            globs: globs as _, module_of: module_of as _, foreign: things as u32, places: Places { root: root as u32, ..foreign.places }, macro_word: put(g, &foreign.macro_word)? as _ };
        let is = g.zeros(n + 1)?;
        g.run("n_definitions", n, &[s, w, len, depth, is])?;
        let macro_count = total(is, n)?;
        let macros = g.alloc(24 * macro_count.max(1))?;
        g.run("n_macros", n, &[s, w, len, is, macros])?;
        let crate_root = put(g, &[&foreign.crate_root[..], &[root as u32]].concat())?;
        let input = put(g, &[Input { s, w, crates: c, crate_root, macros, names, n: n as u32, crate_count: crate_count as u32, macro_count: macro_count as u32, pad: 0 }])?;
        g.run("n_lists", all, &[input, head, next, globs])?;

        // Until nothing changes
        let (mut known, mut now) = (g.alloc(size_of::<Meaning>() * all)?, g.alloc(size_of::<Meaning>() * all)?);
        g.fill(known, NONE, 6 * all)?;
        let mut rounds = 0;
        loop {
            if rounds == 100 { return Ok(None) }
            let changed = g.zeros(2)?;
            g.run("n_resolve", all, &[input, before, known, now, changed])?;
            (known, now) = (now, known);
            rounds += 1;
            let c = g.download::<u32>(changed, 2)?;
            if c[1] != 0 { return Ok(None) }
            if c[0] == 0 { break }
        }
        let asked = queries.len();
        let (answers, several) = (g.alloc(size_of::<Meaning>() * asked.max(1))?, g.alloc(4 * asked.max(1))?);
        g.run("n_answer", asked, &[input, known, put(g, queries)?, asked as u64, answers, several, left])?;
        if g.download::<u32>(left, 1)?[0] != 0 { return Ok(None) }
        let rules = g.alloc(4 * n)?;
        g.run("n_calls", n, &[input, known, depth, from as u64, items, around, k, scope_at, root as u64, rules, left])?;
        if g.download::<u32>(left, 1)?[0] != 0 { return Ok(None) }
        let (mut bindings, mut stands, mut signatures, mut signature_at, mut checked, mut checked_parts) = (vec![], vec![], vec![], vec![], vec![], vec![]);
        let (mut typed, mut typed_parts, mut found): (Vec<Checked>, Vec<Part>, Vec<Checked>) = (vec![], vec![], vec![]);
        if let Some(Bodies { syntax, marks, types }) = bodies {
            let nodes = syntax.nodes.len();
            let buckets = nodes.next_power_of_two();
            let none = |n: usize| -> R<u64> { let p = g.alloc(4 * n.max(1))?; g.fill(p, NONE, n)?; Ok(p) };
            let (parent, owner, which, node_of, head, next) = (none(nodes)?, g.alloc(4 * nodes.max(1))?, none(nodes)?, none(count)?, none(buckets)?, none(nodes)?);
            let (constant, binding, answer) = (g.alloc(4 * nodes.max(1))?, g.alloc(size_of::<Binding>() * nodes.max(1))?, g.alloc(size_of::<Answer>() * nodes.max(1))?);
            let around = Around { items: items as _, around: around as _, count: count as u32, at: scope_at as _, root: root as u32 };
            let input_bodies = BodiesInput { nodes: put(g, &syntax.nodes)? as _, groups: put(g, &syntax.groups)? as _, node_count: nodes as u32, group_count: syntax.groups.len() as u32, shift: from as u32, pad: 0,
                marks: put(g, marks)? as _, constant: put(g, &foreign.constant)? as _ };
            let b = put(g, &[GpuBodiesInput { input: input_bodies, parent, owner, which, constant, bindings: binding, head, next, buckets: buckets as u32, pad: 0, around }])?;
            g.run("b_parents", nodes, &[input, known, b, parent, which, node_of])?;
            g.run("b_owners", nodes, &[input, known, b, node_of, owner])?;
            g.run("b_constants", nodes, &[input, known, b, constant, left])?;
            g.run("b_bindings", nodes, &[input, known, b, binding, head, next])?;
            g.run("b_answers", nodes, &[input, known, b, answer, left])?;
            if g.download::<u32>(left, 1)?[0] != 0 { return Ok(None) }
            (bindings, stands) = (g.download(binding, nodes)?, g.download(answer, nodes)?);
            if let Some(types) = types {
                let first_node = types.terms.len() as u32;
                let (rank, param_node, foreign_terms) = (g.zeros(nodes + 1)?, none(n)?, put(g, &types.terms)?);
                let mut x = GpuTypes { rank, param_at: 0, made_head: none(nodes)?, made_next: none(nodes)?, bound_head: none(nodes)?, bound_next: none(nodes)?, node_of, param_node, info: put(g, &types.info)?,
                    defaults: put(g, &types.defaults)?, supers: put(g, &types.supers)?, first_node, first_extra: first_node + nodes as u32, answers: answer, terms: foreign_terms };
                let t = put(g, &[x])?;
                g.run("t_is_param", nodes, &[input, known, b, t, rank])?;
                x.param_at = g.alloc(4 * total(rank, nodes)?.max(1))?;
                g.upload(t, &[x])?;
                g.run("t_params", nodes, &[input, known, b, t, x.param_at, param_node, x.made_head, x.made_next])?;
                let (head, next) = (none(nodes)?, none(nodes)?);
                g.run("t_bounds", nodes, &[input, known, b, t, head, next])?;
                g.run("t_order", nodes, &[input, known, b, t, head, next, x.bound_head, x.bound_next])?;
                let (term_at, arg_at) = (g.zeros(nodes + 1)?, g.zeros(nodes + 1)?);
                g.run("t_lower", nodes, &[input, known, b, t, 0, 0, term_at, arg_at, types.args.len() as u64, left])?;
                let (extra, more) = (total(term_at, nodes)?, total(arg_at, nodes)?);
                let (terms, args) = (g.alloc(size_of::<Term>() * (x.first_extra as usize + extra))?, g.alloc(4 * (types.args.len() + more).max(1))?);
                g.upload(terms, &types.terms)?;
                g.upload(args, &types.args)?;
                g.run("t_lower", nodes, &[input, known, b, t, terms, args, term_at, arg_at, types.args.len() as u64, left])?;
                if g.download::<u32>(left, 1)?[0] != 0 { return Ok(None) }
                let at = g.zeros(nodes + 1)?;
                let list = put(g, &syntax.nodes)?;
                g.run("t_write", nodes, &[list, nodes as u64, first_node as u64, terms, args, term_at, x.first_extra as u64, at, 0, x.answers])?;
                let size = total(at, nodes)?;
                let out = g.alloc(size_of::<Part>() * size.max(1))?;
                g.run("t_write", nodes, &[list, nodes as u64, first_node as u64, terms, args, term_at, x.first_extra as u64, at, out, x.answers])?;
                (signatures, signature_at) = (g.download(out, size)?, g.download(at, nodes + 1)?);
                let f = &types.world;
                if !f.questions.is_empty() {
                    // Facts and impls of this crate, after those of others
                    fn room<T: Copy>(g: &Gpu, v: &[T], more: usize) -> R<u64> { let p = g.alloc((size_of::<T>() * (v.len() + more)).max(1))?; g.upload(p, v)?; Ok(p) }
                    let parts = room(g, &f.parts, size)?;
                    g.upload(parts + size_of_val(&f.parts[..]) as u64, &signatures)?;
                    let hidden_at = g.zeros(nodes + 1)?;
                    let mut s = SolveInput { parts, facts: put(g, &f.facts)?, fact_at: none(n)?, foreign: things as u32, pad: 0, lists: 0, impls: 0, head: 0, next: 0, trait_head: 0, trait_next: 0, buckets: 1, pad2: 0, lang: put(g, &f.lang)?, written: out, written_at: at,
                        first_part: f.parts.len() as u32, first_list: f.lists.len() as u32, first_impl: f.impls.len() as u32, items: count as u32, hidden_at, lists_count: 0, pad3: 0 };
                    let si = put(g, &[s])?;
                    g.run("s_hides", nodes, &[input, known, b, t, si, hidden_at])?;
                    let owners = count + total(hidden_at, nodes)?;
                    (s.facts, s.lists_count) = (room(g, &f.facts, owners)?, owners as u32);
                    g.upload(si, &[s])?;
                    let (sizes, impl_at, check_at, filled) = (g.zeros(2 * owners + 1)?, g.zeros(nodes + 1)?, g.zeros(nodes + 1)?, g.zeros(2 * owners + 1)?);
                    g.run("s_count", nodes, &[input, known, b, t, si, sizes, impl_at, check_at, left])?;
                    let (more, new, jobs) = (total(sizes, 2 * owners)?, total(impl_at, nodes)?, total(check_at, nodes)?);
                    let impls = f.impls.len() + new;
                    s.buckets = impls.next_power_of_two() as u32;
                    (s.lists, s.impls) = (room(g, &f.lists, more)?, room(g, &f.impls, new)?);
                    (s.head, s.next, s.trait_head, s.trait_next) = (none(s.buckets as usize)?, none(impls)?, none(s.buckets as usize)?, none(impls)?);
                    g.upload(si, &[s])?;
                    let list = g.alloc(8 * jobs.max(1))?;
                    g.run("s_fill", nodes, &[input, known, b, t, si, sizes, filled, impl_at, check_at, s.facts, s.fact_at, s.lists, s.impls, list, left])?;
                    if g.download::<u32>(left, 1)?[0] != 0 { return Ok(None) }
                    g.run("s_sort", owners, &[si, sizes, s.lists])?;
                    g.run("s_tables", impls, &[si, impls as u64, s.head, s.next, s.trait_head, s.trait_next])?;
                    // A kernel must not run for too long where the GPU also draws the screen.
                    // Few enough that several processes have room on the GPU.
                    const WORKERS: usize = 2048;
                    const AT_ONCE: usize = 16384;
                    let workers = WORKERS.min(jobs);
                    let (questions, answers) = (put(g, &f.questions)?, g.alloc(size_of::<Checked>() * jobs.max(1))?);
                    let mut size = 64 * jobs + 4096;
                    loop {
                        let (to, state) = (g.alloc(size_of::<Part>() * size)?, g.zeros(3)?);
                        g.with_memory(workers * check_room(2), |rooms| {
                            for from in (0..jobs).step_by(AT_ONCE) {
                                let end = (from + AT_ONCE).min(jobs);
                                g.upload(state, &[from as u32])?;
                                g.run("s_check", workers, &[input, known, b, t, si, list, end as u64, questions, f.questions.len() as u64, rooms, state, answers, to, size as u64, workers as u64])?;
                                g.download::<u32>(state, 1)?;
                            }
                            Ok(())
                        })?;
                        let used = g.download::<u32>(state + 4, 1)?[0] as usize;
                        if used > size { size = used; continue }
                        (checked, checked_parts) = (g.download(answers, jobs)?, g.download(to, used)?);
                        if g.download::<u32>(state + 8, 1)?[0] > 0 {
                            let (parts, facts, fact_at, lists) = (g.download::<Part>(s.parts, f.parts.len() + signatures.len())?, g.download::<Fact>(s.facts, f.facts.len() + owners)?, g.download::<u32>(s.fact_at, n)?, g.download::<u32>(s.lists, f.lists.len() + more)?);
                            let (all, head, next) = (g.download::<Impl>(s.impls, impls)?, g.download::<u32>(s.head, s.buckets as usize)?, g.download::<u32>(s.next, impls)?);
                            let (trait_head, trait_next) = (g.download::<u32>(s.trait_head, s.buckets as usize)?, g.download::<u32>(s.trait_next, impls)?);
                            let here = SolveInput { parts: parts.as_ptr() as u64, facts: facts.as_ptr() as u64, fact_at: fact_at.as_ptr() as u64, lists: lists.as_ptr() as u64, impls: all.as_ptr() as u64, head: head.as_ptr() as u64, next: next.as_ptr() as u64,
                                trait_head: trait_head.as_ptr() as u64, trait_next: trait_next.as_ptr() as u64, lang: f.lang.as_ptr() as u64, ..s };
                            let to = (&raw mut checked_parts).cast();
                            unsafe { cpu_check(&here, f.questions.as_ptr(), f.questions.len() as u32, checked.as_mut_ptr(), jobs as u32, used as u32, to, keep) }
                        }
                        break
                    }
                    // Bodies, as in infer_types
                    let list = |group: u64, n: usize, groups: usize, key: u64| -> R<(u64, u64)> {
                        let (starts, filled, list, head, next) = (g.zeros(groups + 1)?, g.zeros(groups)?, g.alloc(4 * n.max(1))?, none(groups)?, none(n)?);
                        g.run("i_sizes", n, &[group, n as u64, starts])?;
                        total(starts, groups)?;
                        g.run("i_group", n, &[group, n as u64, starts, filled, list])?;
                        g.run("i_link", groups, &[groups as u64, starts, list, key, head, next])?;
                        Ok((head, next))
                    };
                    let (up, key, named) = (none(nodes)?, none(nodes)?, none(n)?);
                    g.run("i_tree", nodes, &[input, known, b, t, si, up, key, named])?;
                    let (head, next) = list(up, nodes, nodes, key)?;
                    let mut o = InferInput { members: 0, member_head: 0, member_next: 0, member_buckets: 1, pad: 0, traits: 0, trait_head: 0, trait_next: 0, trait_buckets: 1, pad2: 0, head, next, named, type_of: none(nodes)?, seen: none(nodes)?, type_of_word: none(n)? };
                    let oi = put(g, &[o])?;
                    let (member_at, job_at, trait_at) = (g.zeros(nodes + 1)?, g.zeros(nodes + 1)?, g.zeros(all + 1)?);
                    g.run("i_count", nodes, &[input, known, b, t, si, oi, member_at, job_at])?;
                    g.run("i_traits", all, &[input, known, b, t, si, trait_at, 0])?;
                    let (new, count, traits) = (total(member_at, nodes)?, total(job_at, nodes)?, total(trait_at, all)?);
                    o.members = room(g, &f.members, new)?;
                    let mut jobs = g.alloc(4 * count.max(1))?;
                    g.run("i_fill", nodes, &[input, known, b, t, si, oi, member_at, o.members + size_of_val(&f.members[..]) as u64, job_at, jobs])?;
                    o.traits = g.alloc(12 * traits.max(1))?;
                    g.run("i_traits", all, &[input, known, b, t, si, trait_at, o.traits])?;
                    let members = f.members.len() + new;
                    (o.member_buckets, o.trait_buckets) = (members.next_power_of_two() as u32, traits.next_power_of_two() as u32);
                    let (member_group, trait_group) = (none(members)?, none(traits)?);
                    g.run("i_member_group", members, &[o.members, members as u64, o.member_buckets as u64, member_group])?;
                    g.run("i_trait_group", traits, &[o.traits, traits as u64, o.trait_buckets as u64, trait_group])?;
                    (o.member_head, o.member_next) = list(member_group, members, o.member_buckets as usize, 0)?;
                    (o.trait_head, o.trait_next) = list(trait_group, traits, o.trait_buckets as usize, 0)?;
                    g.upload(oi, &[o])?;
                    const ERRORS: usize = 4096;
                    const CHECKERS: usize = 1024;
                    let (errors, error_list) = (g.zeros(2)?, g.alloc(size_of::<Checked>() * ERRORS)?);
                    let outer = none(nodes)?;
                    g.run("c_outer", nodes, &[input, known, b, t, si, outer])?;
                    let (item_head, item_next) = list(outer, nodes, nodes, key)?;
                    g.run("c_check", nodes, &[input, known, b, t, si, oi, errors, error_list, ERRORS as u64, item_head, item_next])?;
                    let jobs_of = impls - f.impls.len() + members + all;
                    g.with_memory(CHECKERS * check_room(2), |rooms| {
                        for from in (0..jobs_of).step_by(8192) {
                            g.upload(errors + 4, &[from as u32])?;
                            g.run("c_overlaps", CHECKERS, &[input, known, b, t, si, oi, errors, error_list, ERRORS as u64, impls as u64, members as u64, (from + 8192).min(jobs_of) as u64, rooms, CHECKERS as u64])?;
                            g.download::<u32>(errors, 1)?;
                        }
                        Ok(())
                    })?;
                    found = g.download(error_list, (g.download::<u32>(errors, 1)?[0] as usize).min(ERRORS))?;
                    let (left, out, stride) = (g.alloc(4 * count.max(1))?, g.alloc(size_of::<Checked>() * nodes)?, INFER + check_room(INFER_ROOM));
                    const BODIES: usize = 1024;
                    let mut w = Work { end: 0, size: INFER_ROOM as u32, cycles: 300_000_000, workers: BODIES.min(count) as u32, out_room: nodes as u32, parts_room: 16 * nodes as u32, stride: stride as u32, pad: 0 };
                    let (wi, to, state) = (put(g, &[w])?, g.alloc(size_of::<Part>() * 16 * nodes)?, g.zeros(4)?);
                    g.with_memory(w.workers as usize * stride, |rooms| {
                        for from in (0..count).step_by(BODIES) {
                            w.end = (from + BODIES).min(count) as u32;
                            g.upload(state, &[from as u32])?;
                            g.upload(wi, &[w])?;
                            let begin = std::time::Instant::now();
                            g.run("i_check", 32 * w.workers as usize, &[input, known, b, t, si, oi, wi, jobs, rooms, state, out, to, left])?;
                            g.download::<u32>(state, 1)?;
                            if std::env::var_os("TIMES").is_some() { eprintln!("bodies {from}..{} of {count}: {:?}", w.end, begin.elapsed()) }
                        }
                        Ok(())
                    })?;
                    let [_, parts, done, more] = g.download::<u32>(state, 4)?[..] else { unreachable!() };
                    if parts > w.parts_room || done > w.out_room { return Err("too little room for the types in bodies".into()) }
                    (typed, typed_parts) = (g.download(out, done as usize)?, g.download(to, parts as usize)?);
                    if more > 0 {
                        // Few bodies need much room or time. The CPU does these, with copies of all that the GPU has made.
                        let begin = std::time::Instant::now();
                        let mut copies: HashMap<u64, Vec<u64>> = HashMap::new();
                        let mut host = |p: &mut u64| -> R<()> {
                            if *p == 0 { return Ok(()) }
                            if !copies.contains_key(p) { copies.insert(*p, g.copy(*p)?); }
                            *p = copies[p].as_ptr() as u64;
                            Ok(())
                        };
                        fn address<T>(p: &mut *const T) -> &mut u64 { unsafe { &mut *(&raw mut *p).cast() } }
                        let mut i = g.download_one::<Input>(input)?;
                        for p in [&mut i.s, &mut i.w, &mut i.crates, &mut i.crate_root, &mut i.macros] { host(p)? }
                        let m = &mut i.names;
                        for p in [address(&mut m.scopes), address(&mut m.entries), address(&mut m.head), address(&mut m.next), address(&mut m.globs), address(&mut m.module_of), address(&mut m.macro_word)] { host(p)? }
                        let mut y = g.download_one::<GpuBodiesInput>(b)?;
                        for p in [address(&mut y.input.nodes), address(&mut y.input.groups), address(&mut y.input.marks), address(&mut y.input.constant), &mut y.parent, &mut y.owner, &mut y.which, &mut y.constant, &mut y.bindings, &mut y.head, &mut y.next,
                            address(&mut y.around.items), address(&mut y.around.around), address(&mut y.around.at)] { host(p)? }
                        for p in [&mut x.rank, &mut x.param_at, &mut x.made_head, &mut x.made_next, &mut x.bound_head, &mut x.bound_next, &mut x.node_of, &mut x.param_node, &mut x.info, &mut x.defaults, &mut x.supers, &mut x.answers, &mut x.terms] { host(p)? }
                        for p in [&mut s.parts, &mut s.facts, &mut s.fact_at, &mut s.lists, &mut s.impls, &mut s.head, &mut s.next, &mut s.trait_head, &mut s.trait_next, &mut s.lang, &mut s.written, &mut s.written_at, &mut s.hidden_at] { host(p)? }
                        for p in [&mut o.members, &mut o.member_head, &mut o.member_next, &mut o.traits, &mut o.trait_head, &mut o.trait_next, &mut o.head, &mut o.next, &mut o.named] { host(p)? }
                        let (mut meanings, rest) = (known, g.download::<u32>(left, more as usize)?);
                        host(&mut meanings)?;
                        let (mut last, mut last_parts): (Vec<Checked>, Vec<Part>) = (vec![], vec![]);
                        unsafe { cpu_infer(&i, meanings as _, &y, &x, &s, &o, rest.as_ptr(), more, keep_checked, (&raw mut last).cast(), keep, (&raw mut last_parts).cast()) }
                        typed.extend(last.into_iter().map(|c| Checked { types: c.types + parts, ..c }));
                        typed_parts.extend(last_parts);
                        if std::env::var_os("TIMES").is_some() { eprintln!("{more} bodies on the CPU: {:?}", begin.elapsed()) }
                    }
                }
            }
        }
        let scopes: Vec<Scope> = g.download(scopes, scope_count)?;
        let items: Vec<Item> = g.download(items, count)?;
        take_errors(&items, &mut typed, &mut found);
        Ok(Some(Resolved {
            rules: g.download(rules, n)?,
            items, item_scope: g.download(item_scope, count)?, own_scope: g.download(own_scope, count)?,
            modules: scopes.iter().enumerate().skip(root).filter(|s| s.1.thing != NONE).map(|(i, s)| (s.thing, i as u32)).collect(), scopes,
            entries: g.download(entries, all)?, meanings: g.download(known, all)?,
            answers: g.download::<Meaning>(answers, asked)?.into_iter().zip(g.download::<u32>(several, asked)?).collect(), rounds, bindings, bodies: stands, signatures, signature_at, checked, checked_parts, typed, typed_parts, found,
        }))
    }
}
