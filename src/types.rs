//! Collects what debuggers need to know about types. The result does not depend on the format of the
//! debug info. Names and structure follow those of rustc's other backends, because debugger scripts
//! for Rust rely on them.
use rustc_abi::{FieldIdx, TagEncoding, VariantIdx, Variants};
use rustc_codegen_ssa::debuginfo::type_names::{compute_debuginfo_type_name, cpp_like_debuginfo, push_item_name};
use rustc_codegen_ssa::debuginfo::{tag_base_type, wants_c_like_enum_debuginfo};
use rustc_data_structures::fx::FxHashMap;
use rustc_hir::def::CtorKind;
use rustc_hir::def_id::DefId;
use rustc_middle::ty::layout::{LayoutOf, TyAndLayout};
use rustc_middle::ty::{self, CoroutineArgs, CoroutineArgsExt, FloatTy, GenericArgs, IntTy, Ty, TyCtxt, TypeVisitableExt, UintTy, Unnormalized, Visibility};

use crate::lower::ModCx;

/// What contains a type or a function.
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    #[default]
    None,
    Namespace(u32),
    Type(u32),
}

#[derive(Default, Debug)]
pub struct Type {
    pub name: String,
    /// The same in all crates, and different for each type. Only on Windows.
    pub unique: String,
    pub scope: Scope,
    pub access: Access,
    pub size: u64,
    pub align: u64,
    pub kind: Kind,
    /// Types that a generic type was made with.
    pub params: Vec<(String, u32)>,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Basic {
    Bool,
    Char,
    /// One byte, which debuggers need to be told about.
    SignedByte,
    Signed,
    Unsigned,
    Float,
}

#[derive(Default, Debug)]
pub enum Kind {
    /// Still to be described.
    #[default]
    Unknown,
    Basic(Basic),
    Alias(u32),
    /// None for `c_void`.
    Pointer(Option<u32>),
    /// Without a number of elements for slices.
    Array(u32, Option<u64>),
    /// What is returned, if anything, and the arguments.
    Function(Option<u32>, Vec<u32>),
    Struct(Vec<Member>),
    Union(Vec<Member>),
    /// Type of the numbers, their names and values.
    Enum(u32, Vec<(String, u128)>),
    /// The tag if there is one, and the variants.
    Variants(Option<Member>, Vec<Variant>),
}

#[derive(Debug)]
pub struct Member {
    pub name: String,
    pub offset: u64,
    pub ty: u32,
    pub access: Access,
    /// A constant that belongs to the type, and is not part of its values.
    pub constant: Option<u64>,
}

#[derive(Copy, Clone, Default, Debug, PartialEq)]
pub enum Access {
    #[default]
    Unknown,
    Public,
    Protected,
    Private,
}

#[derive(Debug)]
pub struct Variant {
    pub name: String,
    /// The tag of this variant. None if it has every value that no other one has.
    pub tag: Option<u128>,
    /// A struct with the fields.
    pub ty: u32,
}

#[derive(Default)]
pub struct Types {
    pub list: Vec<Type>,
    /// Parent and name.
    pub namespaces: Vec<(Option<u32>, String)>,
    namespace_ids: FxHashMap<DefId, u32>,
}

impl Types {
    fn add(&mut self, t: Type) -> u32 {
        self.list.push(t);
        self.list.len() as u32 - 1
    }

