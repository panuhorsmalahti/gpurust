//! Glue between rustc's codegen-unit scheduling and the GPU backend.
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use rustc_ast::expand::allocator::{
    AllocatorMethod, AllocatorTy, NO_ALLOC_SHIM_IS_UNSTABLE, default_fn_name, global_fn_name,
};
use rustc_attr_ir::Linkage as RLinkage;
use rustc_attr_ir::lang_items::LangItem;
use rustc_attr_ir::InlineAttr;
use rustc_codegen_ssa::base::{codegen_global_asm, collect_debugger_visualizers_transitive};
use rustc_codegen_ssa::mir::naked_asm::codegen_naked_asm;
use rustc_codegen_ssa::back::lto::ThinModule;
use rustc_codegen_ssa::back::write::{
    CodegenContext, FatLtoInput, ModuleConfig, SharedEmitter, TargetMachineFactoryFn, ThinLtoInput,
};
use rustc_codegen_ssa::traits::{ExtraBackendMethods, WriteBackendMethods};
use rustc_codegen_ssa::{CachedModuleCodegen, CompiledModule, ModuleCodegen};
use rustc_data_structures::profiling::SelfProfilerRef;
use rustc_errors::DiagCtxt;
use rustc_attr_ir::DebuggerVisualizerType;
use rustc_middle::dep_graph::IncrCompSession;
use rustc_middle::middle::codegen_fn_attrs::CodegenFnAttrFlags;
use rustc_middle::mono::{MonoItem, MonoItemData, Visibility};
use rustc_middle::ty::{self, Instance, TyCtxt, Unnormalized};
use rustc_session::Session;
use rustc_structures::CrateType;
use rustc_session::config::{DebugInfo, EntryFnType, OptLevel};
use rustc_session::output::OutputType;
use rustc_span::def_id::LOCAL_CRATE;
use rustc_span::{DUMMY_SP, Symbol};
use rustc_symbol_mangling::mangle_internal_symbol;

use crate::gmir::Input;
use crate::timer::Timer;
use crate::module::{Inline, Linkage, Module};
use crate::lower::{ModCx, lower_fn};
use crate::{asm, coff, elf, gpu, opt};

#[derive(Copy, Clone)]
pub struct GpuDriver;

/// The disassembler that comes with rustc, for `--emit=asm`.
pub static OBJDUMP: OnceLock<Option<PathBuf>> = OnceLock::new();

fn disassemble(objects: &[&PathBuf], to: &Path) -> Result<(), String> {
    let tool = OBJDUMP.get().and_then(|o| o.as_ref())
        .ok_or("`--emit=asm` needs llvm-objdump: run `rustup component add llvm-tools`")?;
    let r = Command::new(tool).args(["-d", "-r", "--no-show-raw-insn", "--no-addresses"]).args(objects).output()
        .map_err(|e| format!("cannot run {}: {e}", tool.display()))?;
    if !r.status.success() {
        return Err(format!("llvm-objdump failed: {}", String::from_utf8_lossy(&r.stderr)));
    }
    std::fs::write(to, r.stdout).map_err(|e| format!("{}: {e}", to.display()))
}

/// Name of a codegen unit as part of a symbol.
fn symbol_part(name: &str) -> String {
    name.replace(|c: char| !c.is_ascii_alphanumeric(), "_")
}

/// Tells GDB which scripts show the types of the standard library and of this program's crates.
fn gdb_scripts(tcx: TyCtxt<'_>) -> Vec<u8> {
    let mut out = vec![];
    // Libraries would all repeat the same.
    if !tcx.crate_types().iter().all(|t| matches!(t, CrateType::Rlib | CrateType::ProcMacro)) {
        out.extend_from_slice(b"\x01gdb_load_rust_pretty_printers.py\0");
        let name = tcx.crate_name(LOCAL_CRATE);
        for (i, v) in collect_debugger_visualizers_transitive(tcx, DebuggerVisualizerType::GdbPrettyPrinter).iter().enumerate() {
            out.extend_from_slice(format!("\x04pretty-printer-{name}-{i}\n").as_bytes());
            out.extend_from_slice(&v.src);
            out.push(0);
        }
    }
    out
}

