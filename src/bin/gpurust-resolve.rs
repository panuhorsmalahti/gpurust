//! `gpurust-resolve [--cpu] <folder>/<name> <standard library>`: resolves the imports of a crate, and compares the names in all its modules
//! with those that rustc finds. The folder has the arguments and `cfg` of every rustc as .args and .cfg files.
//! Names that only derive macros and other proc macros make are missing. `MISSING` is how many there can be.
//! `OPEN` is how many types in bodies can be left open. Without it, they are only counted.
#![feature(rustc_private)]
extern crate rustc_ast;
extern crate rustc_data_structures;
extern crate rustc_driver;
extern crate rustc_hir;
extern crate rustc_infer;
extern crate rustc_trait_selection;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;
use rustc_codegen_gpu::{lexer::{GpuLexer, Item, Tables, Word, Syntax, items_of, syntax_cpu}, lexer_check::*, names::*, world::*};
use rustc_hir::{def::*, def_id::*};
use rustc_infer::infer::TyCtxtInferExt;
use rustc_trait_selection::infer::InferCtxtExt;
use rustc_middle::ty::{self, Ty, TyCtxt, Visibility, fast_reject::SimplifiedType};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const SPACES: [&str; 3] = ["type", "value", "macro"];
fn space<T>(res: &Res<T>) -> Option<usize> { res.ns().map(|n| match n { Namespace::TypeNS => 0, Namespace::ValueNS => 1, Namespace::MacroNS => 2 }) }

/// Everything that other crates export, from their metadata
struct Other { wanted: std::collections::HashSet<u64>, all: Foreign, macros: Vec<(u32, u32, String)>, modules: HashMap<DefId, u32>, queue: Vec<DefId>, things: HashMap<Res<!>, u32>, names: Vec<String>, list: Vec<Res<!>>, types: ForeignTypes, known: HashMap<(u32, u32, Vec<u32>), u32>, placed: HashMap<u32, u32> }

/// As in `kernels/solve.h`
fn impl_key(p: Part) -> u32 { match p.kind { 1 => 1 + 32 * p.value, 9 | 11 => p.kind + 32 * p.count, 0 | 3..=8 | 10 | 12 => p.kind + 32, 26 => p.value | 1 << 31, _ => 0 } }

impl Other {
    fn scope(&mut self, thing: u32) -> u32 {
        let k = self.all.scopes.len() as u32;
        self.all.scopes.push(Scope { parent: NONE, normal: k, thing, vis: PUBLIC });
        k
    }
    fn thing(&mut self, res: Res<!>) -> u32 {
        if let Some(k) = self.things.get(&res) { return *k }
        let k = self.names.len() as u32;
        self.things.insert(res, k);
        self.names.push(format!("{res:?}"));
        self.list.push(res);
        self.all.module_of.push(NONE);
        self.all.macro_word.push(NONE);
        self.all.constant.push(matches!(res, Res::Def(DefKind::Const { .. } | DefKind::AssocConst { .. } | DefKind::Ctor(_, CtorKind::Const), _)) as u32);
        if let Res::Def(DefKind::Mod | DefKind::Enum | DefKind::Trait, id) = res {
            self.all.module_of[k as usize] = self.scope(k);
            // Names that enums and traits do not have need types.
            if !matches!(res, Res::Def(DefKind::Mod, _)) { self.all.scopes.last_mut().unwrap().normal = NONE }
            self.modules.insert(id, self.all.module_of[k as usize]);
            self.queue.push(id);
        }
        k
    }
    fn add(&mut self, module: u32, name: &str, res: Res<!>) {
        let Some(s) = space(&res) else { return };
        let mut what = [NONE; 3];
        what[s] = self.thing(res);
        self.all.entries.push(Entry { name: name_hash(name), module, kind: 0, vis: PUBLIC, what });
    }
    fn crate_root(&mut self, c: CrateNum) -> u32 { let k = self.thing(Res::Def(DefKind::Mod, c.as_def_id())); self.all.module_of[k as usize] }
}

/// Kinds of terms in `kernels/types.h`
mod term {
    pub const NONE: u32 = 0; pub const THING: u32 = 1; pub const PARAM: u32 = 2; pub const REF: u32 = 3; pub const POINTER: u32 = 5; pub const SLICE: u32 = 7; pub const ARRAY: u32 = 8; pub const TUPLE: u32 = 9;
    pub const NEVER: u32 = 10; pub const FN: u32 = 11; pub const DYN: u32 = 12; pub const BOUND: u32 = 13; pub const BINDING: u32 = 14; pub const OPAQUE: u32 = 15; pub const INFER: u32 = 16; pub const VALUE: u32 = 17;
    pub const LITERAL: u32 = 18; pub const MINUS: u32 = 19; pub const CONST: u32 = 20; pub const PROJECTION: u32 = 21; pub const IMPL: u32 = 22; pub const VARIADIC: u32 = 23; pub const CONDITION: u32 = 24; pub const EQUAL: u32 = 25; pub const PATTERN: u32 = 26;
}

/// All parameters of an item, with those of the impl or trait around it
fn all_params(tcx: TyCtxt, item: DefId) -> Vec<ty::GenericParamDef> {
    let g = tcx.generics_of(item);
    let mut v = g.parent.map_or(vec![], |p| all_params(tcx, p));
    v.extend(g.own_params.iter().cloned());
    v
}
fn is_lifetime(p: &ty::GenericParamDef) -> bool { matches!(p.kind, ty::GenericParamDefKind::Lifetime) }