    /// The namespace that `def` is, usually a module.
    pub fn namespace(&mut self, tcx: TyCtxt<'_>, def: DefId) -> u32 {
        if let Some(&n) = self.namespace_ids.get(&def) {
            return n;
        }
        let parent = tcx.opt_parent(def).map(|p| self.namespace(tcx, p));
        let mut name = String::new();
        push_item_name(tcx, def, false, &mut name);
        self.namespaces.push((parent, name));
        let n = self.namespaces.len() as u32 - 1;
        self.namespace_ids.insert(def, n);
        n
    }
}

fn env<'tcx>() -> ty::TypingEnv<'tcx> {
    ty::TypingEnv::fully_monomorphized()
}

fn access(tcx: TyCtxt<'_>, item: DefId, ty: DefId) -> Access {
    match tcx.visibility(item) {
        Visibility::Public => Access::Public,
        Visibility::Restricted(m) if m.to_def_id() == tcx.parent(ty) => Access::Private,
        Visibility::Restricted(_) => Access::Protected,
    }
}

fn param_names(tcx: TyCtxt<'_>, def: DefId) -> Vec<String> {
    let g = tcx.generics_of(def);
    let mut names = g.parent.map_or(vec![], |p| param_names(tcx, p));
    names.extend(g.own_params.iter().map(|p| p.name.to_string()));
    names
}

/// The tag that stands for a variant, if it is a single value.
fn tag_of<'tcx>(cx: &ModCx<'tcx>, l: TyAndLayout<'tcx>, v: VariantIdx) -> Option<u128> {
    match &l.variants {
        Variants::Single { .. } | Variants::Empty => None,
        Variants::Multiple { tag_encoding: TagEncoding::Direct, .. } => Some(l.ty.discriminant_for_variant(cx.tcx, v).unwrap().val),
        Variants::Multiple { tag_encoding: TagEncoding::Niche { niche_variants, niche_start, untagged_variant }, tag, .. } => {
            let value = (v.as_u32() as u128).wrapping_sub(niche_variants.start.as_u32() as u128).wrapping_add(*niche_start);
            (v != *untagged_variant).then(|| tag.size(cx).truncate(value))
        }
    }
}

impl<'tcx> ModCx<'tcx> {
    fn types(&mut self) -> &mut Types {
        &mut self.m.debug.as_mut().unwrap().types
    }

    /// The number of a type. It is described later, by `describe_types`.
    pub fn type_id(&mut self, t: Ty<'tcx>) -> u32 {
        if let ty::Pat(base, _) = t.kind() {
            return self.type_id(base);
        }
        if let Some(&id) = self.type_ids.get(&t) {
            return id;
        }
        let id = self.types().add(Type::default());
        self.type_ids.insert(t, id);
        self.type_todo.push((t, id, self.type_inside));
        id
    }

    pub fn describe_types(&mut self) {
        while let Some((t, id, inside)) = self.type_todo.pop() {
            self.type_inside = inside;
            let endless = self.grows(t, inside);
            if let ty::Adt(..) = t.kind() && !endless {
                self.type_chain.push((t, inside));
                self.type_inside = Some(self.type_chain.len() - 1);
            }
            let d = if endless {
                let l = self.layout_of(t);
                Type { name: compute_debuginfo_type_name(self.tcx, t, false), size: l.size.bytes(), align: l.align.bytes(), kind: Kind::Struct(vec![]), ..Default::default() }
            } else {
                self.describe(t, id)
            };
            let d = Type { unique: self.unique(t, ""), ..d };
            self.types().list[id as usize] = d;
        }
        self.type_inside = None;
    }

    /// Whether describing a type might never end, because each contains a larger one:
    /// `enum E<T> { More(*const E<Wrap<T>>), End(T) }`
    fn grows(&self, t: Ty<'tcx>, inside: Option<usize>) -> bool {
        let ty::Adt(def, args) = t.kind() else { return false };
        let mut between: Vec<GenericArgs<'tcx>> = vec![args];
        let mut at = inside;
        while let Some(i) = at {
            let (outer, next) = self.type_chain[i];
            let ty::Adt(d, outer_args) = outer.kind() else { unreachable!() };
            // Types in between must use the same parameter, or it is just nested like a box in a box.
            if d == def && args.types().zip(outer_args.types()).any(|(a, o)| a != o && a.contains(o) && between.iter().all(|b| b.types().any(|t| t.contains(o)))) {
                return true;
            }
            between.push(outer_args);
            at = next;
        }
        false
    }

    /// Names and types of what an item was made with.
    pub fn type_params(&mut self, def: DefId, args: GenericArgs<'tcx>) -> Vec<(String, u32)> {
        if args.types().next().is_none() {
            return vec![];
        }
        let tcx = self.tcx;
        std::iter::zip(args.iter(), param_names(tcx, def)).filter_map(|(a, name)| {
            let t = tcx.normalize_erasing_regions(env(), Unnormalized::new_wip(a.as_type()?));
            Some((name, self.type_id(t)))
        }).collect()
    }