fn lower_cgu(tcx: TyCtxt<'_>, name: Symbol) -> Module {
    let cgu = tcx.codegen_unit(name);
    let mut cx = ModCx::new(tcx);
    cx.m.unit = symbol_part(name.as_str());
    let link = |l: RLinkage| match l {
        RLinkage::Internal => Linkage::Local,
        RLinkage::External => Linkage::Export,
        RLinkage::WeakAny | RLinkage::WeakODR | RLinkage::LinkOnceAny | RLinkage::LinkOnceODR => Linkage::Weak,
        RLinkage::AvailableExternally | RLinkage::ExternalWeak => unreachable!("definition with {l:?} linkage"),
    };
    for (item, data) in cgu.items_in_deterministic_order(tcx) {
        match item {
            MonoItem::Fn(i) => {
                if tcx.codegen_instance_attrs(i.def).flags.contains(CodegenFnAttrFlags::NAKED) {
                    let private = link(data.linkage) == Linkage::Local;
                    // The function lives in another object file than its callers.
                    let data = if private { MonoItemData { linkage: RLinkage::External, visibility: Visibility::Hidden, ..data } } else { data };
                    codegen_naked_asm(&mut cx, i, data);
                    if private {
                        cx.set_private_naked(i);
                    }
                    continue;
                }
                let min = tcx.sess.opts.unstable_opts.min_function_alignment;
                let align = tcx.codegen_instance_attrs(i.def).alignment.max(min).map_or(1, |a| a.bytes() as u32);
                let at = cx.m.func_align.len();
                lower_fn(&mut cx, i, link(data.linkage));
                if let Some(a) = cx.m.func_align.get_mut(at) {
                    *a = align;
                    cx.m.func_section[at] = tcx.codegen_instance_attrs(i.def).link_section.map(|s| s.as_str().to_owned());
                    if cx.m.inline[at] != Inline::Never {
                        cx.m.inline[at] = match tcx.codegen_instance_attrs(i.def).inline {
                            InlineAttr::Never => Inline::Never,
                            InlineAttr::None => Inline::Small,
                            InlineAttr::Hint => Inline::Medium,
                            InlineAttr::Always | InlineAttr::Force { .. } => Inline::Large,
                        };
                    }
                }
                cx.foreign_alias(i.def_id(), link);
            }
            MonoItem::Static(d) => {
                cx.define_static(d, link(data.linkage));
                cx.foreign_alias(d, link);
            }
            MonoItem::GlobalAsm(id) => codegen_global_asm(&mut cx, id),
        }
    }
    cx.coverage_tables(&cgu);
    if tcx.sess.opts.debuginfo != DebugInfo::None && tcx.sess.target.emit_debug_gdb_scripts {
        cx.m.gdb_scripts = gdb_scripts(tcx);
    }
    // The C entry point goes next to the user's main, or in the primary unit if main is imported.
    if let Some((main, EntryFnType::Main { sigpipe })) = tcx.entry_fn(()) {
        let inst = Instance::mono(tcx, main);
        let here = if main.is_local() { cgu.contains_item(&MonoItem::Fn(inst)) } else { cgu.is_primary() };
        if here {
            let ret = tcx.fn_sig(main).no_bound_vars().unwrap().output().no_bound_vars().unwrap();
            let env = ty::TypingEnv::fully_monomorphized();
            let ret = tcx.normalize_erasing_regions(env, Unnormalized::new_wip(ret));
            let start = tcx.require_lang_item(LangItem::Start, DUMMY_SP);
            let start = Instance::expect_resolve(tcx, env, start, tcx.mk_args(&[ret.into()]), DUMMY_SP);
            cx.entry(&tcx.sess.target.options.entry_name, start, inst, sigpipe);
        }
    }
    let mut m = cx.finish();
    if tcx.sess.opts.optimize != OptLevel::No {
        let _t = Timer::new("optimizing");
        opt::run(&mut m);
    }
    m.separate_epilogues();
    m
}

impl ExtraBackendMethods for GpuDriver {
    type Module = Module;

