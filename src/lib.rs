//! A rustc codegen backend whose machine-code generation runs on the GPU.
#![feature(rustc_private)]
#![allow(clippy::too_many_arguments)]

extern crate rustc_abi;
extern crate rustc_ast;
extern crate rustc_attr_ir;
extern crate rustc_codegen_llvm;
extern crate rustc_codegen_ssa;
extern crate rustc_const_eval;
extern crate rustc_data_structures;
extern crate rustc_errors;
extern crate rustc_hir;
extern crate rustc_lexer;
extern crate rustc_middle;
extern crate rustc_parse;
extern crate rustc_session;
extern crate rustc_span;
extern crate rustc_structures;
extern crate rustc_symbol_mangling;
extern crate rustc_target;
extern crate rustc_unicode;
extern crate smallvec;
// Prevents duplicating statics that already live in the host rustc process.
#[allow(unused_extern_crates)]
extern crate rustc_driver;

mod abi;
mod asm;
mod batch;
mod codeview;
mod coff;
mod coverage;
mod cuda;
mod debug;
mod driver;
mod dwarf;
mod eh;
mod elf;
mod gmir;
mod gpu;
pub mod lexer;
pub mod lexer_check;
pub mod macros;
mod lower;
mod module;
mod opt;
mod server;
mod timer;
mod types;
pub mod names;
pub mod world;
mod x86;

use std::any::Any;

use rustc_codegen_ssa::back::write::{OngoingCodegen, PendingLto};
use rustc_codegen_ssa::traits::CodegenBackend;
use rustc_codegen_ssa::{CompiledModules, CrateInfo, TargetConfig};
use rustc_data_structures::unord::UnordSet;
use rustc_middle::dep_graph::IncrCompSession;
use rustc_middle::ty::TyCtxt;
use rustc_session::{CodegenBackendInit, EarlySession, Session};
use rustc_session::config::{CFGuard, CFProtection, DebugInfoCompression, InstrumentMcount, LtoCli, PrintRequest};
use rustc_session::output::OutputType;
use rustc_span::{Symbol, sym};
use rustc_target::spec::{Arch, Os, Target};

use driver::GpuDriver;

/// rustc's own backend answers questions about targets: which processors and features they have, and
/// everything about those that this backend generates no code for.
struct GpuBackend {
    llvm: Box<dyn CodegenBackend>,
}

fn supported(target: &Target) -> bool {
    target.arch == Arch::X86_64 && matches!(target.os, Os::Windows | Os::Linux)
}