    fn member(&mut self, name: impl Into<String>, offset: u64, t: Ty<'tcx>) -> Member {
        Member { name: name.into(), offset, ty: self.type_id(t), access: Access::Unknown, constant: None }
    }

    /// The debuggers of Windows expect names and types like those of C++.
    fn cpp(&self) -> bool {
        cpp_like_debuginfo(self.tcx)
    }

    fn unique(&self, t: Ty<'tcx>, part: &str) -> String {
        if self.cpp() { format!("{:032x}{part}", self.tcx.type_id_hash(t).as_u128()) } else { String::new() }
    }

    fn describe(&mut self, t: Ty<'tcx>, id: u32) -> Type {
        let tcx = self.tcx;
        let l = self.layout_of(t);
        let name = |qualified| compute_debuginfo_type_name(tcx, t, qualified);
        let mut d = Type { size: l.size.bytes(), align: l.align.bytes(), ..Default::default() };
        let space = |cx: &mut Self, def: DefId| Scope::Namespace(cx.types().namespace(tcx, tcx.parent(def)));
        match t.kind() {
            ty::Never => (d.name, d.kind) = ("!".into(), Kind::Basic(Basic::Unsigned)),
            ty::Tuple(e) if e.is_empty() && !self.cpp() => (d.name, d.kind) = ("()".into(), Kind::Basic(Basic::Unsigned)),
            ty::Bool => (d.name, d.kind) = ("bool".into(), Kind::Basic(Basic::Bool)),
            ty::Char => (d.name, d.kind) = ("char".into(), Kind::Basic(Basic::Char)),
            ty::Int(i) => {
                d.name = i.name_str().into();
                d.kind = match i {
                    IntTy::Isize => Kind::Alias(self.type_id(tcx.types.i64)),
                    IntTy::I8 => Kind::Basic(Basic::SignedByte),
                    _ => Kind::Basic(Basic::Signed),
                };
            }
            ty::Uint(i) => {
                d.name = i.name_str().into();
                d.kind = match i {
                    UintTy::Usize => Kind::Alias(self.type_id(tcx.types.u64)),
                    _ => Kind::Basic(Basic::Unsigned),
                };
            }
            // There, these have no type of their own.
            ty::Float(FloatTy::F16) if self.cpp() => (d.name, d.kind) = ("f16".into(), Kind::Struct(vec![self.member("bits", 0, tcx.types.u16)])),
            ty::Float(FloatTy::F128) if self.cpp() => {
                (d.name, d.kind) = ("f128".into(), Kind::Struct(vec![self.member("low_bits", 0, tcx.types.u64), self.member("high_bits", 8, tcx.types.u64)]));
            }
            ty::Float(f) => {
                let f: FloatTy = f;
                (d.name, d.kind) = (f.name_str().into(), Kind::Basic(Basic::Float));
            }
            ty::Array(e, n) => d.kind = Kind::Array(self.type_id(e), n.try_to_target_usize(tcx)),
            ty::Slice(e) => d.kind = Kind::Array(self.type_id(e), None),
            ty::Str => d.kind = Kind::Array(self.type_id(tcx.types.u8), None),
            ty::Dynamic(..) => (d.name, d.kind) = (name(true), Kind::Struct(vec![])),
            ty::Foreign(def) => (d.name, d.scope, d.kind) = (name(false), space(self, def), Kind::Struct(vec![])),
            ty::RawPtr(to, _) | ty::Ref(_, to, _) => self.pointer(&mut d, t, to),
            ty::Adt(def, args) if def.is_box() && args.get(1).is_none_or(|a| self.layout_of(a.expect_ty()).is_1zst()) => {
                self.pointer(&mut d, t, t.expect_boxed_ty())
            }
            ty::FnDef(..) | ty::FnPtr(..) => {
                let sig = tcx.normalize_erasing_late_bound_regions(env(), t.fn_sig(tcx));
                let ret = (!sig.output().is_unit()).then(|| self.type_id(sig.output()));
                let args = sig.inputs().iter().map(|a| self.type_id(*a)).collect();
                let f = self.types().add(Type { kind: Kind::Function(ret, args), ..Default::default() });
                (d.name, d.kind) = (name(false), Kind::Pointer(Some(f)));
            }
            ty::Closure(def, _) | ty::CoroutineClosure(def, _) => {
                (d.name, d.scope) = (name(false), space(self, def));
                d.kind = Kind::Struct(self.captures(t, l));
            }
            ty::Coroutine(def, _) => {
                (d.name, d.scope) = (name(false), if self.cpp() { Scope::None } else { space(self, def) });
                d.kind = self.coroutine(t, l, id);
            }
            ty::Tuple(e) => {
                d.name = name(false);
                d.kind = Kind::Struct(e.iter().enumerate().map(|(i, e)| self.member(format!("__{i}"), l.fields.offset(i).bytes(), e)).collect());
            }
            ty::UnsafeBinder(inner) => {
                let inner = tcx.instantiate_bound_regions_with_erased((*inner).into());
                (d.name, d.kind) = (name(true), Kind::Struct(vec![self.member("inner", 0, inner)]));
            }
            ty::Adt(def, args) => {
                (d.name, d.scope) = (name(false), space(self, def.did()));
                if !def.is_union() && !wants_c_like_enum_debuginfo(tcx, l) { d.access = access(tcx, def.did(), def.did()) }
                if def.is_enum() {
                    d.kind = if wants_c_like_enum_debuginfo(tcx, l) {
                        let values = def.discriminants(tcx).map(|(v, x)| (def.variant(v).name.to_string(), x.val)).collect();
                        Kind::Enum(self.type_id(tag_base_type(tcx, l)), values)
                    } else {
                        // Names of enums that look like unions include the path.
                        if self.cpp() { d.scope = Scope::None }
                        self.variants(l, id)
                    };
                } else {
                    let v = def.non_enum_variant();
                    let members = v.fields.iter_enumerated().map(|(i, f)| {
                        let i = i.as_usize();
                        let name = if v.ctor_kind() == Some(CtorKind::Fn) { format!("__{i}") } else { f.name.to_string() };
                        let m = self.member(name, l.fields.offset(i).bytes(), l.field(&*self, i).ty);
                        Member { access: if def.is_union() { Access::Unknown } else { access(tcx, f.did, def.did()) }, ..m }
                    }).collect();
                    d.kind = if def.is_union() { Kind::Union(members) } else { Kind::Struct(members) };
                    d.params = self.type_params(def.did(), args);
                }
            }
            _ => unreachable!("debug info for {t}"),
        }
        d
    }