/// The types of rustc as terms. Lifetimes are left out. item: whose parameters these are
impl Other {
    fn term(&mut self, kind: u32, value: u32, args: Vec<u32>) -> u32 {
        if let Some(t) = self.known.get(&(kind, value, args.clone())) { return *t }
        let (t, first) = (self.types.terms.len() as u32, self.types.args.len() as u32);
        self.types.terms.push(Term { kind, value, first, count: args.len() as u32 });
        self.types.args.extend(&args);
        self.known.insert((kind, value, args), t);
        t
    }
    fn param(&mut self, tcx: TyCtxt, item: DefId, index: u32) -> u32 {
        let before = all_params(tcx, item).iter().filter(|p| p.index < index && !is_lifetime(p)).count();
        self.term(term::PARAM, before as u32, vec![])
    }
    fn arg<'tcx>(&mut self, tcx: TyCtxt<'tcx>, item: DefId, a: ty::GenericArg<'tcx>) -> Option<u32> {
        match a.kind() { ty::GenericArgKind::Lifetime(_) => None, ty::GenericArgKind::Type(t) => Some(self.ty(tcx, item, t)), ty::GenericArgKind::Const(c) => Some(self.constant(tcx, item, c)) }
    }
    fn args<'tcx>(&mut self, tcx: TyCtxt<'tcx>, item: DefId, args: impl IntoIterator<Item = ty::GenericArg<'tcx>>) -> Vec<u32> { args.into_iter().filter_map(|a| self.arg(tcx, item, a)).collect() }
    fn def(&mut self, tcx: TyCtxt, id: DefId) -> u32 { self.thing(Res::Def(tcx.def_kind(id), id)) }
    fn constant<'tcx>(&mut self, tcx: TyCtxt<'tcx>, item: DefId, c: ty::Const<'tcx>) -> u32 {
        match c.kind() {
            ty::ConstKind::Param(p) => self.param(tcx, item, p.index),
            ty::ConstKind::Value(v) => {
                let Some(x) = v.try_to_leaf() else { return self.term(term::LITERAL, 0, vec![]) };
                let bits = x.to_bits_unchecked();
                let (negative, size) = (matches!(v.ty.kind(), ty::Int(_)) && x.to_int(x.size()) < 0, if matches!(v.ty.kind(), ty::Int(_)) { x.to_int(x.size()).unsigned_abs() } else { bits });
                let t = match u32::try_from(size) { Ok(v) => self.term(term::VALUE, v, vec![]), Err(_) => self.term(term::LITERAL, 0, vec![]) };
                if negative { self.term(term::MINUS, 0, vec![t]) } else { t }
            }
            ty::ConstKind::Alias(_, a) => {
                let value = if ty::TypeVisitableExt::has_non_region_param(&c) { None } else { tcx.const_eval_resolve_for_typeck(ty::TypingEnv::fully_monomorphized(), a, rustc_span::DUMMY_SP).ok().and_then(|v| v.ok()) };
                match value { Some(v) => { let c = ty::Const::new_value(tcx, v, a.type_of(tcx).skip_norm_wip()); self.constant(tcx, item, c) } None => self.term(term::CONST, 0, vec![]) }
            }
            _ => self.term(term::CONST, 0, vec![]),
        }
    }
    fn bound<'tcx>(&mut self, tcx: TyCtxt<'tcx>, item: DefId, t: ty::TraitRef<'tcx>) -> u32 {
        let (thing, args) = (self.def(tcx, t.def_id), self.args(tcx, item, t.args));
        self.term(term::BOUND, thing, args)
    }
    fn signature<'tcx>(&mut self, tcx: TyCtxt<'tcx>, item: DefId, s: ty::FnSig<'tcx>) -> u32 {
        let abi = s.abi().as_str();
        let flags = s.safety().is_unsafe() as u32 | (s.c_variadic() as u32) << 1 | if abi == "Rust" { 0 } else { (name_hash(abi) as u32 & 0xfffffff) << 2 };
        let args = s.inputs_and_output.iter().map(|t| self.ty(tcx, item, t)).collect();
        self.term(term::FN, flags, args)
    }
    fn ty<'tcx>(&mut self, tcx: TyCtxt<'tcx>, item: DefId, t: Ty<'tcx>) -> u32 {
        let (kind, value, args) = match t.kind() {
            ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Float(_) | ty::Str => {
                let name = t.to_string();
                let p = rustc_hir::PrimTy::ALL.into_iter().find(|p| p.name_str() == name).unwrap();
                (term::THING, self.thing(Res::PrimTy(p)), vec![])
            }
            ty::Adt(d, a) => (term::THING, self.def(tcx, d.did()), self.args(tcx, item, a)),
            ty::Foreign(d) => (term::THING, self.def(tcx, d), vec![]),
            ty::Array(t, n) => (term::ARRAY, 0, vec![self.ty(tcx, item, t), self.constant(tcx, item, n)]),
            ty::Slice(t) => (term::SLICE, 0, vec![self.ty(tcx, item, t)]),
            ty::RawPtr(t, m) => (term::POINTER + m.is_mut() as u32, 0, vec![self.ty(tcx, item, t)]),
            ty::Ref(_, t, m) => (term::REF + m.is_mut() as u32, 0, vec![self.ty(tcx, item, t)]),
            ty::Pat(t, p) => (term::PATTERN, name_hash(&format!("{p:?}")) as u32, vec![self.ty(tcx, item, t)]),
            ty::Never => (term::NEVER, 0, vec![]),
            ty::Tuple(t) => (term::TUPLE, 0, t.iter().map(|t| self.ty(tcx, item, t)).collect()),
            ty::Param(p) => return self.param(tcx, item, p.index),
            ty::FnPtr(..) => return self.signature(tcx, item, t.fn_sig(tcx).skip_binder()),
            ty::Dynamic(list, _) => {
                let any = self.term(term::INFER, 0, vec![]);
                let args = list.iter().map(|p| match p.skip_binder() {
                    ty::ExistentialPredicate::Trait(t) => { let (thing, mut args) = (self.def(tcx, t.def_id), vec![any]); args.extend(self.args(tcx, item, t.args)); self.term(term::BOUND, thing, args) }
                    ty::ExistentialPredicate::Projection(p) => { let (thing, t) = (self.def(tcx, p.def_id), self.arg(tcx, item, p.term.into_arg())); self.term(term::BINDING, thing, t.into_iter().collect()) }
                    ty::ExistentialPredicate::AutoTrait(d) => { let thing = self.def(tcx, d); self.term(term::BOUND, thing, vec![any]) }
                }).collect();
                (term::DYN, 0, args)
            }
            ty::Alias(_, a) => match a.kind {
                ty::AliasTyKind::Projection { def_id } if !tcx.is_impl_trait_in_trait(def_id) => {
                    let of = tcx.parent(def_id);
                    let count = tcx.generics_of(of).count();
                    let t = self.bound(tcx, item, ty::TraitRef::new_from_args(tcx, of, tcx.mk_args(&a.args.iter().take(count).collect::<Vec<_>>())));
                    let (thing, own) = (self.def(tcx, def_id), self.args(tcx, item, a.args.iter().skip(count)));
                    (term::PROJECTION, thing, [vec![t], own].concat())
                }
                ty::AliasTyKind::Projection { def_id } | ty::AliasTyKind::Opaque { def_id } => (term::OPAQUE, self.def(tcx, def_id), self.args(tcx, item, a.args)),
                _ => (term::OPAQUE, NONE, vec![]),
            },
            _ => (term::NONE, 0, vec![]),
        };
        self.term(kind, value, args)
    }
    /// The place of a term in the parts of the world
    fn place(&mut self, t: u32) -> u32 {
        fn write(o: &mut Other, t: u32) { let x = o.types.terms[t as usize]; o.types.world.parts.push(Part { kind: x.kind, value: x.value, count: x.count }); for k in 0..x.count { let a = o.types.args[(x.first + k) as usize]; write(o, a) } }
        if let Some(p) = self.placed.get(&t) { return *p }
        let p = self.types.world.parts.len() as u32;
        write(self, t);
        self.placed.insert(t, p);
        p
    }
    /// Conditions as in `kernels/types.h`. may_not: types that are not `Sized` unless this says so
    fn conditions<'tcx>(&mut self, tcx: TyCtxt<'tcx>, id: DefId, clauses: &[ty::Clause<'tcx>], may_not: Vec<Ty<'tcx>>) -> Vec<u32> {
        let sized = tcx.lang_items().sized_trait().unwrap();
        let mut out = vec![];
        let (mut is_sized, mut has_size) = (vec![], vec![]);
        let implied: Vec<ty::Clause> = if tcx.def_kind(id) == DefKind::Trait { tcx.explicit_implied_clauses_of(id).skip_binder().iter().map(|c| c.0).collect() } else { vec![] };
        for c in clauses {
            let also = if implied.contains(c) { 4 } else { 0 };
            let t = match c.kind().skip_binder() {
                ty::ClauseKind::Trait(t) => {
                    if t.trait_ref.def_id == sized { is_sized.push(t.self_ty()); if !matches!(tcx.def_kind(id), DefKind::Trait) { continue } }
                    if Some(t.trait_ref.def_id) == tcx.lang_items().meta_sized_trait() { has_size.push(t.self_ty()); continue }
                    let b = self.bound(tcx, id, t.trait_ref);
                    self.term(term::CONDITION, also, vec![b])
                }
                ty::ClauseKind::Projection(p) => {
                    let (a, of) = (p.projection_term.args, tcx.parent(p.def_id()));
                    let n = tcx.generics_of(of).count();
                    let b = self.bound(tcx, id, ty::TraitRef::new_from_args(tcx, of, tcx.mk_args(&a.iter().take(n).collect::<Vec<_>>())));
                    let (thing, own) = (self.def(tcx, p.def_id()), self.args(tcx, id, a.iter().skip(n)));
                    let both = [vec![self.term(term::PROJECTION, thing, [vec![b], own].concat())], self.arg(tcx, id, p.term.into_arg()).into_iter().collect()].concat();
                    let e = self.term(term::EQUAL, 0, both);
                    self.term(term::CONDITION, also, vec![b, e])
                }
                _ => continue,
            };
            out.push(t);
        }
        for t in may_not {
            if is_sized.contains(&t) { continue }
            let (x, thing) = (self.ty(tcx, id, t), self.def(tcx, sized));
            let b = self.term(term::BOUND, thing, vec![x]);
            out.push(self.term(term::CONDITION, if has_size.contains(&t) { 1 } else { 2 }, vec![b]));
        }
        out.into_iter().map(|t| self.place(t)).collect()
    }
    fn list(&mut self, v: Vec<u32>) -> (u32, u32) { let l = &mut self.types.world.lists; l.extend(&v); ((l.len() - v.len()) as u32, v.len() as u32) }
    /// The types of fields, and then the hashes of their names. The number is only that of the fields.
    fn fields<'a>(&mut self, tcx: TyCtxt, of: DefId, fields: impl Iterator<Item = &'a ty::FieldDef>) -> (u32, u32) {
        let (mut types, mut names) = (vec![], vec![]);
        for x in fields {
            let t = self.ty(tcx, of, tcx.type_of(x.did).skip_binder());
            types.push(self.place(t));
            let h = if x.vis.is_public() { name_hash(x.name.as_str()) } else { 0 }; // others cannot be used here
            names.extend([h as u32, (h >> 32) as u32]);
        }
        let count = types.len() as u32;
        (self.list([types, names].concat()).0, count)
    }
    fn fact(&mut self, tcx: TyCtxt, res: Res<!>) -> Fact {
        let mut f = Fact::default();
        let (kind, id) = match res {
            Res::PrimTy(p) => { f.flags = match p { rustc_hir::PrimTy::Int(_) | rustc_hir::PrimTy::Uint(_) => 1, rustc_hir::PrimTy::Float(_) => 2, rustc_hir::PrimTy::Str => 4, _ => 0 }; return f }
            Res::Def(kind, id) => (kind, id),
            _ => return f,
        };
        if let DefKind::Macro(..) = kind {
            let name = tcx.item_name(id);
            if tcx.crate_name(id.krate).as_str() == "core" && matches!(name.as_str(), "Copy" | "Clone" | "Debug" | "Default" | "Hash" | "PartialEq" | "PartialOrd" | "Eq" | "Ord") {
                let of = if name.as_str() == "Copy" { tcx.lang_items().copy_trait() } else { tcx.get_diagnostic_item(name) };
                if let Some(t) = of { f.flags = 1024; f.value = self.def(tcx, t) }
            }
            return f
        }
        if kind == DefKind::TyAlias {
            let params: Vec<_> = all_params(tcx, id).into_iter().filter(|p| !is_lifetime(p)).collect();
            f.params = params.len() as u32;
            f.flags = 131072;
            let t = self.ty(tcx, id, tcx.type_of(id).skip_binder());
            f.value = self.place(t);
            return f
        }
        // What stands for a value
        if matches!(kind, DefKind::Fn | DefKind::AssocFn | DefKind::Ctor(..) | DefKind::Const { .. } | DefKind::AssocConst { .. } | DefKind::Static { .. } | DefKind::Variant) {
            let mut of = id;
            while matches!(tcx.def_kind(of), DefKind::Ctor(..) | DefKind::Variant) { of = tcx.parent(of) }
            let params: Vec<_> = all_params(tcx, of).into_iter().filter(|p| !is_lifetime(p)).collect();
            f.params = params.len() as u32;
            for (k, p) in params.iter().enumerate().take(32) { if matches!(p.kind, ty::GenericParamDefKind::Const { .. }) { f.consts |= 1 << k } }
            if kind == DefKind::Variant {
                f.flags = 8192;
                f.value = self.def(tcx, of);
                let v = tcx.adt_def(of).variant_with_id(id);
                (f.list, f.list_count) = self.fields(tcx, of, v.fields.iter());
                return f
            }
            f.flags = 16384 | if matches!(kind, DefKind::Const { .. } | DefKind::AssocConst { .. }) { 65536 } else { 0 }
                | if let DefKind::Static { safety, .. } = kind && (tcx.is_mutable_static(id) || (tcx.is_foreign_item(id) && safety.is_unsafe())) { 1048576 } else { 0 };
            let function = matches!(kind, DefKind::Fn | DefKind::AssocFn | DefKind::Ctor(_, CtorKind::Fn));
            let t = if function { self.signature(tcx, of, tcx.fn_sig(id).skip_binder().skip_binder()) } else { self.ty(tcx, of, tcx.type_of(id).skip_binder()) };
            f.value = self.place(t);
            // Every function has a type of its own.
            if function { self.types.world.parts[f.value as usize].value |= 1 << 31 }
            let clauses: Vec<ty::Clause> = tcx.explicit_clauses_of(of).clauses.iter().map(|c| c.0).collect();
            let may_not = tcx.generics_of(of).own_params.iter().filter(|p| matches!(p.kind, ty::GenericParamDefKind::Type { .. })).map(|p| Ty::new_param(tcx, p.index, p.name)).collect();
            let c = self.conditions(tcx, of, &clauses, may_not);
            (f.conds, f.cond_count) = self.list(c);
            if matches!(kind, DefKind::AssocFn | DefKind::AssocConst { .. }) { f.parent = self.def(tcx, tcx.parent(id)) }
            if matches!(tcx.def_kind(of), DefKind::Enum) { (f.parent, f.cond_count) = (self.def(tcx, of), 0) } // which has the conditions
            return f
        }
        if !matches!(kind, DefKind::Struct | DefKind::Enum | DefKind::Union | DefKind::Trait | DefKind::TraitAlias | DefKind::AssocTy | DefKind::OpaqueTy | DefKind::Impl { .. } | DefKind::ForeignTy) { return f }
        let params: Vec<_> = all_params(tcx, id).into_iter().filter(|p| !is_lifetime(p)).collect();
        f.params = params.len() as u32;
        for (k, p) in params.iter().enumerate().take(32) { if matches!(p.kind, ty::GenericParamDefKind::Const { .. }) { f.consts |= 1 << k } }
        if kind == DefKind::ForeignTy { f.flags = 64; return f }
        if kind == DefKind::AssocTy && matches!(tcx.def_kind(tcx.parent(id)), DefKind::Trait) { f.parent = self.def(tcx, tcx.parent(id)) }
        let clauses: Vec<ty::Clause> = if kind == DefKind::OpaqueTy { f.flags = 2048; tcx.explicit_item_bounds(id).skip_binder().iter().map(|c| c.0).collect() } else if kind == DefKind::AssocTy { if matches!(tcx.def_kind(tcx.parent(id)), DefKind::Trait) { tcx.explicit_item_bounds(id).skip_binder().iter().map(|c| c.0).collect() } else { vec![] } } else { tcx.explicit_clauses_of(id).clauses.iter().map(|c| c.0).collect() };
        let may_not = if kind == DefKind::OpaqueTy { vec![Ty::new_opaque(tcx, ty::IsRigid::No, id, ty::GenericArgs::identity_for_item(tcx, id))] } else if kind == DefKind::AssocTy { if matches!(tcx.def_kind(tcx.parent(id)), DefKind::Trait) { vec![Ty::new_projection_from_args(tcx, ty::IsRigid::No, id, ty::GenericArgs::identity_for_item(tcx, id))] } else { vec![] } }
            else { params.iter().filter(|p| matches!(p.kind, ty::GenericParamDefKind::Type { .. })).map(|p| Ty::new_param(tcx, p.index, p.name)).collect() };
        let c = self.conditions(tcx, id, &clauses, may_not);
        (f.conds, f.cond_count) = self.list(c);
        match kind {
            DefKind::Struct | DefKind::Enum | DefKind::Union => {
                let d = tcx.adt_def(id);
                f.value = self.def(tcx, id);
                f.flags = 16 | match kind { DefKind::Struct => 8, DefKind::Union => 32768, _ => 0 } | if d.is_phantom_data() { 32 } else { 0 } | if d.is_fundamental() { 262144 } else { 0 };
                (f.list, f.list_count) = self.fields(tcx, id, d.all_fields());
            }
            DefKind::Trait | DefKind::TraitAlias => {
                f.flags = 128 | if kind == DefKind::TraitAlias { 512 } else if tcx.trait_is_auto(id) { 256 } else { 0 };
                f.value = self.def(tcx, id);
                if tcx.trait_def(id).is_fundamental { f.flags |= 262144 }
                if tcx.get_diagnostic_item(rustc_span::sym::Default) == Some(id) { f.flags |= 2097152 }
                if tcx.as_lang_item(id).is_some() { f.flags |= 524288 }
                // Its items, see TraitItem in kernels/checks.h
                let mut items = vec![];
                for i in tcx.associated_items(id).in_definition_order() {
                    let Some(name) = i.opt_name() else { continue };
                    let h = name_hash(name.as_str());
                    let params = tcx.generics_of(i.def_id).own_params.iter().filter(|p| !matches!(p.kind, ty::GenericParamDefKind::Lifetime | ty::GenericParamDefKind::Type { synthetic: true, .. })).count() as u32;
                    let kind = match i.tag() { ty::AssocTag::Fn => i.is_method() as u32 * 8 | (tcx.fn_sig(i.def_id).skip_binder().inputs().skip_binder().len() as u32) << 12, ty::AssocTag::Const => 1, ty::AssocTag::Type => 2 };
                    items.extend([h as u32, (h >> 32) as u32, kind | i.defaultness(tcx).has_value() as u32 * 4 | (params & 255) << 4]);
                }
                (f.list, f.list_count) = self.list(items);
                f.list_count /= 3;
            }
            DefKind::AssocTy => if matches!(tcx.def_kind(tcx.parent(id)), DefKind::Trait) && tcx.associated_item(id).defaultness(tcx).has_value() { let t = self.ty(tcx, id, tcx.type_of(id).skip_binder()); f.value = self.place(t) },
            DefKind::OpaqueTy => (),
            _ => {
                let mut pairs = vec![];
                for i in tcx.associated_items(id).in_definition_order().filter(|i| i.is_type()) {
                    let Some(of) = i.trait_item_def_id() else { continue };
                    let (thing, t) = (self.def(tcx, of), self.ty(tcx, i.def_id, tcx.type_of(i.def_id).skip_binder()));
                    pairs.extend([thing, self.place(t)]);
                }
                (f.list, f.list_count) = self.list(pairs);
                f.list_count /= 2;
            }
        }
        f
    }
    /// The functions and constants of a trait, or of an impl without one, that have a name from this crate
    fn members(&mut self, tcx: TyCtxt, of: DefId) {
        let of_trait = matches!(tcx.def_kind(of), DefKind::Trait);
        for id in tcx.associated_item_def_ids(of) {
            let kind = tcx.def_kind(*id);
            if !matches!(kind, DefKind::AssocFn | DefKind::AssocConst { .. }) { continue }
            let name = name_hash(tcx.item_name(*id).as_str());
            if !self.wanted.contains(&name) { continue }
            let hidden = !(of_trait || tcx.visibility(*id).is_public()) || tcx.lookup_stability(*id).is_some_and(|s| s.is_unstable() && !tcx.features().enabled(s.feature));
            let (mut self_type, mut key) = (NONE, 0);
            if !of_trait {
                let t = self.ty(tcx, of, tcx.type_of(of).skip_binder());
                self_type = self.place(t);
                key = impl_key(self.types.world.parts[self_type as usize]);
            }
            let flags = if kind == DefKind::AssocFn { tcx.associated_item(*id).is_method() as u32 } else { 2 } | if hidden { 4 } else { 0 };
            let m = Member { name, thing: self.def(tcx, *id), of: if of_trait { self.def(tcx, of) } else { NONE }, self_type, key, place: NONE, flags };
            self.types.world.members.push(m);
        }
    }
    fn inherent(&mut self, tcx: TyCtxt, id: Option<DefId>, t: SimplifiedType) {
        let all: Vec<DefId> = id.iter().flat_map(|id| tcx.inherent_impls(*id)).chain(tcx.incoherent_impls(t)).copied().filter(|i| !i.is_local()).collect();
        for i in all { self.members(tcx, i) }
        // Variants, for Self::Name and names in aliases
        let Some(id) = id.filter(|i| !i.is_local() && matches!(tcx.def_kind(*i), DefKind::Enum)) else { return };
        for v in tcx.adt_def(id).variants() {
            let (name, Some((kind, ctor))) = (name_hash(v.name.as_str()), v.ctor) else { continue };
            if !self.wanted.contains(&name) { continue }
            let t = self.ty(tcx, id, tcx.type_of(id).skip_binder());
            let self_type = self.place(t);
            let m = Member { name, thing: self.def(tcx, ctor), of: NONE, self_type, key: impl_key(self.types.world.parts[self_type as usize]), place: NONE, flags: if matches!(kind, CtorKind::Const) { 2 } else { 0 } };
            self.types.world.members.push(m);
        }
    }
    /// All impls of traits in other crates, and what the compiler itself knows
    fn impls(&mut self, tcx: TyCtxt) {
        for c in tcx.crates(()) {
            for id in tcx.trait_impls_in_crate(*c) {
                let t = tcx.impl_trait_ref(*id).skip_binder();
                let b = self.bound(tcx, *id, t);
                let (fact, of, bound) = (self.def(tcx, *id), self.def(tcx, t.def_id), self.place(b));
                let p = self.types.world.parts[bound as usize + 1];
                self.types.world.impls.push(Impl { fact, of, bound, key: impl_key(p), negative: (tcx.impl_polarity(*id) != ty::ImplPolarity::Positive) as u32 });
            }
        }
        {
            use rustc_middle::ty::{FloatTy::*, IntTy::*, UintTy::*};
            use rustc_ast::Mutability::{Mut, Not};
            for t in [SimplifiedType::Bool, SimplifiedType::Char, SimplifiedType::Str, SimplifiedType::Array, SimplifiedType::Slice, SimplifiedType::Never, SimplifiedType::Ref(Not), SimplifiedType::Ref(Mut), SimplifiedType::Ptr(Not), SimplifiedType::Ptr(Mut), SimplifiedType::Int(Isize), SimplifiedType::Int(I8), SimplifiedType::Int(I16), SimplifiedType::Int(I32), SimplifiedType::Int(I64), SimplifiedType::Int(I128), SimplifiedType::Uint(Usize), SimplifiedType::Uint(U8), SimplifiedType::Uint(U16), SimplifiedType::Uint(U32), SimplifiedType::Uint(U64), SimplifiedType::Uint(U128), SimplifiedType::Float(F16), SimplifiedType::Float(F32), SimplifiedType::Float(F64), SimplifiedType::Float(F128)] { self.inherent(tcx, None, t) }
        }
        let l = tcx.lang_items();
        for id in [l.sized_trait(), l.meta_sized_trait(), l.pointee_sized_trait(), l.copy_trait(), l.clone_trait(), l.fn_once_trait(), l.fn_mut_trait(), l.fn_trait(), l.fn_once_output(), l.tuple_trait(), l.pointee_trait(), l.metadata_type(),
            l.discriminant_kind_trait(), l.discriminant_type(), l.destruct_trait(), l.unsize_trait(), l.fn_ptr_trait(), l.future_trait(), l.future_output()] { let t = id.map_or(NONE, |id| self.def(tcx, id)); self.types.world.lang.push(t) }
        for t in [tcx.types.usize, tcx.types.u8] { let t = self.ty(tcx, CRATE_DEF_ID.to_def_id(), t); let t = self.types.terms[t as usize].value; self.types.world.lang.push(t) }
        let t = &tcx.types;
        for t in [t.bool, t.char, t.str_, t.i8, t.i16, t.i32, t.i64, t.i128, t.isize, t.u16, t.u32, t.u64, t.u128, t.f16, t.f32, t.f64, t.f128] { let t = self.ty(tcx, CRATE_DEF_ID.to_def_id(), t); let t = self.types.terms[t as usize].value; self.types.world.lang.push(t) }
        let assoc = |of: Option<DefId>, name: &str| of.and_then(|of| tcx.associated_item_def_ids(of).iter().copied().find(|a| tcx.opt_item_name(*a).is_some_and(|n| n.as_str() == name) && tcx.def_kind(*a) == DefKind::AssocTy));
        let (iterator, into) = (tcx.get_diagnostic_item(rustc_span::sym::Iterator), tcx.get_diagnostic_item(rustc_span::sym::IntoIterator));
        let (try_, neg, not) = (l.branch_fn().map(|f| tcx.parent(f)), l.neg_trait(), l.not_trait());
        let mut list = vec![l.deref_trait(), l.deref_target(), l.index_trait(), assoc(l.index_trait(), "Output"), iterator, assoc(iterator, "Item"), into, assoc(into, "IntoIter"), try_, assoc(try_, "Output"), neg, assoc(neg, "Output"), not, assoc(not, "Output"),
            l.partial_eq_trait(), l.partial_ord_trait(), l.range_struct(), l.range_from_struct(), l.range_to_struct(), l.range_full_struct(), l.range_inclusive_struct(), l.range_to_inclusive_struct()];
        for o in [l.add_trait(), l.sub_trait(), l.mul_trait(), l.div_trait(), l.rem_trait(), l.bitxor_trait(), l.bitand_trait(), l.bitor_trait(), l.shl_trait(), l.shr_trait()] { list.extend([o, assoc(o, "Output")]) }
        list.extend([l.add_assign_trait(), l.sub_assign_trait(), l.mul_assign_trait(), l.div_assign_trait(), l.rem_assign_trait(), l.bitxor_assign_trait(), l.bitand_assign_trait(), l.bitor_assign_trait(), l.shl_assign_trait(), l.shr_assign_trait()]);
        let future = l.into_future_fn().map(|f| tcx.parent(f));
        list.extend([future, assoc(future, "Output"), tcx.get_diagnostic_item(rustc_span::sym::From), l.format_arguments(), l.c_str()]);
        for id in list { let t = id.map_or(NONE, |id| self.def(tcx, id)); self.types.world.lang.push(t) }
        for (of, assoc) in questions(tcx) { let q = Question { of: self.def(tcx, of), assoc: assoc.map_or(NONE, |a| self.def(tcx, a)) }; self.types.world.questions.push(q) }
    }
    /// What signatures need to know about each thing
    fn describe(&mut self, tcx: TyCtxt) {
        let mut k = 0;
        while k < self.list.len() {
            let mut info = Info { kind: 4, params: self.types.defaults.len() as u32, param_count: 0, body: NONE, parent: NONE, supers: self.types.supers.len() as u32, super_count: 0 };
            // Types without parameters have their size here.
            let size = |t| tcx.layout_of(ty::TypingEnv::fully_monomorphized().as_query_input(t)).ok().filter(|l| l.is_sized()).and_then(|l| u32::try_from(l.size.bytes()).ok()).unwrap_or(NONE);
            if let Res::PrimTy(p) = self.list[k] {
                use rustc_hir::PrimTy;
                let t = match p { PrimTy::Int(i) => Ty::new_int(tcx, ty::IntTy::from(i)), PrimTy::Uint(u) => Ty::new_uint(tcx, ty::UintTy::from(u)), PrimTy::Float(f) => Ty::new_float(tcx, ty::FloatTy::from(f)), PrimTy::Str => tcx.types.str_, PrimTy::Bool => tcx.types.bool, PrimTy::Char => tcx.types.char };
                (info.kind, info.body) = (0, size(t))
            }
            if let Res::Def(kind, id) = self.list[k] {
                info.kind = match kind { DefKind::Struct | DefKind::Enum | DefKind::Union | DefKind::ForeignTy => 0, DefKind::TyAlias => 1, DefKind::Trait => 2, DefKind::AssocTy => 3, _ => 4 };
                if matches!(kind, DefKind::Struct | DefKind::Enum | DefKind::Union) && tcx.generics_of(id).is_empty() { info.body = size(tcx.type_of(id).skip_binder()) }
                if tcx.is_diagnostic_item(rustc_span::Symbol::intern("mem_size_of"), id) { info.kind = 6 }
                if matches!(kind, DefKind::Const { .. }) && self.wanted.contains(&name_hash(tcx.item_name(id).as_str())) && tcx.generics_of(id).is_empty() && matches!(tcx.type_of(id).skip_binder().kind(), ty::Uint(_)) {
                    if let Some(v) = tcx.const_eval_poly(id).ok().and_then(|v| v.try_to_scalar_int()).and_then(|v| u32::try_from(v.to_bits_unchecked()).ok()) { (info.kind, info.body) = (5, v) }
                }
                if info.kind < 4 {
                    for p in tcx.generics_of(id).own_params.clone() {
                        let d = match p.kind {
                            ty::GenericParamDefKind::Lifetime => continue,
                            ty::GenericParamDefKind::Type { has_default: true, .. } => self.ty(tcx, id, tcx.type_of(p.def_id).skip_binder()),
                            ty::GenericParamDefKind::Const { has_default: true, .. } => self.constant(tcx, id, tcx.const_param_default(p.def_id).skip_binder()),
                            _ => NONE,
                        };
                        self.types.defaults.push(d);
                        info.param_count += 1;
                    }
                }
                if info.kind == 1 { info.body = self.ty(tcx, id, tcx.type_of(id).skip_binder()) }
                if info.kind == 2 {
                    let mut supers = vec![];
                    for (c, _) in tcx.explicit_super_clauses_of(id).skip_binder() { 
                        let b = match c.kind().skip_binder() {
                            ty::ClauseKind::Trait(t) => self.bound(tcx, id, t.trait_ref),
                            ty::ClauseKind::Projection(p) => { let (thing, t) = (self.def(tcx, p.def_id()), self.arg(tcx, id, p.term.into_arg())); self.term(term::BINDING, thing, t.into_iter().collect()) }
                            _ => continue,
                        };
                        supers.push(b);
                    }
                    info.supers = self.types.supers.len() as u32;
                    info.super_count = supers.len() as u32;
                    self.types.supers.extend(supers);
                }
                if info.kind == 3 { let p = tcx.parent(id); if matches!(tcx.def_kind(p), DefKind::Trait) { info.parent = self.def(tcx, p) } }
            }
            self.types.info.push(info);
            if k >= self.types.world.facts.len() {
                let f = self.fact(tcx, self.list[k]);
                self.types.world.facts.push(f);
                match self.list[k] {
                    Res::Def(DefKind::Struct | DefKind::Enum | DefKind::Union, id) => self.inherent(tcx, Some(id), SimplifiedType::Adt(id)),
                    Res::Def(DefKind::ForeignTy, id) => self.inherent(tcx, Some(id), SimplifiedType::Foreign(id)),
                    Res::Def(DefKind::Trait, id) => { self.members(tcx, id); self.inherent(tcx, Some(id), SimplifiedType::Trait(id)) }
                    _ => {}
                }
            }
            k += 1;
        }
    }
}

