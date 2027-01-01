//! Lowers monomorphized MIR to GMIR. Everything type-dependent (layouts, ABIs, trait resolution)
//! is decided here, on the CPU, so the GPU only sees sizes, slots and symbols.
use rustc_abi::{
    BackendRepr, CanonAbi, ExternAbi, FIRST_VARIANT, FieldIdx, HasDataLayout, Primitive, Scalar, Size,
    TagEncoding, VariantIdx, Variants, X86Call,
};
use rustc_attr_ir::lang_items::LangItem;
use rustc_data_structures::fx::{FxHashMap, FxIndexMap};
use rustc_middle::middle::codegen_fn_attrs::CodegenFnAttrFlags;
use rustc_middle::mir::interpret::{AllocId, GlobalAlloc, Scalar as CScalar};
use rustc_middle::mir::{self, *};
use rustc_middle::ty::adjustment::PointerCoercion;
use rustc_middle::ty::layout::{
    self, FnAbiError, FnAbiOf, FnAbiOfHelpers, FnAbiRequest, LayoutError, LayoutOf, LayoutOfHelpers,
    TyAndLayout, codegen_handle_fn_abi_err,
};
use rustc_middle::ty::{
    self, ExistentialTraitRef, FloatTy, Instance, InstanceKind, ShimKind, Ty, TyCtxt, TypeFoldable,
};
use rustc_codegen_ssa::base::is_call_from_compiler_builtins_to_upstream_monomorphization as unlinkable;
use rustc_codegen_ssa::common::windows_calling_convention_name;
use rustc_hir::def::DefKind;
use rustc_hir::def_id::DefId;
use rustc_session::config::DebugInfo;
use rustc_span::{Span, Spanned};
use rustc_target::callconv::{ArgAbi, ArgAttribute, ArgAttributes, CastTarget, FnAbi, IndirectMode, PassMode};
use rustc_target::spec::{HasTargetSpec, Os, PanicStrategy, StackProtector, Target};

use crate::abi::{Assign, Conv, Loc, SYSV, WIN64};
use crate::asm::{AsmOperand, RegOperand, symbol_ref};
use crate::debug::{Piece, Static, Value, Variable};
use crate::opt::values::{FROZEN, LENT, SIZE, UNIQUE};
use crate::types::Scope;
use crate::{gmir::{self, *}, module::*};

/// A stack slot plus byte offset.
pub type S = (u32, u32);

#[derive(Copy, Clone, Debug)]
pub enum Base {
    Slot(u32),
    /// Memory behind the pointer stored in this slot.
    Ptr(S),
}

#[derive(Copy, Clone, Debug)]
pub struct Place<'tcx> {
    base: Base,
    off: i64,
    meta: Option<S>,
    pub layout: TyAndLayout<'tcx>,
}

#[derive(Copy, Clone, Debug)]
enum Kind<'tcx> {
    Imm(u128),
    Mem(Place<'tcx>),
}

#[derive(Copy, Clone, Debug)]
pub struct V<'tcx> {
    pub layout: TyAndLayout<'tcx>,
    k: Kind<'tcx>,
}

/// Right-hand operand of a binary record.
#[derive(Copy, Clone)]
pub enum Rhs {
    S(S),
    I(i64),
}

/// An outgoing argument, before it is assigned to registers or the stack.
#[derive(Copy, Clone)]
enum Arg {
    /// Slot, size and flags of a register-sized value.
    Val(S, u64, u8),
    /// A 128-bit integer.
    Pair(S),
    /// The value behind this pointer is copied to the stack: pointer, size, alignment.
    ByVal(S, u64, u64),
}

/// Size of the numbers of the x87 unit, C's `long double` on Linux. They are passed in memory and
/// returned in registers of their own, and take up 16 bytes in memory.
const X87: u64 = 10;
/// One register's worth of a value: offset, size, flags. `PAIR` marks the low half of a 128-bit
/// integer, whose high half follows.
type Part = (u64, u64, u8);
const PAIR: u8 = 0x80;

#[derive(Copy, Clone)]
enum Callee {
    Sym(u32),
    Ptr(S),
}

/// Copies up to this size are done inline; larger ones call `memcpy`.
const INLINE_COPY: u64 = 128;

// ---------------------------------------------------------------------------------------------
// Per-codegen-unit state

pub struct ModCx<'tcx> {
    pub tcx: TyCtxt<'tcx>,
    pub m: Module,
    /// Whether panics unwind; otherwise nothing ever runs a cleanup block.
    unwinds: bool,
    names: FxHashMap<String, u32>,
    allocs: FxHashMap<AllocId, u32>,
    todo: Vec<AllocId>,
    /// Number of functions in the assembly object so far.
    asm_count: u32,
    /// Naked functions that only this unit uses.
    pub private_naked: Vec<u32>,
    /// Types in the debug info, and those that are still to be described.
    pub type_ids: FxHashMap<Ty<'tcx>, u32>,
    pub type_todo: Vec<(Ty<'tcx>, u32, Option<usize>)>,
    /// Structs and enums with the one that first mentioned each, and the one being described.
    pub type_chain: Vec<(Ty<'tcx>, Option<usize>)>,
    pub type_inside: Option<usize>,
    /// The coverage counters of each function that has any here.
    pub counters: FxIndexMap<Instance<'tcx>, u32>,
}

impl<'tcx> LayoutOfHelpers<'tcx> for ModCx<'tcx> {
    fn handle_layout_err(&self, err: LayoutError<'tcx>, span: Span, ty: Ty<'tcx>) -> ! {
        self.tcx.dcx().span_fatal(span, format!("failed to get layout for `{ty}`: {err}"))
    }
}
impl<'tcx> FnAbiOfHelpers<'tcx> for ModCx<'tcx> {
    fn handle_fn_abi_err(&self, err: FnAbiError<'tcx>, span: Span, req: FnAbiRequest<'tcx>) -> ! {
        codegen_handle_fn_abi_err(self.tcx, err, span, req).raise_fatal()
    }
}
impl<'tcx> layout::HasTyCtxt<'tcx> for ModCx<'tcx> {
    fn tcx(&self) -> TyCtxt<'tcx> {
        self.tcx
    }
}
impl<'tcx> HasDataLayout for ModCx<'tcx> {
    fn data_layout(&self) -> &rustc_abi::TargetDataLayout {
        &self.tcx.data_layout
    }
}
impl<'tcx> layout::HasTypingEnv<'tcx> for ModCx<'tcx> {
    fn typing_env(&self) -> ty::TypingEnv<'tcx> {
        ty::TypingEnv::fully_monomorphized()
    }
}
impl<'tcx> HasTargetSpec for ModCx<'tcx> {
    fn target_spec(&self) -> &Target {
        &self.tcx.sess.target
    }
}

fn env<'tcx>() -> ty::TypingEnv<'tcx> {
    ty::TypingEnv::fully_monomorphized()
}

impl<'tcx> ModCx<'tcx> {
    pub fn new(tcx: TyCtxt<'tcx>) -> Self {
        let debug = match tcx.sess.opts.debuginfo {
            DebugInfo::None | DebugInfo::LineDirectivesOnly => None,
            _ => Some(crate::debug::Debug::new(tcx)),
        };
        let unwinds = tcx.sess.panic_strategy() == PanicStrategy::Unwind;
        let options = &tcx.sess.opts.unstable_opts;
        let m = Module {
            linux: tcx.sess.target.os == Os::Linux,
            debug,
            producer: format!("rustc version {} with gpurust", tcx.sess.cfg_version),
            function_sections: options.function_sections.unwrap_or(tcx.sess.target.function_sections),
            unwind_tables: unwinds || tcx.sess.must_emit_unwind_tables(),
            stack_sizes: options.emit_stack_sizes,
            ..Default::default()
        };
        ModCx { tcx, m, unwinds, names: Default::default(), allocs: Default::default(), todo: vec![], asm_count: 0, private_naked: vec![], type_ids: Default::default(), type_todo: vec![], type_chain: vec![], type_inside: None, counters: Default::default() }
    }

    pub fn sym(&mut self, name: &str) -> u32 {
        // Tells LLVM not to change the name.
        let name = name.strip_prefix('\x01').unwrap_or(name);
        if let Some(&s) = self.names.get(name) {
            return s;
        }
        let id = self.m.syms.len() as u32;
        self.m.syms.push(Symbol { name: name.into(), linkage: Linkage::Import, tls: false });
        self.names.insert(name.into(), id);
        id
    }

    /// Name for the next function in the assembly object.
    pub fn asm_name(&mut self) -> String {
        self.asm_count += 1;
        format!("gpurust_{}_asm{}", self.m.unit, self.asm_count)
    }

    pub fn lookup(&self, name: &str) -> Option<u32> {
        self.names.get(name).copied()
    }

    /// Gives a symbol of this unit another name.
    pub fn alias(&mut self, sym: u32, name: &str, linkage: Linkage) {
        let a = self.sym(name);
        self.m.syms[a as usize].linkage = linkage;
        self.m.syms[a as usize].tls = self.m.syms[sym as usize].tls;
        self.m.aliases.push((a, sym));
    }

    /// The default implementation of an externally implementable item also defines, weakly, the
    /// foreign item that it implements.
    pub fn foreign_alias(&mut self, def: DefId, link: impl Fn(rustc_attr_ir::Linkage) -> Linkage) {
        if let Some((foreign, linkage, _)) = self.tcx.codegen_fn_attrs(def).foreign_item_symbol_alias {
            let sym = self.instance_sym(Instance::mono(self.tcx, def));
            let name = self.tcx.symbol_name(Instance::mono(self.tcx, foreign)).name;
            self.alias(sym, name, link(linkage));
        }
    }

    pub fn set_private_naked(&mut self, i: Instance<'tcx>) {
        let s = self.instance_sym(i);
        self.private_naked.push(s);
    }

    fn need_personality(&mut self) {
        if self.m.personality.is_none() {
            let s = if !self.m.linux { self.sym("__C_specific_handler") } else { match self.tcx.lang_items().eh_personality() {
                Some(def) => self.instance_sym(Instance::mono(self.tcx, def)),
                None => {
                    let name = rustc_symbol_mangling::eh_personality_symbol(self.tcx);
                    self.sym(&name)
                }
            }};
            self.m.personality = Some(s);
        }
    }

    fn instance_sym(&mut self, i: Instance<'tcx>) -> u32 {
        let n = self.tcx.symbol_name(i).name;
        let def = i.def_id();
        if matches!(self.tcx.def_kind(def), DefKind::Fn | DefKind::AssocFn)
            && matches!(self.tcx.fn_sig(def).skip_binder().abi(), ExternAbi::Vectorcall { .. })
        {
            // The name ends with the size of the arguments.
            let abi = self.fn_abi_of_instance(i, ty::List::empty());
            if let Some(n) = windows_calling_convention_name(&self.tcx.sess.target, abi.conv, n, &abi.args) {
                return self.sym(&n);
            }
        }
        self.sym(n)
    }

    fn alloc_sym(&mut self, id: AllocId) -> u32 {
        if let Some(&s) = self.allocs.get(&id) {
            return s;
        }
        let name = format!(".Lalloc.{}", self.allocs.len());
        let s = self.sym(&name);
        self.m.syms[s as usize].linkage = Linkage::Local;
        self.allocs.insert(id, s);
        self.todo.push(id);
        s
    }

    fn vtable_sym(&mut self, ty: Ty<'tcx>, tr: Option<ExistentialTraitRef<'tcx>>) -> u32 {
        let id = self.tcx.vtable_allocation((ty, tr));
        self.alloc_sym(id)
    }

    fn static_sym(&mut self, def: DefId) -> u32 {
        let attrs = self.tcx.codegen_fn_attrs(def);
        if let Some(linkage) = attrs.import_linkage {
            // The static is a pointer to the symbol, which is null if nothing defines it.
            let name = self.tcx.symbol_name(Instance::mono(self.tcx, def)).name;
            let pointer = format!("_rust_extern_with_linkage_{name}");
            if let Some(s) = self.lookup(&pointer) {
                return s;
            }
            let (s, target) = (self.sym(&pointer), self.sym(name));
            self.m.syms[s as usize].linkage = Linkage::Local;
            if linkage == rustc_attr_ir::Linkage::ExternalWeak {
                self.m.syms[target as usize].linkage = Linkage::WeakImport;
            }
            self.m.data.push(Data { sym: s, aliases: vec![], bytes: vec![0; 8], align: 8, writable: false, section: None, retain: false, relocs: vec![(0, target)], relative: vec![] });
            return s;
        }
        let tls = attrs.flags.contains(CodegenFnAttrFlags::THREAD_LOCAL);
        let s = self.instance_sym(Instance::mono(self.tcx, def));
        self.m.syms[s as usize].tls = tls;
        s
    }

    /// Whether a static may be in a DLL. Its address is then only known through a pointer named
    /// `__imp_`, which the linker or, for static linking, `import_pointers` provides.
    fn dll_import(&self, def: DefId) -> bool {
        let tcx = self.tcx;
        if self.m.linux || def.is_local() && !tcx.is_foreign_item(def) {
            return false;
        }
        let attrs = tcx.codegen_fn_attrs(def);
        if attrs.import_linkage.is_some() {
            return false;
        }
        let rust = !tcx.is_foreign_item(def) || attrs.flags.contains(CodegenFnAttrFlags::EXTERNALLY_IMPLEMENTABLE_ITEM);
        !def.is_local() && rust && !tcx.is_codegened_item(def) || tcx.native_library(def).is_some_and(|l| l.kind.is_dllimport())
    }

    /// Defines the pointers that other crates use to reach the statics of this one.
    fn import_pointers(&mut self) {
        if self.m.linux || !self.tcx.crate_types().contains(&rustc_structures::CrateType::Rlib) {
            return;
        }
        let mut statics: Vec<u32> = self.m.data.iter().map(|d| d.sym).collect();
        statics.extend(self.m.aliases.iter().filter(|(_, s)| !self.m.func_syms.contains(s)).map(|&(a, _)| a));
        for s in statics {
            let Symbol { ref name, linkage, tls } = self.m.syms[s as usize];
            if tls || !matches!(linkage, Linkage::Export | Linkage::Weak) {
                continue;
            }
            let p = self.sym(&format!("__imp_{name}"));
            self.m.syms[p as usize].linkage = linkage;
            self.m.data.push(Data { sym: p, aliases: vec![], bytes: vec![0; 8], align: 8, writable: false, section: None, retain: false, relocs: vec![(0, s)], relative: vec![] });
        }
    }

    /// Symbol an allocation id refers to, or `None` for integer-like type ids.
    pub fn global_sym(&mut self, id: AllocId) -> Option<u32> {
        Some(match self.tcx.global_alloc(id) {
            GlobalAlloc::Memory(_) => self.alloc_sym(id),
            GlobalAlloc::Function { instance, .. } => self.instance_sym(instance),
            GlobalAlloc::VTable(ty, d) => {
                let tr = d.principal().map(|p| self.tcx.instantiate_bound_regions_with_erased(p));
                self.vtable_sym(ty, tr)
            }
            GlobalAlloc::Static(def) => self.static_sym(def),
            GlobalAlloc::TypeId { .. } => return None,
        })
    }

    fn unsupported(&self, span: Span, what: &str) {
        self.tcx.dcx().span_err(span, format!("rustc_codegen_gpu does not support {what} yet"));
    }

    fn define_data(&mut self, sym: u32, alloc: &mir::interpret::Allocation, section: Option<String>) {
        let bytes = alloc.inspect_with_uninit_and_ptr_outside_interpreter(0..alloc.len()).to_vec();
        let mut relocs = vec![];
        for &(off, prov) in alloc.provenance().ptrs().iter() {
            let o = off.bytes() as usize;
            if let Some(t) = self.global_sym(prov.alloc_id()) {
                relocs.push((o as u32, t)); // the addend stays in place, as COFF expects
            }
        }
        self.m.data.push(Data {
            sym,
            aliases: vec![],
            bytes,
            align: alloc.align.bytes() as u32,
            writable: alloc.mutability.is_mut(),
            section,
            retain: false,
            relocs,
            relative: vec![],
        });
    }

    pub fn define_static(&mut self, def: DefId, linkage: Linkage) {
        let sym = self.static_sym(def);
        self.m.syms[sym as usize].linkage = linkage;
        let attrs = self.tcx.codegen_fn_attrs(def);
        let section = attrs.link_section.map(|s| s.as_str().to_owned());
        if let Ok(alloc) = self.tcx.eval_static_initializer(def) {
            self.define_data(sym, alloc.inner(), section);
            self.m.data.last_mut().unwrap().retain = attrs.flags.contains(CodegenFnAttrFlags::USED_LINKER);
            self.debug_static(def, sym);
        }
    }

    /// Describes a static variable to debuggers.
    fn debug_static(&mut self, def: DefId, sym: u32) {
        let tcx = self.tcx;
        if !self.m.debug.as_ref().is_some_and(|d| d.full) || matches!(tcx.def_kind(def), DefKind::Static { nested: true, .. }) {
            return;
        }
        let i = Instance::mono(tcx, def);
        let ty = self.type_id(i.ty(tcx, env()));
        let name = tcx.item_name(def).to_string();
        let linkage = tcx.symbol_name(i).name;
        let d = self.m.debug.as_mut().unwrap();
        let span = rustc_span::hygiene::walk_chain_collapsed(tcx.def_span(def), rustc_span::DUMMY_SP);
        let Some((file, line, _)) = d.locate(tcx, span) else { return };
        let scope = Scope::Namespace(d.types.namespace(tcx, tcx.parent(def)));
        let linkage = (name != linkage).then(|| linkage.to_owned());
        d.statics.push(Static { sym, name, linkage, scope, ty, file, line });
    }

    /// The number of a function in the debug info.
    fn subject(&mut self, i: Instance<'tcx>) -> u32 {
        let tcx = self.tcx;
        let d = self.m.debug.as_mut().unwrap();
        let (full, scopes) = (d.full, d.scopes);
        let (s, new) = d.subject(tcx, i);
        if new && scopes {
            let scope = self.function_scope(i);
            self.m.debug.as_mut().unwrap().subjects[s as usize].scope = scope;
        }
        if new && full {
            let outer = tcx.typeck_root_def_id(i.def_id());
            let params = self.type_params(outer, i.args.truncate_to(tcx, tcx.generics_of(outer)));
            self.m.debug.as_mut().unwrap().subjects[s as usize].params = params;
        }
        s
    }

    pub fn finish(mut self) -> Module {
        self.describe_types();
        let mut shared: FxHashMap<(Vec<u8>, u32, Vec<(u32, u32)>), usize> = Default::default();
        while let Some(id) = self.todo.pop() {
            let sym = self.allocs[&id];
            let alloc = self.tcx.global_alloc(id).unwrap_memory();
            self.define_data(sym, alloc.inner(), None);
            // Identical constants share memory, as in other backends.
            let d = self.m.data.last().unwrap();
            if !d.writable {
                let key = (d.bytes.clone(), d.align, d.relocs.clone());
                let at = self.m.data.len() - 1;
                let first = *shared.entry(key).or_insert(at);
                if first != at {
                    self.m.data.pop();
                    self.m.data[first].aliases.push(sym);
                }
            }
        }
        if !self.m.linux && self.m.personality.is_some() {
            self.m.filters = Some((self.catch_filter(), self.terminate_filter()));
        }
        self.finish_asm();
        self.import_pointers();
        if self.m.linux {
            // Symbols visible outside this unit may end up in a shared library.
            for o in &mut self.m.ops {
                if o.op == op::SYMADDR && o.cc == access::DIRECT && self.m.syms[o.c as usize].linkage != Linkage::Local {
                    o.cc = access::GOT;
                }
            }
        }
        self.m
    }

    /// Emits a small hand-written function: `body` receives a builder positioned after the prologue.
    pub fn synth(&mut self, name: &str, body: impl FnOnce(&mut Raw<'_, 'tcx>)) {
        let sym = self.sym(name);
        self.m.syms[sym as usize].linkage = Linkage::Export;
        let mut r = Raw::begin(self, sym);
        body(&mut r);
        r.end();
    }

    /// Starts an exception filter: a local function that gets pointers to the exception and to the
    /// frame, and returns 1 to stop the unwinding there. Exceptions that are not from a `throw`,
    /// like access violations, always pass. The body gets the exception record and the frame.
    fn filter(&mut self, name: &str, body: impl FnOnce(&mut Raw<'_, 'tcx>, S, S)) -> u32 {
        self.synth(name, |r| {
            let mut abi = r.assign();
            let (info, frame) = (r.param(&mut abi, 8, false), r.param(&mut abi, 8, false));
            let record = r.load(info, 0, 8);
            let code = r.load(record, 0, 4);
            let pass = r.label();
            let ours = r.cmp(cmp::EQ, 4, false, code, Rhs::I(0xE06D_7363));
            r.br(op::BRZ, ours, 1, pass);
            body(r, record, frame);
            for (result, last) in [(1, false), (0, true)] {
                let v = r.konst(result, 4);
                r.op(Op { op: op::RETSET, w: 4, a: v.0, ..Default::default() });
                r.op(Op { op: op::RET, ..Default::default() });
                if !last {
                    r.place_label(pass);
                }
            }
        });
        let s = self.sym(name);
        self.m.syms[s as usize].linkage = Linkage::Local;
        s
    }

    fn terminate_filter(&mut self) -> u32 {
        self.filter("gpurust_terminate_filter", |r, record, _| {
            let foreign = r.label();
            let object = r.rust_panic(record, foreign);
            let none = r.konst(0, 8);
            r.store(object, 8, none, 8);
            r.place_label(foreign);
        })
    }

    /// Stopping at a pad discards the stack of the code that panicked, and the exception with it. So
    /// this moves the exception of a Rust panic to the reserved area of the frame, followed by a
    /// pointer to it that is null for other exceptions.
    fn catch_filter(&mut self) -> u32 {
        self.filter("gpurust_catch_filter", |r, record, frame| {
            let foreign = r.label();
            let none = r.konst(0, 8);
            r.store(frame, -8, none, 8);
            let object = r.rust_panic(record, foreign);
            let exception = r.load(object, 0, 24);
            r.store(frame, -32, exception, 24);
            r.store(object, 8, none, 8);
            let moved = r.bin(bin::ADD, 8, false, frame, Rhs::I(-32));
            r.store(frame, -8, moved, 8);
            r.place_label(foreign);
        })
    }

    /// Allocator shim entry: forwards `nargs` integer arguments to `to`.
    pub fn forward(&mut self, from: &str, to: &str, nargs: usize, ret: bool) {
        self.synth(from, |r| {
            let mut abi = r.assign();
            let slots: Vec<S> = (0..nargs).map(|_| r.param(&mut abi, 8, false)).collect();
            let c = r.cx.sym(to);
            let out = r.call_c(Callee::Sym(c), &slots, ret);
            if let Some(o) = out {
                r.op(Op { op: op::RETSET, w: 8, a: o.0, ..Default::default() });
            }
            r.op(Op { op: op::RET, ..Default::default() });
        });
    }

    pub fn empty_fn(&mut self, name: &str) {
        self.synth(name, |r| r.op(Op { op: op::RET, ..Default::default() }));
    }