impl CodegenBackend for GpuBackend {
    fn name(&self) -> &'static str {
        "gpu"
    }

    fn init(&mut self, sess: &EarlySession) -> (CodegenBackendInit, TargetConfig) {
        if !supported(&sess.target) {
            return self.llvm.init(sess);
        }
        if !sess.opts.prints.is_empty() {
            self.llvm.init(sess);
        }
        driver::OBJDUMP.get_or_init(|| {
            let tool = format!("lib/rustlib/{}/bin/llvm-objdump{}", rustc_session::config::host_tuple(), std::env::consts::EXE_SUFFIX);
            sess.opts.sysroot.all_paths().map(|p| p.join(&tool)).find(|p| p.exists())
        });
        if !matches!(sess.opts.cg.lto, LtoCli::No | LtoCli::Unspecified) {
            sess.dcx().warn("rustc_codegen_gpu does not optimize across crates yet, so LTO has no effect");
            // The linker step would otherwise leave out every library that LTO is supposed to have
            // merged. Backends have no sanctioned way to change an option, so this writes through a
            // shared reference, which Rust formally does not allow. It works in practice: rustc has
            // a single thread at this point and reads the options only later.
            unsafe {
                (&raw const sess.opts.cg.lto).cast_mut().write(LtoCli::No);
                // An optimization that rustc accepts only together with LTO.
                (&raw const sess.opts.unstable_opts.virtual_function_elimination).cast_mut().write(false);
            }
        }
        if sess.opts.output_types.should_codegen() {
            server::prepare();
        }
        let init = CodegenBackendInit {
            backend_target_features: vec![],
            replaced_rustc_intrinsics: vec![],
            fallback_rustc_intrinsics: vec![],
            thin_lto_supported: false,
        };
        let config = TargetConfig {
            rust_target_features: UnordSet::from_iter([sym::fxsr, sym::sse, sym::sse2, Symbol::intern("x87")]),
            has_reliable_f16: false,
            has_reliable_f16_math: false,
            has_reliable_f16b: false,
            has_reliable_f128: false,
            has_reliable_f128_math: false,
        };
        (init, config)
    }

    fn target_cpu(&self, sess: &Session) -> String {
        sess.opts.cg.target_cpu.clone().unwrap_or_else(|| sess.target.cpu.to_string())
    }

    fn print(&self, req: &PrintRequest, out: &mut String, sess: &Session) {
        self.llvm.print(req, out, sess);
    }

    fn codegen_crate(&self, tcx: TyCtxt<'_>) -> Box<dyn Any> {
        if !supported(&tcx.sess.target) {
            tcx.dcx().fatal("rustc_codegen_gpu only generates code for x86_64 Windows and Linux for now");
        }
        for (kind, what) in [(OutputType::LlvmAssembly, "llvm-ir"), (OutputType::Bitcode, "llvm-bc")] {
            if tcx.sess.opts.output_types.contains_key(&kind) {
                tcx.dcx().fatal(format!("rustc_codegen_gpu does not use LLVM, so `--emit={what}` is not available"));
            }
        }
        let (cg, unstable) = (&tcx.sess.opts.cg, &tcx.sess.opts.unstable_opts);
        for (on, option) in [
            (cg.control_flow_guard != CFGuard::Disabled, "-Ccontrol-flow-guard"),
            (cg.profile_generate.enabled(), "-Cprofile-generate"),
            (cg.profile_use.is_some(), "-Cprofile-use"),
            (unstable.cf_protection != CFProtection::None, "-Zcf-protection"),
            (unstable.instrument_mcount != InstrumentMcount::Disabled, "-Zinstrument-mcount"),
            (!tcx.sess.sanitizers().is_empty(), "-Zsanitizer"),
        ] {
            if on {
                tcx.dcx().warn(format!("rustc_codegen_gpu does not support `{option}` yet, so it has no effect"));
            }
        }
        let compression = match unstable.debuginfo_compression {
            DebugInfoCompression::None => None,
            DebugInfoCompression::Zlib => Some("zlib"),
            DebugInfoCompression::Zstd => Some("zstd"),
        };
        if let Some(c) = compression && tcx.sess.target.os == Os::Linux {
            tcx.dcx().warn(format!("unsupported debuginfo compression algorithm {c} - will fall back to uncompressed debuginfo"));
        }
        gpu::prepare();
        Box::new(rustc_codegen_ssa::base::codegen_crate(GpuDriver, tcx))
    }

    fn join_codegen(&self, ongoing: Box<dyn Any>, sess: &Session, incr: Option<&mut IncrCompSession>) -> Box<dyn Any> {
        ongoing.downcast::<OngoingCodegen<GpuDriver>>().unwrap().join(sess, incr)
    }

    fn perform_lto(&self, pending: Box<dyn Any>, sess: &Session, incr: Option<&mut IncrCompSession>, info: &CrateInfo) -> CompiledModules {
        pending.downcast::<PendingLto<GpuDriver>>().unwrap().perform_lto(sess, incr, info)
    }
}

#[unsafe(no_mangle)]
pub fn __rustc_codegen_backend() -> Box<dyn CodegenBackend> {
    Box::new(GpuBackend { llvm: rustc_codegen_llvm::LlvmCodegenBackend::new() })
}