/// Traits that types in signatures are checked for, and associated types
fn questions(tcx: TyCtxt) -> Vec<(DefId, Option<DefId>)> {
    let l = tcx.lang_items();
    let mut v: Vec<(DefId, Option<DefId>)> = [l.sized_trait(), l.copy_trait(), l.unpin_trait()].into_iter().flatten().map(|t| (t, None)).collect();
    for name in ["Clone", "PartialEq", "Eq", "Ord", "PartialOrd", "Hash", "Debug", "Display", "Default", "Error", "Send", "Sync", "unwind_safe_trait", "ref_unwind_safe_trait", "Any", "ToString", "ToOwned", "Borrow", "AsRef", "From", "Into",
        "TryFrom", "IoRead", "IoWrite", "FmtWrite", "Iterator", "DoubleEndedIterator", "IntoIterator", "Deref", "IntoFuture"] { if let Some(t) = tcx.get_diagnostic_item(rustc_span::Symbol::intern(name)) { v.push((t, None)) } }
    for name in ["Iterator", "IntoIterator", "Deref", "ToOwned", "IntoFuture"] {
        let Some(t) = tcx.get_diagnostic_item(rustc_span::Symbol::intern(name)) else { continue };
        for a in tcx.associated_items(t).in_definition_order().filter(|a| a.is_type()) { v.push((t, Some(a.def_id))) }
    }
    v
}