    /// The C `main`, which calls `std::rt::lang_start(main, argc, argv, sigpipe)`.
    pub fn entry(&mut self, name: &str, start: Instance<'tcx>, user_main: Instance<'tcx>, sigpipe: u8) {
        self.synth(name, |r| {
            let mut abi = r.assign();
            let argc32 = r.param(&mut abi, 4, false);
            let argv = r.param(&mut abi, 8, false);
            let argc = r.ext(argc32, 4, 8, true);
            let ms = r.cx.instance_sym(user_main);
            let mainp = r.symaddr(ms, 0);
            let sp = r.konst(sigpipe as u128, 8);
            let c = r.cx.instance_sym(start);
            let out = r.call_c(Callee::Sym(c), &[mainp, argc, argv, sp], true).unwrap();
            r.op(Op { op: op::RETSET, w: 8, a: out.0, ..Default::default() });
            r.op(Op { op: op::RET, ..Default::default() });
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Record builder: no knowledge of Rust types

pub struct Raw<'a, 'tcx> {
    pub cx: &'a mut ModCx<'tcx>,
    fidx: usize,
    labels: Vec<u32>,
    first_call: usize,
    /// Landing pad label for the calls being emitted.
    pad: Option<(u32, PadAction)>,
    /// Calling conventions of this function and of the next call.
    conv: Conv,
    callee_conv: Conv,
    /// Set for a tail call: the size of the argument area it can use. Cleared if that is too small.
    tail_area: Option<u32>,
    /// Size of the stack arguments that this function removes, if it does.
    pops: Option<u32>,
    /// The next call is to a function that does.
    callee_pops: bool,
    /// Bytes used by variables that are too large for the normal part of the frame.
    huge: u64,
    /// The statement that new slots belong to, or 0 for those that outlive statements.
    scope: u32,
    /// Where the records and slots of this statement start.
    statement: (usize, usize),
    /// The record after the last label.
    label_at: usize,
    /// Temporaries whose value went elsewhere, see `retarget`.
    /// Temporaries that hold a constant.
    consts: Vec<(u32, u128)>,
    /// What the next call promises about pointers that it gets, see `values::LENT`.
    promised: Vec<(S, i64)>,
    retired: rustc_data_structures::fx::FxHashSet<u32>,
}

impl<'a, 'tcx> Raw<'a, 'tcx> {
    fn begin(cx: &'a mut ModCx<'tcx>, sym: u32) -> Self {
        let fidx = cx.m.funcs.len();
        cx.m.funcs.push(Func {
            op_start: cx.m.ops.len() as u32,
            local_start: cx.m.locals.len() as u32,
            win: !cx.m.linux as u32,
            ..Default::default()
        });
        cx.m.func_syms.push(sym);
        cx.m.func_align.push(1);
        cx.m.func_section.push(None);
        cx.m.inline.push(Inline::Small);
        cx.m.statements.push((cx.m.ops.len() as u32, 0));
        cx.m.funclets.push(u32::MAX);
        let first_call = cx.m.calls.len();
        let conv = if cx.m.linux { Conv::SysV } else { Conv::Win64 };
        let mut r = Raw { cx, fidx, labels: vec![], first_call, pad: None, conv, callee_conv: conv, tail_area: None, pops: None, callee_pops: false, huge: 0, scope: 0, statement: (0, 0), label_at: 0, consts: vec![], promised: vec![], retired: rustc_data_structures::fx::FxHashSet::default() };
        r.op(Op { op: op::FUNC, c: fidx as u32, a: u32::MAX, ..Default::default() });
        r
    }

    fn end(self) {
        let m = &mut self.cx.m;
        let f = &mut m.funcs[self.fidx];
        let start = f.op_start as usize;
        f.op_count = (m.ops.len() - start) as u32;
        f.local_count = m.locals.len() as u32 - f.local_start;
        for o in &mut m.ops[start..] {
            if matches!(o.op, op::JMP | op::BRZ | op::BRNZ | op::BREQ) {
                let t = self.labels[o.c as usize];
                assert!(t != u32::MAX, "unplaced label");
                o.c = t;
            } else if o.op == op::THUNK {
                (o.a, o.c) = (self.labels[o.a as usize], self.labels[o.c as usize]);
                assert!(o.a != u32::MAX && o.c != u32::MAX, "unplaced label");
            }
        }
        if m.locals[m.funcs[self.fidx].local_start as usize..].iter().any(|l| l.log_align > 4) {
            let funclet = m.funclets[self.fidx] as usize;
            for (i, o) in m.ops.iter_mut().enumerate().skip(start) {
                o.f |= if i < funclet { F_RSP } else { F_RBX };
            }
        }
        for &l in &self.labels {
            if l != u32::MAX && let Some(o) = m.ops.get_mut(l as usize) {
                o.f |= F_TARGET;
            }
        }
        let (f, aligned) = (self.fidx as u32, m.locals[m.funcs[self.fidx].local_start as usize..].iter().any(|l| l.log_align > 4));
        let mut foreign = false;
        for (i, o) in m.ops.iter_mut().enumerate().skip(start) {
            match o.op {
                op::RET => o.c = f,
                op::TAIL => o.b = f,
                op::FUNC => o.imm = self.huge as i64,
                op::SAVE => foreign = true,
                _ => {}
            }
            if i >= m.funclets[self.fidx] as usize {
                o.f |= F_MEM;
            }
        }
        // Variables stay in memory where registers would be in the way: of calls to functions that
        // preserve fewer, of incoming arguments, and of exceptions that Windows stops here.
        let reserved = m.funcs[self.fidx].reserved != 0;
        m.funcs[self.fidx].regs = match (m.linux, self.conv) {
            _ if aligned || foreign || reserved => 0,
            (true, _) => 5,
            (false, Conv::SysV) => 0,
            (false, _) => 7,
        };
        for c in &mut m.calls[self.first_call..] {
            if c.pad != u32::MAX {
                c.pad = self.labels[c.pad as usize];
                assert!(c.pad != u32::MAX, "unplaced landing pad");
            }
        }
        // The prologue only references the stack probe when the frame is large; interning the
        // symbol unconditionally would leave an unused undefined symbol for no_std programs.
        let bytes: u64 = m.locals[m.funcs[self.fidx].local_start as usize..]
            .iter().map(|l| l.size as u64 + (1u64 << l.log_align)).sum::<u64>() + m.funcs[self.fidx].out_area as u64;
        if bytes > i32::MAX as u64 || aligned && self.huge > 0 {
            self.cx.tcx.dcx().fatal("rustc_codegen_gpu does not support stack frames with several GiB of smaller or specially aligned variables");
        }
        if self.cx.m.linux {
            self.cx.m.ops[start].cc = 1;
        } else {
            let probe = if bytes + self.huge >= 4000 { self.cx.sym("__chkstk") } else { 0 };
            self.cx.m.ops[start].a = probe;
        }
    }

    /// A slot for two scalars of `a` and `b` bytes, the second of which is at offset `at`.
    fn pair_slot(&mut self, size: u64, align: u64, a: u64, b: u64, at: u64) -> u32 {
        let s = self.slot(at, align);
        self.cx.m.locals[s as usize].width = a as u8;
        let t = self.slot(size - at, b);
        let l = &mut self.cx.m.locals[t as usize];
        (l.width, l.glued) = (b as u8, 1);
        s
    }
    /// Where the second part of a slot starts, if it has one.
    fn split(&self, s: u32) -> Option<u32> {
        let l = &self.cx.m.locals;
        l.get(s as usize + 1).filter(|n| n.glued != 0).map(|_| l[s as usize].size)
    }
    pub fn op(&mut self, mut o: Op) {
        for (slot, off) in [(&mut o.dst, &mut o.doff), (&mut o.a, &mut o.aoff), (&mut o.b, &mut o.boff)] {
            if *off > 0 && let Some(at) = self.split(*slot) && *off >= at {
                (*slot, *off) = (*slot + 1, *off - at);
            }
        }
        // Registers are not for slots of statements that contain loops, as these are not followed.
        if matches!(o.op, op::JMP | op::BRZ | op::BRNZ | op::BREQ) && self.scope != 0
            && let at = self.labels[o.c as usize] && at != u32::MAX && at as usize >= self.statement.0
        {
            for l in &mut self.cx.m.locals[self.statement.1..] {
                l.width *= (l.scope == 0) as u8;
            }
        }
        debug_assert!(![o.dst, o.a, o.b].iter().any(|s| *s != 0 && self.retired.contains(s)) || matches!(o.op, op::STORE | op::THUNK), "use of a retired slot: {o:?}");
        self.cx.m.ops.push(o);
    }
    /// Starts a statement: slots from here on only live until the next one.
    fn next_statement(&mut self) {
        self.scope = self.cx.m.locals.len() as u32 + 1;
        self.statement = (self.cx.m.ops.len(), self.cx.m.locals.len());
        self.cx.m.statements.push((self.statement.0 as u32, self.scope));
        self.consts.clear();
    }
    /// Makes the last record write its result to `d` instead of the temporary `s`, which must not be
    /// used afterwards. Returns whether that was possible.
    fn retarget(&mut self, d: S, s: S, size: u64) -> bool {
        let m = &mut self.cx.m;
        let last = m.ops.len() - 1;
        let o = m.ops[last];
        let width = match o.op {
            op::BIN | op::SELECT | op::FBIN | op::FSQRT | op::RETGET => o.w,
            op::UN if matches!(o.cc, un::CLZ | un::CTZ | un::POPCNT) => 4,
            op::UN => o.w,
            op::CMP | op::FCMP => 1,
            op::EXT | op::F2I | op::I2F | op::F2F => o.cc,
            op::SYMADDR | op::LEA => 8,
            _ => return false,
        } as u64;
        if self.label_at > last || (o.dst, o.doff) != s || o.w > 8 && o.op != op::CMP || width != size
            || !matches!(size, 1 | 2 | 4 | 8) || m.locals[s.0 as usize].scope == 0 || d.0 == s.0
        {
            return false;
        }
        m.ops.pop();
        self.op(Op { dst: d.0, doff: d.1, ..o });
        if cfg!(debug_assertions) {
            self.retired.insert(s.0);
        }
        true
    }
    fn slot(&mut self, size: u64, align: u64) -> u32 {
        let Ok(size) = u32::try_from(size) else {
            self.cx.tcx.dcx().fatal("rustc_codegen_gpu: stack slot larger than 4 GiB")
        };
        self.cx.m.locals.push(gmir::Local {
            size,
            scope: self.scope,
            func: self.fidx as u32,
            log_align: align.max(1).trailing_zeros() as u8,
            width: if matches!(size, 1 | 2 | 4 | 8) { size as u8 } else { 0 },
            ..Default::default()
        });
        self.cx.m.locals.len() as u32 - 1
    }
    fn tmp(&mut self, size: u64) -> S {
        (self.slot(size, size.next_power_of_two().clamp(1, 16)), 0)
    }
    fn label(&mut self) -> u32 {
        self.labels.push(u32::MAX);
        self.labels.len() as u32 - 1
    }
    fn place_label(&mut self, l: u32) {
        self.labels[l as usize] = self.cx.m.ops.len() as u32;
        self.label_at = self.cx.m.ops.len();
    }
    fn jmp(&mut self, l: u32) {
        self.op(Op { op: op::JMP, c: l, ..Default::default() });
    }
    fn br(&mut self, kind: u8, a: S, w: u64, l: u32) {
        self.op(Op { op: kind, w: w as u8, a: a.0, aoff: a.1, c: l, ..Default::default() });
    }
    fn trap(&mut self) {
        self.op(Op { op: op::TRAP, ..Default::default() });
    }
    fn konst_to(&mut self, d: S, v: u128, size: u64) {
        let mut i = 0;
        while i < size {
            let mut w = (size - i).min(8);
            if !w.is_power_of_two() {
                w = 1 << w.ilog2();
            }
            let part = (v >> (8 * i)) as u64;
            let imm = if w == 8 { part } else { part & ((1 << (8 * w)) - 1) };
            self.op(Op { op: op::CONST, w: w as u8, dst: d.0, doff: d.1 + i as u32, imm: imm as i64, ..Default::default() });
            i += w;
        }
    }
    fn konst(&mut self, v: u128, size: u64) -> S {
        let d = self.tmp(size);
        self.konst_to(d, v, size);
        if self.scope != 0 {
            self.consts.push((d.0, v));
        }
        d
    }
    fn symaddr(&mut self, sym: u32, add: i64) -> S {
        let d = self.tmp(8);
        if i32::try_from(add).is_ok() {
            self.op(Op { op: op::SYMADDR, dst: d.0, c: sym, imm: add, ..Default::default() });
            d
        } else {
            self.op(Op { op: op::SYMADDR, dst: d.0, c: sym, ..Default::default() });
            self.bin(bin::ADD, 8, false, d, Rhs::I(add))
        }
    }
    fn bin_to(&mut self, d: S, o: u8, cc: u8, w: u64, sg: bool, a: S, b: Rhs, c: u32) {
        let mut r = Op { op: o, w: w as u8, cc, f: sg as u8, dst: d.0, doff: d.1, a: a.0, aoff: a.1, c, ..Default::default() };
        match b {
            Rhs::S(s) => (r.b, r.boff) = s,
            Rhs::I(i) => {
                r.f |= F_BIMM;
                r.imm = i;
            }
        }
        self.op(r);
    }
    fn bin(&mut self, k: u8, w: u64, sg: bool, a: S, b: Rhs) -> S {
        if let (bin::MUL, 1..=8, Rhs::I(i @ 1..)) = (k, w, &b) && i.count_ones() == 1 {
            let by = i.trailing_zeros() as i64;
            return if by == 0 { a } else { self.bin(bin::SHL, w, sg, a, Rhs::I(by)) };
        }
        let d = self.tmp(w);
        self.bin_to(d, op::BIN, k, w, sg, a, b, 0);
        d
    }
    /// Pointer to the C++ exception object of a Rust panic; goes to `foreign` for other exceptions.
    /// `panic_unwind` defines the object: a pointer that identifies it, and the boxed payload. When a
    /// filter stops the unwinding, the C++ runtime destroys the object, which aborts the program
    /// unless the payload was taken out, leaving null.
    fn rust_panic(&mut self, record: S, foreign: u32) -> S {
        let object = self.load(record, 40, 8);
        self.br(op::BRZ, object, 8, foreign);
        // ThrowInfo -> CatchableTypeArray -> CatchableType -> TypeDescriptor, by offsets from the
        // start of the module that threw.
        let (mut at, base) = (self.load(record, 48, 8), self.load(record, 56, 8));
        for field in [12, 4, 4] {
            let offset = self.load(at, field, 4);
            let offset = self.ext(offset, 4, 8, false);
            at = self.bin(bin::ADD, 8, false, base, Rhs::S(offset));
        }
        for (start, size, text) in [(16, 8, "rust_pan"), (24, 2, "ic"), (26, 1, "\0")] {
            let part = self.load(at, start, size);
            let mut bytes = [0; 8];
            bytes[..text.len()].copy_from_slice(text.as_bytes());
            let same = self.cmp(cmp::EQ, size, false, part, Rhs::I(i64::from_le_bytes(bytes)));
            self.br(op::BRZ, same, 1, foreign);
        }
        object
    }
    fn cmp(&mut self, k: u8, w: u64, sg: bool, a: S, b: Rhs) -> S {
        let d = self.tmp(1);
        self.bin_to(d, op::CMP, k, w, sg, a, b, 0);
        d
    }
    fn un(&mut self, k: u8, w: u64, a: S) -> S {
        let d = self.tmp(w.max(4));
        self.op(Op { op: op::UN, w: w as u8, cc: k, dst: d.0, a: a.0, aoff: a.1, ..Default::default() });
        d
    }
    fn ext(&mut self, a: S, from: u64, to: u64, sg: bool) -> S {
        let d = self.tmp(to);
        self.op(Op { op: op::EXT, w: from as u8, cc: to as u8, f: sg as u8, dst: d.0, a: a.0, aoff: a.1, ..Default::default() });
        d
    }
    fn select(&mut self, cond: S, w: u64, a: S, b: S) -> S {
        // The condition field has no offset, so it must sit at the start of its slot.
        let c = if cond.1 == 0 { cond } else { self.ext(cond, 1, 1, false) };
        let d = self.tmp(w);
        self.op(Op { op: op::SELECT, w: w as u8, dst: d.0, a: a.0, aoff: a.1, b: b.0, boff: b.1, c: c.0, ..Default::default() });
        d
    }
    fn lea(&mut self, a: S) -> S {
        let d = self.tmp(8);
        self.op(Op { op: op::LEA, dst: d.0, a: a.0, aoff: a.1, ..Default::default() });
        d
    }
    fn load(&mut self, p: S, off: i64, size: u64) -> S {
        let d = self.tmp(size);
        self.load_to(d, p, off, size);
        d
    }
    fn load_to(&mut self, d: S, p: S, off: i64, size: u64) {
        self.op(Op { op: op::LOAD, dst: d.0, doff: d.1, a: p.0, aoff: p.1, imm: off, c: size as u32, ..Default::default() });
    }
    fn store(&mut self, p: S, off: i64, v: S, size: u64) {
        self.op(Op { op: op::STORE, a: p.0, aoff: p.1, b: v.0, boff: v.1, imm: off, c: size as u32, ..Default::default() });
    }
    fn copy(&mut self, d: S, s: S, size: u64) {
        if size == 16 && d != s && d.0 != s.0 && [d, s].iter().any(|x| x.1 == 0 && self.split(x.0) == Some(8)) {
            self.copy(d, s, 8);
            self.copy((d.0, d.1 + 8), (s.0, s.1 + 8), 8);
        } else if d != s && size > 0 {
            self.op(Op { op: op::COPY, dst: d.0, doff: d.1, a: s.0, aoff: s.1, c: size as u32, ..Default::default() });
        }
    }
    /// What ordinary functions use on this platform.
    fn default_conv(&self) -> Conv {
        if self.cx.m.linux { Conv::SysV } else { Conv::Win64 }
    }
    fn assign(&self) -> Assign {
        Assign::new(self.conv)
    }
    fn param(&mut self, abi: &mut Assign, w: u64, float: bool) -> S {
        let d = self.tmp(w);
        let l = abi.next(w, float);
        self.param_to(d, w, l);
        d
    }
    fn param_to(&mut self, d: S, w: u64, l: Loc) {
        let o = Op { op: op::PARAM, w: w as u8, dst: d.0, doff: d.1, ..Default::default() };
        self.op(match l {
            Loc::Gpr(r) => Op { cc: r, ..o },
            Loc::Xmm(r) => Op { cc: r, f: F_FLOAT, ..o },
            // Above the saved rbp and the return address.
            Loc::Stack(at) => Op { c: at + 16, f: F_STACK, ..o },
        });
    }

    fn call_raw(&mut self, callee: Callee, args: &[Arg]) {
        self.call_with(callee, args, false)
    }

    /// Loads arguments and calls.
    fn call_with(&mut self, callee: Callee, args: &[Arg], variadic: bool) {
        // The calls made while preparing the arguments are ordinary ones.
        let usual = self.default_conv();
        let conv = std::mem::replace(&mut self.callee_conv, usual);
        let mut abi = Assign::new(conv);
        let pops = std::mem::take(&mut self.callee_pops);
        let promised = std::mem::take(&mut self.promised);
        // Functions that remove their arguments can be given another size of them.
        let tail = self.tail_area.filter(|_| !pops);
        let (mut regs, mut stack) = (vec![], vec![]);
        // Another argument can be the same pointer without that promise.
        let single = |s: S| args.iter().filter(|a| matches!(a, Arg::Val(x, ..) if *x == s)).count() == 1;
        for &a in args {
            let mut put = |s: S, w: u64, f: u8, l: Loc| {
                let mut o = Op { op: op::ARG, w: w as u8, f: f & F_SIGNED, a: s.0, aoff: s.1, ..Default::default() };
                if let Some(p) = promised.iter().find(|p| p.0 == s && w == 8 && single(s)) { o.imm = p.1 }
                if !matches!(l, Loc::Xmm(_)) && w <= 8 && s.1 == 0
                    && let Some(&(_, v)) = self.consts.iter().rev().take(8).find(|c| c.0 == s.0)
                {
                    let imm = if f & F_SIGNED != 0 { sext(v, w) } else { (v & (u128::MAX >> (128 - 8 * w))) as i64 };
                    (o.a, o.aoff, o.f, o.imm) = (0, 0, o.f | F_BIMM, imm);
                }
                match l {
                    Loc::Gpr(r) => regs.push(Op { cc: r, ..o }),
                    Loc::Xmm(r) => regs.push(Op { cc: r, f: F_FLOAT, ..o }),
                    // A tail call overwrites the arguments of this function.
                    Loc::Stack(at) if tail.is_some() => stack.push(Op { c: at + 16, cc: 1, f: o.f | F_STACK, ..o }),
                    Loc::Stack(at) => stack.push(Op { c: at, f: o.f | F_STACK, ..o }),
                }
            };
            match a {
                Arg::Val(s, w, f) => {
                    let l = abi.next(w, f & F_FLOAT != 0);
                    put(s, w, f, l);
                    if variadic && conv != Conv::SysV && let Loc::Xmm(i) = l {
                        // Win64 variadic callees read floats from the integer registers.
                        put(s, w, 0, Loc::Gpr([1, 2, 8, 9][i as usize]));
                    }
                }
                Arg::Pair(s) => {
                    let [lo, hi] = abi.pair();
                    put(s, 8, 0, lo);
                    put((s.0, s.1 + 8), 8, 0, hi);
                }
                Arg::ByVal(p, size, align) => {
                    let c = abi.stack_offset(size, align);
                    let d = self.tmp(8);
                    let (cc, c) = if tail.is_some() { (0, c + 16) } else { (1, c) };
                    self.op(Op { op: op::LEA, f: F_STACK, cc, c, dst: d.0, ..Default::default() });
                    if size <= INLINE_COPY {
                        let t = self.load(p, 0, size);
                        self.store(d, 0, t, size);
                    } else {
                        // Uses registers only, so it cannot disturb the outgoing stack area.
                        let n = self.konst(size as u128, 8);
                        self.call_lib("memcpy", &[d, p, n], false);
                    }
                }
            }
        }
        // Stack arguments go first: loading them uses rax, never an argument register.
        for o in stack.into_iter().chain(regs) {
            self.op(o);
        }
        if variadic && conv == Conv::SysV {
            self.op(Op { op: op::SETAL, c: abi.floats as u32, ..Default::default() });
        }
        if let Some(area) = tail {
            if abi.area() > area {
                self.tail_area = None;
            }
            let o = Op { op: op::TAIL, ..Default::default() };
            return self.op(match callee {
                Callee::Sym(c) => Op { c, ..o },
                Callee::Ptr(p) => Op { cc: 1, a: p.0, aoff: p.1, ..o },
            });
        }
        let f = &mut self.cx.m.funcs[self.fidx];
        f.out_area = f.out_area.max(abi.area());
        let size = abi.area().next_multiple_of(16);
        if self.tail_area.is_some() {
            let o = Op { op: op::TAIL, w: 1, imm: size as i64 | (self.pops.unwrap() as i64) << 32, ..Default::default() };
            return self.op(match callee {
                Callee::Sym(c) => Op { c, ..o },
                Callee::Ptr(p) => Op { cc: 1, a: p.0, aoff: p.1, ..o },
            });
        }
        let imm = if pops { size as i64 } else { 0 };
        if self.cx.unwinds {
            let (pad, action) = self.pad.unwrap_or((u32::MAX, PadAction::Cleanup));
            let op = self.cx.m.ops.len() as u32;
            self.cx.m.calls.push(CallSite { op, pad, action });
            if self.pad.is_some() {
                self.cx.need_personality();
            }
        }
        self.op(match callee {
            Callee::Sym(c) => Op { op: op::CALL, c, imm, ..Default::default() },
            Callee::Ptr(p) => Op { op: op::CALLP, a: p.0, aoff: p.1, imm, ..Default::default() },
        });
    }
    fn retget(&mut self, d: S, w: u64, reg: u8, f: u8) {
        self.op(Op { op: op::RETGET, w: w as u8, cc: reg, f, dst: d.0, doff: d.1, ..Default::default() });
    }
    /// Call taking and returning only pointer-sized integers.
    fn call_c(&mut self, callee: Callee, args: &[S], ret: bool) -> Option<S> {
        let a: Vec<_> = args.iter().map(|&s| Arg::Val(s, 8, 0)).collect();
        self.call_raw(callee, &a);
        ret.then(|| {
            let d = self.tmp(8);
            self.retget(d, 8, 0, 0);
            d
        })
    }
    fn call_lib(&mut self, name: &str, args: &[S], ret: bool) -> Option<S> {
        let c = self.cx.sym(name);
        self.promised = match name {
            "memcpy" | "memmove" => vec![(args[0], LENT), (args[1], FROZEN)],
            "memset" => vec![(args[0], LENT)],
            _ => vec![],
        };
        self.call_c(Callee::Sym(c), args, ret)
    }
}

// ---------------------------------------------------------------------------------------------
// MIR function lowering

/// Variables of this size have their own part of the frame: the distance to them may not fit into 32 bits.
const HUGE: u64 = 1 << 30;

pub struct Fx<'a, 'tcx> {
    /// Whether the frame contains the stack protector's value.
    guard: bool,
    r: Raw<'a, 'tcx>,
    tcx: TyCtxt<'tcx>,
    instance: Instance<'tcx>,
    mir: &'tcx Body<'tcx>,
    abi: &'tcx FnAbi<'tcx, Ty<'tcx>>,
    locals: Vec<Place<'tcx>>,
    blocks: Vec<u32>,
    ret_ptr: Option<S>,
    /// Exception being cleaned up.
    exc: Option<S>,
    /// Landing pads that are still to be emitted, and whether cleanup code uses them.
    pads: Vec<(UnwindAction, bool, u32)>,
    /// The block being lowered is cleanup code.
    in_cleanup: bool,
    /// Holds the caller's registers in a Win64 function on Linux.
    saved: Option<u32>,
    /// Pointers to the arguments that the caller passed in memory, for reuse by tail calls.
    arg_ptrs: Vec<Option<S>>,
    /// Size of the caller's argument area.
    arg_area: u32,
    /// The call being lowered is a tail call.
    tail: bool,
    /// Which arguments of the next call are variables that nothing uses afterwards, so that the
    /// callee can have them without a copy.
    moved: Vec<bool>,
    caller_loc: Option<V<'tcx>>,
    span: Span,
    /// The inlined call or block in the debug info for each source scope.
    sites: Vec<u32>,
}

impl<'a, 'tcx> std::ops::Deref for Fx<'a, 'tcx> {
    type Target = Raw<'a, 'tcx>;
    fn deref(&self) -> &Self::Target {
        &self.r
    }
}
impl std::ops::DerefMut for Fx<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.r
    }
}

fn is_signed(ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Int(_))
}
fn float_size(ty: Ty<'_>) -> Option<u64> {
    match ty.kind() {
        ty::Float(FloatTy::F32) => Some(4),
        ty::Float(FloatTy::F64) => Some(8),
        ty::Float(FloatTy::F16) => Some(2),
        ty::Float(FloatTy::F128) => Some(16),
        _ => None,
    }
}
fn sext(v: u128, size: u64) -> i64 {
    let sh = 64 - 8 * size.min(8);
    ((v as u64) << sh) as i64 >> sh
}

pub fn lower_fn<'tcx>(cx: &mut ModCx<'tcx>, instance: Instance<'tcx>, linkage: Linkage) {
    let tcx = cx.tcx;
    let mir = tcx.instance_mir(instance.def);
    let sym = cx.instance_sym(instance);
    cx.m.syms[sym as usize].linkage = linkage;
    let abi = cx.fn_abi_of_instance(instance, ty::List::empty());
    let mut r = Raw::begin(cx, sym);
    let blocks = mir.basic_blocks.iter().map(|_| r.label()).collect();
    let returns = abi.ret.layout.ty;
    let args: Vec<_> = abi.args.iter().map(|a| a.layout.ty).collect();
    let mut fx = Fx {
        guard: false, r, tcx, instance, mir, abi, blocks, locals: vec![], ret_ptr: None, exc: None, pads: vec![], saved: None, arg_ptrs: vec![], arg_area: 0, tail: false, moved: vec![], in_cleanup: false, caller_loc: None, span: mir.span, sites: vec![],
    };
    let info = SourceInfo::outermost(mir.span);
    fx.debug_sites();
    fx.mark_line_at(info, fx.r.cx.m.funcs.last().unwrap().op_start);
    if fx.prologue() {
        fx.debug_variables();
        fx.place_guard();
        fx.body();
    }
    fx.r.end();
    if cx.m.debug.is_some() {
        let f = cx.m.funcs.len() as u32 - 1;
        let name = cx.subject(instance);
        let full = cx.m.debug.as_ref().unwrap().full;
        let ret = (full && !returns.is_unit()).then(|| cx.type_id(returns));
        // Debuggers on Windows crash if arrays of bytes or of empty values are in this list (see
        // rust-lang/rust#40477).
        let args = if full && !cx.m.linux {
            args.into_iter().map(|t| {
                let t = match t.kind() {
                    ty::Array(e, _) if e == tcx.types.u8 || cx.layout_of(e).is_zst() => Ty::new_imm_ptr(tcx, e),
                    _ => t,
                };
                cx.type_id(t)
            }).collect()
        } else {
            vec![]
        };
        let d = cx.m.debug.as_mut().unwrap();
        d.subjects[name as usize].ret = ret;
        d.subjects[name as usize].args = args;
        d.names.insert(f, name);
    }
}