    fn pointer(&mut self, d: &mut Type, t: Ty<'tcx>, to: Ty<'tcx>) {
        let tcx = self.tcx;
        d.name = compute_debuginfo_type_name(tcx, t, true);
        let target = (!to.is_c_void(tcx)).then(|| match to.kind() {
            ty::Slice(e) => self.type_id(e),
            ty::Str => self.type_id(tcx.types.u8),
            _ => self.type_id(to),
        });
        let tail = tcx.struct_tail_for_codegen(to, env());
        let names = match tail.kind() {
            ty::Str | ty::Slice(_) => ["data_ptr", "length"],
            ty::Dynamic(..) => ["pointer", "vtable"],
            _ => return d.kind = Kind::Pointer(target),
        };
        let thin = self.types().add(Type { size: 8, align: 8, kind: Kind::Pointer(target), ..Default::default() });
        // A box is described as if it contained just the pointer.
        let t = if t.is_box() { Ty::new_mut_ptr(tcx, to) } else { t };
        let l = self.layout_of(t);
        let pointer = Member { name: names[0].into(), offset: l.fields.offset(0).bytes(), ty: thin, access: Access::Unknown, constant: None };
        let extra = self.member(names[1], l.fields.offset(1).bytes(), l.field(&*self, 1).ty);
        d.kind = Kind::Struct(vec![pointer, extra]);
    }