/// crates: the files that they were compiled to, or for those of the standard library their names
fn other_crates(tcx: TyCtxt, crates: &[String], edition: u32, no_std: bool, wanted: std::collections::HashSet<u64>) -> Other {
    let mut o = Other { wanted, all: Foreign::default(), modules: HashMap::new(), queue: vec![], things: HashMap::new(), names: vec![], macros: vec![], list: vec![], types: ForeignTypes::default(), known: HashMap::new(), placed: HashMap::new() };
    let places = [(); 4].map(|_| o.scope(NONE));
    let same = |a: &Path, b: &Path| a.file_name() == b.file_name();
    let mut found: BTreeMap<String, CrateNum> = BTreeMap::new();
    for c in tcx.crates(()) {
        let name = tcx.crate_name(*c).to_string();
        if matches!(&name[..], "std" | "core" | "alloc" | "proc_macro" | "test") || !found.contains_key(&name) { found.insert(name, *c); }
    }
    let known: Vec<&str> = if no_std { vec!["core"] } else { vec!["std", "core"] };
    for name in known { if let Some(c) = found.get(name) { o.add(places[1], name, Res::Def(DefKind::Mod, c.as_def_id())) } }
    for (name, e) in tcx.sess.opts.externs.iter() {
        let files: Vec<PathBuf> = e.files().into_iter().flatten().map(|f| f.original().clone()).collect();
        let c = tcx.crates(()).iter().find(|c| { let s = tcx.used_crate_source(**c); s.paths().any(|p| files.iter().any(|f| same(f, p))) });
        // proc_macro has no file.
        let Some(c) = c.or(found.get(name).filter(|_| files.is_empty())).copied() else { continue }; // or it is not used
        found.insert(name.clone(), c);
        o.add(places[1], name, Res::Def(DefKind::Mod, c.as_def_id()));
    }
    for (name, c) in &found { o.add(places[0], name, Res::Def(DefKind::Mod, c.as_def_id())) }
    for p in rustc_hir::PrimTy::ALL { o.add(places[2], p.name_str(), Res::PrimTy(p)) }
    let compiled: Vec<Option<CrateNum>> = crates.iter().map(|n| {
        let from_file = tcx.crates(()).iter().find(|c| tcx.used_crate_source(**c).paths().any(|p| p.file_name().is_some_and(|f| f.to_string_lossy() == n[..])));
        from_file.or(found.get(n)).copied()
    }).collect();
    o.all.crate_root = compiled.iter().map(|c| c.map_or(NONE, |c| o.crate_root(c))).collect();
    let all = |o: &mut Other| while let Some(id) = o.queue.pop() {
        let module = o.modules[&id];
        let main = tcx.module_children(id).iter();
        for c in main { if c.vis.is_public() { o.add(module, c.ident.as_str(), c.res) } }
    };
    all(&mut o);
    // std::prelude::rust_20xx
    let mut prelude = found.get(if no_std { "core" } else { "std" }).map(|c| c.as_def_id());
    for name in ["prelude", &format!("rust_{edition}")] {
        prelude = prelude.and_then(|p| tcx.module_children(p).iter().find(|c| c.ident.as_str() == name && matches!(c.res, Res::Def(DefKind::Mod, _)))).map(|c| c.res.def_id());
    }
    let prelude = prelude.and_then(|p| o.modules.get(&p).copied()).unwrap_or(places[2]);
    o.all.places = Places { root: 0, all_crates: places[0], extern_prelude: places[1], prelude, primitives: places[2] };
    // Types need things that are not public.
    o.impls(tcx);
    o.describe(tcx);
    while !o.queue.is_empty() { all(&mut o); o.types.info.clear(); o.types.defaults.clear(); o.types.supers.clear(); o.describe(tcx) }
    for m in &mut o.types.world.members { m.place = o.types.world.facts[m.thing as usize].value }
    // rustc adds `extern crate std` or core to every crate. Globs only see it in the 2015 edition.
    let first = if no_std { "core" } else { "std" };
    if let Some(c) = found.get(first).filter(|_| edition == 2015) {
        let root = o.all.scopes.len() as u32;
        o.add(root, first, Res::Def(DefKind::Mod, c.as_def_id()));
        o.all.entries.last_mut().unwrap().vis = root;
    }
    for (res, k) in &o.things {
        let Res::Def(DefKind::Macro(..), id) = res else { continue };
        // alloc is part of core here.
        let c = if tcx.crate_name(id.krate).as_str() == "alloc" { Some(0) } else { compiled.iter().position(|c| *c == Some(id.krate)) };
        if let Some(c) = c { o.macros.push((*k, c as u32, tcx.item_name(*id).to_string())) }
    }
    o.types.world.facts.push(Fact::default());
    o.types.info.push(Info { kind: 4, params: 0, param_count: 0, body: NONE, parent: NONE, supers: 0, super_count: 0 });
    o.list.push(Res::Err);
    o.all.module_of.push(NONE); // the root of this crate
    o.all.macro_word.push(NONE);
    o.all.constant.push(0);
    o.names.push("crate".into());
    o
}

fn local_path(tcx: TyCtxt, id: DefId) -> String {
    let path = tcx.def_path(id).to_string_no_crate_verbose();
    // Without numbers of things with the same path
    format!("crate{}", path.split("::").filter(|p| !p.starts_with("{extern")).map(|p| p.split_once('#').map_or(p, |x| if p.starts_with('{') { p } else { x.0 })).collect::<Vec<_>>().join("::"))
}
fn in_body_of(tcx: TyCtxt, id: DefId) -> bool {
    let mut p = id;
    while let Some(up) = tcx.opt_parent(p) { p = up; if matches!(tcx.def_kind(p), DefKind::Fn | DefKind::AssocFn | DefKind::Const { .. } | DefKind::AssocConst { .. } | DefKind::Static { .. } | DefKind::AnonConst | DefKind::Closure) { return true } }
    false
}

/// A type as text. The order in `dyn` does not matter.
fn show(p: &[Part], at: &mut usize, thing: &dyn Fn(u32) -> String) -> String {
    let x = p[*at];
    *at += 1;
    let mut a: Vec<String> = (0..x.count).map(|_| show(p, at, thing)).collect();
    if x.kind == term::DYN { a.sort(); a.dedup() }
    let a = a.join(", ");
    match x.kind {
        term::THING if a.is_empty() => thing(x.value),
        term::THING => format!("{}<{a}>", thing(x.value)), term::PARAM => format!("#{}", x.value), 3 => format!("&{a}"), 4 => format!("&mut {a}"), 5 => format!("*const {a}"), 6 => format!("*mut {a}"),
        term::SLICE => format!("[{a}]"), term::ARRAY => format!("[{a};]"), term::TUPLE => format!("({a})"), term::NEVER => "!".into(), term::FN => format!("fn {:x}({a})", x.value), term::DYN => format!("dyn({a})"),
        term::BOUND => format!("{}<{a}>", thing(x.value)), term::BINDING => format!("{} = {a}", if x.value == NONE { "?".into() } else { thing(x.value) }), term::OPAQUE => "impl".into(), term::INFER => "_".into(), term::VALUE => x.value.to_string(),
        term::LITERAL => "literal".into(), term::MINUS => format!("-{a}"), term::CONST => "{const}".into(), term::PROJECTION => format!("{}::[{a}]", thing(x.value)), term::IMPL => format!("impl {a}"), term::VARIADIC => "...".into(), term::PATTERN => format!("{a} is {:x}", x.value), term::EQUAL => format!("equal({a})"),
        _ => "???".into(),
    }
}
/// rustc adds conditions about the size, and leaves some out.
fn is_condition(text: &str) -> bool { let t = text.split("<").next().unwrap(); !["Sized))", "MetaSized))", "PointeeSized))"].iter().any(|s| t.ends_with(&format!("marker::{s}"))) }
impl Other {
    fn text(&self, tcx: TyCtxt, t: u32) -> String {
        fn write(o: &Other, t: u32, out: &mut Vec<Part>) { let x = o.types.terms[t as usize]; out.push(Part { kind: x.kind, value: x.value, count: x.count }); for k in 0..x.count { write(o, o.types.args[(x.first + k) as usize], out) } }
        let mut parts = vec![];
        write(self, t, &mut parts);
        show(&parts, &mut 0, &|t| match self.list[t as usize] { Res::Def(_, id) if id.is_local() => if in_body_of(tcx, id) { format!("in a body: {}", tcx.item_name(id)) } else { local_path(tcx, id) }, _ => self.names[t as usize].clone() })
    }
}

/// The places of parts depend on the order of the threads.
fn same_checks(a: &Resolved, b: &Resolved) -> bool {
    let of = |r: &Resolved, c: &Checked| r.checked_parts[c.types as usize..(c.types + c.type_count) as usize].to_vec();
    let mut same = a.checked.len() == b.checked.len();
    let mut shown = 0;
    for (x, y) in a.checked.iter().zip(&b.checked) {
        if (Checked { types: 0, ..*x }) == (Checked { types: 0, ..*y }) && of(a, x) == of(b, y) { continue }
        same = false;
        shown += 1;
        if shown < 4 { println!("traits: {x:?} on the GPU, or {y:?}") }
    }
    same
}

struct Compare { cpu: bool, base: PathBuf, library: Vec<PathBuf>, result: i32 }

/// All expressions and patterns of a body, without those of closures, which have bodies of their own
struct Typed { list: Vec<(bool, rustc_hir::HirId, rustc_span::Span)> } // whether it is a pattern
impl<'v> rustc_hir::intravisit::Visitor<'v> for Typed {
    fn visit_expr(&mut self, e: &'v rustc_hir::Expr<'v>) {
        // x? is a `match` with patterns that are not in the source.
        if let rustc_hir::ExprKind::Match(value, _, rustc_hir::MatchSource::TryDesugar(_)) = e.kind {
            let from = e.span.ctxt().outer_expn_data();
            if e.span.desugaring_kind().is_some() && !from.call_site.from_expansion() { self.list.push((false, e.hir_id, e.span.with_ctxt(from.call_site.ctxt()))) }
            return self.visit_expr(value)
        }
        // (a, b) = c is { let (x, y) = c; a = x; b = y; }, where the assignments have the places of a and b.
        if let rustc_hir::ExprKind::Assign(place, ..) = e.kind && place.span == e.span { return self.visit_expr(place) }
        self.list.push((false, e.hir_id, e.span)); rustc_hir::intravisit::walk_expr(self, e)
    }
    fn visit_local(&mut self, l: &'v rustc_hir::LetStmt<'v>) {
        if let rustc_hir::LocalSource::AssignDesugar = l.source { return l.init.into_iter().for_each(|e| self.visit_expr(e)) }
        rustc_hir::intravisit::walk_local(self, l)
    }
    fn visit_pat(&mut self, p: &'v rustc_hir::Pat<'v>) { self.list.push((true, p.hir_id, p.span)); rustc_hir::intravisit::walk_pat(self, p) }
}
impl rustc_driver::Callbacks for Compare {
    fn after_expansion<'tcx>(&mut self, _: &rustc_interface::interface::Compiler, tcx: TyCtxt<'tcx>) -> rustc_driver::Compilation {
        self.result = self.compare(tcx);
        rustc_driver::Compilation::Stop
    }
}