impl<'a, 'tcx> Fx<'a, 'tcx> {
    fn mono<T: TypeFoldable<TyCtxt<'tcx>> + Copy>(&self, v: T) -> T {
        self.instance.instantiate_mir_and_normalize_erasing_regions(
            self.tcx, env(), ty::EarlyBinder::bind(self.tcx, v),
        )
    }
    fn layout(&self, ty: Ty<'tcx>) -> TyAndLayout<'tcx> {
        self.r.cx.layout_of(ty)
    }
    fn field_layout(&self, l: TyAndLayout<'tcx>, i: usize) -> TyAndLayout<'tcx> {
        l.field(&*self.r.cx, i)
    }
    fn has_meta(&self, ty: Ty<'tcx>) -> bool {
        self.tcx.type_has_metadata(ty, env())
    }
    fn unsup(&mut self, what: &str) {
        self.r.cx.unsupported(self.span, what);
        self.trap();
    }
    fn block(&self, bb: BasicBlock) -> u32 {
        self.blocks[bb.index()]
    }

    // --- places and values ---

    /// Offsets and sizes of the scalars in a pair.
    fn halves(&self, l: TyAndLayout<'tcx>) -> Option<[(u64, u64); 2]> {
        let BackendRepr::ScalarPair { a, b, b_offset } = l.backend_repr else { return None };
        Some([(0, a.size(&*self.r.cx).bytes()), (b_offset.bytes(), b.size(&*self.r.cx).bytes())])
    }
    fn stack(&mut self, layout: TyAndLayout<'tcx>) -> Place<'tcx> {
        let (size, align) = (layout.size.bytes(), layout.align.bytes());
        if size >= HUGE && align <= 16 {
            self.r.huge += size.next_multiple_of(16);
            let (p, b, at) = (self.tmp(8), self.r.fidx as u32, self.r.huge);
            self.op(Op { op: op::LEA, f: F_STACK, cc: 2, dst: p.0, b, imm: -(at as i64), ..Default::default() });
            return Place { base: Base::Ptr(p), off: 0, meta: None, layout };
        }
        let s = match self.halves(layout) {
            Some([(_, a), (at, b)]) if align <= 16 && a <= 8 && b <= 8 && at == a.next_multiple_of(b) && align >= b => {
                self.pair_slot(size, align, a, b, at)
            }
            _ => self.slot(size, align),
        };
        Place { base: Base::Slot(s), off: 0, meta: None, layout }
    }
    fn at(&self, s: S, layout: TyAndLayout<'tcx>) -> Place<'tcx> {
        Place { base: Base::Slot(s.0), off: s.1 as i64, meta: None, layout }
    }
    fn val(&self, s: S, layout: TyAndLayout<'tcx>) -> V<'tcx> {
        V { layout, k: Kind::Mem(self.at(s, layout)) }
    }
    fn imm(&self, v: u128, layout: TyAndLayout<'tcx>) -> V<'tcx> {
        V { layout, k: Kind::Imm(v) }
    }
    fn read(&self, p: Place<'tcx>) -> V<'tcx> {
        V { layout: p.layout, k: Kind::Mem(p) }
    }

    /// Address of a place, in a slot.
    fn addr(&mut self, p: Place<'tcx>) -> S {
        match p.base {
            Base::Slot(s) => self.lea((s, p.off as u32)),
            Base::Ptr(s) if p.off == 0 => s,
            Base::Ptr(s) => self.bin(bin::ADD, 8, false, s, Rhs::I(p.off)),
        }
    }

    /// Makes `size` bytes of `v` starting at `off` available in a slot.
    fn part(&mut self, v: V<'tcx>, off: u64, size: u64) -> S {
        match v.k {
            Kind::Imm(i) => self.konst(i.checked_shr(8 * off as u32).unwrap_or(0), size),
            Kind::Mem(p) => match p.base {
                Base::Slot(s) => (s, (p.off + off as i64) as u32),
                Base::Ptr(s) => self.load(s, p.off + off as i64, size),
            },
        }
    }
    fn scalar(&mut self, v: V<'tcx>) -> S {
        self.part(v, 0, v.layout.size.bytes())
    }
    fn rhs(&mut self, v: V<'tcx>, signed: bool) -> Rhs {
        let size = v.layout.size.bytes();
        match v.k {
            Kind::Imm(i) if size <= 8 => Rhs::I(if signed { sext(i, size) } else { i as i64 }),
            _ => Rhs::S(self.scalar(v)),
        }
    }
    fn pair(&mut self, v: V<'tcx>) -> (S, S) {
        let BackendRepr::ScalarPair { a, b, b_offset } = v.layout.backend_repr else {
            rustc_span::bug!("expected scalar pair, got {:?}", v.layout)
        };
        let (sa, sb) = (a.size(&*self.r.cx).bytes(), b.size(&*self.r.cx).bytes());
        (self.part(v, 0, sa), self.part(v, b_offset.bytes(), sb))
    }

    fn write(&mut self, d: Place<'tcx>, v: V<'tcx>) {
        // Transmutes may disagree on layout but never on size.
        let n = v.layout.size.bytes().min(d.layout.size.bytes());
        if n == 0 {
            return;
        }
        // Pairs are copied by scalar, so that each can be in a register.
        if let Kind::Mem(m) = v.k
            && let Some(halves) = self.halves(v.layout)
            && v.layout.size == d.layout.size
        {
            let whole = |p: Place<'tcx>| if let Base::Slot(s) = p.base { s } else { u32::MAX };
            // Loads that would overwrite their own pointer, and moves within a slot, take a detour.
            let detour = match (d.base, m.base) {
                (Base::Slot(a), Base::Ptr((p, _))) => p == a || p == a + 1,
                _ => whole(d) == whole(m),
            };
            let parts = halves.map(|(off, size)| {
                if !detour {
                    return None;
                }
                let t = self.tmp(size);
                let s = self.part(v, off, size);
                self.copy(t, s, size);
                Some(t)
            });
            for ((off, size), t) in halves.into_iter().zip(parts) {
                let s = match (t, d.base, m.base) {
                    (Some(t), ..) => t,
                    (_, Base::Slot(a), Base::Ptr(p)) => {
                        self.load_to((a, (d.off + off as i64) as u32), p, m.off + off as i64, size);
                        continue;
                    }
                    _ => self.part(v, off, size),
                };
                match d.base {
                    Base::Slot(a) => self.copy((a, (d.off + off as i64) as u32), s, size),
                    Base::Ptr(p) => self.store(p, d.off + off as i64, s, size),
                }
            }
            return;
        }
        match (d.base, v.k) {
            (Base::Slot(s), Kind::Imm(i)) => self.konst_to((s, d.off as u32), i, n),
            (Base::Ptr(p), Kind::Imm(i)) => {
                let v = sext(i, n.min(8));
                if matches!(n, 1 | 2 | 4 | 8) && v == v as i32 as i64 {
                    let (a, aoff) = p;
                    return self.op(Op { op: op::STORE, f: F_BIMM, a, aoff, b: v as u32, imm: d.off, c: n as u32, ..Default::default() });
                }
                let t = self.konst(i, n);
                self.store(p, d.off, t, n);
            }
            (_, Kind::Mem(m)) if n > INLINE_COPY => {
                let (da, sa) = (self.addr(d), self.addr(m));
                let len = self.konst(n as u128, 8);
                self.call_lib("memcpy", &[da, sa, len], false);
            }
            (Base::Slot(a), Kind::Mem(m)) => match m.base {
                Base::Slot(b) => self.copy((a, d.off as u32), (b, m.off as u32), n),
                Base::Ptr(p) => self.load_to((a, d.off as u32), p, m.off, n),
            },
            (Base::Ptr(p), Kind::Mem(m)) => {
                let s = match m.base {
                    Base::Slot(b) => (b, m.off as u32),
                    Base::Ptr(q) => self.load(q, m.off, n),
                };
                self.store(p, d.off, s, n);
            }
        }
    }
    /// Writes the result of an operation, in a temporary that is not needed anymore.
    fn write_s(&mut self, d: Place<'tcx>, s: S) {
        if let Base::Slot(x) = d.base && self.retarget((x, d.off as u32), s, d.layout.size.bytes()) {
            return;
        }
        let v = self.val(s, d.layout);
        self.write(d, v);
    }
    fn write_pair(&mut self, d: Place<'tcx>, a: S, b: S) {
        let Some([(_, na), (at, nb)]) = self.halves(d.layout) else {
            rustc_span::bug!("write_pair to {:?}", d.layout)
        };
        if let Base::Slot(s) = d.base && ![s, s + 1].contains(&b.0) {
            self.copy((s, d.off as u32), a, na);
            return self.copy((s, (d.off + at as i64) as u32), b, nb);
        }
        let t = self.stack(d.layout);
        let Base::Slot(ts) = t.base else { unreachable!() };
        self.copy((ts, 0), a, na);
        self.copy((ts, at as u32), b, nb);
        let v = self.read(t);
        self.write(d, v);
    }

    fn deref(&mut self, p: Place<'tcx>) -> Place<'tcx> {
        let inner = self.layout(p.layout.ty.builtin_deref(true).expect("deref of non-pointer"));
        let v = self.read(p);
        let ptr = self.part(v, 0, 8);
        let meta = self.has_meta(inner.ty).then(|| self.part(v, 8, 8));
        Place { base: Base::Ptr(ptr), off: 0, meta, layout: inner }
    }

    fn field(&mut self, p: Place<'tcx>, i: usize) -> Place<'tcx> {
        let fl = self.field_layout(p.layout, i);
        let off = p.layout.fields.offset(i).bytes();
        let meta = if self.has_meta(fl.ty) { p.meta } else { None };
        let static_off = fl.is_sized() || off == 0
            || matches!(fl.ty.kind(), ty::Slice(_) | ty::Str | ty::Foreign(_));
        if static_off {
            return Place { off: p.off + off as i64, meta, layout: fl, ..p };
        }
        // The offset of a dyn tail depends on its runtime alignment.
        let (_, mut align) = self.size_align(fl, p.meta);
        if let ty::Adt(d, _) = p.layout.ty.kind()
            && let Some(pack) = d.repr().pack
        {
            align = self.bin(bin::MIN, 8, false, align, Rhs::I(pack.bytes() as i64));
        }
        let o = self.konst(off as u128, 8);
        let o = self.align_up(o, align);
        let base = self.addr(p);
        let ptr = self.bin(bin::ADD, 8, false, base, Rhs::S(o));
        Place { base: Base::Ptr(ptr), off: 0, meta, layout: fl }
    }

    fn align_up(&mut self, v: S, align: S) -> S {
        let m = self.bin(bin::SUB, 8, false, align, Rhs::I(1));
        let t = self.bin(bin::ADD, 8, false, v, Rhs::S(m));
        let n = self.un(un::NEG, 8, align);
        self.bin(bin::AND, 8, false, t, Rhs::S(n))
    }

    fn elem_layout(&mut self, p: Place<'tcx>) -> TyAndLayout<'tcx> {
        match p.layout.ty.kind() {
            ty::Array(t, _) | ty::Slice(t) => self.layout(t),
            _ => rustc_span::bug!("index into {:?}", p.layout.ty),
        }
    }
    fn index_const(&mut self, p: Place<'tcx>, i: u64) -> Place<'tcx> {
        let el = self.elem_layout(p);
        Place { off: p.off + (el.size.bytes() * i) as i64, meta: None, layout: el, ..p }
    }
    fn index(&mut self, p: Place<'tcx>, i: S) -> Place<'tcx> {
        let el = self.elem_layout(p);
        let base = self.addr(p);
        let o = self.bin(bin::MUL, 8, false, i, Rhs::I(el.size.bytes() as i64));
        let ptr = self.bin(bin::ADD, 8, false, base, Rhs::S(o));
        Place { base: Base::Ptr(ptr), off: 0, meta: None, layout: el }
    }

    fn place(&mut self, pl: mir::Place<'tcx>) -> Place<'tcx> {
        let mut p = self.locals[pl.local.index()];
        for e in pl.projection {
            p = match e {
                PlaceElem::Deref => self.deref(p),
                PlaceElem::Field(f, _) => self.field(p, f.index()),
                PlaceElem::Downcast(_, v) => Place { layout: p.layout.for_variant(&*self.r.cx, v), ..p },
                PlaceElem::Index(l) => {
                    let iv = self.read(self.locals[l.index()]);
                    let i = self.scalar(iv);
                    self.index(p, i)
                }
                PlaceElem::ConstantIndex { offset, from_end, .. } => match (from_end, p.layout.ty.kind()) {
                    (false, _) => self.index_const(p, offset),
                    (true, ty::Array(_, n)) => {
                        let n = self.mono(n).try_to_target_usize(self.tcx).unwrap();
                        self.index_const(p, n - offset)
                    }
                    (true, _) => {
                        let i = self.bin(bin::SUB, 8, false, p.meta.unwrap(), Rhs::I(offset as i64));
                        self.index(p, i)
                    }
                },
                PlaceElem::Subslice { from, to, from_end } => {
                    let el = self.elem_layout(p);
                    let off = p.off + (el.size.bytes() * from) as i64;
                    if let ty::Array(t, _) = p.layout.ty.kind() {
                        let l = self.layout(Ty::new_array(self.tcx, t, to - from));
                        Place { off, layout: l, ..p }
                    } else {
                        assert!(from_end);
                        let m = self.bin(bin::SUB, 8, false, p.meta.unwrap(), Rhs::I((from + to) as i64));
                        Place { off, meta: Some(m), ..p }
                    }
                }
                PlaceElem::UnwrapUnsafeBinder(t) => {
                    let t = self.mono(t);
                    Place { layout: self.layout(t), ..p }
                }
                PlaceElem::Wrap(k) => {
                    let t = self.mono(k.wrap_type(self.tcx, p.layout.ty));
                    Place { layout: self.layout(t), ..p }
                }
                PlaceElem::View(_) => {
                    self.unsup("view types");
                    p
                }
                PlaceElem::PhantomDeref | PlaceElem::OpaqueCast(_) => rustc_span::bug!("{e:?} in codegen"),
            };
        }
        p
    }

    fn operand(&mut self, o: &Operand<'tcx>) -> V<'tcx> {
        match o {
            Operand::Copy(p) | Operand::Move(p) => {
                let p = self.place(*p);
                self.read(p)
            }
            Operand::Constant(c) => {
                let cv = self.mono(c.const_);
                let val = cv.eval(self.tcx, env(), c.span).expect("erroneous constant missed by collector");
                self.constant(val, cv.ty())
            }
            Operand::RuntimeChecks(c) => {
                let l = self.layout(self.tcx.types.bool);
                self.imm(c.value(self.tcx.sess) as u128, l)
            }
        }
    }

    fn constant(&mut self, c: ConstValue, ty: Ty<'tcx>) -> V<'tcx> {
        let layout = self.layout(ty);
        if layout.is_zst() {
            let p = self.stack(layout);
            return self.read(p);
        }
        match c {
            ConstValue::ZeroSized => unreachable!(),
            ConstValue::Scalar(CScalar::Int(i)) => self.imm(i.to_bits(i.size()), layout),
            ConstValue::Scalar(CScalar::Ptr(ptr, _)) => {
                let (prov, off) = ptr.prov_and_relative_offset();
                let id = prov.alloc_id();
                if let GlobalAlloc::Memory(a) = self.tcx.global_alloc(id)
                    && a.inner().len() == 0
                {
                    return self.imm(a.inner().align.bytes().wrapping_add(off.bytes()) as u128, layout);
                }
                if let GlobalAlloc::Static(def) = self.tcx.global_alloc(id)
                    && self.r.cx.dll_import(def)
                {
                    let name = self.tcx.symbol_name(Instance::mono(self.tcx, def)).name;
                    let pointer = self.r.cx.sym(&format!("__imp_{name}"));
                    let pointer = self.symaddr(pointer, 0);
                    let mut s = self.load(pointer, 0, 8);
                    if off.bytes() != 0 {
                        s = self.bin(bin::ADD, 8, false, s, Rhs::I(off.bytes() as i64));
                    }
                    return self.val(s, layout);
                }
                match self.r.cx.global_sym(id) {
                    None => self.imm(off.bytes() as u128, layout),
                    Some(s) => {
                        let s = self.symaddr(s, off.bytes() as i64);
                        self.val(s, layout)
                    }
                }
            }
            ConstValue::Indirect { alloc_id, offset } => {
                let s = self.r.cx.alloc_sym(alloc_id);
                let p = self.symaddr(s, 0);
                V { layout, k: Kind::Mem(Place { base: Base::Ptr(p), off: offset.bytes() as i64, meta: None, layout }) }
            }
            ConstValue::Slice { alloc_id, meta } => {
                let s = self.r.cx.alloc_sym(alloc_id);
                let p = self.symaddr(s, 0);
                let n = self.konst(meta as u128, 8);
                let t = self.stack(layout);
                self.write_pair(t, p, n);
                self.read(t)
            }
        }
    }

    /// (size, align) of a possibly unsized value, as pointer-sized slots.
    fn size_align(&mut self, l: TyAndLayout<'tcx>, meta: Option<S>) -> (S, S) {
        if l.is_sized() {
            return (self.konst(l.size.bytes() as u128, 8), self.konst(l.align.bytes() as u128, 8));
        }
        match l.ty.kind() {
            ty::Dynamic(..) => {
                let vt = meta.unwrap();
                (self.load(vt, 8 * ty::COMMON_VTABLE_ENTRIES_SIZE as i64, 8),
                 self.load(vt, 8 * ty::COMMON_VTABLE_ENTRIES_ALIGN as i64, 8))
            }
            ty::Slice(_) | ty::Str => {
                let u = self.field_layout(l, 0);
                (self.bin(bin::MUL, 8, false, meta.unwrap(), Rhs::I(u.size.bytes() as i64)),
                 self.konst(u.align.bytes() as u128, 8))
            }
            ty::Adt(..) | ty::Tuple(..) => {
                let i = l.fields.count() - 1;
                let fl = self.field_layout(l, i);
                let (us, mut ua) = self.size_align(fl, meta);
                if let ty::Adt(d, _) = l.ty.kind()
                    && let Some(pack) = d.repr().pack
                {
                    ua = self.bin(bin::MIN, 8, false, ua, Rhs::I(pack.bytes() as i64));
                }
                let al = self.bin(bin::MAX, 8, false, ua, Rhs::I(l.align.bytes() as i64));
                let sz = self.bin(bin::ADD, 8, false, us, Rhs::I(l.fields.offset(i).bytes() as i64));
                (self.align_up(sz, al), al)
            }
            _ => {
                let msg = full_names(|| format!("attempted to compute the size or alignment of extern type `{}`", l.ty));
                self.panic_str(&msg);
                (self.konst(0, 8), self.konst(1, 8))
            }
        }
    }

    // --- prologue / epilogue ---

    fn is_float(&self, s: Scalar) -> bool {
        matches!(s.primitive(), Primitive::Float(_))
    }
    fn scalar_flags(&self, s: Scalar) -> u8 {
        if self.is_float(s) { F_FLOAT }
        else if matches!(s.primitive(), Primitive::Int(_, rustc_abi::Signedness::Signed)) { F_SIGNED }
        else { 0 }
    }
    /// Register-sized parts of a directly passed value.
    fn scalar_parts(&mut self, l: TyAndLayout<'tcx>) -> Vec<Part> {
        let c = &*self.r.cx;
        let scalars = match l.backend_repr {
            BackendRepr::Scalar(a) => vec![(0, a)],
            BackendRepr::ScalarPair { a, b, b_offset } => vec![(0, a), (b_offset.bytes(), b)],
            _ => rustc_span::bug!("{l:?} is not passed as scalars"),
        };
        let mut out = vec![];
        for (off, s) in scalars {
            let (size, f) = (s.size(c).bytes(), self.scalar_flags(s));
            if size == 16 && f & F_FLOAT == 0 {
                out.extend([(off, 8, PAIR), (off + 8, 8, 0)]);
            } else {
                out.push((off, size, f));
            }
        }
        out
    }

    /// Register-sized parts of a value passed as the registers in `cast`. Integer parts are always
    /// 8 bytes, so the value must be in a slot padded to a multiple of that.
    fn cast_parts(&mut self, cast: &CastTarget) -> Vec<Part> {
        let part = |off, r: rustc_abi::Reg| (off, r.size.bytes(), if r.kind == rustc_abi::RegKind::Integer { 0 } else { F_FLOAT });
        let (mut out, mut off) = (vec![], 0);
        for &r in &cast.prefix {
            out.push(part(off, r));
            off += if r.size.bytes() == X87 { 16 } else { r.size.bytes() };
        }
        off = cast.rest_offset.map_or(off, |o| o.bytes());
        let (unit, end) = (cast.rest.unit, off + cast.rest.total.bytes());
        while off < end {
            let p = part(off, unit);
            if p.2 == 0 {
                out.push((off, 8, 0));
                off += 8;
            } else {
                out.push(p);
                off += if p.1 == X87 { 16 } else { p.1 };
            }
        }
        for p in &mut out {
            if p.2 == 0 {
                p.1 = 8;
            } else if !matches!(p.1, 4 | 8 | X87 | 16) {
                self.unsup("passing vectors larger than 128 bits by value");
                return vec![];
            }
        }
        out
    }

    /// Copies a value to a slot that `cast_parts` can be read from.
    fn cast_slot(&mut self, l: TyAndLayout<'tcx>, parts: &[Part]) -> u32 {
        let end = parts.iter().map(|p| p.0 + p.1).max().unwrap_or(0);
        self.slot(l.size.bytes().max(end).next_multiple_of(8), 16)
    }

    /// Win64 passes vectors by reference even when rustc calls them direct. The callee may read
    /// all 16 bytes of the register it would otherwise get.
    fn by_ref_vector(&self, l: TyAndLayout<'tcx>, conv: Conv) -> bool {
        conv == Conv::Win64 && matches!(l.backend_repr, BackendRepr::SimdVector { count, .. } if count.as_u64() > 1)
    }

    /// Parts of values that go through a padded slot: casts and vectors.
    fn slot_parts(&mut self, a: &ArgAbi<'tcx, Ty<'tcx>>) -> Option<Vec<Part>> {
        match (&a.mode, a.layout.backend_repr) {
            (PassMode::Cast { cast, .. }, _) => Some(self.cast_parts(cast)),
            (PassMode::Direct(_), BackendRepr::SimdVector { element, count }) => {
                let size = a.layout.size.bytes();
                Some(if count.as_u64() == 1 && size == 16 {
                    vec![(0, 8, PAIR), (8, 8, 0)]
                } else if count.as_u64() == 1 {
                    vec![(0, size, self.scalar_flags(element))]
                } else if size <= 16 {
                    vec![(0, 16, F_FLOAT)]
                } else {
                    self.unsup("passing vectors larger than 128 bits by value");
                    vec![]
                })
            }
            _ => None,
        }
    }

    fn set_ret(&mut self, parts: &[Part], s: impl Fn(&mut Self, Part) -> S) {
        let (mut ints, mut floats) = (0, 0);
        // Those form a stack, with the first one at the top.
        let order: Vec<_> = if parts.first().is_some_and(|p| p.1 == X87) { parts.iter().rev().collect() } else { parts.iter().collect() };
        for &p in order {
            let v = s(self, p);
            let reg = if p.2 & F_FLOAT != 0 { &mut floats } else { &mut ints };
            self.r.op(Op { op: op::RETSET, w: p.1 as u8, cc: *reg, f: p.2 & !PAIR, a: v.0, aoff: v.1, ..Default::default() });
            *reg += 1;
        }
    }
    fn get_ret(&mut self, parts: &[Part], t: u32) {
        let (mut ints, mut floats) = (0, 0);
        for &(off, w, f) in parts {
            let reg = if f & F_FLOAT != 0 { &mut floats } else { &mut ints };
            self.r.retget((t, off as u32), w, *reg, f & F_FLOAT);
            *reg += 1;
        }
    }

    /// Returns false if the function can never be entered.
    fn prologue(&mut self) -> bool {
        let abi = self.abi;
        let mir = self.mir;
        for a in mir.args_iter() {
            let t = self.mono(mir.local_decls[a].ty);
            if self.layout(t).is_uninhabited() {
                self.trap();
                return false;
            }
        }
        // All incoming registers are saved first; anything else could clobber them.
        self.r.conv = self.convention(abi);
        if self.r.conv != Conv::SysV && self.r.cx.m.linux {
            let s = self.slot(SAVE_SIZE, 16);
            self.op(Op { op: op::SAVE, dst: s, ..Default::default() });
            self.saved = Some(s);
        }
        let varargs = abi.c_variadic.then(|| self.save_varargs());
        let mut n = self.assign();
        if matches!(abi.ret.mode, PassMode::Indirect { .. }) {
            self.ret_ptr = Some(self.param(&mut n, 8, false));
        }
        let mut deferred = vec![];
        let mut incoming = vec![];
        for a in &abi.args {
            let p = self.receive(a, &mut n, &mut deferred);
            self.arg_ptrs.push(if let Base::Ptr(s) = p.base { Some(s) } else { None });
            incoming.push(p);
        }
        for (d, s, size) in deferred {
            self.copy(d, s, size);
        }
        self.arg_area = n.area();
        self.r.pops = (abi.conv == CanonAbi::RustTail).then(|| n.area().next_multiple_of(16));
        if let Some(area) = varargs {
            let list = self.layout(self.mono(mir.local_decls[mir.args_iter().last().unwrap()].ty));
            incoming.push(self.va_list(list, area, &n));
        }
        let ret_layout = self.layout(self.mono(mir.return_ty()));
        let ret = match self.ret_ptr {
            Some(p) => Place { base: Base::Ptr(p), off: 0, meta: None, layout: ret_layout },
            None => self.stack(ret_layout),
        };
        self.locals.push(ret);
        let mut it = incoming.into_iter();
        for a in mir.args_iter() {
            let layout = self.layout(self.mono(mir.local_decls[a].ty));
            let p = if Some(a) == mir.spread_arg {
                let t = self.stack(layout);
                for i in 0..layout.fields.count() {
                    let src = it.next().unwrap();
                    let d = self.field(t, i);
                    let v = self.read(src);
                    self.write(d, v);
                }
                t
            } else {
                Place { layout, ..it.next().unwrap() }
            };
            self.locals.push(p);
        }
        if self.instance.def.requires_caller_location(self.tcx) {
            let p = it.next().unwrap();
            self.caller_loc = Some(self.read(p));
        }
        for l in mir.vars_and_temps_iter() {
            let layout = self.layout(self.mono(mir.local_decls[l].ty));
            if layout.is_unsized() {
                self.unsup("unsized locals");
                return false;
            }
            let p = self.stack(layout);
            self.locals.push(p);
        }
        true
    }

    /// Saves every register that can hold an argument, in the order that `va_arg` expects.
    fn save_varargs(&mut self) -> u32 {
        let area = self.slot(176, 16);
        if self.r.conv == Conv::SysV {
            for (i, r) in SYSV.into_iter().enumerate() {
                self.param_to((area, 8 * i as u32), 8, Loc::Gpr(r));
            }
            for i in 0..8 {
                self.param_to((area, 48 + 16 * i), 16, Loc::Xmm(i as u8));
            }
        } else {
            for (i, r) in WIN64.into_iter().enumerate() {
                self.param_to((area, 8 * i as u32), 8, Loc::Gpr(r));
            }
        }
        area
    }

    /// The `VaList` of a C-variadic function, positioned after its named arguments `n`.
    fn va_list(&mut self, layout: TyAndLayout<'tcx>, area: u32, n: &Assign) -> Place<'tcx> {
        let list = self.stack(layout);
        let Base::Slot(l) = list.base else { unreachable!() };
        // Address relative to the caller's argument area, above the saved rbp and return address.
        let above = |fx: &mut Self, at: u32| {
            let d = fx.tmp(8);
            fx.op(Op { op: op::LEA, f: F_STACK, c: 16 + at, dst: d.0, ..Default::default() });
            d
        };
        if self.r.conv == Conv::SysV {
            let gp = self.konst(8 * n.ints as u128, 4);
            self.copy((l, 0), gp, 4);
            let fp = self.konst(48 + 16 * n.floats as u128, 4);
            self.copy((l, 4), fp, 4);
            let rest = above(self, n.area());
            self.copy((l, 8), rest, 8);
            let regs = self.lea((area, 0));
            self.copy((l, 16), regs, 8);
        } else {
            // The register arguments go to their reserved places in front of the others.
            let home = above(self, 0);
            self.store(home, 0, (area, 0), 32);
            let first = above(self, if n.ints < 4 { 8 * n.ints as u32 } else { n.area() });
            self.copy((l, 0), first, 8);
        }
        list
    }

    /// `va_arg(list)`: reads the next argument as the type of `d`.
    fn va_arg(&mut self, list: S, d: Place<'tcx>) {
        let sig = self.tcx.mk_fn_sig_safe_rust_abi([d.layout.ty], self.tcx.types.unit);
        let sig = ty::FnSig { fn_sig_kind: sig.fn_sig_kind.set_abi(ExternAbi::C { unwind: false }), ..sig };
        let abi = self.r.cx.fn_abi_of_fn_ptr(ty::Binder::dummy(sig), ty::List::empty());
        let arg = &abi.args[0];
        let size = d.layout.size.bytes();
        let from = |p: S| V { k: Kind::Mem(Place { base: Base::Ptr(p), off: 0, meta: None, layout: d.layout }), layout: d.layout };
        if !self.r.cx.m.linux {
            let p = self.load(list, 0, 8);
            let next = self.bin(bin::ADD, 8, false, p, Rhs::I(8));
            self.store(list, 0, next, 8);
            let p = if matches!(arg.mode, PassMode::Indirect { .. }) || self.by_ref_vector(arg.layout, Conv::Win64) { self.load(p, 0, 8) } else { p };
            return self.write(d, from(p));
        }
        let parts = if let PassMode::Indirect { .. } = arg.mode { vec![] } else { self.slot_parts(arg).unwrap_or_else(|| self.scalar_parts(d.layout)) };
        let parts = if parts.iter().any(|p| p.1 == X87) { vec![] } else { parts };
        let floats = parts.iter().filter(|p| p.2 & F_FLOAT != 0).count() as i64;
        let ints = parts.len() as i64 - floats;
        let out = self.stack(d.layout);
        let Base::Slot(o) = out.base else { unreachable!() };
        let (memory, done) = (self.label(), self.label());
        if parts.is_empty() {
            self.jmp(memory);
        }
        let regs = self.load(list, 16, 8);
        let mut at = [(0, 0); 2];
        for (i, (n, limit, step)) in [(ints, 48, 8), (floats, 176, 16)].into_iter().enumerate() {
            if n > 0 {
                let pos = self.load(list, 4 * i as i64, 4);
                let full = self.cmp(cmp::GT, 4, false, pos, Rhs::I(limit - step * n));
                self.br(op::BRNZ, full, 1, memory);
                let pos = self.ext(pos, 4, 8, false);
                at[i] = self.bin(bin::ADD, 8, false, regs, Rhs::S(pos));
            }
        }
        for (i, (n, step)) in [(ints, 8), (floats, 16)].into_iter().enumerate() {
            if n > 0 {
                let pos = self.load(list, 4 * i as i64, 4);
                let pos = self.bin(bin::ADD, 4, false, pos, Rhs::I(step * n));
                self.store(list, 4 * i as i64, pos, 4);
            }
        }
        let mut used = [0, 0];
        for (off, w, f) in parts {
            let i = (f & F_FLOAT != 0) as usize;
            let w = w.min(size - off);
            let x = self.load(at[i], used[i], w);
            used[i] += [8, 16][i];
            self.copy((o, off as u32), x, w);
        }
        self.jmp(done);
        self.place_label(memory);
        let mut p = self.load(list, 8, 8);
        if d.layout.align.bytes() > 8 {
            p = self.bin(bin::ADD, 8, false, p, Rhs::I(15));
            p = self.bin(bin::AND, 8, false, p, Rhs::I(-16));
        }
        let next = self.bin(bin::ADD, 8, false, p, Rhs::I(size.next_multiple_of(8) as i64));
        self.store(list, 8, next, 8);
        self.write(out, from(p));
        self.place_label(done);
        let r = self.read(out);
        self.write(d, r);
    }

    /// The calling convention of a function.
    fn convention(&mut self, abi: &FnAbi<'tcx, Ty<'tcx>>) -> Conv {
        match abi.conv {
            CanonAbi::X86(X86Call::SysV64) => Conv::SysV,
            CanonAbi::X86(X86Call::Win64) => Conv::Win64,
            CanonAbi::X86(X86Call::Vectorcall) => {
                if abi.args.iter().skip(6).any(|a| matches!(a.layout.backend_repr, BackendRepr::SimdVector { .. })) {
                    self.unsup("vectorcall functions with this many vectors");
                }
                Conv::Vectorcall
            }
            CanonAbi::C | CanonAbi::Rust | CanonAbi::RustCold | CanonAbi::RustPreserveNone | CanonAbi::RustTail => self.r.default_conv(),
            c => {
                self.unsup(&format!("the {c:?} calling convention"));
                self.r.default_conv()
            }
        }
    }

    /// Puts a secret value next to the saved rbp and the return address.
    fn place_guard(&mut self) {
        let wanted = match self.tcx.sess.stack_protector() {
            StackProtector::None => false,
            StackProtector::All => true,
            StackProtector::Strong => {
                let mut array = self.mir.local_decls.iter().any(|d| self.mono(d.ty).is_array());
                for s in self.mir.basic_blocks.iter().flat_map(|b| &b.statements) {
                    if let StatementKind::Assign(a) = &s.kind && let Rvalue::Ref(_, _, p) | Rvalue::RawPtr(_, p) = &a.1 {
                        array |= !p.is_indirect();
                    }
                }
                array
            }
        };
        if !wanted {
            return;
        }
        if !self.r.cx.m.linux {
            self.tcx.dcx().warn("rustc_codegen_gpu supports -Zstack-protector only on Linux, so functions are not protected");
            return;
        }
        let f = self.r.fidx;
        self.r.cx.m.funcs[f].reserved = 16;
        let p = self.tmp(8);
        self.op(Op { op: op::LEA, f: F_STACK, c: -8i32 as u32, dst: p.0, ..Default::default() });
        let v = self.secret();
        self.op(Op { op: op::STORE, cc: 1, a: p.0, b: v.0, c: 8, ..Default::default() });
        self.guard = true;
    }

    fn secret(&mut self) -> S {
        let v = self.tmp(8);
        self.op(Op { op: op::SYMADDR, cc: access::GUARD, dst: v.0, ..Default::default() });
        v
    }

    /// Stops the program if something overwrote that value. To be used before leaving the frame.
    fn check_guard(&mut self) {
        if !self.guard {
            return;
        }
        // A new address: the slot with the old one may have been overwritten too.
        let (p, v) = (self.tmp(8), self.tmp(8));
        self.op(Op { op: op::LEA, f: F_STACK, c: -8i32 as u32, dst: p.0, ..Default::default() });
        self.op(Op { op: op::LOAD, cc: 1, a: p.0, dst: v.0, c: 8, ..Default::default() });
        let good = self.secret();
        let same = self.cmp(cmp::EQ, 8, false, v, Rhs::S(good));
        let fine = self.r.label();
        self.br(op::BRNZ, same, 1, fine);
        self.call_lib("__stack_chk_fail", &[], false);
        self.trap();
        self.place_label(fine);
    }

    fn optimized(&self) -> bool { self.tcx.sess.opts.optimize != rustc_session::config::OptLevel::No }

    fn leave(&mut self) {
        if let Some(s) = self.saved {
            self.op(Op { op: op::SAVE, dst: s, cc: 1, ..Default::default() });
        }
        let imm = self.r.pops.unwrap_or(0) as i64;
        self.op(Op { op: op::RET, imm, ..Default::default() });
    }

    /// Notes what Rust promises about a pointer in the parameter that was just received.
    fn promise(&mut self, attrs: &ArgAttributes, owned: bool) {
        let has = |a| attrs.regular.contains(a);
        let valid = owned || has(ArgAttribute::NoFree);
        if !valid || !has(ArgAttribute::NoAlias) { return }
        let frozen = if has(ArgAttribute::ReadOnly) { FROZEN } else { 0 };
        let size = attrs.pointee_size.bytes().min(1 << 20) as i64;
        if let Some(o) = self.r.cx.m.ops.last_mut() && o.op == op::PARAM && o.w == 8 { o.imm = UNIQUE | frozen | size << SIZE }
    }

    fn receive_parts(&mut self, n: &mut Assign, t: u32, parts: &[Part]) {
        let mut hi = None;
        for &(off, w, f) in parts {
            if w == X87 {
                let l = Loc::Stack(n.stack_offset(16, 16));
                self.param_to((t, off as u32), 16, l);
                continue;
            }
            let l = match hi.take() {
                Some(l) => l,
                None if f & PAIR != 0 => {
                    let [lo, h] = n.pair();
                    hi = Some(h);
                    lo
                }
                None => n.next(w, f & F_FLOAT != 0),
            };
            self.param_to((t, off as u32), w, l);
        }
    }

    fn receive(&mut self, a: &ArgAbi<'tcx, Ty<'tcx>>, n: &mut Assign, later: &mut Vec<(S, S, u64)>) -> Place<'tcx> {
        let l = a.layout;
        if let PassMode::Direct(_) = a.mode && self.by_ref_vector(l, self.r.conv) {
            let ptr = self.param(n, 8, false);
            return Place { base: Base::Ptr(ptr), off: 0, meta: None, layout: l };
        }
        if let Some(parts) = self.slot_parts(a) {
            let t = self.cast_slot(l, &parts);
            self.receive_parts(n, t, &parts);
            let p = self.stack(l);
            let Base::Slot(s) = p.base else { unreachable!() };
            later.push(((s, 0), (t, 0), l.size.bytes()));
            return p;
        }
        match &a.mode {
            PassMode::Ignore => self.stack(l),
            PassMode::Direct(_) | PassMode::Pair(..) => {
                let p = self.stack(l);
                let Base::Slot(s) = p.base else { unreachable!() };
                let parts = self.scalar_parts(l);
                for (i, part) in parts.iter().enumerate() {
                    if part.2 & PAIR != 0 || parts.len() > 2 { self.receive_parts(n, s, &parts[i..]); break }
                    self.receive_parts(n, s, &[*part]);
                    match &a.mode {
                        PassMode::Direct(x) if parts.len() == 1 => self.promise(x, false),
                        PassMode::Pair(x, y) if parts.len() == 2 => self.promise(if i == 0 { x } else { y }, false),
                        _ => {}
                    }
                }
                p
            }
            PassMode::Cast { .. } => unreachable!(),
            PassMode::Indirect { attrs, mode: IndirectMode::OnStack, .. } => {
                let align = attrs.pointee_align.unwrap_or(l.align).bytes();
                let c = n.stack_offset(l.size.bytes(), align) + 16;
                let ptr = self.tmp(8);
                self.op(Op { op: op::LEA, f: F_STACK, c, dst: ptr.0, ..Default::default() });
                Place { base: Base::Ptr(ptr), off: 0, meta: None, layout: l }
            }
            PassMode::Indirect { attrs, .. } => {
                let ptr = self.param(n, 8, false);
                self.promise(attrs, true);
                Place { base: Base::Ptr(ptr), off: 0, meta: None, layout: l }
            }
            PassMode::IndirectUnsized { .. } => {
                let ptr = self.param(n, 8, false);
                let meta = self.param(n, 8, false);
                Place { base: Base::Ptr(ptr), off: 0, meta: Some(meta), layout: l }
            }
        }
    }

    fn ret(&mut self) {
        self.check_guard();
        let v = self.read(self.locals[0]);
        if let Some(parts) = self.slot_parts(&self.abi.ret) {
            let t = self.cast_slot(v.layout, &parts);
            let size = v.layout.size.bytes();
            let s = self.part(v, 0, size);
            self.copy((t, 0), s, size);
            self.set_ret(&parts, |_, p| (t, p.0 as u32));
            self.leave();
            return;
        }
        match &self.abi.ret.mode {
            PassMode::Ignore => {}
            PassMode::Indirect { .. } | PassMode::IndirectUnsized { .. } => {
                let p = self.ret_ptr.unwrap(); // both conventions return the pointer in rax
                self.op(Op { op: op::RETSET, w: 8, a: p.0, aoff: p.1, ..Default::default() });
            }
            PassMode::Direct(_) | PassMode::Pair(..) => {
                let parts = self.scalar_parts(v.layout);
                self.set_ret(&parts, |fx, p| fx.part(v, p.0, p.1));
            }
            PassMode::Cast { .. } => unreachable!(),
        }
        self.leave();
    }

    // --- calls ---

    fn call_abi(&mut self, callee: Callee, abi: &FnAbi<'tcx, Ty<'tcx>>, args: &[V<'tcx>], self_ptr: Option<S>, dest: Place<'tcx>) {
        let mut out: Vec<Arg> = vec![];
        let conv = self.convention(abi);
        let moved = std::mem::take(&mut self.moved);
        let mut dest = dest;
        if let Base::Ptr(p) = dest.base {
            // The callee may change the variable this pointer came from.
            let c = self.tmp(8);
            self.copy(c, p, 8);
            dest.base = Base::Ptr(c);
        }
        // A tail call cannot pass pointers into this frame: such arguments replace the ones that this
        // function got, which are of the same type, once all of them have been computed.
        let mut replace = vec![];
        let reuse = |fx: &Self, i: usize| {
            let same = fx.tail && i < args.len() && fx.abi.args.get(i).is_some_and(|a| a.layout.size == args[i].layout.size);
            if same { fx.arg_ptrs.get(i).copied().flatten() } else { None }
        };
        let ptr = |s| Arg::Val(s, 8, 0);
        let mut promised = vec![];
        let promise = |attrs: &ArgAttributes| {
            if attrs.regular.contains(ArgAttribute::ReadOnly | ArgAttribute::CapturesReadOnly) { FROZEN }
            else if attrs.regular.contains(ArgAttribute::CapturesAddress) { LENT } else { 0 }
        };
        if matches!(abi.ret.mode, PassMode::Indirect { .. }) {
            let p = self.addr(dest);
            promised.push((p, LENT));
            out.push(ptr(p));
        }
        for (i, (&v, a)) in args.iter().zip(&abi.args).enumerate() {
            if i == 0 && let Some(p) = self_ptr {
                out.push(ptr(p));
                continue;
            }
            let size = v.layout.size.bytes();
            if let PassMode::Direct(_) = a.mode && self.by_ref_vector(a.layout, conv) {
                let t = (self.slot(16, 16), 0);
                let s = self.part(v, 0, size);
                self.copy(t, s, size);
                if let Some(p) = reuse(self, i) {
                    replace.push((p, self.val(t, v.layout)));
                    out.push(ptr(p));
                } else {
                    out.push(ptr(self.lea(t)));
                }
                continue;
            }
            if let Some(parts) = self.slot_parts(a) {
                let t = self.cast_slot(v.layout, &parts);
                let s = self.part(v, 0, size);
                self.copy((t, 0), s, size);
                if parts[..].first().is_some_and(|p| p.2 & PAIR != 0) {
                    out.push(Arg::Pair((t, 0)));
                } else {
                    for &(off, w, f) in &parts {
                        out.push(if w == X87 { Arg::ByVal(self.lea((t, off as u32)), 16, 16) } else { Arg::Val((t, off as u32), w, f) });
                    }
                }
                continue;
            }
            match &a.mode {
                PassMode::Ignore => {}
                PassMode::Direct(_) | PassMode::Pair(..) => {
                    let mut parts = self.scalar_parts(a.layout).into_iter();
                    while let Some((off, w, f)) = parts.next() {
                        if f & PAIR != 0 {
                            parts.next();
                            out.push(Arg::Pair(self.part(v, off, 16)));
                        } else {
                            let s = self.part(v, off, w);
                            match &a.mode {
                                PassMode::Pair(_, y) if off > 0 => promised.push((s, promise(y))),
                                PassMode::Direct(x) | PassMode::Pair(x, _) => promised.push((s, promise(x))),
                                _ => {}
                            }
                            out.push(Arg::Val(s, w, f));
                        }
                    }
                }
                PassMode::Cast { .. } => unreachable!(),
                PassMode::Indirect { mode, .. } if !self.tail && *mode != IndirectMode::OnStack && moved.get(i) == Some(&true)
                    && let Kind::Mem(p) = v.k => {
                    let p = self.addr(p);
                    promised.push((p, LENT));
                    out.push(ptr(p));
                }
                PassMode::Indirect { attrs, mode, .. } => {
                    let t = self.stack(v.layout);
                    self.write(t, v);
                    let p = self.addr(t);
                    promised.push((p, LENT));
                    out.push(if let Some(p) = reuse(self, i) && *mode != IndirectMode::OnStack {
                        replace.push((p, self.read(t)));
                        ptr(p)
                    } else if *mode == IndirectMode::OnStack {
                        Arg::ByVal(p, size, attrs.pointee_align.unwrap_or(a.layout.align).bytes())
                    } else {
                        if self.tail {
                            self.unsup("tail calls that pass a variable of this function by reference");
                        }
                        ptr(p)
                    });
                }
                PassMode::IndirectUnsized { .. } => {
                    let Kind::Mem(p) = v.k else { unreachable!() };
                    out.push(ptr(self.addr(p)));
                    out.push(ptr(p.meta.unwrap()));
                }
            }
        }
        for (p, v) in replace {
            self.write(Place { base: Base::Ptr(p), off: 0, meta: None, layout: v.layout }, v);
        }
        if self.tail {
            if conv != self.r.conv || self.saved.is_some() || self.r.pops.is_some() != (abi.conv == CanonAbi::RustTail) {
                return self.unsup("tail calls between calling conventions");
            }
            self.r.tail_area = Some(self.arg_area);
            self.r.callee_conv = conv;
            self.r.callee_pops = abi.conv == CanonAbi::RustTail;
            self.check_guard();
            self.call_with(callee, &out, abi.c_variadic);
            if self.r.tail_area.take().is_none() {
                self.unsup("tail calls to functions that need more space for arguments than the caller has");
            }
            return;
        }
        // System V functions may overwrite registers that this function's caller expects back.
        let save = (conv == Conv::SysV && !self.r.cx.m.linux).then(|| self.slot(SAVE_SIZE, 16));
        if let Some(s) = save {
            self.op(Op { op: op::SAVE, dst: s, ..Default::default() });
        }
        self.r.callee_conv = conv;
        self.r.callee_pops = abi.conv == CanonAbi::RustTail;
        self.r.promised = promised;
        self.call_with(callee, &out, abi.c_variadic);
        if let Some(s) = save {
            self.op(Op { op: op::SAVE, dst: s, cc: 1, ..Default::default() });
        }
        if let Some(parts) = self.slot_parts(&abi.ret) {
            let t = self.cast_slot(abi.ret.layout, &parts);
            self.get_ret(&parts, t);
            let v = self.val((t, 0), abi.ret.layout);
            return self.write(dest, v);
        }
        match &abi.ret.mode {
            PassMode::Ignore | PassMode::Indirect { .. } | PassMode::IndirectUnsized { .. } => {}
            PassMode::Direct(_) | PassMode::Pair(..) => {
                let t = self.stack(abi.ret.layout);
                let Base::Slot(ts) = t.base else { unreachable!() };
                let parts = self.scalar_parts(abi.ret.layout);
                self.get_ret(&parts, ts);
                let v = self.read(t);
                self.write(dest, v);
            }
            PassMode::Cast { .. } => unreachable!(),
        }
    }

    fn call(&mut self, si: SourceInfo, func: &Operand<'tcx>, args: &[Spanned<Operand<'tcx>>], dest: mir::Place<'tcx>, target: Option<BasicBlock>) {
        let fty = self.mono(func.ty(self.mir, self.tcx));
        let sig = fty.fn_sig(self.tcx);
        let mut instance = None;
        if let ty::FnDef(def, ga) = fty.kind() {
            let inst = Instance::expect_resolve(self.tcx, env(), def, ga.no_bound_vars().unwrap(), si.span);
            instance = Some(inst);
            match inst.def {
                InstanceKind::Intrinsic(_) => match self.intrinsic(si, inst, args, dest, target) {
                    Some(fallback) => instance = Some(fallback),
                    None => {
                        match target {
                            Some(t) => { let l = self.block(t); self.jmp(l) }
                            None => self.trap(),
                        }
                        return;
                    }
                },
                InstanceKind::LlvmIntrinsic(_) => {
                    let name = self.tcx.symbol_name(inst).name;
                    self.llvm_intrinsic(name, args, dest);
                    let l = self.block(target.unwrap());
                    return self.jmp(l);
                }
                InstanceKind::Shim(ShimKind::DropGlue(_, None)) => {
                    let l = self.block(target.unwrap());
                    return self.jmp(l);
                }
                _ => {}
            }
        }
        // `compiler_builtins` must not refer to `core`.
        if target.is_none() && instance.is_some_and(|i| unlinkable(self.tcx, i)) {
            return self.trap();
        }
        let extra = &args[sig.inputs().skip_binder().len()..];
        let extra = self.tcx.mk_type_list_from_iter(
            extra.iter().map(|a| self.mono(a.node.ty(self.mir, self.tcx))));
        let abi = match instance {
            Some(i) => self.r.cx.fn_abi_of_instance(i, extra),
            None => self.r.cx.fn_abi_of_fn_ptr(sig, extra),
        };
        let dest = self.place(dest);
        let (mut vals, mut moved): (Vec<V<'tcx>>, Vec<bool>) = (vec![], vec![]);
        let is_moved = |o: &Operand<'tcx>| matches!(o, Operand::Move(p) if p.as_local().is_some());
        if sig.abi() == ExternAbi::RustCall {
            // The last argument is a tuple whose fields are passed separately.
            let (tup, first) = args.split_last().unwrap();
            for a in first {
                moved.push(is_moved(&a.node));
                vals.push(self.operand(&a.node));
            }
            let t = self.operand(&tup.node);
            let tp = match t.k {
                Kind::Mem(p) => p,
                Kind::Imm(_) => {
                    let p = self.stack(t.layout);
                    self.write(p, t);
                    p
                }
            };
            for i in 0..t.layout.fields.count() {
                let f = self.field(tp, i);
                moved.push(is_moved(&tup.node));
                vals.push(self.read(f));
            }
        } else {
            for a in args {
                moved.push(is_moved(&a.node));
                vals.push(self.operand(&a.node));
            }
        }
        if instance.is_some_and(|i| i.def.requires_caller_location(self.tcx)) {
            vals.push(self.caller_location(si));
        }
        assert_eq!(vals.len(), abi.args.len(), "argument count mismatch calling {fty:?}");

        let (callee, self_ptr) = match instance {
            Some(Instance { def: InstanceKind::Virtual(_, idx), .. }) => {
                let (p, vt) = self.dyn_self(vals[0]);
                (Callee::Ptr(self.load(vt, 8 * idx as i64, 8)), Some(p))
            }
            Some(i) => (Callee::Sym(self.r.cx.instance_sym(i)), None),
            None => {
                let f = self.operand(func);
                (Callee::Ptr(self.scalar(f)), None)
            }
        };
        self.moved = moved;
        self.call_abi(callee, abi, &vals, self_ptr, dest);
        match target {
            Some(t) => {
                let l = self.block(t);
                self.jmp(l);
            }
            None => self.trap(),
        }
    }

    /// Splits a trait-object receiver into its data pointer and vtable.
    fn dyn_self(&mut self, v: V<'tcx>) -> (S, S) {
        if let BackendRepr::ScalarPair { .. } = v.layout.backend_repr {
            return self.pair(v);
        }
        let Kind::Mem(p) = v.k else { unreachable!() };
        let meta = p.meta.expect("virtual call on a thin receiver");
        (self.addr(p), meta)
    }

    fn caller_location(&mut self, si: SourceInfo) -> V<'tcx> {
        let (mir, loc, tcx) = (self.mir, self.caller_loc, self.tcx);
        mir.caller_location_span(si, loc, tcx, |span| {
            let c = tcx.span_as_caller_location(span);
            self.constant(c, tcx.caller_location_ty())
        })
    }

    /// Calls a panic lang item whose arguments are all scalars.
    fn panic(&mut self, item: LangItem, args: &[S], loc: Option<SourceInfo>) {
        let inst = Instance::mono(self.tcx, self.tcx.require_lang_item(item, self.span));
        if unlinkable(self.tcx, inst) {
            return self.trap();
        }
        let sym = self.r.cx.instance_sym(inst);
        let mut a = args.to_vec();
        if let Some(si) = loc {
            let l = self.caller_location(si);
            a.push(self.scalar(l));
        }
        self.call_c(Callee::Sym(sym), &a, false);
        self.trap();
    }

    fn panic_str(&mut self, msg: &str) {
        let id = self.tcx.allocate_bytes_dedup(msg.as_bytes(), rustc_const_eval::interpret::CTFE_ALLOC_SALT);
        let s = self.r.cx.alloc_sym(id);
        let p = self.symaddr(s, 0);
        let n = self.konst(msg.len() as u128, 8);
        self.panic(LangItem::PanicNounwind, &[p, n], None);
    }

    fn drop_place(&mut self, p: Place<'tcx>, target: BasicBlock) {
        let l = self.block(target);
        let inst = Instance::resolve_drop_glue(self.tcx, p.layout.ty);
        if !matches!(inst.def, InstanceKind::Shim(ShimKind::DropGlue(_, None))) {
            let a = self.addr(p);
            if let ty::Dynamic(..) = p.layout.ty.kind() {
                let f = self.load(p.meta.unwrap(), 8 * ty::COMMON_VTABLE_ENTRIES_DROPINPLACE as i64, 8);
                self.br(op::BRZ, f, 8, l);
                self.call_c(Callee::Ptr(f), &[a], false);
            } else {
                let c = self.r.cx.instance_sym(inst);
                let mut args = vec![a];
                args.extend(p.meta);
                self.call_c(Callee::Sym(c), &args, false);
            }
        }
        self.jmp(l);
    }

    // --- unwinding ---

    fn exception(&mut self) -> S {
        if let Some(e) = self.exc {
            return e;
        }
        let scope = std::mem::take(&mut self.r.scope);
        let e = self.tmp(8);
        self.r.scope = scope;
        self.exc = Some(e);
        e
    }

    fn pad_for(&mut self, u: UnwindAction) -> Option<(u32, PadAction)> {
        let action = match u {
            UnwindAction::Cleanup(_) => PadAction::Cleanup,
            UnwindAction::Terminate(_) => PadAction::Terminate,
            UnwindAction::Continue | UnwindAction::Unreachable => return None,
        };
        if !self.r.cx.unwinds {
            return None;
        }
        let cleanup = self.in_cleanup;
        let l = match self.pads.iter().find(|p| (p.0, p.1) == (u, cleanup)) {
            Some(p) => p.2,
            None => {
                let l = self.label();
                self.pads.push((u, cleanup, l));
                l
            }
        };
        Some((l, action))
    }

    // --- body ---

    fn body(&mut self) {
        let mir = self.mir;
        // MIR's entry block comes first, so control falls into it.
        let live = traversal::mono_reachable_as_bitset(mir, self.tcx, self.instance);
        let runs = |bb, data: &mir::BasicBlockData<'tcx>, fx: &Self| live.contains(bb) && (!data.is_cleanup || fx.r.cx.unwinds);
        // On Windows, cleanup code is a function of its own, which comes last.
        let funclet = !self.r.cx.m.linux && mir.basic_blocks.iter_enumerated().any(|(bb, d)| d.is_cleanup && runs(bb, d, self));
        for (bb, data) in mir.basic_blocks.iter_enumerated() {
            if !runs(bb, data, self) {
                let l = self.block(bb);
                self.place_label(l);
                self.trap();
            } else if !funclet || !data.is_cleanup {
                self.lower_block(bb, data);
            }
        }
        let prologue = self.label();
        self.landing_pads(prologue);
        if funclet {
            self.place_label(prologue);
            let c = self.r.fidx;
            self.r.cx.m.funclets[c] = self.r.cx.m.ops.len() as u32;
            self.op(Op { op: op::FUNCLET, c: c as u32, ..Default::default() });
            self.in_cleanup = true;
            for (bb, data) in mir.basic_blocks.iter_enumerated() {
                if data.is_cleanup && runs(bb, data, self) {
                    self.lower_block(bb, data);
                }
            }
            self.landing_pads(prologue);
        }
    }

    /// Notes where the following code comes from.
    fn mark_line(&mut self, info: SourceInfo) {
        self.mark_line_at(info, self.r.cx.m.ops.len() as u32);
    }
    fn mark_line_at(&mut self, info: SourceInfo, op: u32) {
        if self.r.cx.m.debug.is_none() {
            return;
        }
        let span = rustc_span::hygiene::walk_chain_collapsed(info.span, self.mir.span);
        let site = self.sites[info.scope.index()];
        let tcx = self.tcx;
        self.r.cx.m.debug.as_mut().unwrap().mark(tcx, op, span, site);
    }

    /// Whether to tell debuggers where variables are. The optimizer does not keep track of them.
    fn has_variables(&self) -> bool {
        self.tcx.sess.opts.optimize == rustc_session::config::OptLevel::No && self.r.cx.m.debug.as_ref().is_some_and(|d| d.full)
    }

    /// Finds the inlined call, or the block with variables, that each scope belongs to.
    fn debug_sites(&mut self) {
        if self.r.cx.m.debug.is_none() {
            return;
        }
        let (tcx, mir) = (self.tcx, self.mir);
        let mut blocks = vec![false; mir.source_scopes.len()];
        if self.has_variables() {
            for v in &mir.var_debug_info {
                blocks[v.source_info.scope.index()] = true;
            }
        }
        // Scopes come after those around them.
        for (s, data) in mir.source_scopes.iter_enumerated() {
            let parent = data.parent_scope.map_or(0, |p| self.sites[p.index()]);
            let site = if let Some((callee, call)) = data.inlined {
                let callee = self.mono(callee);
                let call = rustc_span::hygiene::walk_chain_collapsed(call, mir.span);
                let callee = self.r.cx.subject(callee);
                self.r.cx.m.debug.as_mut().unwrap().inlined(tcx, callee, call, parent)
            } else if blocks[s.index()] && data.parent_scope.is_some() {
                let span = rustc_span::hygiene::walk_chain_collapsed(data.span, mir.span);
                self.r.cx.m.debug.as_mut().unwrap().block(tcx, span, parent)
            } else {
                parent
            };
            self.sites.push(site);
        }
    }

    /// Whether a statement only puts a constant aside for a later one, where debuggers should not stop.
    fn prepares_constant(&self, s: &Statement<'tcx>) -> bool {
        let StatementKind::Assign(a) = &s.kind else { return false };
        let (Some(to), Rvalue::Use(Operand::Constant(_), _)) = (a.0.as_local(), &a.1) else { return false };
        self.has_variables() && to != RETURN_PLACE
            && !self.mir.var_debug_info.iter().any(|v| matches!(&v.value, mir::VarDebugInfoContents::Place(p) if p.local == to))
    }

    /// Keeps a slot in memory while the function runs, where debuggers find it.
    fn keep_in_memory(&mut self, s: u32) {
        let l = &mut self.r.cx.m.locals;
        l[s as usize].width = 0;
        if l[s as usize].glued != 0 {
            l[s as usize - 1].width = 0;
        } else if let Some(n) = l.get_mut(s as usize + 1).filter(|n| n.glued != 0) {
            n.width = 0;
        }
    }

    /// Tells debuggers where the variables are.
    fn debug_variables(&mut self) {
        if !self.has_variables() {
            return;
        }
        let mir = self.mir;
        let mut known: FxHashMap<(rustc_span::Symbol, mir::SourceScope, Ty<'tcx>), usize> = Default::default();
        for v in &mir.var_debug_info {
            let (place, projection) = match &v.value {
                mir::VarDebugInfoContents::Place(p) => (self.locals[p.local.index()], p.projection.as_slice()),
                mir::VarDebugInfoContents::Const(c) => {
                    let c = self.operand(&Operand::Constant(Box::new(*c)));
                    match c.k {
                        Kind::Mem(p) => (p, &[][..]),
                        // Like an assignment, so that debuggers can stop there.
                        Kind::Imm(_) if self.sites[v.source_info.scope.index()] == 0 || self.mir.source_scopes[v.source_info.scope].inlined_parent_scope.is_none() => {
                            self.mark_line(v.source_info);
                            let p = self.stack(c.layout);
                            self.write(p, c);
                            (p, &[][..])
                        }
                        Kind::Imm(x) => {
                            let p = Place { base: Base::Slot(u32::MAX), off: 0, meta: None, layout: c.layout };
                            let bytes = x.to_le_bytes()[..c.layout.size.bytes() as usize].to_vec();
                            self.debug_variable(v, p.layout, Value::Bytes(bytes), &mut known);
                            continue;
                        }
                    }
                }
            };
            let (slot, mut offsets) = match place.base {
                Base::Slot(s) => (s, vec![place.off]),
                Base::Ptr(s) => (s.0, vec![s.1 as i64, place.off]),
            };
            let mut l = place.layout;
            for p in projection {
                match *p {
                    mir::ProjectionElem::Deref => {
                        offsets.push(0);
                        l = self.layout(l.ty.builtin_deref(true).unwrap());
                    }
                    mir::ProjectionElem::Field(f, _) => {
                        *offsets.last_mut().unwrap() += l.fields.offset(f.index()).bytes() as i64;
                        l = self.field_layout(l, f.index());
                    }
                    mir::ProjectionElem::Downcast(_, x) => l = l.for_variant(&*self.r.cx, x),
                    mir::ProjectionElem::ConstantIndex { offset, .. } => {
                        *offsets.last_mut().unwrap() += l.fields.offset(offset as usize).bytes() as i64;
                        l = self.field_layout(l, 0);
                    }
                    _ => unreachable!("{p:?} in debug info"),
                }
            }
            let mut slot = slot;
            if offsets.len() > 2 && !self.r.cx.m.linux {
                // CodeView follows just one pointer. Others are followed here, which is possible for
                // what the function gets from its caller.
                let mir::VarDebugInfoContents::Place(p) = &v.value else { unreachable!() };
                if p.local.index() == 0 || p.local.index() > mir.arg_count {
                    continue;
                }
                let p = self.place(*p);
                let at = self.addr(p);
                let to = self.stack(self.layout(Ty::new_mut_ptr(self.tcx, self.tcx.types.u8)));
                let Base::Slot(s) = to.base else { unreachable!() };
                self.copy((s, 0), at, 8);
                (slot, offsets) = (s, vec![0, 0]);
            }
            self.keep_in_memory(slot);
            self.debug_variable(v, l, Value::Slot(slot, offsets), &mut known);
        }
        self.debug_unnamed();
    }

    /// Describes arguments without a name too, except for what a closure captured.
    fn debug_unnamed(&mut self) {
        let mir = self.mir;
        for a in mir.args_iter() {
            let whole = |v: &mir::VarDebugInfo<'tcx>| match &v.value {
                mir::VarDebugInfoContents::Place(p) if p.local == a => Some(p.projection.is_empty()),
                _ => None,
            };
            let uses: Vec<_> = mir.var_debug_info.iter().filter_map(whole).collect();
            if uses.contains(&true) || a.index() == 1 && !uses.is_empty() {
                continue;
            }
            let place = self.locals[a.index()];
            let (slot, offsets) = match place.base {
                Base::Slot(s) => (s, vec![place.off]),
                Base::Ptr(s) => (s.0, vec![s.1 as i64, place.off]),
            };
            self.keep_in_memory(slot);
            let span = rustc_span::hygiene::walk_chain_collapsed(mir.local_decls[a].source_info.span, mir.span);
            let (ty, func) = (self.r.cx.type_id(place.layout.ty), self.r.fidx as u32);
            let d = self.r.cx.m.debug.as_mut().unwrap();
            let (file, line, _) = d.locate(self.tcx, span).unwrap_or((0, 0, 0));
            let pieces = vec![Piece { at: 0, size: None, value: Value::Slot(slot, offsets) }];
            d.variables.push(Variable { func, site: 0, name: String::new(), ty, argument: Some(a.index() as u32), file, line, pieces });
        }
    }

    /// Notes one variable, or a part of it, of which `l` describes the value.
    fn debug_variable(&mut self, v: &mir::VarDebugInfo<'tcx>, l: TyAndLayout<'tcx>, value: Value, known: &mut FxHashMap<(rustc_span::Symbol, mir::SourceScope, Ty<'tcx>), usize>) {
        let mut piece = Piece { at: 0, size: None, value };
        let ty = match &v.composite {
            None => l.ty,
            Some(c) => {
                let ty = self.mono(c.ty);
                let mut whole = self.layout(ty);
                let size = whole.size;
                for p in &c.projection {
                    let mir::ProjectionElem::Field(f, _) = p else { unreachable!("{p:?} in debug info") };
                    piece.at += whole.fields.offset(f.index()).bytes() as u32;
                    whole = self.field_layout(whole, f.index());
                }
                if whole.size.bytes() == 0 {
                    return;
                }
                if whole.size != size {
                    piece.size = Some(whole.size.bytes() as u32);
                }
                ty
            }
        };
        let key = (v.name, v.source_info.scope, ty);
        if piece.size.is_some() && let Some(&at) = known.get(&key) {
            self.r.cx.m.debug.as_mut().unwrap().variables[at].pieces.push(piece);
            return;
        }
        let span = rustc_span::hygiene::walk_chain_collapsed(v.source_info.span, self.mir.span);
        let whole_local = matches!(&v.value, mir::VarDebugInfoContents::Place(p) if p.projection.is_empty());
        let ty = self.r.cx.type_id(ty);
        let (func, site) = (self.r.fidx as u32, self.sites[v.source_info.scope.index()]);
        let d = self.r.cx.m.debug.as_mut().unwrap();
        let (file, line, _) = d.locate(self.tcx, span).unwrap_or((0, 0, 0));
        known.insert(key, d.variables.len());
        let argument = v.argument_index.filter(|_| v.composite.is_none() && whole_local).map(|i| i as u32);
        d.variables.push(Variable { func, site, name: v.name.to_string(), ty, argument, file, line, pieces: vec![piece] });
    }

    fn lower_block(&mut self, bb: BasicBlock, data: &'tcx mir::BasicBlockData<'tcx>) {
        let l = self.block(bb);
        self.place_label(l);
        if let Some(d) = &mut self.r.cx.m.debug {
            d.new_block = true;
        }
        for s in &data.statements {
            self.r.next_statement();
            self.span = s.source_info.span;
            if !self.prepares_constant(s) {
                self.mark_line(s.source_info);
            }
            self.statement(s);
        }
        let t = &data.terminator;
        self.r.next_statement();
        self.span = t.source_info.span;
        self.mark_line(t.source_info);
        self.r.pad = t.unwind().and_then(|u| self.pad_for(*u));
        self.terminator(t);
        self.r.pad = None;
    }

    /// Emits the landing pads used so far. `funclet` is where the cleanup code of Windows starts.
    fn landing_pads(&mut self, funclet: u32) {
        for (u, _, l) in std::mem::take(&mut self.pads) {
            self.place_label(l);
            self.r.next_statement();
            match u {
                UnwindAction::Cleanup(bb) => {
                    let l = self.block(bb);
                    if self.r.cx.m.linux {
                        let e = self.exception();
                        self.retget(e, 8, 0, 0);
                        self.jmp(l);
                    } else {
                        self.op(Op { op: op::THUNK, a: l, c: funclet, ..Default::default() });
                    }
                }
                UnwindAction::Terminate(r) => self.panic(r.lang_item(), &[], None),
                _ => unreachable!(),
            }
        }
    }

    fn terminator(&mut self, t: &Terminator<'tcx>) {
        match &t.kind {
            TerminatorKind::Goto { target, .. } => {
                let l = self.block(*target);
                self.jmp(l);
            }
            TerminatorKind::Return => self.ret(),
            TerminatorKind::Unreachable => self.trap(),
            TerminatorKind::UnwindResume if !self.r.cx.m.linux => {
                let c = self.r.fidx as u32;
                self.op(Op { op: op::FUNCRET, c, ..Default::default() });
            }
            TerminatorKind::UnwindResume => {
                let e = self.exception();
                self.call_lib("_Unwind_Resume", &[e], false);
                self.trap();
            }
            TerminatorKind::UnwindTerminate(r) => self.panic(r.lang_item(), &[], None),
            TerminatorKind::Drop { place, target, .. } => {
                let p = self.place(*place);
                self.drop_place(p, *target);
            }
            TerminatorKind::SwitchInt { discr, targets } => {
                let d = self.operand(discr);
                let w = d.layout.size.bytes();
                let s = self.scalar(d);
                // The last case needs no test if there are no others.
                let last = (self.optimized() && self.mir.basic_blocks[targets.otherwise()].is_empty_unreachable()).then(|| targets.iter().last()).flatten();
                for (v, bb) in targets.iter() {
                    if let Some((u, bb)) = last && u == v {
                        let l = self.block(bb);
                        return self.jmp(l);
                    }
                    let l = self.block(bb);
                    if w == 16 {
                        let k = self.konst(v, 16);
                        let c = self.cmp(cmp::EQ, 16, false, s, Rhs::S(k));
                        self.br(op::BRNZ, c, 1, l);
                    } else {
                        self.op(Op { op: op::BREQ, w: w as u8, a: s.0, aoff: s.1, c: l, imm: v as i64, ..Default::default() });
                    }
                }
                let l = self.block(targets.otherwise());
                self.jmp(l);
            }
            TerminatorKind::Assert { cond, expected, msg, target, .. } => {
                let l = self.block(*target);
                if !self.tcx.sess.overflow_checks() && msg.is_optional_overflow_check() {
                    return self.jmp(l);
                }
                let c = self.operand(cond);
                let c = self.scalar(c);
                self.br(if *expected { op::BRNZ } else { op::BRZ }, c, 1, l);
                let mut args = vec![];
                let mut get = |fx: &mut Self, o: &Operand<'tcx>| {
                    let v = fx.operand(o);
                    let s = fx.scalar(v);
                    let n = v.layout.size.bytes();
                    if n == 16 {
                        args.extend([s, (s.0, s.1 + 8)]);
                    } else {
                        let s = if n == 8 { s } else { fx.ext(s, n, 8, false) };
                        args.push(s);
                    }
                };
                let item = match &**msg {
                    AssertKind::BoundsCheck { len, index } => {
                        get(self, index);
                        get(self, len);
                        LangItem::PanicBoundsCheck
                    }
                    AssertKind::MisalignedPointerDereference { required, found } => {
                        get(self, required);
                        get(self, found);
                        LangItem::PanicMisalignedPointerDereference
                    }
                    AssertKind::NullPointerDereference => LangItem::PanicNullPointerDereference,
                    AssertKind::NullReferenceConstructed => LangItem::PanicNullReferenceConstructed,
                    AssertKind::InvalidEnumConstruction(s) => {
                        get(self, s);
                        LangItem::PanicInvalidEnumConstruction
                    }
                    m => m.panic_function(),
                };
                self.panic(item, &args, Some(t.source_info));
            }
            TerminatorKind::Call { func, args, destination, target, fn_span, .. } => {
                let si = SourceInfo { span: *fn_span, ..t.source_info };
                self.call(si, func, args, *destination, *target);
            }
            TerminatorKind::InlineAsm { template, operands, targets, options, .. } => {
                // The one form std needs so far: `__fastfail`, used by `abort`.
                if let [rustc_ast::InlineAsmTemplatePiece::String(t)] = &template[..]
                    && matches!(&**t, "int $0x29" | "int $$0x29")
                    && let [InlineAsmOperand::In { value, .. }] = &operands[..]
                    && targets.is_empty()
                {
                    let v = self.operand(value);
                    let s = self.scalar(v);
                    self.op(Op { op: op::ARG, w: 4, cc: 1, a: s.0, aoff: s.1, ..Default::default() });
                    self.op(Op { op: op::TRAP, cc: 1, ..Default::default() });
                } else {
                    self.inline_asm(template, operands, targets, *options);
                }
            }
            TerminatorKind::TailCall { func, args, fn_span } => {
                self.tail = true;
                let si = SourceInfo { span: *fn_span, ..t.source_info };
                self.call(si, func, args, mir::Place::return_place(), None);
                self.tail = false;
            }
            k => rustc_span::bug!("unexpected terminator in codegen: {k:?}"),
        }
    }

    /// Runs an `asm!` block through its wrapper function: inputs and outputs travel in one stack slot.
    fn inline_asm(&mut self, template: &[rustc_ast::InlineAsmTemplatePiece], operands: &[InlineAsmOperand<'tcx>], targets: &[BasicBlock], options: rustc_ast::InlineAsmOptions) {
        const REG: u32 = 64; // the largest register
        let state = self.slot(REG as u64 * operands.len().max(1) as u64, 64);
        let mut ops = vec![];
        let mut outs: Vec<(Place<'tcx>, u32)> = vec![];
        let input = |fx: &mut Self, o: &Operand<'tcx>, at: u32| {
            let v = fx.operand(o);
            let size = v.layout.size.bytes();
            if size < 8 {
                fx.op(Op { op: op::CONST, w: 8, dst: state, doff: at, ..Default::default() });
            }
            let s = fx.part(v, 0, size);
            fx.copy((state, at), s, size);
            !v.layout.is_uninhabited()
        };
        for (i, o) in operands.iter().enumerate() {
            let at = i as u32 * REG;
            let text = |fx: &mut Self, c: CScalar, l| AsmOperand::Text(fx.r.cx.asm_const(c, l, fx.span));
            ops.push(match o {
                InlineAsmOperand::In { reg, value } => {
                    if !input(self, value, at) {
                        return self.trap(); // never reached: the operand has no values
                    }
                    AsmOperand::Reg(RegOperand { reg: *reg, input: true, early: false, load: Some(at), store: None })
                }
                InlineAsmOperand::Out { reg, late, place } => {
                    if let Some(p) = place {
                        outs.push((self.place(*p), at));
                    }
                    AsmOperand::Reg(RegOperand { reg: *reg, input: false, early: !late, load: None, store: place.map(|_| at) })
                }
                InlineAsmOperand::InOut { reg, late, in_value, out_place } => {
                    if !input(self, in_value, at) {
                        return self.trap();
                    }
                    if let Some(p) = out_place {
                        outs.push((self.place(*p), at));
                    }
                    // Without an output place the register is still overwritten.
                    let _ = late;
                    AsmOperand::Reg(RegOperand { reg: *reg, input: true, early: true, load: Some(at), store: out_place.map(|_| at) })
                }
                InlineAsmOperand::Const { value } => {
                    let l = self.layout(self.mono(value.const_.ty()));
                    let c = self.mono(value.const_).eval(self.tcx, env(), self.span).expect("erroneous constant missed by collector");
                    let ConstValue::Scalar(c) = c else { rustc_span::bug!("asm const {c:?}") };
                    text(self, rustc_codegen_ssa::common::asm_const_ptr_clean(self.tcx, c), l)
                }
                InlineAsmOperand::SymFn { value } => {
                    let ty = self.mono(value.const_.ty());
                    let ty::FnDef(def, args) = ty.kind() else { rustc_span::bug!("asm sym {ty:?}") };
                    let inst = Instance::resolve_for_fn_ptr(self.tcx, env(), def, args.no_bound_vars().unwrap()).unwrap();
                    AsmOperand::Text(symbol_ref(self.tcx.symbol_name(inst).name))
                }
                InlineAsmOperand::SymStatic { def_id } => {
                    AsmOperand::Text(symbol_ref(self.tcx.symbol_name(Instance::mono(self.tcx, *def_id)).name))
                }
                InlineAsmOperand::Label { target_index } => AsmOperand::Label(*target_index),
            });
        }
        let cx = &mut *self.r.cx;
        let name = cx.asm_name();
        let Some(text) = crate::asm::wrapper(self.tcx, self.instance.def_id(), cx.m.linux, &name, template, &ops, options) else {
            return self.unsup("inline assembly that needs this many registers");
        };
        cx.m.asm += &text;
        let c = cx.sym(&name);
        let p = self.lea((state, 0));
        self.call_raw(Callee::Sym(c), &[Arg::Val(p, 8, 0)]);
        let exit = self.tmp(4);
        self.retget(exit, 4, 0, 0);
        for (d, at) in outs {
            let v = self.val((state, at), d.layout);
            self.write(d, v);
        }
        for (i, &t) in targets.iter().enumerate().rev() {
            let l = self.block(t);
            if i == 0 {
                return self.jmp(l);
            }
            self.op(Op { op: op::BREQ, w: 4, a: exit.0, aoff: exit.1, c: l, imm: i as i64, ..Default::default() });
        }
        self.trap();
    }

    fn statement(&mut self, s: &Statement<'tcx>) {
        match &s.kind {
            StatementKind::Assign(a) => {
                let d = self.place(a.0);
                self.rvalue(d, &a.1);
            }
            StatementKind::SetDiscriminant { place, variant_index } => {
                let p = self.place(**place);
                self.set_discr(p, *variant_index);
            }
            StatementKind::Intrinsic(i) => match &**i {
                NonDivergingIntrinsic::Assume(_) => {}
                NonDivergingIntrinsic::CopyNonOverlapping(c) => {
                    let (d, s, n) = (self.operand(&c.dst), self.operand(&c.src), self.operand(&c.count));
                    self.mem_op("memcpy", d, s, n);
                }
            },
            StatementKind::Coverage(kind) => {
                let i = match s.source_info.scope.inlined_instance(&self.mir.source_scopes) {
                    Some(i) => self.mono(i),
                    None => self.instance,
                };
                if let Some((counter, n)) = self.r.cx.counter(i, kind) {
                    let p = self.symaddr(counter, 8 * n as i64);
                    let old = self.load(p, 0, 8);
                    let new = self.bin(bin::ADD, 8, false, old, Rhs::I(1));
                    self.store(p, 0, new, 8);
                }
            }
            // The optimizer lets variables share memory.
            StatementKind::StorageDead(l) if self.tcx.sess.opts.optimize != rustc_session::config::OptLevel::No && l.index() > self.mir.arg_count => {
                let Place { base, layout, .. } = self.locals[l.index()];
                if let Base::Slot(dst) = base && layout.size.bytes() > 0 {
                    self.op(Op { op: op::DEAD, dst, c: layout.size.bytes() as u32, ..Default::default() });
                }
            }
            _ => {}
        }
    }

    /// memcpy/memmove of `count` elements of the type `dst` points to.
    fn mem_op(&mut self, f: &str, dst: V<'tcx>, src: V<'tcx>, count: V<'tcx>) {
        let el = self.layout(dst.layout.ty.builtin_deref(true).unwrap()).size.bytes();
        let (d, s, n) = (self.scalar(dst), self.scalar(src), self.scalar(count));
        let n = self.bin(bin::MUL, 8, false, n, Rhs::I(el as i64));
        self.call_lib(f, &[d, s, n], false);
    }

    fn rvalue(&mut self, d: Place<'tcx>, rv: &Rvalue<'tcx>) {
        match rv {
            Rvalue::Use(Operand::Constant(c), _) if self.mono(c.const_).eval(self.tcx, env(), c.span).is_ok_and(|v| v.all_bytes_uninit(self.tcx)) => {}
            Rvalue::Use(o, _) | Rvalue::WrapUnsafeBinder(o, _) => {
                let v = self.operand(o);
                self.write(d, v);
            }
            Rvalue::Ref(_, _, p) | Rvalue::RawPtr(_, p) => {
                let p = self.place(*p);
                let a = self.addr(p);
                match p.meta {
                    Some(m) if self.has_meta(p.layout.ty) => self.write_pair(d, a, m),
                    _ => self.write_s(d, a),
                }
            }
            Rvalue::Reborrow(_, _, p) => {
                let p = self.place(*p);
                let v = self.read(p);
                self.write(d, v);
            }
            Rvalue::ThreadLocalRef(def) => {
                if !def.is_local() && self.tcx.needs_thread_local_shim(*def) {
                    let i = Instance { def: InstanceKind::Shim(ShimKind::ThreadLocal(*def)), args: ty::GenericArgs::empty() };
                    let c = self.r.cx.instance_sym(i);
                    let p = self.call_c(Callee::Sym(c), &[], true).unwrap();
                    self.write_s(d, p);
                } else if self.r.cx.m.linux {
                    let c = self.r.cx.static_sym(*def);
                    let p = self.tmp(8);
                    self.op(Op { op: op::SYMADDR, cc: access::TLS, dst: p.0, c, ..Default::default() });
                    self.write_s(d, p);
                } else {
                    let c = self.r.cx.static_sym(*def);
                    let index = self.r.cx.sym("_tls_index");
                    let index = self.symaddr(index, 0);
                    let index = self.load(index, 0, 4);
                    let p = self.tmp(8);
                    self.op(Op { op: op::SYMADDR, cc: access::SECREL, dst: p.0, a: index.0, aoff: index.1, c, ..Default::default() });
                    self.write_s(d, p);
                }
            }
            Rvalue::BinaryOp(o, ab) => {
                let (a, b) = (self.operand(&ab.0), self.operand(&ab.1));
                self.binop(d, *o, a, b);
            }
            Rvalue::UnaryOp(o, a) => {
                let v = self.operand(a);
                let w = v.layout.size.bytes();
                match o {
                    UnOp::PtrMetadata => {
                        if let BackendRepr::ScalarPair { .. } = v.layout.backend_repr {
                            let m = self.pair(v).1;
                            self.write_s(d, m);
                        }
                    }
                    UnOp::Not if v.layout.ty.is_bool() => {
                        let s = self.scalar(v);
                        let r = self.bin(bin::XOR, 1, false, s, Rhs::I(1));
                        self.write_s(d, r);
                    }
                    UnOp::Neg if let Some(n) = float_size(v.layout.ty) => {
                        // Flip the sign bit, which sits in the last (at most 8-byte) chunk.
                        self.write(d, v);
                        let hi = n.saturating_sub(8);
                        let cw = n.min(8);
                        let s = self.part(v, hi, cw);
                        let r = self.bin(bin::XOR, cw, false, s, Rhs::I((1u64 << (8 * cw - 1)) as i64));
                        match d.base {
                            Base::Slot(x) => self.copy((x, (d.off + hi as i64) as u32), r, cw),
                            Base::Ptr(p) => self.store(p, d.off + hi as i64, r, cw),
                        }
                    }
                    UnOp::Not | UnOp::Neg => {
                        let s = self.scalar(v);
                        let r = self.un(if *o == UnOp::Not { un::NOT } else { un::NEG }, w, s);
                        self.write_s(d, r);
                    }
                }
            }
            Rvalue::Discriminant(p) => {
                let p = self.place(*p);
                self.get_discr(d, p);
            }
            Rvalue::Repeat(o, n) => {
                let v = self.operand(o);
                let n = self.mono(*n).try_to_target_usize(self.tcx).unwrap();
                self.repeat(d, v, n);
            }
            Rvalue::Aggregate(k, ops) => match &**k {
                AggregateKind::RawPtr(..) => {
                    let (p, m) = (self.operand(&ops[FieldIdx::from_u32(0)]), self.operand(&ops[FieldIdx::from_u32(1)]));
                    let ps = self.scalar(p);
                    if m.layout.is_zst() {
                        self.write_s(d, ps);
                    } else {
                        let ms = self.scalar(m);
                        self.write_pair(d, ps, ms);
                    }
                }
                k => {
                    let (variant, active) = match k {
                        AggregateKind::Adt(_, v, _, _, a) => (*v, *a),
                        _ => (FIRST_VARIANT, None),
                    };
                    let vd = if let AggregateKind::Adt(..) = k {
                        Place { layout: d.layout.for_variant(&*self.r.cx, variant), ..d }
                    } else {
                        d
                    };
                    for (i, o) in ops.iter_enumerated() {
                        let v = self.operand(o);
                        let i = active.unwrap_or(i).index();
                        let f = if let AggregateKind::Array(_) = k { self.index_const(d, i as u64) } else { self.field(vd, i) };
                        self.write(f, v);
                    }
                    self.set_discr(d, variant);
                }
            },
            Rvalue::Cast(k, o, ty) => {
                let ty = self.mono(*ty);
                self.cast(d, *k, o, ty);
            }
            Rvalue::CopyForDeref(_) => rustc_span::bug!("CopyForDeref in codegen"),
        }
    }

    fn repeat(&mut self, d: Place<'tcx>, v: V<'tcx>, n: u64) {
        let size = v.layout.size.bytes();
        if size == 0 || n == 0 {
            return;
        }
        let fill = match v.k {
            Kind::Imm(0) => Some(self.konst(0, 8)),
            _ if size == 1 => {
                let s = self.scalar(v);
                Some(self.ext(s, 1, 8, false))
            }
            _ => None,
        };
        if n <= 8 && size <= 8 {
            for i in 0..n {
                let e = self.index_const(d, i);
                self.write(e, v);
            }
        } else if let Some(b) = fill {
            let a = self.addr(d);
            let len = self.konst((size * n) as u128, 8);
            self.call_lib("memset", &[a, b, len], false);
        } else {
            let i = self.konst(0, 8);
            let (top, done) = (self.label(), self.label());
            self.place_label(top);
            let c = self.cmp(cmp::EQ, 8, false, i, Rhs::I(n as i64));
            self.br(op::BRNZ, c, 1, done);
            let e = self.index(d, i);
            self.write(e, v);
            self.bin_to(i, op::BIN, bin::ADD, 8, false, i, Rhs::I(1), 0);
            self.jmp(top);
            self.place_label(done);
        }
    }

    fn binop(&mut self, d: Place<'tcx>, o: BinOp, a: V<'tcx>, b: V<'tcx>) {
        let ty = a.layout.ty;
        let w = a.layout.size.bytes();
        let sg = is_signed(ty);
        let cc = match o {
            BinOp::Eq => Some(cmp::EQ),
            BinOp::Ne => Some(cmp::NE),
            BinOp::Lt => Some(cmp::LT),
            BinOp::Le => Some(cmp::LE),
            BinOp::Gt => Some(cmp::GT),
            BinOp::Ge => Some(cmp::GE),
            _ => None,
        };
        if w == 0 {
            // Comparing unit-like values.
            let r = matches!(o, BinOp::Eq | BinOp::Le | BinOp::Ge) as u128;
            let v = self.imm(r, d.layout);
            return self.write(d, v);
        }
        if let Some(fw) = float_size(ty) {
            if fw != 4 && fw != 8 {
                return self.soft_float(d, o, cc, a, b);
            }
            let (x, y) = (self.scalar(a), self.scalar(b));
            if o == BinOp::Rem {
                let c = self.r.cx.sym(if fw == 4 { "fmodf" } else { "fmod" });
                self.call_raw(Callee::Sym(c), &[Arg::Val(x, fw, F_FLOAT), Arg::Val(y, fw, F_FLOAT)]);
                let t = self.tmp(fw);
                self.retget(t, fw, 0, F_FLOAT);
                return self.write_s(d, t);
            }
            let (code, k, rw) = match (cc, o) {
                (Some(c), _) => (op::FCMP, c, 1),
                (_, BinOp::Add) => (op::FBIN, fbin::ADD, fw),
                (_, BinOp::Sub) => (op::FBIN, fbin::SUB, fw),
                (_, BinOp::Mul) => (op::FBIN, fbin::MUL, fw),
                (_, BinOp::Div) => (op::FBIN, fbin::DIV, fw),
                _ => rustc_span::bug!("float op {o:?}"),
            };
            let t = self.tmp(rw);
            self.op(Op { op: code, w: fw as u8, cc: k, dst: t.0, a: x.0, aoff: x.1, b: y.0, boff: y.1, ..Default::default() });
            return self.write_s(d, t);
        }
        if let (Some(c), BackendRepr::ScalarPair { .. }) = (cc, a.layout.backend_repr) {
            // Wide pointers: compare addresses, then metadata.
            let ((p, m), (q, n)) = (self.pair(a), self.pair(b));
            let r = if c == cmp::EQ || c == cmp::NE {
                let (x, y) = (self.cmp(c, 8, false, p, Rhs::S(q)), self.cmp(c, 8, false, m, Rhs::S(n)));
                self.bin(if c == cmp::EQ { bin::AND } else { bin::OR }, 1, false, x, Rhs::S(y))
            } else {
                let strict = if c == cmp::LT || c == cmp::LE { cmp::LT } else { cmp::GT };
                let eq = self.cmp(cmp::EQ, 8, false, p, Rhs::S(q));
                let hi = self.cmp(strict, 8, false, p, Rhs::S(q));
                let lo = self.cmp(c, 8, false, m, Rhs::S(n));
                self.select(eq, 1, lo, hi)
            };
            return self.write_s(d, r);
        }
        let x = self.scalar(a);
        if let Some(c) = cc {
            let y = self.rhs(b, sg);
            let r = self.cmp(c, w, sg, x, y);
            return self.write_s(d, r);
        }
        match o {
            BinOp::Cmp => {
                let y = self.rhs(b, sg);
                let gt = self.cmp(cmp::GT, w, sg, x, y);
                let lt = self.cmp(cmp::LT, w, sg, x, y);
                let r = self.bin(bin::SUB, 1, false, gt, Rhs::S(lt));
                self.write_s(d, r);
            }
            BinOp::Offset => {
                let el = self.layout(ty.builtin_deref(true).unwrap()).size.bytes();
                let y = self.scalar(b);
                let o = self.bin(bin::MUL, 8, false, y, Rhs::I(el as i64));
                let r = self.bin(bin::ADD, 8, false, x, Rhs::S(o));
                self.write_s(d, r);
            }
            BinOp::Shl | BinOp::ShlUnchecked | BinOp::Shr | BinOp::ShrUnchecked => {
                let k = if matches!(o, BinOp::Shl | BinOp::ShlUnchecked) { bin::SHL } else { bin::SHR };
                let y = self.shift_amount(b, w);
                let r = self.bin(k, w, sg, x, y);
                self.write_s(d, r);
            }
            BinOp::AddWithOverflow | BinOp::SubWithOverflow | BinOp::MulWithOverflow => {
                let k = match o {
                    BinOp::AddWithOverflow => bin::ADD,
                    BinOp::SubWithOverflow => bin::SUB,
                    _ => bin::MUL,
                };
                if let Base::Slot(s) = d.base
                    && (d.off, w <= 8) == (0, true)
                    && self.r.split(s) == Some(w as u32)
                {
                    let y = self.rhs(b, sg);
                    return self.bin_to((s, 0), op::OVF, k, w, sg, x, y, s + 1);
                }
                let (r, f) = self.overflowing(k, w, sg, x, b);
                self.write_pair(d, r, f);
            }
            BinOp::Div | BinOp::Rem if w == 16 => {
                let y = self.scalar(b);
                let name = match (o == BinOp::Div, sg) {
                    (true, true) => "__divti3",
                    (true, false) => "__udivti3",
                    (false, true) => "__modti3",
                    (false, false) => "__umodti3",
                };
                let r = self.call128(name, x, y, None);
                self.write_s(d, r);
            }
            _ => {
                let k = match o {
                    BinOp::Add | BinOp::AddUnchecked => bin::ADD,
                    BinOp::Sub | BinOp::SubUnchecked => bin::SUB,
                    BinOp::Mul | BinOp::MulUnchecked => bin::MUL,
                    BinOp::Div => bin::DIV,
                    BinOp::Rem => bin::REM,
                    BinOp::BitXor => bin::XOR,
                    BinOp::BitAnd => bin::AND,
                    BinOp::BitOr => bin::OR,
                    _ => unreachable!(),
                };
                let y = self.rhs(b, sg);
                let r = self.bin(k, w, sg, x, y);
                self.write_s(d, r);
            }
        }
    }

    /// Shift counts may have any integer type; only the low bits matter.
    fn shift_amount(&mut self, b: V<'tcx>, w: u64) -> Rhs {
        if let Kind::Imm(i) = b.k {
            return Rhs::I((i as u64 & (8 * w - 1)) as i64);
        }
        let s = self.part(b, 0, 1);
        let e = self.ext(s, 1, w.min(8), false);
        Rhs::S(if w == 16 { self.bin(bin::AND, 8, false, e, Rhs::I(127)) } else { e })
    }

    fn overflowing(&mut self, k: u8, w: u64, sg: bool, x: S, b: V<'tcx>) -> (S, S) {
        if w == 16 && k == bin::MUL {
            let y = self.scalar(b);
            let o = self.konst(0, 4);
            let r = self.call128(if sg { "__rust_i128_mulo" } else { "__rust_u128_mulo" }, x, y, Some(o));
            return (r, self.cmp(cmp::NE, 4, false, o, Rhs::I(0)));
        }
        let y = self.rhs(b, sg);
        let (d, f) = (self.tmp(w), self.tmp(1));
        self.bin_to(d, op::OVF, k, w, sg, x, y, f.0);
        (d, f)
    }

    /// 128-bit runtime call. Win64 takes operands by pointer and returns in xmm0.
    fn call128(&mut self, name: &str, x: S, y: S, ovf: Option<S>) -> S {
        if self.r.cx.m.linux {
            let mut args = vec![Arg::Pair(x), Arg::Pair(y)];
            if let Some(o) = ovf {
                args.push(Arg::Val(self.lea(o), 8, 0));
            }
            let c = self.r.cx.sym(name);
            self.call_raw(Callee::Sym(c), &args);
            let t = self.tmp(16);
            self.get_ret(&[(0, 8, 0), (8, 8, 0)], t.0);
            return t;
        }
        // The callee may assume 16-byte alignment and may overwrite its arguments.
        let (a, b) = (self.tmp(16), self.tmp(16));
        self.copy(a, x, 16);
        self.copy(b, y, 16);
        let mut args = vec![self.lea(a), self.lea(b)];
        if let Some(o) = ovf {
            args.push(self.lea(o));
        }
        self.call_lib(name, &args, false);
        let t = self.tmp(16);
        self.retget(t, 16, 0, 0);
        t
    }

    fn cast(&mut self, d: Place<'tcx>, k: CastKind, o: &Operand<'tcx>, _: Ty<'tcx>) {
        if let CastKind::PointerCoercion(PointerCoercion::ReifyFnPointer(_), _) = k {
            let from = self.mono(o.ty(self.mir, self.tcx));
            let ty::FnDef(def, args) = from.kind() else { rustc_span::bug!("reify {from:?}") };
            let i = Instance::resolve_for_fn_ptr(self.tcx, env(), def, args.no_bound_vars().unwrap()).unwrap();
            let s = self.r.cx.instance_sym(i);
            let p = self.symaddr(s, 0);
            return self.write_s(d, p);
        }
        let v = self.operand(o);
        let from = v.layout.ty;
        match k {
            CastKind::PointerCoercion(PointerCoercion::ClosureFnPointer(_), _) => {
                let ty::Closure(def, args) = from.kind() else { rustc_span::bug!("closure cast {from:?}") };
                let i = Instance::resolve_closure(self.tcx, def, args, ty::ClosureKind::FnOnce);
                let s = self.r.cx.instance_sym(i);
                let p = self.symaddr(s, 0);
                self.write_s(d, p);
            }
            CastKind::PointerCoercion(PointerCoercion::Unsize, _) => self.unsize(d, v),
            CastKind::Transmute | CastKind::BoxDerefTransmute | CastKind::Subtype
            | CastKind::PointerCoercion(PointerCoercion::UnsafeFnPointer, _) => {
                if v.layout.size != d.layout.size {
                    return self.trap(); // unreachable by construction: transmute of unequal sizes
                }
                self.write(d, v)
            }
            CastKind::PointerCoercion(..) => rustc_span::bug!("{k:?} in codegen"),
            _ => self.num_cast(d, v),
        }
    }

    /// Calls a function of `compiler_builtins`, all of which are ordinary `extern "C"` functions.
    fn builtin(&mut self, name: &str, args: &[V<'tcx>], d: Place<'tcx>) {
        let sig = self.tcx.mk_fn_sig_safe_rust_abi(args.iter().map(|a| a.layout.ty), d.layout.ty);
        let sig = ty::FnSig { fn_sig_kind: sig.fn_sig_kind.set_abi(ExternAbi::C { unwind: false }), ..sig };
        let abi = self.r.cx.fn_abi_of_fn_ptr(ty::Binder::dummy(sig), ty::List::empty());
        let c = self.r.cx.sym(name);
        self.call_abi(Callee::Sym(c), abi, args, None, d);
    }

    /// Tells the optimizer to keep the memory accesses from record `at` on.
    fn volatile(&mut self, at: usize) {
        for o in &mut self.r.cx.m.ops[at..] {
            if matches!(o.op, op::LOAD | op::STORE) {
                o.cc = 1;
            }
        }
    }

    /// Converts to another numeric type through a temporary.
    fn converted(&mut self, v: V<'tcx>, ty: Ty<'tcx>) -> V<'tcx> {
        let t = self.stack(self.layout(ty));
        self.num_cast(t, v);
        self.read(t)
    }

    /// Arithmetic on the types that x86-64 has no instructions for: `f16` and `f128`.
    fn soft_float(&mut self, d: Place<'tcx>, o: BinOp, cc: Option<u8>, a: V<'tcx>, b: V<'tcx>) {
        if a.layout.size.bytes() == 2 {
            // Exact in f32, whose precision is high enough that rounding twice changes nothing.
            let f32 = self.tcx.types.f32;
            let (x, y) = (self.converted(a, f32), self.converted(b, f32));
            if cc.is_some() {
                return self.binop(d, o, x, y);
            }
            let t = self.stack(self.layout(f32));
            self.binop(t, o, x, y);
            let r = self.read(t);
            return self.num_cast(d, r);
        }
        let Some(c) = cc else {
            let f = match o {
                BinOp::Add => "__addtf3",
                BinOp::Sub => "__subtf3",
                BinOp::Mul => "__multf3",
                BinOp::Div => "__divtf3",
                BinOp::Rem => "fmodf128",
                _ => rustc_span::bug!("float op {o:?}"),
            };
            return self.builtin(f, &[a, b], d);
        };
        // Each of these returns a number whose comparison with zero is false for NaN (true for `ne`).
        let f = ["__eqtf2", "__netf2", "__lttf2", "__letf2", "__gttf2", "__getf2"][c as usize];
        let t = self.stack(self.layout(self.tcx.types.isize));
        self.builtin(f, &[a, b], t);
        let t = self.read(t);
        let t = self.scalar(t);
        let r = self.cmp(c, 8, true, t, Rhs::I(0));
        self.write_s(d, r);
    }

    /// Casts that involve `f16` or `f128`, or a float and a 128-bit integer.
    fn soft_cast(&mut self, d: Place<'tcx>, v: V<'tcx>) {
        let types = &self.tcx.types;
        let (from, to) = (v.layout.ty, d.layout.ty);
        let name = |w| match w { 2 => "hf", 4 => "sf", 8 => "df", _ => "tf" };
        let int = |w| match w { 4 => "si", 8 => "di", _ => "ti" };
        let f = match (float_size(from), float_size(to)) {
            (Some(a), Some(b)) if a == b => return self.write(d, v),
            (Some(a), Some(b)) => format!("__{}{}{}f2", if a < b { "extend" } else { "trunc" }, name(a), &name(b)[..1]),
            // Every integer that f16 can hold at all is exact in f32.
            (Some(2), None) => {
                let x = self.converted(v, types.f32);
                return self.num_cast(d, x);
            }
            (None, Some(2)) => {
                let x = self.converted(v, types.f32);
                return self.num_cast(d, x);
            }
            // The functions exist for integers of at least 32 bits.
            (None, Some(b)) => {
                let w = v.layout.size.bytes();
                if w < 4 {
                    let x = self.converted(v, types.i32);
                    return self.num_cast(d, x);
                }
                format!("__float{}{}{}", if is_signed(from) { "" } else { "un" }, int(w), name(b))
            }
            (Some(a), None) => {
                let w = d.layout.size.bytes();
                if w < 4 {
                    // Saturates at the bounds of the small type, then truncates.
                    let x = self.converted(v, types.f64);
                    return self.num_cast(d, x);
                }
                format!("__fix{}{}{}", if is_signed(to) { "" } else { "uns" }, name(a), int(w))
            }
            _ => unreachable!(),
        };
        self.builtin(&f, &[v], d);
    }

    /// `v as T`, where `d` has type `T`.
    fn num_cast(&mut self, d: Place<'tcx>, v: V<'tcx>) {
        let (from, ty) = (v.layout.ty, d.layout.ty);
        {
            {
                let (fw, tw) = (v.layout.size.bytes(), d.layout.size.bytes());
                if let BackendRepr::ScalarPair { .. } = v.layout.backend_repr {
                    if let BackendRepr::ScalarPair { .. } = d.layout.backend_repr {
                        return self.write(d, v);
                    }
                    let p = self.pair(v).0;
                    return self.write_s(d, p);
                }
                let (ff, tf) = (float_size(from), float_size(ty));
                if let (None, None, Kind::Imm(i), 1..) = (ff, tf, v.k, fw) {
                    let (up, bits) = (128 - 8 * fw as u32, 8 * tw as u32);
                    let i = if is_signed(from) { ((i << up) as i128 >> up) as u128 } else { i };
                    let r = self.imm(i & (u128::MAX >> (128 - bits)), d.layout);
                    return self.write(d, r);
                }
                if [ff, tf].iter().any(|f| matches!(f, Some(2 | 16))) || (ff.is_some() || tf.is_some()) && fw.max(tw) == 16 {
                    return self.soft_cast(d, v);
                }
                let s = self.scalar(v);
                let code = match (ff, tf) {
                    (None, None) => op::EXT,
                    (None, Some(_)) => op::I2F,
                    (Some(_), None) => op::F2I,
                    (Some(_), Some(_)) if fw == tw => return self.write(d, v),
                    (Some(_), Some(_)) => op::F2F,
                };
                let sg = if code == op::F2I { is_signed(ty) } else { is_signed(from) };
                let t = self.tmp(tw);
                self.op(Op { op: code, w: fw as u8, cc: tw as u8, f: sg as u8, dst: t.0, a: s.0, aoff: s.1, ..Default::default() });
                self.write_s(d, t);
            }
        }
    }

    fn unsize_meta(&mut self, a: Ty<'tcx>, b: Ty<'tcx>, old: Option<S>) -> S {
        let (a, b) = self.tcx.struct_lockstep_tails_for_codegen(a, b, env());
        match (a.kind(), b.kind()) {
            (ty::Array(_, n), ty::Slice(_)) => {
                let n = n.try_to_target_usize(self.tcx).unwrap();
                self.konst(n as u128, 8)
            }
            (ty::Dynamic(da, _), ty::Dynamic(db, _)) => {
                let old = old.unwrap();
                if da.principal_def_id() == db.principal_def_id() || db.principal_def_id().is_none() {
                    return old;
                }
                match self.tcx.supertrait_vtable_slot((a, b)) {
                    Some(i) => self.load(old, 8 * i as i64, 8),
                    None => old,
                }
            }
            (_, ty::Dynamic(db, _)) => {
                let tr = db.principal().map(|p| self.tcx.instantiate_bound_regions_with_erased(p));
                let s = self.r.cx.vtable_sym(a, tr);
                self.symaddr(s, 0)
            }
            _ => rustc_span::bug!("invalid unsizing {a:?} -> {b:?}"),
        }
    }

    fn unsize(&mut self, d: Place<'tcx>, v: V<'tcx>) {
        let (a, b) = (v.layout.ty, d.layout.ty);
        if let (Some(pa), Some(pb)) = (a.builtin_deref(true), b.builtin_deref(true)) {
            let (p, old) = if self.has_meta(pa) {
                let (p, m) = self.pair(v);
                (p, Some(m))
            } else {
                (self.scalar(v), None)
            };
            let m = self.unsize_meta(pa, pb, old);
            return self.write_pair(d, p, m);
        }
        // Smart pointer: exactly one field actually changes type.
        let Kind::Mem(src) = v.k else {
            let t = self.stack(v.layout);
            self.write(t, v);
            let v = self.read(t);
            return self.unsize(d, v);
        };
        if let (ty::Pat(x, _), ty::Pat(y, _)) = (a.kind(), b.kind()) {
            let sv = Place { layout: self.layout(x), ..src };
            let dv = Place { layout: self.layout(y), ..d };
            let sv = self.read(sv);
            return self.unsize(dv, sv);
        }
        for i in 0..v.layout.fields.count() {
            let (sf, df) = (self.field(src, i), self.field(d, i));
            if df.layout.is_zst() {
                continue;
            }
            let fv = self.read(sf);
            if sf.layout.ty == df.layout.ty {
                self.write(df, fv);
            } else {
                self.unsize(df, fv);
            }
        }
    }

    // --- enums ---

    fn set_discr(&mut self, p: Place<'tcx>, v: VariantIdx) {
        if p.layout.is_variant_uninhabited(v) {
            return;
        }
        let Variants::Multiple { tag_field, ref tag_encoding, .. } = p.layout.variants else { return };
        let value = match *tag_encoding {
            TagEncoding::Direct => p.layout.ty.discriminant_for_variant(self.tcx, v).unwrap().val,
            TagEncoding::Niche { untagged_variant, ref niche_variants, niche_start } => {
                if v == untagged_variant {
                    return;
                }
                ((v.as_u32() - niche_variants.start.as_u32()) as u128).wrapping_add(niche_start)
            }
        };
        let f = self.field(p, tag_field.index());
        let iv = self.imm(f.layout.size.truncate(value), f.layout);
        self.write(f, iv);
    }

    fn get_discr(&mut self, d: Place<'tcx>, p: Place<'tcx>) {
        let dw = d.layout.size.bytes();
        if p.layout.is_uninhabited() {
            return;
        }
        let (tag, tag_field, enc) = match &p.layout.variants {
            Variants::Empty => return,
            Variants::Single { index } => {
                let v = p.layout.ty.discriminant_for_variant(self.tcx, *index)
                    .map_or(index.as_u32() as u128, |x| x.val);
                let iv = self.imm(d.layout.size.truncate(v), d.layout);
                return self.write(d, iv);
            }
            Variants::Multiple { tag, tag_field, tag_encoding, .. } => (*tag, *tag_field, tag_encoding.clone()),
        };
        let f = self.field(p, tag_field.index());
        let w = f.layout.size.bytes();
        let fv = self.read(f);
        let t = self.scalar(fv);
        match enc {
            TagEncoding::Direct => {
                let sg = matches!(tag.primitive(), Primitive::Int(_, rustc_abi::Signedness::Signed));
                let r = self.ext(t, w, dw, sg);
                self.write_s(d, r);
            }
            TagEncoding::Niche { untagged_variant, niche_variants, niche_start } => {
                let start = niche_variants.start.as_u32() as u128;
                let max = (niche_variants.last.as_u32() - niche_variants.start.as_u32()) as u128;
                let ns = Size::from_bytes(w).truncate(niche_start);
                let k = |fx: &mut Self, v: u128| if w == 16 { Rhs::S(fx.konst(v, 16)) } else { Rhs::I(v as i64) };
                let nk = k(self, ns);
                let rel = self.bin(bin::SUB, w, false, t, nk);
                let mk = k(self, max);
                let is_niche = self.cmp(cmp::LE, w, false, rel, mk);
                let wide = self.ext(rel, w, dw, false);
                let sk = if dw == 16 { Rhs::S(self.konst(start, 16)) } else { Rhs::I(start as i64) };
                let tagged = self.bin(bin::ADD, dw, false, wide, sk);
                let other = self.konst(untagged_variant.as_u32() as u128, dw);
                let r = self.select(is_niche, dw, tagged, other);
                self.write_s(d, r);
            }
        }
    }

    // --- intrinsics ---

    /// Lowers an intrinsic call, or returns the instance to call instead.
    fn intrinsic(&mut self, si: SourceInfo, inst: Instance<'tcx>, args: &[Spanned<Operand<'tcx>>], dest: mir::Place<'tcx>, target: Option<BasicBlock>) -> Option<Instance<'tcx>> {
        let info = self.tcx.intrinsic(inst.def_id()).unwrap();
        let name = self.tcx.item_name(inst.def_id());
        let name = name.as_str();
        let ga = inst.args;
        const HANDLED: &[&str] = &[
            "abort_immediate", "breakpoint", "copy", "volatile_copy_memory", "volatile_copy_nonoverlapping_memory",
            "write_bytes", "volatile_set_memory", "size_of_val", "align_of_val", "vtable_size", "vtable_align",
            "exact_div", "integer_max", "integer_min", "saturating_add", "saturating_sub", "rotate_left", "rotate_right",
            "arith_offset", "ptr_mask", "ctlz", "ctlz_nonzero", "cttz", "cttz_nonzero", "ctpop", "bitreverse", "bswap",
            "assert_inhabited", "assert_zero_valid", "assert_mem_uninitialized_valid", "volatile_load", "volatile_store",
            "unaligned_volatile_load", "unaligned_volatile_store",
            "nontemporal_store", "ptr_offset_from", "ptr_offset_from_unsigned", "caller_location", "catch_unwind",
            "compare_bytes", "sqrt", "black_box", "raw_eq", "fadd_fast", "fsub_fast", "fmul_fast",
            "fdiv_fast", "frem_fast", "fadd_algebraic", "fsub_algebraic", "fmul_algebraic", "fdiv_algebraic",
            "frem_algebraic", "float_to_int_unchecked", "va_arg", "select_unpredictable",
        ];
        const SIMD: &[&str] = &[
            "simd_eq", "simd_ne", "simd_lt", "simd_le", "simd_gt", "simd_ge", "simd_add", "simd_sub", "simd_mul",
            "simd_div", "simd_rem", "simd_and", "simd_or", "simd_xor", "simd_shl", "simd_shr", "simd_splat",
            "simd_bitmask", "simd_extract", "simd_insert", "simd_extract_dyn", "simd_insert_dyn", "simd_shuffle",
            "simd_shuffle_const_generic", "simd_select", "simd_select_bitmask", "simd_neg", "simd_cast", "simd_as",
            "simd_cast_ptr", "simd_expose_provenance", "simd_with_exposed_provenance", "simd_arith_offset",
            "simd_saturating_add", "simd_saturating_sub", "simd_bswap", "simd_bitreverse", "simd_ctlz", "simd_cttz",
            "simd_ctpop", "simd_funnel_shl", "simd_funnel_shr", "simd_carryless_mul", "simd_fabs", "simd_fsqrt",
            "simd_ceil", "simd_floor", "simd_round", "simd_round_ties_even", "simd_trunc", "simd_fma",
            "simd_relaxed_fma", "simd_minimum_number_nsz", "simd_maximum_number_nsz", "simd_fsin", "simd_fcos",
            "simd_fexp", "simd_fexp2", "simd_flog", "simd_flog2", "simd_flog10", "simd_gather", "simd_scatter",
            "simd_masked_load", "simd_masked_store", "simd_reduce_add_ordered", "simd_reduce_add_unordered",
            "simd_reduce_mul_ordered", "simd_reduce_mul_unordered", "simd_reduce_all", "simd_reduce_any",
            "simd_reduce_and", "simd_reduce_or", "simd_reduce_xor", "simd_reduce_min", "simd_reduce_max",
        ];
        let forced = self.tcx.sess.opts.unstable_opts.force_intrinsic_fallback && !info.must_be_overridden;
        let fallback = forced || name == "sqrt" && !matches!(float_size(ga.type_at(0)), Some(4 | 8))
            || name == "select_unpredictable" && !(self.layout(ga.type_at(0)).backend_repr.is_scalar() && self.layout(ga.type_at(0)).size.bytes() <= 8);
        if fallback || !HANDLED.contains(&name) && !SIMD.contains(&name) && !name.starts_with("atomic_") {
            if info.must_be_overridden {
                self.unsup(&format!("the `{name}` intrinsic"));
                return None;
            }
            return Some(Instance::new_raw(inst.def_id(), ga));
        }
        let v: Vec<V<'tcx>> = args.iter().map(|a| self.operand(&a.node)).collect();
        // With MIR optimizations, asserts that always fail have no target.
        if target.is_none() && !name.starts_with("assert_") {
            if name != "abort_immediate" {
                self.unsup(&format!("the diverging `{name}` intrinsic"));
            }
            return None;
        }
        let d = self.place(dest);
        let w = v.first().map_or(0, |v| v.layout.size.bytes());
        let sg = v.first().is_some_and(|v| is_signed(v.layout.ty));
        match name {
            "breakpoint" => self.trap(),
            "copy" => self.mem_op("memmove", v[1], v[0], v[2]),
            "volatile_copy_memory" => self.mem_op("memmove", v[0], v[1], v[2]),
            "volatile_copy_nonoverlapping_memory" => self.mem_op("memcpy", v[0], v[1], v[2]),
            "write_bytes" | "volatile_set_memory" => {
                let el = self.layout(v[0].layout.ty.builtin_deref(true).unwrap()).size.bytes();
                let (p, b, n) = (self.scalar(v[0]), self.scalar(v[1]), self.scalar(v[2]));
                let b = self.ext(b, 1, 8, false);
                let n = self.bin(bin::MUL, 8, false, n, Rhs::I(el as i64));
                self.call_lib("memset", &[p, b, n], false);
            }
            "compare_bytes" => {
                let a: Vec<S> = v.iter().map(|x| self.scalar(*x)).collect();
                let r = self.call_lib("memcmp", &a, true).unwrap();
                self.write_s(d, r);
            }
            "raw_eq" => {
                let n = self.layout(ga.type_at(0)).size.bytes();
                if n == 0 {
                    let one = self.imm(1, d.layout);
                    self.write(d, one);
                } else {
                    let (p, q) = (self.scalar(v[0]), self.scalar(v[1]));
                    let n = self.konst(n as u128, 8);
                    let r = self.call_lib("memcmp", &[p, q, n], true).unwrap();
                    let e = self.cmp(cmp::EQ, 4, false, r, Rhs::I(0));
                    self.write_s(d, e);
                }
            }
            "size_of_val" | "align_of_val" => {
                let l = self.layout(ga.type_at(0));
                let meta = if let BackendRepr::ScalarPair { .. } = v[0].layout.backend_repr { Some(self.pair(v[0]).1) } else { None };
                let (s, a) = self.size_align(l, meta);
                self.write_s(d, if name == "size_of_val" { s } else { a });
            }
            "vtable_size" | "vtable_align" => {
                let p = self.scalar(v[0]);
                let i = if name == "vtable_size" { ty::COMMON_VTABLE_ENTRIES_SIZE } else { ty::COMMON_VTABLE_ENTRIES_ALIGN };
                let r = self.load(p, 8 * i as i64, 8);
                self.write_s(d, r);
            }
            "exact_div" => self.binop(d, BinOp::Div, v[0], v[1]),
            "integer_max" | "integer_min" => {
                let x = self.scalar(v[0]);
                if w == 16 {
                    let y = self.scalar(v[1]);
                    let c = self.cmp(if name == "integer_max" { cmp::GE } else { cmp::LE }, 16, sg, x, Rhs::S(y));
                    let r = self.select(c, 16, x, y);
                    self.write_s(d, r);
                } else {
                    let y = self.rhs(v[1], sg);
                    let r = self.bin(if name == "integer_max" { bin::MAX } else { bin::MIN }, w, sg, x, y);
                    self.write_s(d, r);
                }
            }
            "saturating_add" | "saturating_sub" | "rotate_left" | "rotate_right" | "arith_offset" | "ptr_mask" | "ctlz" | "ctlz_nonzero" | "cttz" | "cttz_nonzero" | "ctpop" | "bitreverse" | "bswap" => self.int_op(name, d, &v),
            "select_unpredictable" => {
                let (c, x, y) = (self.scalar(v[0]), self.scalar(v[1]), self.scalar(v[2]));
                let r = self.select(c, d.layout.size.bytes(), x, y);
                self.write_s(d, r);
            }
            "assert_inhabited" | "assert_zero_valid" | "assert_mem_uninitialized_valid" => {
                let ty = ga.type_at(0);
                let req = layout::ValidityRequirement::from_rustc_intrinsic(self.tcx.item_name(inst.def_id()));
                if let Some(req) = req
                    && !self.tcx.check_validity_requirement((req, env().as_query_input(ty))).unwrap()
                {
                    let uninhabited = self.layout(ty).is_uninhabited();
                    let msg = full_names(|| if uninhabited {
                        format!("attempted to instantiate uninhabited type `{ty}`")
                    } else if name == "assert_zero_valid" {
                        format!("attempted to zero-initialize type `{ty}`, which is invalid")
                    } else {
                        format!("attempted to leave type `{ty}` uninitialized, which is invalid")
                    });
                    self.panic_str(&msg);
                }
            }
            "volatile_load" | "unaligned_volatile_load" => {
                let p = self.scalar(v[0]);
                let src = Place { base: Base::Ptr(p), off: 0, meta: None, layout: d.layout };
                let x = self.read(src);
                let at = self.r.cx.m.ops.len();
                self.write(d, x);
                self.volatile(at);
            }
            "volatile_store" | "unaligned_volatile_store" | "nontemporal_store" => {
                let p = self.scalar(v[0]);
                let at = self.r.cx.m.ops.len();
                self.write(Place { base: Base::Ptr(p), off: 0, meta: None, layout: v[1].layout }, v[1]);
                self.volatile(at);
            }
            "ptr_offset_from" | "ptr_offset_from_unsigned" => {
                let el = self.layout(ga.type_at(0)).size.bytes();
                let (p, q) = (self.scalar(v[0]), self.scalar(v[1]));
                let r = self.bin(bin::SUB, 8, false, p, Rhs::S(q));
                // There is no remainder.
                let signed = name == "ptr_offset_from";
                let r = if el.is_power_of_two() { self.bin(bin::SHR, 8, signed, r, Rhs::I(el.trailing_zeros() as i64)) }
                    else { self.bin(bin::DIV, 8, signed, r, Rhs::I(el as i64)) };
                self.write_s(d, r);
            }
            "caller_location" => {
                let l = self.caller_location(si);
                self.write(d, l);
            }
            "black_box" => {
                let f = self.r.fidx;
                self.r.cx.m.inline[f] = Inline::Never;
                self.write(d, v[0])
            }
            "catch_unwind" => {
                let (f, data) = (self.scalar(v[0]), self.scalar(v[1]));
                let (caught, done) = (self.label(), self.label());
                let outer = self.r.pad.take();
                self.r.pad = self.r.cx.unwinds.then_some((caught, PadAction::Catch));
                self.call_c(Callee::Ptr(f), &[data], false);
                self.r.pad = None;
                let z = self.imm(0, d.layout);
                self.write(d, z);
                self.jmp(done);
                self.place_label(caught);
                let e = self.tmp(8);
                if self.r.cx.m.linux {
                    self.retget(e, 8, 0, 0);
                } else if self.in_cleanup {
                    self.unsup("catch_unwind inlined into cleanup code");
                } else {
                    // Left there by `catch_filter`.
                    let f = self.r.fidx;
                    self.r.cx.m.funcs[f].reserved = 32;
                    self.op(Op { op: op::PARAM, f: F_STACK, w: 8, dst: e.0, c: -8i32 as u32, ..Default::default() });
                }
                let handler = self.scalar(v[2]);
                self.call_c(Callee::Ptr(handler), &[data, e], false);
                let one = self.imm(1, d.layout);
                self.write(d, one);
                self.place_label(done);
                self.r.pad = outer;
            }
            "sqrt" => {
                let x = self.scalar(v[0]);
                let t = self.tmp(w);
                self.op(Op { op: op::FSQRT, w: w as u8, dst: t.0, a: x.0, aoff: x.1, ..Default::default() });
                self.write_s(d, t);
            }
            "fadd_fast" | "fadd_algebraic" => self.binop(d, BinOp::Add, v[0], v[1]),
            "fsub_fast" | "fsub_algebraic" => self.binop(d, BinOp::Sub, v[0], v[1]),
            "fmul_fast" | "fmul_algebraic" => self.binop(d, BinOp::Mul, v[0], v[1]),
            "fdiv_fast" | "fdiv_algebraic" => self.binop(d, BinOp::Div, v[0], v[1]),
            "frem_fast" | "frem_algebraic" => self.binop(d, BinOp::Rem, v[0], v[1]),
            "float_to_int_unchecked" => self.num_cast(d, v[0]),
            "va_arg" => {
                let list = self.scalar(v[0]);
                self.va_arg(list, d);
            }
            "simd_shuffle" => {
                let n = d.layout.ty.simd_size_and_type(self.tcx).0;
                let idx = self.shuffle_indices(&args[2].node, n);
                self.shuffle(d, v[0], v[1], &idx);
            }
            "simd_shuffle_const_generic" => {
                let idx: Vec<u32> = ga[2].expect_const().to_branch().iter().map(|i| i.to_leaf().to_u32()).collect();
                self.shuffle(d, v[0], v[1], &idx);
            }
            _ if name.starts_with("simd_") => self.simd(&name[5..], d, &v),
            _ => self.atomic(name, d, &v),
        }
        None
    }

    /// Value of an operand that LLVM requires to be an immediate. Without optimizations it can come
    /// from a local that is assigned once, from a cast constant.
    fn immediate(&mut self, o: &Operand<'tcx>) -> Option<i64> {
        let ty = self.mono(o.ty(self.mir, self.tcx));
        match o {
            Operand::Constant(c) => {
                let c = self.mono(c.const_).eval(self.tcx, env(), self.span).ok()?;
                let bits = c.try_to_scalar_int()?.to_bits_unchecked();
                let sh = 128 - 8 * self.layout(ty).size.bytes() as u32;
                Some(if is_signed(ty) { ((bits << sh) as i128 >> sh) as i64 } else { bits as i64 })
            }
            Operand::Copy(p) | Operand::Move(p) => {
                let l = p.as_local()?;
                let mut defs = self.mir.basic_blocks.iter().flat_map(|b| &b.statements).filter_map(|s| match &s.kind {
                    StatementKind::Assign(a) if a.0.as_local() == Some(l) => Some(&a.1),
                    _ => None,
                });
                let (Some(Rvalue::Use(from, ..) | Rvalue::Cast(CastKind::IntToInt, from, _)), None) = (defs.next(), defs.next()) else { return None };
                self.immediate(from)
            }
            _ => None,
        }
    }

    /// The intrinsics behind `core::arch`, which are declared as `extern "llvm-intrinsic"` functions.
    fn llvm_intrinsic(&mut self, name: &str, args: &[Spanned<Operand<'tcx>>], dest: mir::Place<'tcx>) {
        let v: Vec<V<'tcx>> = args.iter().map(|a| self.operand(&a.node)).collect();
        let d = self.place(dest);
        let base = crate::x86::base_name(name);
        let lane = |fx: &mut Self, v: V<'tcx>, i: u64| {
            let (_, t) = v.layout.ty.simd_size_and_type(fx.tcx);
            let w = fx.layout(t).size.bytes();
            (fx.part(v, i * w, w), w)
        };
        match base {
            "pause" => return self.op(Op { op: op::PAUSE, ..Default::default() }),
            "lfence" => return self.op(Op { op: op::FENCE, cc: 0xE8, ..Default::default() }),
            "mfence" => return self.op(Op { op: op::FENCE, cc: 0xF0, ..Default::default() }),
            "sfence" => return self.op(Op { op: op::FENCE, cc: 0xF8, ..Default::default() }),
            // Registers never hold vectors between records, and prefetching is only a hint.
            "vzeroupper" | "vzeroall" | "llvm.prefetch.p0" => return,
            "ldu.dq" => {
                let p = self.scalar(v[0]);
                return self.write(d, V { k: Kind::Mem(Place { base: Base::Ptr(p), off: 0, meta: None, layout: d.layout }), layout: d.layout });
            }
            "maskmov.dqu" => {
                let p = self.scalar(v[2]);
                for i in 0..16 {
                    let ((x, _), (m, _)) = (lane(self, v[0], i), lane(self, v[1], i));
                    let c = self.bin(bin::SHR, 1, false, m, Rhs::I(7));
                    self.when(c, 1, |fx| fx.store(p, i as i64, x, 1));
                }
                return;
            }
            "addcarry.32" | "addcarry.64" | "subborrow.32" | "subborrow.64" => {
                let w = v[1].layout.size.bytes();
                let k = if base.starts_with("add") { bin::ADD } else { bin::SUB };
                let c = self.scalar(v[0]);
                let c = self.cmp(cmp::NE, 1, false, c, Rhs::I(0));
                let c = self.ext(c, 1, w, false);
                let cv = self.stack(v[1].layout);
                self.write_s(cv, c);
                let cv = self.read(cv);
                let x = self.scalar(v[1]);
                let (r, f) = self.overflowing(k, w, false, x, v[2]);
                let (r, g) = self.overflowing(k, w, false, r, cv);
                let f = self.bin(bin::OR, 1, false, f, Rhs::S(g));
                let (carry, sum) = (self.field(d, 0), self.field(d, 1));
                self.write_s(carry, f);
                return self.write_s(sum, r);
            }
            _ => {}
        }
        if let Some((_, k)) = base.split_once("comi") && let Some((k, _)) = k.split_once('.') {
            let k = match k { "eq" => cmp::EQ, "neq" => cmp::NE, "lt" => cmp::LT, "le" => cmp::LE, "gt" => cmp::GT, _ => cmp::GE };
            let ((x, w), (y, _)) = (lane(self, v[0], 0), lane(self, v[1], 0));
            let t = self.tmp(1);
            self.op(Op { op: op::FCMP, w: w as u8, cc: k, dst: t.0, a: x.0, aoff: x.1, b: y.0, boff: y.1, ..Default::default() });
            let t = self.ext(t, 1, 4, false);
            return self.write_s(d, t);
        }
        if base.starts_with("gather.") {
            // Lanes whose mask has the sign bit set are loaded from `slice + offset * scale`.
            let Some(scale) = self.immediate(&args[4].node) else { return self.unsup("a gather with a variable scale") };
            let (src, out) = (v[0], self.stack(d.layout));
            self.write(out, src);
            let (p, n) = (self.scalar(v[1]), d.layout.ty.simd_size_and_type(self.tcx).0);
            // `gather.q.d` has only two offsets for four lanes; the rest become zero.
            let have = n.min(v[2].layout.ty.simd_size_and_type(self.tcx).0);
            let w = d.layout.size.bytes() / n;
            let Base::Slot(o) = out.base else { unreachable!() };
            for i in 0..n {
                let to = (o, (i * w) as u32);
                if i >= have {
                    let z = self.konst(0, w);
                    self.copy(to, z, w);
                    continue;
                }
                let ((m, _), (x, ow)) = (lane(self, v[3], i), lane(self, v[2], i));
                let c = self.bin(bin::SHR, w, false, m, Rhs::I(8 * w as i64 - 1));
                self.when(c, w, |fx| {
                    let x = fx.ext(x, ow, 8, true);
                    let x = fx.bin(bin::MUL, 8, false, x, Rhs::I(scale));
                    let q = fx.bin(bin::ADD, 8, false, p, Rhs::S(x));
                    let x = fx.load(q, 0, w);
                    fx.copy(to, x, w);
                });
            }
            let r = self.read(out);
            return self.write(d, r);
        }
        let wide = v.iter().map(|v| v.layout).chain([d.layout]).any(|l| l.size.bytes() > 32);
        let Some(insn) = crate::x86::lookup(name).filter(|_| !wide) else { return self.rare_intrinsic(name, args, &v, d) };
        let has = |b: u32| insn.bits >> b & 1 == 1;
        let mut imm = insn.bits;
        if has(vec::HASIMM) {
            let Some(i) = self.immediate(&args.last().unwrap().node) else {
                return self.unsup(&format!("a variable immediate for `{name}`"));
            };
            imm |= i & 0xff;
            // The comparisons above 7 exist only in AVX.
            if base.starts_with("cmp.") && i & 0xff > 7 {
                imm |= 1 << vec::VEX;
            }
        }
        // String instructions take a length after each operand.
        let lens = has(vec::LENS);
        let (mut a, mut b) = (v[0], if has(vec::UNARY) { None } else { Some(v[if lens { 2 } else { 1 }]) });
        if insn.swap {
            (a, b) = (b.unwrap(), Some(a));
        }
        let w = d.layout.size.bytes();
        let (aw, bw) = (a.layout.size.bytes(), b.map_or(0, |b| b.layout.size.bytes()));
        if w == 32 || aw == 32 {
            imm |= 1 << vec::VEX;
        }
        imm |= (aw.ilog2() as i64) << vec::AW | (bw.max(1).ilog2() as i64) << vec::BW;
        let x = self.part(a, 0, aw);
        let y = b.map_or((0, 0), |b| self.part(b, 0, bw));
        let mut c = 0;
        if has(vec::HASC) {
            let s = self.part(v[2], 0, 16);
            c = self.tmp(16).0;
            self.copy((c, 0), s, 16);
        } else if lens {
            c = self.tmp(8).0;
            for (i, k) in [1, 3].into_iter().enumerate() {
                let s = self.scalar(v[k]);
                self.copy((c, 4 * i as u32), s, 4);
            }
        }
        let t = (self.slot(w, w), 0);
        self.op(Op { op: op::VEC, w: w as u8, cc: insn.opcode, dst: t.0, a: x.0, aoff: x.1, b: y.0, boff: y.1, c, imm, ..Default::default() });
        let r = self.val(t, d.layout);
        self.write(d, r);
    }

    /// Calls an LLVM intrinsic through a function that LLVM compiles.
    fn rare_intrinsic(&mut self, name: &str, args: &[Spanned<Operand<'tcx>>], v: &[V<'tcx>], d: Place<'tcx>) {
        const SIZE: u32 = 64; // the largest vector
        let state = self.slot(SIZE as u64 * (v.len() as u64 + 1).max(d.layout.size.bytes().div_ceil(64)), 64);
        let mut types = vec![];
        for (i, (v, a)) in v.iter().zip(args).enumerate() {
            // Some parameters accept only constants.
            let c = if v.layout.ty.is_integral() { self.immediate(&a.node) } else { None };
            types.push((v.layout, c));
            let size = v.layout.size.bytes();
            let s = self.part(*v, 0, size);
            self.copy((state, SIZE * (i as u32 + 1)), s, size);
        }
        let shim = self.r.cx.asm_name();
        if self.r.cx.intrinsic_shim(self.instance.def_id(), &shim, name, SIZE, &types, d.layout).is_none() {
            return self.unsup(&format!("the LLVM intrinsic `{name}`"));
        }
        let c = self.r.cx.sym(&shim);
        let p = self.lea((state, 0));
        self.call_raw(Callee::Sym(c), &[Arg::Val(p, 8, 0)]);
        let r = self.val((state, 0), d.layout);
        self.write(d, r);
    }

    /// Integer and pointer intrinsics, also used for the lanes of vectors.
    fn int_op(&mut self, name: &str, d: Place<'tcx>, v: &[V<'tcx>]) {
        let w = v[0].layout.size.bytes();
        let sg = is_signed(v[0].layout.ty);
        match name {
            "saturating_add" | "saturating_sub" => {
                let add = name == "saturating_add";
                let x = self.scalar(v[0]);
                let (r, f) = self.overflowing(if add { bin::ADD } else { bin::SUB }, w, sg, x, v[1]);
                let bits = 8 * w as u32;
                let all = u128::MAX >> (128 - bits);
                let sat = if !sg {
                    self.konst(if add { all } else { 0 }, w)
                } else {
                    // Signed overflow always goes in the direction of the left operand's sign.
                    let (lo, hi) = (self.konst(1 << (bits - 1), w), self.konst(all >> 1, w));
                    let z = self.konst(0, w);
                    let neg = self.cmp(cmp::LT, w, true, x, Rhs::S(z));
                    self.select(neg, w, lo, hi)
                };
                let r = self.select(f, w, sat, r);
                self.write_s(d, r);
            }
            "rotate_left" | "rotate_right" => {
                let x = self.scalar(v[0]);
                let left = name == "rotate_left";
                if w == 16 {
                    let n = self.part(v[1], 0, 1);
                    let n = self.ext(n, 1, 8, false);
                    let n = self.bin(bin::AND, 8, false, n, Rhs::I(127));
                    let m = self.un(un::NEG, 8, n);
                    let m = self.bin(bin::AND, 8, false, m, Rhs::I(127));
                    let a = self.bin(if left { bin::SHL } else { bin::SHR }, 16, false, x, Rhs::S(n));
                    let b = self.bin(if left { bin::SHR } else { bin::SHL }, 16, false, x, Rhs::S(m));
                    let r = self.bin(bin::OR, 16, false, a, Rhs::S(b));
                    self.write_s(d, r);
                } else {
                    let n = self.shift_amount(v[1], w);
                    let r = self.bin(if left { bin::ROL } else { bin::ROR }, w, false, x, n);
                    self.write_s(d, r);
                }
            }
            "arith_offset" => self.binop(d, BinOp::Offset, v[0], v[1]),
            "ptr_mask" => {
                let (p, m) = (self.scalar(v[0]), self.scalar(v[1]));
                let r = self.bin(bin::AND, 8, false, p, Rhs::S(m));
                self.write_s(d, r);
            }
            "ctlz" | "ctlz_nonzero" | "cttz" | "cttz_nonzero" | "ctpop" => {
                let k = match &name[..4] { "ctlz" => un::CLZ, "cttz" => un::CTZ, _ => un::POPCNT };
                let r = if w == 16 {
                    let (lo, hi) = (self.part(v[0], 0, 8), self.part(v[0], 8, 8));
                    let (cl, ch) = (self.un(k, 8, lo), self.un(k, 8, hi));
                    if k == un::POPCNT {
                        self.bin(bin::ADD, 4, false, cl, Rhs::S(ch))
                    } else {
                        // Use the far half only when the near half is all zeros.
                        let (near, cn, cf) = if k == un::CLZ { (hi, ch, cl) } else { (lo, cl, ch) };
                        let far = self.bin(bin::ADD, 4, false, cf, Rhs::I(64));
                        let c = self.cmp(cmp::NE, 8, false, near, Rhs::I(0));
                        self.select(c, 4, cn, far)
                    }
                } else {
                    let x = self.scalar(v[0]);
                    self.un(k, w, x)
                };
                self.write_s(d, r);
            }
            "bitreverse" | "bswap" => {
                let k = if name == "bswap" { un::BSWAP } else { un::BITREV };
                if w == 16 {
                    let (lo, hi) = (self.part(v[0], 0, 8), self.part(v[0], 8, 8));
                    let (a, b) = (self.un(k, 8, hi), self.un(k, 8, lo));
                    let t = self.tmp(16);
                    self.copy(t, a, 8);
                    self.copy((t.0, 8), b, 8);
                    self.write_s(d, t);
                } else {
                    let x = self.scalar(v[0]);
                    let r = self.un(k, w, x);
                    self.write_s(d, r);
                }
            }
            _ => rustc_span::bug!("integer operation {name}"),
        }
    }

    /// Calls a C math function on `f32` or `f64` values.
    fn math(&mut self, name: &str, w: u64, args: &[S]) -> S {
        let c = self.r.cx.sym(&format!("{name}{}", if w == 4 { "f" } else { "" }));
        let a: Vec<_> = args.iter().map(|&s| Arg::Val(s, w, F_FLOAT)).collect();
        self.call_raw(Callee::Sym(c), &a);
        let t = self.tmp(w);
        self.retget(t, w, 0, F_FLOAT);
        t
    }

    /// Lane numbers of a `simd_shuffle` index operand, which is always a constant.
    fn shuffle_indices(&mut self, o: &Operand<'tcx>, n: u64) -> Vec<u32> {
        let Operand::Constant(c) = o else { rustc_span::bug!("shuffle index {o:?}") };
        let c = self.mono(c.const_).eval(self.tcx, env(), self.span).expect("erroneous constant missed by collector");
        let ConstValue::Indirect { alloc_id, offset } = c else { rustc_span::bug!("shuffle index {c:?}") };
        let a = self.tcx.global_alloc(alloc_id).unwrap_memory().inner();
        let at = offset.bytes() as usize;
        let b = a.inspect_with_uninit_and_ptr_outside_interpreter(at..at + 4 * n as usize);
        b.chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    }

    fn shuffle(&mut self, d: Place<'tcx>, x: V<'tcx>, y: V<'tcx>, idx: &[u32]) {
        let (n, t) = x.layout.ty.simd_size_and_type(self.tcx);
        let w = self.layout(t).size.bytes();
        let out = self.stack(d.layout);
        let Base::Slot(o) = out.base else { unreachable!() };
        let size = x.layout.size.bytes();
        let (x, y) = (self.part(x, 0, size), self.part(y, 0, size));
        for (i, &from) in idx.iter().enumerate() {
            let (s, k) = if (from as u64) < n { (x, from as u64) } else { (y, from as u64 - n) };
            self.copy((o, (i as u64 * w) as u32), (s.0, s.1 + (k * w) as u32), w);
        }
        let v = self.read(out);
        self.write(d, v);
    }

    /// Runs `body` only if the integer `c` is not zero.
    fn when(&mut self, c: S, w: u64, body: impl FnOnce(&mut Self)) {
        let l = self.label();
        self.br(op::BRZ, c, w, l);
        body(self);
        self.place_label(l);
    }

    /// Vector operations, expanded lane by lane.
    /// Operations on whole vectors that are one or a few SSE2 instructions.
    fn simd_128(&mut self, name: &str, d: Place<'tcx>, v: &[V<'tcx>]) -> bool {
        let Some(last) = v.last().filter(|v| v.layout.size.bytes() == 16 && v.layout.ty.is_simd()) else {
            // Bytes in all lanes, as in searches through hash tables.
            if name == "splat" && d.layout.size.bytes() == 16 && v[0].layout.size.bytes() == 1 {
                let x = self.scalar(v[0]);
                let x = self.ext(x, 1, 8, false);
                let x = self.bin(bin::MUL, 8, false, x, Rhs::I(0x0101_0101_0101_0101));
                let t = (self.slot(16, 16), 0);
                // punpcklqdq puts two halves together.
                let imm = 1 << vec::PFX | 1 << vec::MAP | 3 << vec::AW | 3 << vec::BW;
                self.op(Op { op: op::VEC, w: 16, cc: 0x6C, dst: t.0, a: x.0, aoff: x.1, b: x.0, boff: x.1, imm, ..Default::default() });
                let r = self.val(t, d.layout);
                self.write(d, r);
                return true;
            }
            return false;
        };
        let (_, ty) = last.layout.ty.simd_size_and_type(self.tcx);
        let float = float_size(ty);
        let w = self.layout(ty).size.bytes();
        let int = float.is_none().then(|| w.trailing_zeros() as usize);
        if w > 8 {
            return false;
        }
        const SSE: i64 = 1 << vec::PFX | 1 << vec::MAP | 4 << vec::AW | 4 << vec::BW;
        let of = |list: [u8; 4]| int.map(|i| list[i]).filter(|o| *o != 0).map(|o| (o, SSE, false));
        let fp = |o: u8| match float {
            Some(4) => Some((o, SSE & !(1 << vec::PFX), false)),
            Some(8) => Some((o, SSE, false)),
            _ => None,
        };
        let insn = match name {
            "add" => of([0xFC, 0xFD, 0xFE, 0xD4]).or_else(|| fp(0x58)),
            "sub" => of([0xF8, 0xF9, 0xFA, 0xFB]).or_else(|| fp(0x5C)),
            "mul" => of([0, 0xD5, 0, 0]).or_else(|| fp(0x59)),
            "div" => fp(0x5E),
            "and" => of([0xDB; 4]),
            "or" => of([0xEB; 4]),
            "xor" => of([0xEF; 4]),
            "eq" => of([0x74, 0x75, 0x76, 0]),
            "gt" if is_signed(ty) => of([0x64, 0x65, 0x66, 0]),
            "lt" if is_signed(ty) => of([0x64, 0x65, 0x66, 0]).map(|(o, bits, _)| (o, bits, true)),
            "bitmask" => {
                let (opcode, bits) = match w {
                    1 => (0xD7, SSE),
                    4 => (0x50, SSE & !(1 << vec::PFX)),
                    8 => (0x50, SSE),
                    _ => return false,
                };
                let x = self.part(v[0], 0, 16);
                let t = self.tmp(4);
                let imm = bits | vec::RES_GPR << vec::RES | 1 << vec::UNARY;
                self.op(Op { op: op::VEC, w: 4, cc: opcode, dst: t.0, a: x.0, aoff: x.1, b: x.0, boff: x.1, imm, ..Default::default() });
                let r = self.val(t, d.layout);
                self.write(d, r);
                return true;
            }
            _ => None,
        };
        let Some((opcode, imm, swap)) = insn.filter(|_| v.len() == 2 && d.layout.size.bytes() == 16) else { return false };
        let (x, y) = if swap { (v[1], v[0]) } else { (v[0], v[1]) };
        let (x, y) = (self.part(x, 0, 16), self.part(y, 0, 16));
        let t = (self.slot(16, 16), 0);
        self.op(Op { op: op::VEC, w: 16, cc: opcode, dst: t.0, a: x.0, aoff: x.1, b: y.0, boff: y.1, imm, ..Default::default() });
        let r = self.val(t, d.layout);
        self.write(d, r);
        true
    }

    fn simd(&mut self, name: &str, d: Place<'tcx>, v: &[V<'tcx>]) {
        if self.simd_128(name, d, v) {
            return;
        }
        let lanes = |fx: &mut Self, ty: Ty<'tcx>| {
            let (n, t) = ty.simd_size_and_type(fx.tcx);
            (n, fx.layout(t))
        };
        let lane = |p: Place<'tcx>, l: TyAndLayout<'tcx>, i: u64| Place { off: p.off + (l.size.bytes() * i) as i64, layout: l, ..p };
        // The destination may alias an operand.
        let (dest, d) = (d, self.stack(d.layout));
        let mem = |fx: &mut Self, v: V<'tcx>| match v.k {
            Kind::Mem(p) => p,
            Kind::Imm(_) => {
                let t = fx.stack(v.layout);
                fx.write(t, v);
                t
            }
        };
        match name {
            "splat" => {
                let (n, l) = lanes(self, d.layout.ty);
                for i in 0..n {
                    self.write(lane(d, l, i), v[0]);
                }
            }
            "bitmask" => {
                let (n, l) = lanes(self, v[0].layout.ty);
                let (src, w) = (mem(self, v[0]), l.size.bytes());
                let Base::Slot(out) = d.base else { unreachable!() };
                for byte in 0..d.layout.size.bytes() {
                    let acc = self.konst(0, 8);
                    for i in 8 * byte..n.min(8 * byte + 8) {
                        let x = self.part(self.read(src), i * w + w - 1, 1);
                        let bit = self.bin(bin::SHR, 1, false, x, Rhs::I(7));
                        let bit = self.ext(bit, 1, 8, false);
                        let bit = self.bin(bin::SHL, 8, false, bit, Rhs::I(i as i64 % 8));
                        self.bin_to(acc, op::BIN, bin::OR, 8, false, acc, Rhs::S(bit), 0);
                    }
                    self.copy((out, byte as u32), acc, 1);
                }
            }
            "select" | "select_bitmask" => {
                let (n, l) = lanes(self, d.layout.ty);
                let (m, a, b) = (mem(self, v[0]), mem(self, v[1]), mem(self, v[2]));
                for i in 0..n {
                    let c = if name == "select" {
                        let (_, ml) = lanes(self, v[0].layout.ty);
                        let x = self.read(lane(m, ml, i));
                        let x = self.scalar(x);
                        self.cmp(cmp::NE, ml.size.bytes(), false, x, Rhs::I(0))
                    } else {
                        let x = self.part(self.read(m), i / 8, 1);
                        let x = self.bin(bin::SHR, 1, false, x, Rhs::I(i as i64 % 8));
                        self.bin(bin::AND, 1, false, x, Rhs::I(1))
                    };
                    let (x, y) = (self.read(lane(a, l, i)), self.read(lane(b, l, i)));
                    let (x, y) = (self.scalar(x), self.scalar(y));
                    let r = self.select(c, l.size.bytes(), x, y);
                    self.write_s(lane(d, l, i), r);
                }
            }
            "neg" => {
                let (n, l) = lanes(self, d.layout.ty);
                let (a, w) = (mem(self, v[0]), l.size.bytes());
                for i in 0..n {
                    let x = self.read(lane(a, l, i));
                    let x = self.scalar(x);
                    let r = if float_size(l.ty).is_some() {
                        self.bin(bin::XOR, w, false, x, Rhs::I((1u64 << (8 * w - 1)) as i64))
                    } else {
                        self.un(un::NEG, w, x)
                    };
                    self.write_s(lane(d, l, i), r);
                }
            }
            "cast" | "as" => {
                let ((n, l), (_, dl)) = (lanes(self, v[0].layout.ty), lanes(self, d.layout.ty));
                let a = mem(self, v[0]);
                for i in 0..n {
                    let x = self.read(lane(a, l, i));
                    self.num_cast(lane(d, dl, i), x);
                }
            }
            "cast_ptr" | "expose_provenance" | "with_exposed_provenance" => {
                let a = Place { layout: d.layout, ..mem(self, v[0]) };
                let a = self.read(a);
                self.write(d, a);
            }
            "arith_offset" => {
                let ((n, l), (_, ol)) = (lanes(self, v[0].layout.ty), lanes(self, v[1].layout.ty));
                let size = self.layout(l.ty.builtin_deref(true).unwrap()).size.bytes();
                let (a, b) = (mem(self, v[0]), mem(self, v[1]));
                for i in 0..n {
                    let (x, y) = (self.read(lane(a, l, i)), self.read(lane(b, ol, i)));
                    let (x, y) = (self.scalar(x), self.scalar(y));
                    let y = self.bin(bin::MUL, 8, false, y, Rhs::I(size as i64));
                    let r = self.bin(bin::ADD, 8, false, x, Rhs::S(y));
                    self.write_s(lane(d, l, i), r);
                }
            }
            "saturating_add" | "saturating_sub" | "bswap" | "bitreverse" => {
                let (n, l) = lanes(self, d.layout.ty);
                let a: Vec<_> = v.iter().map(|&v| mem(self, v)).collect();
                for i in 0..n {
                    let x: Vec<_> = a.iter().map(|&a| self.read(lane(a, l, i))).collect();
                    self.int_op(name, lane(d, l, i), &x);
                }
            }
            "ctlz" | "cttz" | "ctpop" => {
                let (n, l) = lanes(self, d.layout.ty);
                let a = mem(self, v[0]);
                let count = self.layout(self.tcx.types.u32);
                for i in 0..n {
                    let t = self.stack(count);
                    let x = self.read(lane(a, l, i));
                    self.int_op(name, t, &[x]);
                    let c = self.read(t);
                    let c = self.scalar(c);
                    let c = self.ext(c, 4, l.size.bytes(), false);
                    self.write_s(lane(d, l, i), c);
                }
            }
            "funnel_shl" | "funnel_shr" => {
                let (n, l) = lanes(self, d.layout.ty);
                let w = l.size.bytes();
                let a: Vec<_> = v.iter().map(|&v| mem(self, v)).collect();
                for i in 0..n {
                    let mut x = vec![];
                    for &a in &a {
                        let y = self.read(lane(a, l, i));
                        x.push(self.scalar(y));
                    }
                    // The far half is shifted in two steps, so that a shift of zero drops it all.
                    let bits = 8 * w as i64;
                    let sh = self.bin(bin::AND, w, false, x[2], Rhs::I(bits - 1));
                    let last = self.konst(bits as u128 - 1, w);
                    let inv = self.bin(bin::SUB, w, false, last, Rhs::S(sh));
                    let (near, far, k, back) = if name == "funnel_shl" { (x[0], x[1], bin::SHL, bin::SHR) } else { (x[1], x[0], bin::SHR, bin::SHL) };
                    let near = self.bin(k, w, false, near, Rhs::S(sh));
                    let far = self.bin(back, w, false, far, Rhs::I(1));
                    let far = self.bin(back, w, false, far, Rhs::S(inv));
                    let r = self.bin(bin::OR, w, false, near, Rhs::S(far));
                    self.write_s(lane(d, l, i), r);
                }
            }
            "carryless_mul" => {
                let (n, l) = lanes(self, d.layout.ty);
                let (a, b, w) = (mem(self, v[0]), mem(self, v[1]), l.size.bytes());
                for i in 0..n {
                    let (x, y) = (self.read(lane(a, l, i)), self.read(lane(b, l, i)));
                    let (x, y) = (self.scalar(x), self.scalar(y));
                    let acc = self.konst(0, w);
                    let one = self.konst(1, w);
                    for bit in 0..8 * w as i64 {
                        let m = self.bin(bin::SHR, w, false, y, Rhs::I(bit));
                        let m = self.bin(bin::AND, w, false, m, Rhs::S(one));
                        let m = self.un(un::NEG, w, m);
                        let t = self.bin(bin::SHL, w, false, x, Rhs::I(bit));
                        let t = self.bin(bin::AND, w, false, t, Rhs::S(m));
                        self.bin_to(acc, op::BIN, bin::XOR, w, false, acc, Rhs::S(t), 0);
                    }
                    self.write_s(lane(d, l, i), acc);
                }
            }
            "fabs" | "fsqrt" | "ceil" | "floor" | "round" | "round_ties_even" | "trunc" | "fma" | "relaxed_fma"
            | "minimum_number_nsz" | "maximum_number_nsz" | "fsin" | "fcos" | "fexp" | "fexp2" | "flog" | "flog2" | "flog10" => {
                let (n, l) = lanes(self, d.layout.ty);
                let w = l.size.bytes();
                if w != 4 && w != 8 {
                    return self.unsup("f16/f128 vectors");
                }
                let a: Vec<_> = v.iter().map(|&v| mem(self, v)).collect();
                for i in 0..n {
                    let mut x = vec![];
                    for &a in &a {
                        let y = self.read(lane(a, l, i));
                        x.push(self.scalar(y));
                    }
                    let r = match name {
                        "fabs" => {
                            let m = self.konst(u64::MAX as u128 >> (65 - 8 * w), w);
                            self.bin(bin::AND, w, false, x[0], Rhs::S(m))
                        }
                        "fsqrt" => {
                            let t = self.tmp(w);
                            self.op(Op { op: op::FSQRT, w: w as u8, dst: t.0, a: x[0].0, aoff: x[0].1, ..Default::default() });
                            t
                        }
                        // Rounds to even in the default floating-point environment, which Rust assumes.
                        "round_ties_even" => self.math("rint", w, &x),
                        "relaxed_fma" => self.math("fma", w, &x),
                        "minimum_number_nsz" => self.math("fmin", w, &x),
                        "maximum_number_nsz" => self.math("fmax", w, &x),
                        "fsin" | "fcos" | "fexp" | "fexp2" | "flog" | "flog2" | "flog10" => self.math(&name[1..], w, &x),
                        _ => self.math(name, w, &x),
                    };
                    self.write_s(lane(d, l, i), r);
                }
            }
            "gather" | "scatter" | "masked_load" | "masked_store" => {
                let (val, ptr, mask) = if name.starts_with("masked") { (v[2], v[1], v[0]) } else { (v[0], v[1], v[2]) };
                let ((n, l), (_, ml)) = (lanes(self, val.layout.ty), lanes(self, mask.layout.ty));
                let (w, a, m) = (l.size.bytes(), mem(self, val), mem(self, mask));
                let load = matches!(name, "gather" | "masked_load");
                if load {
                    let x = self.read(a);
                    self.write(d, x);
                }
                let ptrs = mem(self, ptr);
                for i in 0..n {
                    let c = self.read(lane(m, ml, i));
                    let c = self.scalar(c);
                    self.when(c, ml.size.bytes(), |fx| {
                        let (p, off) = if name.starts_with("masked") {
                            (fx.scalar(ptr), (i * w) as i64)
                        } else {
                            let pl = fx.layout(ptr.layout.ty.simd_size_and_type(fx.tcx).1);
                            let p = fx.read(lane(ptrs, pl, i));
                            (fx.scalar(p), 0)
                        };
                        if load {
                            let x = fx.load(p, off, w);
                            fx.write_s(lane(d, l, i), x);
                        } else {
                            let x = fx.read(lane(a, l, i));
                            let x = fx.scalar(x);
                            fx.store(p, off, x, w);
                        }
                    });
                }
            }
            _ if name.starts_with("reduce_") => {
                let (n, l) = lanes(self, v[0].layout.ty);
                let (a, w) = (mem(self, v[0]), l.size.bytes());
                let acc = self.stack(l);
                let (first, start) = if name.ends_with("_ordered") { (v[1], 0) } else { (self.read(lane(a, l, 0)), 1) };
                self.write(acc, first);
                for i in start..n {
                    let (x, y) = (self.read(acc), self.read(lane(a, l, i)));
                    let o = match &name[7..] {
                        "add_ordered" | "add_unordered" => BinOp::Add,
                        "mul_ordered" | "mul_unordered" => BinOp::Mul,
                        "and" | "all" => BinOp::BitAnd,
                        "or" | "any" => BinOp::BitOr,
                        "xor" => BinOp::BitXor,
                        k => {
                            let (x, y) = (self.scalar(x), self.scalar(y));
                            let r = if float_size(l.ty).is_some() {
                                self.math(if k == "min" { "fmin" } else { "fmax" }, w, &[x, y])
                            } else {
                                let c = self.cmp(if k == "min" { cmp::LT } else { cmp::GT }, w, is_signed(l.ty), x, Rhs::S(y));
                                self.select(c, w, x, y)
                            };
                            self.write_s(acc, r);
                            continue;
                        }
                    };
                    self.binop(acc, o, x, y);
                }
                let r = self.read(acc);
                if matches!(name, "reduce_all" | "reduce_any") {
                    let r = self.scalar(r);
                    let r = self.cmp(cmp::NE, w, false, r, Rhs::I(0));
                    self.write_s(d, r);
                } else {
                    self.write(d, r);
                }
            }
            "extract" | "insert" | "extract_dyn" | "insert_dyn" => {
                let (_, l) = lanes(self, v[0].layout.ty);
                let i = self.scalar(v[1]);
                let i = self.ext(i, 4, 8, false);
                let o = self.bin(bin::MUL, 8, false, i, Rhs::I(l.size.bytes() as i64));
                let t = self.stack(v[0].layout);
                self.write(t, v[0]);
                let base = self.addr(t);
                let p = self.bin(bin::ADD, 8, false, base, Rhs::S(o));
                let e = Place { base: Base::Ptr(p), off: 0, meta: None, layout: l };
                if name.starts_with("insert") {
                    self.write(e, v[2]);
                    let r = self.read(t);
                    self.write(d, r);
                } else {
                    let x = self.read(e);
                    self.write(d, x);
                }
            }
            _ => {
                let o = match name {
                    "eq" => BinOp::Eq,
                    "ne" => BinOp::Ne,
                    "lt" => BinOp::Lt,
                    "le" => BinOp::Le,
                    "gt" => BinOp::Gt,
                    "ge" => BinOp::Ge,
                    "add" => BinOp::Add,
                    "sub" => BinOp::Sub,
                    "mul" => BinOp::Mul,
                    "div" => BinOp::Div,
                    "rem" => BinOp::Rem,
                    "and" => BinOp::BitAnd,
                    "or" => BinOp::BitOr,
                    "xor" => BinOp::BitXor,
                    "shl" => BinOp::Shl,
                    _ => BinOp::Shr,
                };
                let ((n, l), (_, dl)) = (lanes(self, v[0].layout.ty), lanes(self, d.layout.ty));
                let (a, b) = (mem(self, v[0]), mem(self, v[1]));
                let bool_l = self.layout(self.tcx.types.bool);
                for i in 0..n {
                    let (x, y) = (self.read(lane(a, l, i)), self.read(lane(b, l, i)));
                    if matches!(o, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) {
                        // Vector comparisons produce all-ones or all-zeros lanes.
                        let t = self.stack(bool_l);
                        self.binop(t, o, x, y);
                        let c = self.read(t);
                        let c = self.scalar(c);
                        let c = self.ext(c, 1, dl.size.bytes(), false);
                        let m = self.un(un::NEG, dl.size.bytes(), c);
                        self.write_s(lane(d, dl, i), m);
                    } else {
                        self.binop(lane(d, dl, i), o, x, y);
                    }
                }
            }
        }
        let r = self.read(d);
        self.write(dest, r);
    }

    fn atomic(&mut self, name: &str, d: Place<'tcx>, v: &[V<'tcx>]) {
        let kind = &name["atomic_".len()..];
        if kind.contains("fence") {
            return self.op(Op { op: op::FENCE, ..Default::default() });
        }
        let p = self.scalar(v[0]);
        if kind == "load" {
            let src = Place { base: Base::Ptr(p), off: 0, meta: None, layout: d.layout };
            let x = self.read(src);
            return self.write(d, x);
        }
        let l = v[1].layout;
        let w = l.size.bytes();
        if w > 8 {
            return self.unsup("128-bit atomics");
        }
        let x = self.scalar(v[1]);
        let t = self.tmp(w);
        let mut o = Op { op: op::RMW, w: w as u8, dst: t.0, a: p.0, aoff: p.1, b: x.0, boff: x.1, ..Default::default() };
        match kind {
            // xchg is a full barrier, so it is valid for every ordering.
            "store" => {
                o.op = op::XCHG;
                return self.op(o);
            }
            "xchg" => o.op = op::XCHG,
            "xadd" => o.op = op::XADD,
            "cxchg" | "cxchgweak" => {
                let new = self.scalar(v[2]);
                o.op = op::CAS;
                (o.c, o.imm) = (new.0, new.1 as i64);
                self.op(o);
                let ok = self.cmp(cmp::EQ, w, false, t, Rhs::S(x));
                return self.write_pair(d, t, ok);
            }
            "xsub" => o.cc = bin::SUB,
            "and" => o.cc = bin::AND,
            "or" => o.cc = bin::OR,
            "xor" => o.cc = bin::XOR,
            "nand" => o.cc = bin::NAND,
            "max" | "min" => {
                o.cc = if kind == "max" { bin::MAX } else { bin::MIN };
                o.f = F_SIGNED;
            }
            "umax" | "umin" => o.cc = if kind == "umax" { bin::MAX } else { bin::MIN },
            _ => return self.unsup(&format!("the `{name}` intrinsic")),
        }
        self.op(o);
        self.write_s(d, t);
    }
}

/// Runs `f` with types printed the way rustc does in messages of the compiled program.
fn full_names(f: impl FnOnce() -> String) -> String {
    rustc_middle::ty::print::with_no_visible_paths!(rustc_middle::ty::print::with_no_trimmed_paths!(f()))
}