    /// Variables that closures and coroutines have captured.
    fn captures(&mut self, t: Ty<'tcx>, l: TyAndLayout<'tcx>) -> Vec<Member> {
        let (def, types) = match t.kind() {
            ty::Coroutine(def, args) => (def, args.as_coroutine().upvar_tys()),
            ty::Closure(def, args) => (def, args.as_closure().upvar_tys()),
            ty::CoroutineClosure(def, args) => (def, args.as_coroutine_closure().upvar_tys()),
            _ => unreachable!(),
        };
        let names = self.tcx.closure_saved_names_of_captured_variables(def);
        types.iter().zip(names).enumerate().map(|(i, (t, name))| self.member(name.as_str(), l.fields.offset(i).bytes(), t)).collect()
    }

    fn tag(&mut self, l: TyAndLayout<'tcx>, name: &str) -> Option<Member> {
        let Variants::Multiple { tag_field, .. } = &l.variants else { return None };
        Some(self.member(name, l.fields.offset(tag_field.as_usize()).bytes(), tag_base_type(self.tcx, l)))
    }

    fn variants(&mut self, l: TyAndLayout<'tcx>, id: u32) -> Kind {
        let ty::Adt(def, args) = l.ty.kind() else { unreachable!() };
        let visible = access(self.tcx, def.did(), def.did());
        let params = self.type_params(def.did(), args);
        let variants = def.variants().iter_enumerated().map(|(i, v)| {
            let vl = l.for_variant(self, i);
            let members = (0..vl.fields.count()).map(|f| {
                let name = if v.ctor_kind() == Some(CtorKind::Fn) { format!("__{f}") } else { v.fields[FieldIdx::from_usize(f)].name.to_string() };
                let m = self.member(name, vl.fields.offset(f).bytes(), vl.field(&*self, f).ty);
                Member { access: visible, ..m }
            }).collect();
            let unique = self.unique(l.ty, &format!("::{}", v.name));
            let ty = Type { name: v.name.to_string(), unique, scope: Scope::Type(id), access: visible, size: l.size.bytes(), align: l.align.bytes(), kind: Kind::Struct(members), params: params.clone() };
            Variant { name: v.name.to_string(), tag: tag_of(self, l, i), ty: self.types().add(ty) }
        }).collect();
        if self.cpp() {
            return self.cpp_variants(l, id, variants);
        }
        Kind::Variants(self.tag(l, ""), variants)
    }

    fn coroutine(&mut self, t: Ty<'tcx>, l: TyAndLayout<'tcx>, id: u32) -> Kind {
        let tcx = self.tcx;
        let ty::Coroutine(def, args) = t.kind() else { unreachable!() };
        let states = tcx.coroutine_layout(def, args).unwrap();
        let Variants::Multiple { variants, .. } = &l.variants else { unreachable!() };
        let indices: Vec<_> = variants.indices().collect();
        let variants = indices.into_iter().map(|i| {
            let vl = l.for_variant(self, i);
            let mut members: Vec<_> = (0..vl.fields.count()).map(|f| {
                let saved = states.variant_fields[i][FieldIdx::from_usize(f)];
                let name = states.field_tys[saved].debuginfo_name.map_or_else(|| format!("__{f}"), |n| n.to_string());
                self.member(name, vl.fields.offset(f).bytes(), vl.field(&*self, f).ty)
            }).collect();
            members.extend(self.captures(t, l));
            let name = CoroutineArgs::variant_name(i).into_owned();
            let unique = self.unique(t, &format!("::{name}"));
            let ty = Type { name, unique, scope: Scope::Type(id), access: Access::Unknown, size: l.size.bytes(), align: l.align.bytes(), kind: Kind::Struct(members), params: vec![] };
            Variant { name: i.as_usize().to_string(), tag: tag_of(self, l, i), ty: self.types().add(ty) }
        }).collect();
        if self.cpp() {
            return self.cpp_variants(l, id, variants);
        }
        Kind::Variants(self.tag(l, "__state"), variants)
    }