/// Everything about a name, as text: module, name, space, and what it is. Then who can see it.
type Listed = BTreeMap<(String, String, usize, String), String>;

impl Compare {
    /// Parses the expanded crate: its words, items and syntax tree
    fn parse(&self, world: &World, from: usize) -> (Vec<Word>, Vec<Item>, Syntax) {
        let (_, words) = world.words.split_at(from);
        // As if there was nothing before the crate
        let words: Vec<Word> = words.iter().map(|w| Word { partner: if w.partner == NONE { NONE } else { w.partner - from as u32 }, ..*w }).collect();
        let time = std::time::Instant::now();
        let items: Vec<Item> = items_of(&words);
        let syntax = syntax_cpu(&world.text, &words, &items);
        let on_cpu = time.elapsed();
        if !self.cpu {
            let g = GpuLexer::new(Tables::new()).unwrap_or_else(|e| fail(e));
            let run = || g.parse_words(&world.text, &words).unwrap_or_else(|e| fail(e));
            run();
            let time = std::time::Instant::now();
            let gpu = run();
            println!("Syntax: CPU {:.1} ms, GPU {:.1} ms", on_cpu.as_secs_f64() * 1e3, time.elapsed().as_secs_f64() * 1e3);
            if gpu.0 != items || gpu.1 != syntax { fail("DIFFERENT syntax on the GPU") }
        }
        (words, items, syntax)
    }
    /// Compares the syntax tree of the expanded crate, and what its paths stand for, with rustc's. Returns how many items differ.
    fn syntax(&self, theirs: Vec<Branch>, world: &World, (words, items, syntax): &(Vec<Word>, Vec<Item>, Syntax), means: &dyn Fn(u32) -> String) -> usize {
        let mut left = 0;
        for (w, _) in syntax.bad.iter().enumerate().filter(|b| *b.1 != 0) { left += 1; println!("no syntax: {}", concat(&world.text, &words[w..(w + 60).min(words.len())])); }
        let mut count: HashMap<String, (i32, Vec<u32>)> = HashMap::new();
        let mut nodes = 0;
        let (mut only_ours, mut only_theirs) = (vec![], vec![]);
        for (b, w) in branches(&world.text, words, syntax, items, means) { nodes += b.size(); let c = count.entry(b.to_string()).or_default(); c.0 += 1; c.1.push(w); only_ours.push((b, w)); }
        for b in theirs { match count.get_mut(&b.to_string()) { Some(c) if c.0 > 0 => c.0 -= 1, _ => only_theirs.push(b) } }
        only_ours.retain(|b| { let c = count.get_mut(&b.0.to_string()).unwrap(); c.0 -= 1; c.0 >= 0 });
        for (i, (b, w)) in only_ours.iter().enumerate() {
            let close = only_theirs.get(i).map_or("nothing".into(), |t| b.difference(t));
            println!("different syntax: {} IN {}", close.chars().take(400).collect::<String>(), concat(&world.text, &words[*w as usize..(*w as usize + 60).min(words.len())]));
        }
        println!("{nodes} nodes in {} items, {left} groups without syntax: {} items only by rustc, {} only here", items.len(), only_theirs.len(), only_ours.len());
        left + only_ours.len().max(only_theirs.len())
    }
    /// Compares which types in signatures have which traits, and what their associated types are. Returns how many answers differ.
    fn traits(&self, tcx: TyCtxt, other: &mut Other, r: &Resolved, text: &dyn Fn(&[Part]) -> String, label: &dyn Fn(u32) -> String) -> usize {
        let asked = questions(tcx);
        // Impls that proc macros made are not known here.
        let mut unknown: std::collections::HashSet<DefId> = Default::default();
        for id in tcx.trait_impls_in_crate(LOCAL_CRATE) {
            let e = tcx.def_span(*id).ctxt().outer_expn_data();
            if matches!(e.kind, rustc_span::ExpnKind::Macro(rustc_span::MacroKind::Attr | rustc_span::MacroKind::Derive, _)) && e.macro_def_id.is_none_or(|m| tcx.crate_name(m.krate).as_str() != "core") { unknown.insert(tcx.impl_trait_ref(*id).skip_binder().def_id); }
        }
        let name = |q: usize| match asked[q].1 { None => tcx.item_name(asked[q].0).to_string(), Some(a) => format!("{}::{}", tcx.item_name(asked[q].0), tcx.item_name(a)) };
        let mut here: BTreeMap<String, i32> = BTreeMap::new();
        let (mut types, mut yes, mut unsure, mut limits, mut not_done) = (0, 0, 0, 0, 0);
        // Types and questions without an answer here
        let mut open: BTreeMap<String, i32> = BTreeMap::new();
        for c in &r.checked {
            let mut p = &r.checked_parts[c.types as usize..(c.types + c.type_count) as usize];
            let l = format!("{}.{}", label(c.node), c.part);
            if c.flags != 2 { not_done += 1; *open.entry(l).or_default() += 1; continue }
            let mut take = || { let mut left = 1; let mut k = 0; while left > 0 { left += p[k].count; left -= 1; k += 1 } let t = text(&p[..k]); p = &p[k..]; t };
            let t = take();
            if t.contains("{const}") || t.contains("literal") { not_done += 1; *open.entry(l).or_default() += 1; continue } // rustc evaluates it
            types += 1;
            *here.entry(format!("{l}: {t}")).or_default() += 1;
            for q in 0..asked.len() {
                match c.bits[q / 16] >> (2 * (q % 16)) & 3 {
                    0 => (),
                    2 => { yes += 1; let what = if asked[q].1.is_some() { format!(" = {}", take()) } else { String::new() }; *here.entry(format!("{l}: {t}: {}{what}", name(q))).or_default() += 1 }
                    v => { unsure += 1; if v == 3 { limits += 1 } *open.entry(format!("{l}: {t}: {}", name(q))).or_default() += 1 }
                }
            }
        }
        let mut only_rustc = vec![];
        for id in tcx.iter_local_def_id() {
            let id = id.to_def_id();
            let mut up = Some(id);
            let mut derived = false;
            while let Some(p) = up { derived |= matches!(tcx.def_span(p).ctxt().outer_expn_data().kind, rustc_span::ExpnKind::Macro(rustc_span::MacroKind::Attr | rustc_span::MacroKind::Derive, _) | rustc_span::ExpnKind::AstPass(_)); up = tcx.opt_parent(p) }
            if derived { continue }
            let mut of = id;
            let list: Vec<Ty> = match tcx.def_kind(id) {
                DefKind::Fn | DefKind::AssocFn => tcx.instantiate_bound_regions_with_erased(tcx.fn_sig(id).skip_binder()).inputs_and_output.to_vec(),
                DefKind::Static { nested: true, .. } => continue,
                DefKind::Const { .. } | DefKind::AssocConst { .. } | DefKind::Static { .. } | DefKind::Impl { .. } => vec![tcx.type_of(id).skip_binder()],
                DefKind::Field => { of = tcx.parent(id); if tcx.def_kind(of) == DefKind::Variant { of = tcx.parent(of) } vec![tcx.type_of(id).skip_binder()] }
                _ => continue,
            };
            let l = match tcx.def_kind(id) { DefKind::Field => "field".into(), DefKind::Impl { .. } => "impl".into(), _ => tcx.item_name(id).to_string() };
            let env = ty::TypingEnv::non_body_analysis(tcx, of);
            for (k, t) in list.into_iter().enumerate() {
                let l = format!("{l}.{k}");
                let Ok(t) = tcx.try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(t)) else { only_rustc.push(format!("{l}: cannot be normalized")); continue };
                let mut say = |s: String, key: &str| match here.get_mut(&s) {
                    Some(c) if *c > 0 => { *c -= 1; true }
                    _ => { if let Some(c) = open.get_mut(key) { *c -= 1; if *c == 0 { open.remove(key); } } else { only_rustc.push(s) } false }
                };
                let x = other.ty(tcx, of, t);
                let shown = format!("{l}: {}", other.text(tcx, x));
                if !say(shown.clone(), &l) { continue }
                let (infcx, param_env) = tcx.infer_ctxt().build_with_typing_env(env);
                for (q, (of_trait, assoc)) in asked.iter().enumerate() {
                    let args: Vec<ty::GenericArg> = (0..tcx.generics_of(*of_trait).count()).map(|_| t.into()).collect();
                    let key = format!("{shown}: {}", name(q));
                    if !infcx.type_implements_trait(*of_trait, args.clone(), param_env).must_apply_modulo_regions() { continue }
                    if unknown.contains(of_trait) { continue }
                    let what = match assoc {
                        None => String::new(),
                        Some(a) => match tcx.try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(Ty::new_projection(tcx, ty::IsRigid::No, *a, args))) { Ok(t) => { let t = other.ty(tcx, of, t); format!(" = {}", other.text(tcx, t)) } Err(_) => " = ?".into() },
                    };
                    say(format!("{key}{what}"), &key);
                }
            }
        }
        if std::env::var_os("OPEN").is_some() { for (t, c) in open.iter().filter(|o| *o.1 > 0) { println!("left open ({c}): {t}") } }
        let only_here: Vec<String> = here.into_iter().flat_map(|(t, c)| std::iter::repeat_n(t, c.max(0) as usize)).collect();
        for t in &only_rustc { println!("trait only by rustc: {t}") }
        for t in &only_here { println!("trait only here: {t}") }
        println!("{types} types with {yes} traits, {not_done} types and {unsure} answers left open, {limits} of them because of limits: {} only by rustc, {} only here", only_rustc.len(), only_here.len());
        only_rustc.len().max(only_here.len())
    }
    /// Compares the types of all expressions and patterns in bodies, by their place in the source. place: the kind, and where a node starts and ends
    fn bodies(&self, tcx: TyCtxt, other: &mut Other, world: &World, r: &Resolved, place: &dyn Fn(u32) -> (u32, u32, u32), text: &dyn Fn(&[Part]) -> String) -> usize {
        if r.typed.is_empty() { return 0 }
        // Where the text of each file is
        let mut files: HashMap<&[u8], u32> = HashMap::new();
        for (k, s) in world.text.starts.iter().enumerate() {
            let end = world.text.starts.get(k + 1).map_or(world.text.bytes.len(), |e| *e as usize);
            files.insert(&world.text.bytes[*s as usize..end - 1], *s);
        }
        let source = tcx.sess.source_map();
        let mut theirs: BTreeMap<(bool, u32, u32), Vec<(Option<String>, LocalDefId)>> = BTreeMap::new();
        let (mut all_bodies, mut incomplete) = (std::collections::HashSet::new(), std::collections::HashSet::new());
        for owner in tcx.hir_body_owners() {
            let root = tcx.typeck_root_def_id_local(owner);
            if matches!(tcx.def_kind(owner), DefKind::AnonConst) { continue }
            let results = tcx.typeck(owner);
            let mut all = Typed { list: vec![] };
            rustc_hir::intravisit::Visitor::visit_body(&mut all, tcx.hir_body_owned_by(owner));
            for (pattern, id, span) in all.list {
                if span.from_expansion() || span.is_dummy() { continue }
                let Some(t) = results.node_type_opt(id) else { continue };
                let file = source.lookup_source_file(span.lo());
                let Some(start) = file.src.as_ref().and_then(|s| files.get(s.as_bytes())) else { continue };
                // A literal for $n:tt has the place of $n in the macro.
                if source.span_to_snippet(span).is_ok_and(|s| s.starts_with('$')) { continue }
                let at = |p: rustc_span::BytePos| start + (p - file.start_pos).0;
                let special = t.walk().any(|a| matches!(a.kind(), ty::GenericArgKind::Type(t) if matches!(t.kind(), ty::FnDef(..) | ty::Closure(..) | ty::Coroutine(..) | ty::CoroutineClosure(..) | ty::CoroutineWitness(..)) || t.ty_adt_def().is_some_and(|d| Some(d.did()) == tcx.lang_items().resume_ty())));
                let text = (!special).then(|| { let t = other.ty(tcx, root.to_def_id(), tcx.erase_and_anonymize_regions(t)); other.text(tcx, t) });
                theirs.entry((pattern, at(span.lo()), at(span.hi()))).or_default().push((text, root));
                all_bodies.insert(root);
            }
        }
        let (mut same, mut open, mut different, mut special, mut left) = (0, 0, 0, 0, 0);
        let mut kinds: BTreeMap<u32, [u32; 2]> = BTreeMap::new();
        let mut why = BTreeMap::new();
        let mut ours: HashMap<(bool, u32, u32), Vec<(u32, String)>> = HashMap::new();
        for c in &r.typed {
            let (kind, from, to) = place(c.node);
            if c.part > 0 { left += 1; *why.entry(c.part).or_insert(0u32) += 1 }
            let parts = &r.typed_parts[c.types as usize..(c.types + c.type_count) as usize];
            // Not known, or constants that are not evaluated
            let known = !parts.is_empty() && !parts.iter().any(|p| matches!(p.kind, 0 | 18 | 20 | 28..));
            ours.entry(((70..90).contains(&kind) || kind == 93, from, to)).or_default().push((kind, if known { text(parts) } else { String::new() }));
        }
        for (key, list) in &theirs {
            for (t, body) in list {
                let Some(t) = t else { special += 1; continue };
                let mine = ours.get(key);
                let kind = mine.and_then(|m| m.first()).map_or(0, |m| m.0);
                let k = kinds.entry(kind).or_default();
                k[0] += 1;
                match mine {
                    Some(m) if m.iter().any(|m| m.1 == *t) => { same += 1; k[1] += 1 }
                    Some(m) if m.iter().all(|m| !m.1.is_empty()) => {
                        different += 1;
                        let words = String::from_utf8_lossy(&world.text.bytes[key.1 as usize..key.2 as usize]).split_whitespace().collect::<Vec<_>>().join(" ");
                        let (k, s) = world.text.starts.iter().enumerate().take_while(|s| *s.1 <= key.1).last().unwrap();
                        let line = world.text.bytes[*s as usize..key.1 as usize].iter().filter(|b| **b == b'\n').count() + 1;
                        println!("type of {} (file {k}, line {line}): {}, or {t} by rustc", words.chars().take(90).collect::<String>(), m[0].1);
                        if std::env::var_os("LINES").is_some() {
                            let text = &world.text.bytes[..key.1 as usize];
                            let mut a = text.len();
                            for _ in 0..4 { a = text[..a].iter().rposition(|b| *b == b'\n').unwrap_or(0) }
                            println!("  | {}", String::from_utf8_lossy(&world.text.bytes[a..(key.2 as usize + 60).min(world.text.bytes.len())]).replace('\n', "\n  | "));
                        }
                    }
                    _ => {
                        open += 1;
                        incomplete.insert(*body);
                        if std::env::var_os("OPEN").is_some() { println!("open: {kind} {} ({t})", String::from_utf8_lossy(&world.text.bytes[key.1 as usize..key.2 as usize]).chars().take(90).collect::<String>()) }
                    }
                }
            }
        }
        if std::env::var_os("KINDS").is_some() { for (k, [all, good]) in kinds { println!("kind {k}: {good} of {all}") }; for (line, n) in why { println!("given up at line {line} of infer.h: {n}") } }
        println!("{same} of {} types of expressions and patterns found, {open} left open, {different} different; {special} are of closures or functions, and {left} of all, also from macros, in bodies that were given up", same + open + different);
        let allowed = std::env::var("OPEN").ok().and_then(|m| m.parse().ok()).unwrap_or(usize::MAX);
        if open > allowed { println!("DIFFERENT: only {allowed} types can be left open") }
        println!("{} of {} bodies have all types", all_bodies.len() - incomplete.len(), all_bodies.len());
        different + usize::from(open > allowed)
    }
    fn compare(&self, tcx: TyCtxt) -> i32 {
        // What rustc found
        let local = |id: DefId| local_path(tcx, id);
        let (mut theirs, mut unclear): (Listed, BTreeSet<(String, String)>) = Default::default();
        let resolutions = tcx.resolutions(());
        let text_of = |res: Res<!>| match res.opt_def_id() {
            Some(id) if id.is_local() => local(id),
            _ => format!("{res:?}"),
        };
        // Names of things inside of bodies, where the path does not tell which one it is
        let in_body = |id: DefId| in_body_of(tcx, id);
        let owner = |id: DefId| match tcx.def_kind(id) { DefKind::Impl { .. } => "impl".into(), _ => tcx.opt_item_name(id).map_or("?".into(), |n| n.to_string()) };
        // Other queries remove the tree.
        let (tree, no_std) = {
            let (resolver, krate) = (tcx.resolver_for_lowering().0.borrow(), tcx.resolver_for_lowering().1.borrow());
            let labels: rustc_data_structures::unord::UnordMap<_, _> = resolver.owners.items().flat_map(|(_, o)| o.label_res_map.items().map(|(a, b)| (*a, *b))).collect();
            let lifetimes: rustc_data_structures::unord::UnordMap<_, _> = resolver.owners.items().flat_map(|(_, o)| o.lifetimes_res_map.items().map(|(a, b)| (*a, *b))).collect();
            let params: rustc_data_structures::unord::UnordMap<_, _> = resolver.owners.items().flat_map(|(_, o)| o.node_id_to_def_id.items().map(|(a, b)| (b.to_def_id(), *a))).collect();
            // The item that has a parameter
            let around = |id| {
                let mut of = tcx.parent(id);
                while matches!(tcx.def_kind(of), DefKind::Closure | DefKind::AnonConst | DefKind::OpaqueTy | DefKind::Field | DefKind::Variant) { of = tcx.parent(of) }
                owner(of)
            };
            let param_name = |id, numbers: &HashMap<_, String>| params.get(&id).and_then(|p| numbers.get(p)).cloned().unwrap_or("?".into());
            let means = |id, numbers: &HashMap<_, String>| {
                if let Some(to) = labels.get(&id) { return format!("={}", numbers.get(to).map_or("?", |s| s)) }
                match lifetimes.get(&id) {
                    Some(rustc_middle::middle::resolve::LifetimeRes::Static) => return "=static+0".into(),
                    Some(rustc_middle::middle::resolve::LifetimeRes::Param { param, .. }) => {
                        return format!("={} of {}+0", param_name(param.to_def_id(), numbers), around(param.to_def_id()))
                    }
                    _ => {}
                }
                let Some(r) = resolver.partial_res_map.get(&id) else { return String::new() };
                let what = match r.base_res() {
                    Res::Local(id) => numbers.get(&id).cloned().unwrap_or("self".into()),
                    Res::Def(DefKind::TyParam | DefKind::ConstParam, id) => format!("{} of {}", param_name(id, numbers), around(id)),
                    Res::SelfTyParam { trait_ } => format!("Self of {}", owner(trait_)),
                    Res::SelfTyAlias { alias_to, .. } => format!("Self of {}", owner(alias_to)),
                    Res::SelfCtor(of) => format!("constructor of {}", owner(of)),
                    Res::Def(DefKind::Ctor(..), id) if id.is_local() && in_body(id) => format!("in a body: {}()", tcx.item_name(tcx.parent(id))),
                    Res::Def(DefKind::Mod, id) if id == CRATE_DEF_ID.to_def_id() && r.unresolved_segments() > 0 => "type".into(),
                    Res::Def(_, id) if id.is_local() && in_body(id) => format!("in a body: {}", tcx.item_name(id)),
                    Res::Def(kind, id) => text_of(Res::Def(kind, id)),
                    Res::PrimTy(p) => text_of(Res::PrimTy(p)),
                    other => format!("{other:?}"),
                };
                format!("={what}+{}", r.unresolved_segments())
            };
            (branches_rustc(&krate, &means), krate.attrs.iter().any(|a| a.has_name(rustc_span::sym::no_std)))
        };
        // With errors, rustc can stop here. Only what follows is needed to find them.
        let only_errors = std::env::var_os("CHECK").is_some();
        if !only_errors { for m in tcx.iter_local_def_id() {
            // Not those inside of functions
            let mut around = m;
            while let Some(p) = tcx.opt_local_parent(around) { around = p; if tcx.def_kind(p) != DefKind::Mod { break } }
            if around.to_def_id() != CRATE_DEF_ID.to_def_id() { continue }
            for c in resolutions.module_children.get(&m).into_iter().flatten() {
                let Some(s) = space(&c.res).filter(|_| c.ident.as_str() != "_") else { continue };
                let vis = match c.vis { Visibility::Public => "pub".into(), Visibility::Restricted(m) => local(m.to_def_id()) };
                theirs.insert((local(m.to_def_id()), c.ident.name.to_string(), s, text_of(c.res)), vis);
            }
            for c in resolutions.ambig_module_children.get(&m).into_iter().flatten() { unclear.insert((local(m.to_def_id()), c.main.ident.name.to_string())); }
        } }

        // The same here
        let crates = Compiled::read(self.base.parent().unwrap());
        let (name, mut needed) = (self.base.file_name().unwrap().to_string_lossy(), vec![]);
        let source = crates.source(&name);
        let mut world = World::new(&self.library, self.cpu, &source.set);
        crates.needs(&name, &mut needed);
        for n in &needed { world.depend(&crates.source(n)) }
        // Only members with these names can be used.
        let mut wanted = std::collections::HashSet::new();
        let mut names = |t: &[u8]| for n in t.split(|b| !(b.is_ascii_alphanumeric() || *b == b'_' || *b >= 128)) { if let Ok(n) = std::str::from_utf8(n) { wanted.insert(name_hash(n)); } };
        names(&world.text.bytes);
        for f in tcx.sess.source_map().files().iter() { if let Some(s) = &f.src { names(s.as_bytes()) } }
        let mut other = other_crates(tcx, &world.files, source.edition, no_std, wanted);
        let known = world.macros();
        for (thing, c, name) in &other.macros { if let Some(w) = known.get(&(*c, name.clone())) { other.all.macro_word[*thing as usize] = *w } }
        world.foreign = Some(other.all.clone());
        let (from, counts) = world.expand(&source, |_, _| ());
        let parsed = self.parse(&world, from);
        // What comes next needs the whole tree.
        let bad: Vec<usize> = (0..parsed.2.bad.len()).filter(|w| parsed.2.bad[*w] != 0).collect();
        for w in &bad { println!("no syntax: {}", concat(&world.text, &parsed.0[*w..(*w + 60).min(parsed.0.len())])) }
        if !bad.is_empty() { println!("left to rustc"); return 1 }
        let starts: BTreeSet<u32> = parsed.2.nodes.iter().filter(|n| n.kind == 97).map(|n| n.start + from as u32).collect();
        let bodies = Bodies { syntax: &parsed.2, marks: &world.marks, types: Some(&other.types) };
        let word = |w: u32| { let w = world.words[w as usize]; std::str::from_utf8(&world.text.bytes[w.start as usize..w.end as usize]).unwrap().trim_start_matches("r#").to_string() };
        let mut asked: Vec<(u32, String)> = vec![];
        let resolved = resolve_cpu(&world.text, &world.words, from, &world.crates, &other.all, Some(&bodies), &mut |r| {
            // Every name that a module could have: its own, and those of the modules that it has glob imports of
            let root = other.all.scopes.len();
            let mut own: Vec<BTreeSet<u64>> = vec![BTreeSet::new(); r.scopes.len()];
            for e in r.entries.iter().filter(|e| e.kind != 2) { own[e.module as usize].insert(e.name); }
            let mut spelled: HashMap<u64, String> = HashMap::new();
            for w in &world.words[from..] { let t = std::str::from_utf8(&world.text.bytes[w.start as usize..w.end as usize]).unwrap_or(""); spelled.entry(name_hash(t)).or_insert_with(|| t.trim_start_matches("r#").into()); }
            for (_, name, _, _) in theirs.keys() { spelled.entry(name_hash(name)).or_insert_with(|| name.clone()); }
            loop {
                let mut more = false;
                for (e, m) in r.entries.iter().zip(&r.meanings).filter(|(e, m)| e.kind == 2 && m.res[0] != NONE) {
                    let to = r.module_of(m.res[0], &other.all);
                    if to == NONE || to == e.module { continue }
                    let new: Vec<u64> = own[to as usize].difference(&own[e.module as usize]).copied().collect();
                    more |= !new.is_empty();
                    own[e.module as usize].extend(new);
                }
                if !more { break }
            }
            // Not those in blocks
            let mut in_block = vec![false; r.scopes.len()];
            for m in root + 1..r.scopes.len() { in_block[m] = r.scopes[m].thing == NONE || in_block[r.scopes[m].parent as usize] }
            for m in (root..r.scopes.len()).filter(|m| !in_block[*m]) { for n in own[m].iter().filter(|n| **n != name_hash("_")) { asked.push((m as u32, spelled.get(n).cloned().unwrap_or_else(|| "?".into()))) } }
            asked.iter().map(|(m, n)| Query { name: name_hash(n), module: *m, pad: 0 }).collect()
        });
        let Some(mut r) = resolved else { println!("left to rustc"); return 1 };
        let errors = |r: &Resolved| {
            let mut all: Vec<(u32, u32, usize, usize)> = r.found.iter().map(|e| {
                let byte = world.words[if e.flags != 0 { e.node as usize } else { parsed.2.nodes[e.node as usize].start as usize + from }].start;
                let (file, start) = world.text.starts.iter().enumerate().take_while(|s| *s.1 <= byte).last().unwrap();
                (e.node, e.part, file, world.text.bytes[*start as usize..byte as usize].iter().filter(|b| **b == b'\n').count() + 1)
            }).collect();
            all.sort();
            all
        };
        if !self.cpu && std::env::var_os("CHECK").is_some() {
            let g = GpuNames::new().unwrap_or_else(|e| fail(e));
            let Some(g) = g.resolve(&world.text, &world.words, from, &world.crates, &other.all, Some(&bodies), &[]).unwrap_or_else(|e| fail(e)) else { fail("left to rustc on the GPU") };
            if errors(&g) != errors(&r) { println!("other errors on the GPU: {:?}", errors(&g)); return 2 }
        }
        let found_errors = errors(&r);
        for (_, code, file, line) in &found_errors { println!("error[E{code:04}] in file {file}, line {line}") }
        if std::env::var_os("CHECK").is_some() { return !found_errors.is_empty() as i32 }
        // Those in bodies are found without the parser.
        let mut syntax = 0;
        let found: BTreeSet<u32> = r.items.iter().filter(|i| !matches!(i.kind, 0 | 1 | 19 | 20)).map(|i| i.start).collect();
        for w in found.symmetric_difference(&starts) { syntax += 1; println!("item only {}: {}", if found.contains(w) { "without the parser" } else { "from the parser" }, concat(&world.text, &world.words[*w as usize..(*w as usize + 20).min(world.words.len())])) }
        if !self.cpu {
            let queries: Vec<Query> = asked.iter().map(|(m, n)| Query { name: name_hash(n), module: *m, pad: 0 }).collect();
            let g = GpuNames::new().unwrap_or_else(|e| fail(e));
            let run = || g.resolve(&world.text, &world.words, from, &world.crates, &other.all, Some(&bodies), &queries).unwrap_or_else(|e| fail(e));
            let gpu = run();
            let time = std::time::Instant::now();
            resolve_cpu(&world.text, &world.words, from, &world.crates, &other.all, Some(&bodies), &mut |_| vec![]);
            let on_cpu = time.elapsed();
            let time = std::time::Instant::now();
            g.resolve(&world.text, &world.words, from, &world.crates, &other.all, Some(&bodies), &[]).unwrap_or_else(|e| fail(e));
            println!("Names: CPU {:.1} ms, GPU {:.1} ms", on_cpu.as_secs_f64() * 1e3, time.elapsed().as_secs_f64() * 1e3);
            let Some(mut g) = gpu else { fail("left to rustc on the GPU") };
            // The types of each node, in any order
            let by_node = |r: &Resolved| {
                let mut all: Vec<(u32, bool, Vec<Part>)> = r.typed.iter().map(|c| (c.node, c.part > 0, r.typed_parts[c.types as usize..(c.types + c.type_count) as usize].to_vec())).collect();
                all.sort_by_key(|a| a.0);
                all
            };
            let (here, there) = (by_node(&g), by_node(&r));
            let other_types = here.iter().zip(&there).filter(|(a, b)| a != b).count() + here.len().abs_diff(there.len());
            println!("{} types in bodies on the GPU, {other_types} of them not as on the CPU", here.len());
            (r.typed, r.typed_parts) = (std::mem::take(&mut g.typed), std::mem::take(&mut g.typed_parts));
            if let Some(k) = (0..g.signature_at.len().min(r.signature_at.len()).saturating_sub(1)).find(|k| {
                let of = |r: &Resolved| r.signatures[r.signature_at[*k] as usize..r.signature_at[*k + 1] as usize].to_vec();
                of(&g) != of(&r)
            }) {
                let n = parsed.2.nodes[k];
                let of = |r: &Resolved| r.signatures[r.signature_at[k] as usize..r.signature_at[k + 1] as usize].to_vec();
                println!("signature of {}: {:?} on the GPU, or {:?}", concat(&world.text, &parsed.0[n.start as usize..(n.end as usize).min(n.start as usize + 60)]), of(&g), of(&r));
            }
            for (what, same) in [("items", g.items == r.items), ("modules", g.scopes == r.scopes && g.item_scope == r.item_scope && g.own_scope == r.own_scope), ("entries", g.entries == r.entries),
                ("types in bodies", other_types == 0), ("errors", errors(&g) == found_errors), ("imports", g.meanings == r.meanings), ("names", g.answers == r.answers), ("macros", g.rules == r.rules), ("variables", g.bindings == r.bindings), ("paths", g.bodies == r.bodies), ("signatures", g.signatures == r.signatures && g.signature_at == r.signature_at), ("traits", same_checks(&g, &r)), ("rounds", g.rounds == r.rounds)] { if !same { fail(format!("DIFFERENT {what} on the GPU")) } }
        }
        let mut path = vec![String::from("?"); r.scopes.len()];
        path[other.all.scopes.len()] = "crate".into();
        let things = other.names.len() as u32;
        let mut called: HashMap<u32, String> = HashMap::new();
        for (i, item) in r.items.iter().enumerate() {
            if item.kind == 20 { // a block, as its function
                let f = r.items[..i].iter().rposition(|f| f.kind == 7 && f.last >= item.last);
                let around = path[r.item_scope[i] as usize].clone();
                path[r.own_scope[i] as usize] = f.filter(|f| r.item_scope[*f] == r.item_scope[i]).map_or(around.clone(), |f| format!("{around}::{}", word(r.items[f].name)));
            }
            if r.item_scope[i] == NONE || item.name == NONE { continue }
            let p = format!("{}::{}", path[r.item_scope[i] as usize], word(item.name));
            if r.own_scope[i] != NONE { path[r.own_scope[i] as usize] = p.clone() }
            called.insert(things + 2 * item.name, p);
        }
        for e in &r.entries[other.all.entries.len()..] {
            if e.kind != 0 { continue }
            for w in e.what.into_iter().filter(|w| *w != NONE) {
                let w = (w - things) / 2;
                called.entry(things + 2 * w).or_insert_with(|| format!("{}::{}", path[e.module as usize], word(w)));
            }
        }
        let names = other.names.clone();
        let what = |t: u32| if t < things { names[t as usize].clone() } else if (t - things) % 2 == 1 { format!("{}::{{constructor#0}}", called.get(&(t - 1)).map_or("?", |s| s)) } else { called.get(&t).cloned().unwrap_or_else(|| format!("? {}", word((t - things) / 2))) };
        // What the paths of nodes stand for
        let root = other.all.scopes.len();
        let mut in_block = vec![false; r.scopes.len()];
        for m in root + 1..r.scopes.len() { in_block[m] = r.scopes[m].thing == NONE || in_block[r.scopes[m].parent as usize] }
        let in_body: BTreeSet<u32> = r.entries[other.all.entries.len()..].iter().filter(|e| e.kind == 0 && in_block[e.module as usize]).flat_map(|e| e.what).collect();
        let nodes = &parsed.2.nodes;
        let item_name = |i: &Item| if i.kind == 16 { "impl".into() } else { word(i.name) };
        let item_of: HashMap<u32, &Item> = r.items.iter().filter(|i| i.kind != 20).map(|i| (i.start, i)).collect();
        let owner_of: HashMap<u32, u32> = r.bindings.iter().filter(|b| b.kind != 0 && b.item != NONE).map(|b| (b.word, b.item)).collect();
        // Variables and labels are counted in each item with a tree of its own.
        let mut numbers: HashMap<u32, String> = HashMap::new();
        let tops: BTreeSet<u32> = parsed.1.iter().map(|i| i.start).collect();
        // Whether a parameter is in a `where`: nothing between them can have braces.
        let in_where = |w: u32| {
            let mut k = w as usize + from;
            while k > from {
                k -= 1;
                let x = world.words[k];
                if x.partner < k as u32 { k = x.partner as usize; if world.words[k].code == '{' as u32 { return false } continue }
                if x.code == '{' as u32 || x.code == ';' as u32 { return false }
                if token_text(&world.text, &x) == "where" { return true }
            }
            false
        };
        // Kind of number, place, the word that it is known by, and for labels the node
        let mut names: Vec<(usize, u32, u32, u32)> = nodes.iter().enumerate().filter_map(|(j, n)| match n.kind {
            71 => { let mut w = n.start; while matches!(&word(w + from as u32)[..], "mut" | "ref") { w += 1 } Some((0, w, w + from as u32, 0)) }
            12 | 13 | 14 | 17 if word(n.start + from as u32).starts_with('\'') => Some((0, n.start, n.start + from as u32, j as u32 + 1)),
            96 => Some((if in_where(n.start) { 2 } else { 1 }, n.start, n.start + from as u32, 0)),
            _ => None,
        }).collect();
        names.sort();
        let mut label: HashMap<u32, u32> = HashMap::new();
        let (mut top, mut k) = (None, 0);
        for (kind, at, w, node) in names {
            let t = Some((kind, tops.range(..=at).next_back()));
            if t != top { top = t; k = 0 }
            k += 1;
            numbers.insert(w, format!("{}#{}{k}", word(w), ["", "p", "w"][kind]));
            if node > 0 { label.insert(node - 1, w); }
        }
        let means = |j: u32| {
            let a = r.bodies[j as usize];
            let what_is = match a.kind {
                0 => return String::new(),
                1 if in_body.contains(&a.value) => format!("in a body: {}{}", word((a.value - things) / 2), if (a.value - things) % 2 == 1 { "()" } else { "" }),
                1 => what(a.value),
                2 => numbers.get(&a.value).cloned().unwrap_or("self".into()),
                3 => format!("{} of {}", numbers[&a.value], owner_of.get(&a.value).map_or("?".into(), |o| item_name(item_of[&(nodes[*o as usize].start + from as u32)]))),
                4 => format!("Self of {}", item_name(&r.items[a.value as usize])),
                5 => format!("constructor of {}", item_name(&r.items[a.value as usize])),
                6 => "type".into(),
                8 => "static".into(),
                _ => return format!("={}", numbers[&label[&a.value]]),
            };
            format!("={what_is}+{}", a.rest)
        };
        syntax += self.syntax(tree, &world, &parsed, &means);
        println!("{} paths", r.bodies.iter().filter(|a| a.kind != 0).count());
        // The types in signatures, as text
        let called_here = |t: u32| if in_body.contains(&t) { format!("in a body: {}", word((t - things) / 2)) } else { what(t) };
        let mut signatures: BTreeMap<String, i32> = BTreeMap::new();
        let (mut count, mut conditions, mut conditions_bad) = (0, 0, 0);
        // The item that the bound at node j is a condition of. Not for those in `dyn`, and the trait of an impl
        let mut parents = vec![NONE; nodes.len()];
        for (j, n) in nodes.iter().enumerate() {
            let g = &parsed.2.groups;
            let (lo, mut c) = if n.kind == 100 { (g[n.first as usize], g.get(n.first as usize + 1).copied().unwrap_or(nodes.len() as u32)) } else { (n.first, j as u32) };
            while c > lo { let x = &nodes[c as usize - 1]; parents[c as usize - 1] = j as u32; c = if x.kind == 100 { c - 1 } else { x.first } }
        }
        let owner = |j: u32| {
            let (mut c, mut p, mut direct) = (j, parents[j as usize], true);
            while p != NONE {
                match nodes[p as usize].kind {
                    58 if direct => return None,
                    97 => {
                        let i = item_of[&(nodes[p as usize].start + from as u32)];
                        let end = nodes[c as usize];
                        // The word after it
                        let after = if end.kind == 100 { parsed.0[end.start as usize].partner + 1 } else { end.end };
                        if i.kind == 16 && parsed.0[after as usize].code < 33 { return Some(i) }
                        return if i.kind == 16 && token_text(&world.text, &parsed.0[after as usize]) == "for" { None } else { Some(i) };
                    }
                    k => { direct &= k == 100; c = p; p = parents[p as usize] }
                }
            }
            None
        };
        for (j, n) in nodes.iter().enumerate() {
            let (a, b) = (r.signature_at[j] as usize, r.signature_at[j + 1] as usize);
            if a == b { continue }
            if n.kind < 90 { continue } // types in bodies, and those in front of names there
            if n.kind == 101 {
                let all = &r.signatures[a..b];
                let i = r.bodies.len().min(j);
                let Some(mut o) = owner(i as u32) else { continue };
                // rustc moves some conditions of a trait to its associated types.
                if o.kind == 10 && let Some(t) = r.items.iter().rfind(|t| t.start < o.start && t.last > o.last && t.kind != 19) && t.kind == 14 { o = t }
                if all[0].value & 1 == 1 || all[0].count == 0 { conditions_bad += (all[0].count == 0) as usize; continue } // ?Sized
                let mut at = 1;
                for _ in 0..all[0].count { let text = show(all, &mut at, &called_here); if is_condition(&text) { conditions += 1; *signatures.entry(format!("{} where {text}", item_name(o))).or_default() += 1 } }
                continue
            }
            let label = if n.kind == 94 { "field".to_string() } else {
                let i = item_of[&(n.start + from as u32)];
                // Not for modules, macros, traits and others
                if !matches!(i.kind, 4 | 5 | 7 | 10 | 16) { continue }
                if (r.signatures[a].kind, r.signatures[a].value) == (term::NONE, 2) { continue }
                item_name(i)
            };
            count += 1;
            *signatures.entry(format!("{label}: {}", show(&r.signatures[a..b], &mut 0, &called_here))).or_default() += 1;
        }
        let parts = r.signatures.len();
        let (mut only_rustc, mut found) = (vec![], vec![]);
        for id in tcx.iter_local_def_id() {
            let id = id.to_def_id();
            // Not what derive macros and the like made
            let mut up = Some(id);
            let mut derived = false;
            while let Some(p) = up { derived |= matches!(tcx.def_span(p).ctxt().outer_expn_data().kind, rustc_span::ExpnKind::Macro(rustc_span::MacroKind::Attr | rustc_span::MacroKind::Derive, _) | rustc_span::ExpnKind::AstPass(_)); up = tcx.opt_parent(p) }
            if derived { continue }
            // Conditions. Those of `impl Trait` belong to the item around it.
            let kind = tcx.def_kind(id);
            if matches!(kind, DefKind::Struct | DefKind::Enum | DefKind::Union | DefKind::Trait | DefKind::TraitAlias | DefKind::Impl { .. } | DefKind::Fn | DefKind::AssocFn | DefKind::TyAlias | DefKind::AssocTy | DefKind::OpaqueTy) {
                let made = kind == DefKind::AssocTy && tcx.associated_item(id).is_impl_trait_in_trait();
                let mut clauses: Vec<ty::Clause> = if made || kind == DefKind::OpaqueTy { vec![] } else { tcx.explicit_clauses_of(id).clauses.iter().map(|c| c.0).collect() };
                let desugared = kind == DefKind::OpaqueTy && !matches!(tcx.local_opaque_ty_origin(id.expect_local()), rustc_hir::OpaqueTyOrigin::FnReturn { .. } | rustc_hir::OpaqueTyOrigin::TyAlias { .. });
                let bounds = kind == DefKind::OpaqueTy && !desugared || !made && kind == DefKind::AssocTy && matches!(tcx.def_kind(tcx.parent(id)), DefKind::Trait);
                if bounds { clauses.extend(tcx.explicit_item_bounds(id).skip_binder().iter().map(|c| c.0)) }
                let mut of = id;
                while matches!(tcx.def_kind(of), DefKind::OpaqueTy) { of = tcx.parent(of) }
                if tcx.def_kind(of) == DefKind::AssocTy && tcx.def_kind(tcx.parent(of)) == DefKind::Trait { of = tcx.parent(of) }
                let label = if matches!(tcx.def_kind(of), DefKind::Impl { .. }) { "impl".into() } else { tcx.opt_item_name(of).map_or("?".into(), |n| n.to_string()) };
                for c in clauses {
                    let t = match c.kind().skip_binder() {
                        ty::ClauseKind::Trait(t) => other.bound(tcx, id, t.trait_ref),
                        ty::ClauseKind::Projection(p) => {
                            let (a, of) = (p.projection_term.args, tcx.parent(p.def_id()));
                            let n = tcx.generics_of(of).count();
                            let b = other.bound(tcx, id, ty::TraitRef::new_from_args(tcx, of, tcx.mk_args(&a.iter().take(n).collect::<Vec<_>>())));
                            let (thing, own) = (other.def(tcx, p.def_id()), other.args(tcx, id, a.iter().skip(n)));
                            let both = [vec![other.term(term::PROJECTION, thing, [vec![b], own].concat())], other.arg(tcx, id, p.term.into_arg()).into_iter().collect()].concat();
                            other.term(term::EQUAL, 0, both)
                        }
                        _ => continue,
                    };
                    let text = other.text(tcx, t);
                    if is_condition(&text) { found.push(format!("{label} where {text}")) }
                }
            }
            let t = match kind {
                DefKind::Fn | DefKind::AssocFn => other.signature(tcx, id, tcx.fn_sig(id).skip_binder().skip_binder()),
                DefKind::AssocTy if tcx.associated_item(id).is_impl_trait_in_trait() || !tcx.associated_item(id).defaultness(tcx).has_value() => continue,
                DefKind::Static { nested: true, .. } => continue, // made by evaluating constants
                DefKind::TyAlias | DefKind::AssocTy | DefKind::Const { .. } | DefKind::AssocConst { .. } | DefKind::Static { .. } => other.ty(tcx, id, tcx.type_of(id).skip_binder()),
                DefKind::Field => other.ty(tcx, { let p = tcx.parent(id); if tcx.def_kind(p) == DefKind::Variant { tcx.parent(p) } else { p } }, tcx.type_of(id).skip_binder()),
                DefKind::Impl { of_trait } => {
                    let mut parts = vec![other.ty(tcx, id, tcx.type_of(id).skip_binder())];
                    if of_trait { parts.push(other.bound(tcx, id, tcx.impl_trait_ref(id).skip_binder())) }
                    other.term(term::IMPL, 0, parts)
                }
                _ => continue,
            };
            let label = match tcx.def_kind(id) { DefKind::Field => "field".into(), DefKind::Impl { .. } => "impl".into(), _ => tcx.item_name(id).to_string() };
            found.push(format!("{label}: {}", other.text(tcx, t)));
        }
        for text in found {
            match signatures.get_mut(&text) { Some(c) if *c > 0 => *c -= 1, _ => only_rustc.push(text) }
        }
        let mut only_here: Vec<String> = signatures.into_iter().flat_map(|(t, c)| std::iter::repeat_n(t, c.max(0) as usize)).collect();
        // Constants that are not evaluated here can be anything.
        let fits = |with: &str, t: &str| {
            let mut parts = with.split("{const}");
            let Some(mut rest) = t.strip_prefix(parts.next().unwrap()) else { return false };
            let parts: Vec<&str> = parts.collect();
            for (i, p) in parts.iter().enumerate() {
                let n = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(rest.len());
                let Some(r) = rest[n..].strip_prefix(p) else { return false };
                if i + 1 == parts.len() && !r.is_empty() { return false }
                rest = r;
            }
            !parts.is_empty()
        };
        let before = only_rustc.len();
        only_rustc.retain(|t| match only_here.iter().position(|o| fits(o, t)) { Some(k) => { only_here.swap_remove(k); false } None => true });
        let later = before - only_rustc.len();
        if later > 0 { println!("{later} signatures with constants that are not evaluated") }
        let allowed = std::env::var("LATER").ok().and_then(|m| m.parse().ok()).unwrap_or(usize::MAX);
        if later > allowed { println!("DIFFERENT: only {allowed} constants can be left") }
        for t in &only_rustc { println!("signature only by rustc: {t}") }
        for t in &only_here { println!("signature only here: {t}") }
        println!("{count} signatures and {conditions} conditions with {parts} parts: {} only by rustc, {} only here", only_rustc.len(), only_here.len());
        let wrong_traits = self.traits(tcx, &mut other, &r, &|t: &[Part]| show(t, &mut 0, &called_here), &|node| {
            let n = nodes[node as usize];
            if n.kind == 94 { "field".into() } else { item_name(item_of[&(n.start + from as u32)]) }
        });
        let wrong_bodies = self.bodies(tcx, &mut other, &world, &r, &|j| { let n = nodes[j as usize]; 
            let (bytes, last) = (&world.text.bytes, parsed.0[n.end as usize - 1]);
            // In x.0.1, the word is 0.1.
            let end = if n.kind == 23 && bytes[last.start as usize] == b'.' { let w = parsed.0[n.end as usize]; w.start + bytes[w.start as usize..].iter().position(|b| *b == b'.').unwrap() as u32 } else { last.end };
            (n.kind, world.words[n.start as usize + from].start, end) }, &|t: &[Part]| show(t, &mut 0, &called_here));
        let wrong_types = wrong_bodies + wrong_traits + only_rustc.len().max(only_here.len()) + conditions_bad + usize::from(later > allowed) + found_errors.len();
        let (mut ours, mut also): (Listed, BTreeSet<(String, String)>) = Default::default();
        for ((m, name), (a, several)) in asked.iter().zip(&r.answers) {
            for s in 0..3 {
                if a.res[s] == NONE { continue }
                if several >> s & 1 != 0 { also.insert((path[*m as usize].clone(), name.clone())); }
                ours.insert((path[*m as usize].clone(), name.clone(), s, what(a.res[s])), if a.vis[s] == PUBLIC { "pub".into() } else { path[a.vis[s] as usize].clone() });
            }
        }
        for name in ["std", "core"] { theirs.retain(|k, _| (&k.0[..], &k.1[..], k.2) != ("crate", name, 0) || ours.contains_key(k)) }
        let clear = |k: &(String, String, usize, String)| !unclear.contains(&(k.0.clone(), k.1.clone()));
        let (mut missing, mut extra, mut vis) = (0, 0, 0);
        for (m, n) in unclear.symmetric_difference(&also) { extra += 1; println!("not clear only {}: {n} in {m}", if also.contains(&(m.clone(), n.clone())) { "here" } else { "for rustc" }) }
        let show = |who: &str, k: &(String, String, usize, String), v: &str| println!("{who}: {} in {}, {}: {} ({v})", k.1, k.0, SPACES[k.2], k.3);
        for (k, v) in theirs.iter().filter(|(k, _)| clear(k)) {
            match ours.get(k) { None => { missing += 1; show("only rustc", k, v) } Some(o) if o != v => { vis += 1; show(&format!("visible in {o}"), k, v) } _ => () }
        }
        for (k, v) in ours.iter().filter(|(k, _)| clear(k)) { if !theirs.contains_key(k) { extra += 1; show("only here", k, v) } }
        let imports = r.entries.iter().filter(|e| e.kind != 0).count();
        println!("{} names in {} modules, {imports} imports in {} rounds: {missing} only by rustc, {extra} only here, {vis} with another visibility; {} stand for several things",
            theirs.len(), r.scopes.len() - other.all.scopes.len(), r.rounds, unclear.len());
        (syntax > 0 || wrong_types > 0 || counts.by_name > 0 || extra > 0 || vis > 0 || theirs.is_empty() || missing > std::env::var("MISSING").ok().and_then(|m| m.parse().ok()).unwrap_or(0)) as i32
    }
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let cpu = args.next_if(|a| a == "--cpu").is_some();
    let full = |p: String| std::path::absolute(p).unwrap();
    let base = full(args.next().expect("crate"));
    let mut library = vec![];
    args.for_each(|a| find(&full(a), &mut library));
    let compiled = Compiled::read(base.parent().unwrap()).args.remove(&*base.file_name().unwrap().to_string_lossy()).expect("arguments of the crate");
    std::env::set_current_dir(&compiled[0]).unwrap_or_else(|e| fail(e));
    let args: Vec<String> = ["rustc".to_string()].into_iter().chain(compiled[1..].iter().cloned()).collect();
    let mut compare = Compare { cpu, base, library, result: 1 };
    let _ = rustc_driver::catch_with_exit_code(|| rustc_driver::compiler_entrypoint(&args, &mut compare));
    std::process::exit(compare.result);
}