    fn codegen_allocator<'tcx>(&self, tcx: TyCtxt<'tcx>, name: &str, methods: &[AllocatorMethod]) -> Module {
        let mut cx = ModCx::new(tcx);
        cx.m.unit = symbol_part(name);
        for m in methods {
            let n = m.inputs.iter().map(|i| if let AllocatorTy::Layout = i.ty { 2 } else { 1 }).sum();
            let ret = matches!(m.output, AllocatorTy::ResultPtr);
            cx.forward(
                &mangle_internal_symbol(tcx, &global_fn_name(m.name)),
                &mangle_internal_symbol(tcx, &default_fn_name(m.name)),
                n,
                ret,
            );
        }
        cx.empty_fn(&mangle_internal_symbol(tcx, NO_ALLOC_SHIM_IS_UNSTABLE));
        cx.finish()
    }

    fn compile_codegen_unit(&self, tcx: TyCtxt<'_>, name: Symbol, _bitcode: bool) -> (ModuleCodegen<Module>, u64) {
        let start = Instant::now();
        let _t = Timer::new("lowering");
        let node = tcx.codegen_unit(name).codegen_dep_node(tcx);
        let (module, _) = tcx.dep_graph.with_task(
            node,
            tcx,
            || ModuleCodegen::new_regular(name.as_str().to_owned(), lower_cgu(tcx, name)),
            Some(rustc_middle::dep_graph::hash_result),
        );
        (module, start.elapsed().as_nanos() as u64)
    }
}

impl WriteBackendMethods for GpuDriver {
    type Module = Module;
    type ModuleBuffer = Infallible;
    type TargetMachine = ();
    type ThinData = Infallible;

    fn target_machine_factory(&self, _: &Session) -> TargetMachineFactoryFn<Self> {
        Arc::new(|_, _| ())
    }

    fn optimize_and_codegen_fat_lto(_: &Session, _: &CodegenContext, _: &SharedEmitter, _: TargetMachineFactoryFn<Self>,
        _: &[String], _: &[PathBuf], _: Vec<FatLtoInput<Self>>) -> CompiledModule {
        unreachable!("LTO is not supported")
    }

    fn run_thin_lto(_: &Session, _: &CodegenContext, _: Option<&IncrCompSession>, _: &[String], _: &[PathBuf],
        _: Vec<ThinLtoInput<Self>>) -> (Vec<ThinModule<Self>>, Vec<CachedModuleCodegen>) {
        unreachable!("LTO is not supported")
    }

    fn optimize(_: &CodegenContext, _: &SelfProfilerRef, _: &SharedEmitter, _: &mut ModuleCodegen<Module>, _: &ModuleConfig) {}

    fn optimize_and_codegen_thin(_: &CodegenContext, _: &SelfProfilerRef, _: &SharedEmitter,
        _: TargetMachineFactoryFn<Self>, _: ThinModule<Self>) -> CompiledModule {
        unreachable!("LTO is not supported")
    }

    fn codegen(cgcx: &CodegenContext, prof: &SelfProfilerRef, emitter: &SharedEmitter,
        module: ModuleCodegen<Module>, config: &ModuleConfig) -> CompiledModule {
        let _t = prof.generic_activity_with_arg("gpu codegen", &*module.name);
        let dcx = DiagCtxt::new(Box::new(emitter.clone()));
        let m = &module.module_llvm;
        let path = cgcx.output_filenames.temp_path_for_cgu(OutputType::Object, &module.name);
        let res = gpu::compile(Input { ops: &m.ops, locals: &m.locals, funcs: &m.funcs, want_slots: m.debug.as_ref().is_some_and(|d| !d.variables.is_empty()) })
            .map(|code| {
                let _t = Timer::new("object file");
                if m.linux { elf::write(m, &code) } else { coff::write(m, &code) }
            })
            .and_then(|obj| std::fs::write(&path, obj).map_err(|e| format!("{}: {e}", path.display())));
        if let Err(e) = res {
            dcx.handle().fatal(format!("GPU code generation failed: {e}"));
        }
        let asm_object = (!m.asm.is_empty() || !m.shims.is_empty()).then(|| cgcx.output_filenames.temp_path_ext_for_cgu("asm.o", &module.name));
        if let Some(p) = &asm_object && let Err(e) = asm::assemble(m, p) {
            dcx.handle().fatal(e);
        }
        let assembly = config.emit_asm.then(|| cgcx.output_filenames.temp_path_for_cgu(OutputType::Assembly, &module.name));
        if let Some(to) = &assembly {
            let objects: Vec<_> = std::iter::once(&path).chain(&asm_object).collect();
            if let Err(e) = disassemble(&objects, to) {
                dcx.handle().fatal(e);
            }
        }
        CompiledModule {
            name: module.name,
            kind: module.kind,
            object: Some(path),
            global_asm_object: asm_object,
            dwarf_object: None,
            bytecode: None,
            assembly,
            llvm_ir: None,
        }
    }

    fn serialize_module(_: Module, _: bool) -> Infallible {
        unreachable!("LTO is not supported")
    }
}