    /// Variants as a union, which has the names and structure that rustc's scripts for debuggers on
    /// Windows look for. Each variant is wrapped together with the tags that it has.
    fn cpp_variants(&mut self, l: TyAndLayout<'tcx>, id: u32, variants: Vec<Variant>) -> Kind {
        let tcx = self.tcx;
        let used: Vec<usize> = match &l.variants {
            Variants::Empty => vec![],
            Variants::Single { index } => vec![index.as_usize()],
            Variants::Multiple { variants, .. } => variants.indices().map(|i| i.as_usize()).collect(),
        };
        let (size, align) = (l.size.bytes(), l.align.bytes());
        let (small, tag) = (self.type_id(tcx.types.u32), self.type_id(tcx.types.u64));
        let values = used.iter().map(|&i| (self.types().list[variants[i].ty as usize].name.clone(), i as u128)).collect();
        let unique = self.unique(l.ty, "::VariantNames");
        let names = self.types().add(Type { name: "VariantNames".into(), unique, scope: Scope::Type(id), size: 4, align: 4, kind: Kind::Enum(small, values), ..Default::default() });
        let constant = |name: &str, ty, v| Member { name: name.into(), offset: 0, ty, access: Access::Unknown, constant: Some(v) };
        let mut members = vec![];
        for &i in &used {
            let v = &variants[i];
            let mut inner = vec![
                Member { name: "value".into(), offset: 0, ty: v.ty, access: Access::Unknown, constant: None },
                constant("NAME", names, i as u64),
            ];
            let wide = matches!(&l.variants, Variants::Multiple { tag, .. } if tag.size(self).bytes() > 8);
            let mut add = |what: &str, v: u128| {
                if wide {
                    inner.push(constant(&format!("DISCR128_{what}_LO"), tag, v as u64));
                    inner.push(constant(&format!("DISCR128_{what}_HI"), tag, (v >> 64) as u64));
                } else {
                    inner.push(constant(&format!("DISCR_{what}"), tag, v as u64));
                }
            };
            match (&l.variants, v.tag) {
                (_, Some(v)) => add("EXACT", v),
                (Variants::Multiple { tag, .. }, None) => {
                    let valid = l.for_variant(self, VariantIdx::from_usize(i)).largest_niche.unwrap().valid_range;
                    add("BEGIN", tag.size(self).truncate(valid.start.min(valid.end)));
                    add("END", tag.size(self).truncate(valid.start.max(valid.end)));
                }
                _ => add("EXACT", 0),
            }
            let unique = self.unique(l.ty, &format!("::Variant{i}"));
            let ty = self.types().add(Type { name: format!("Variant{i}"), unique, scope: Scope::Type(id), size, align, kind: Kind::Struct(inner), ..Default::default() });
            members.push(Member { name: format!("variant{i}"), offset: 0, ty, access: Access::Unknown, constant: None });
        }
        match &l.variants {
            Variants::Multiple { tag: t, tag_field, .. } => {
                let at = l.fields.offset(tag_field.as_usize()).bytes();
                if t.size(self).bytes() > 8 {
                    members.push(self.member("tag128_lo", at, tcx.types.u64));
                    members.push(self.member("tag128_hi", at + 8, tcx.types.u64));
                } else {
                    members.push(self.member("tag", at, tag_base_type(tcx, l)));
                }
            }
            Variants::Single { .. } => members.push(constant("tag", names, 0)),
            Variants::Empty => {}
        }
        Kind::Union(members)
    }

    /// Where debuggers find a function. Methods belong to their type.
    pub fn function_scope(&mut self, i: ty::Instance<'tcx>) -> Scope {
        let tcx = self.tcx;
        if let Some(imp) = tcx.inherent_impl_of_assoc(i.def_id()) {
            let this = tcx.instantiate_and_normalize_erasing_regions(i.args, env(), tcx.type_of(imp));
            if let ty::Adt(def, _) = this.kind() && !def.is_box() {
                let full = self.m.debug.as_ref().unwrap().full;
                return if this.has_param() || !full { Scope::Namespace(self.types().namespace(tcx, def.did())) } else { Scope::Type(self.type_id(this)) };
            }
        }
        match tcx.opt_parent(i.def_id()) {
            Some(p) => Scope::Namespace(self.types().namespace(tcx, p)),
            None => Scope::None,
        }
    }
}
