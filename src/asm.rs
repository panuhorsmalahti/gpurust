//! `asm!`, `global_asm!` and naked functions. Assembly text is collected per codegen unit and
//! assembled by the LLVM in the installed rustc. An `asm!` block becomes a small function that loads
//! its registers from a block of memory, runs the template and stores its outputs back.
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use rustc_ast::{InlineAsmOptions, InlineAsmTemplatePiece};
use rustc_codegen_ssa::back::symbol_export::escape_symbol_name;
use rustc_codegen_ssa::common::asm_const_to_str;
use rustc_codegen_ssa::traits::{AsmCodegenMethods, GlobalAsmOperandRef};
use rustc_data_structures::fx::{FxHashMap, FxHashSet};
use rustc_middle::mir::interpret::Scalar;
use rustc_middle::ty::layout::{LayoutOf, TyAndLayout};
use rustc_middle::ty::{self, Instance, TyCtxt};
use rustc_span::{DUMMY_SP, Span};
use rustc_target::asm::{InlineAsmArch, InlineAsmReg, InlineAsmRegOrRegClass, X86InlineAsmReg, allocatable_registers};

use crate::module::{Linkage, Module};
use crate::lower::ModCx;

/// One register operand of an `asm!` block.
pub struct RegOperand {
    pub reg: InlineAsmRegOrRegClass,
    /// The register holds a value before the template runs.
    pub input: bool,
    /// It may be written while inputs are still in use.
    pub early: bool,
    /// Offset in the state block to load the input from.
    pub load: Option<u32>,
    /// Offset in the state block to store the output to.
    pub store: Option<u32>,
}

pub enum AsmOperand {
    Reg(RegOperand),
    Text(String),
    /// Jumps out of the block; the wrapper then returns this number.
    Label(usize),
}

/// Symbols are written as `\x01name\x02` until the whole unit is known: only then is it clear
/// whether they are private to the main object file.
pub fn symbol_ref(name: &str) -> String {
    format!("\u{1}{}\u{2}", name.strip_prefix('\x01').unwrap_or(name))
}

/// Picks a register for every register operand.
fn allocate(tcx: TyCtxt<'_>, def: rustc_hir::def_id::DefId, ops: &[AsmOperand]) -> Option<Vec<Option<InlineAsmReg>>> {
    let sess = tcx.sess;
    let map = allocatable_registers(InlineAsmArch::X86_64, sess.relocation_model(), tcx.asm_target_features(def), &sess.target);
    // Registers in use before and after the template runs.
    let (mut before, mut after) = (FxHashSet::default(), FxHashSet::default());
    let mut out = vec![None; ops.len()];
    let regs = || ops.iter().enumerate().filter_map(|(i, o)| if let AsmOperand::Reg(r) = o { Some((i, r)) } else { None });
    let mut claim = |out: &mut Vec<_>, i: usize, r: &RegOperand, reg: InlineAsmReg, check: bool| {
        let (b, a) = (r.input || r.early, r.store.is_some() || !r.input || r.early);
        let mut free = true;
        reg.overlapping_regs(|x| free &= !(b && before.contains(&x) || a && after.contains(&x)));
        if check && !free {
            return false;
        }
        if b {
            before.insert(reg);
        }
        if a {
            after.insert(reg);
        }
        out[i] = Some(reg);
        true
    };
    for (i, r) in regs() {
        if let InlineAsmRegOrRegClass::Reg(reg) = r.reg {
            claim(&mut out, i, r, reg, false);
        }
    }
    // The most constrained operands choose first.
    for both in [true, false] {
        for (i, r) in regs() {
            if let InlineAsmRegOrRegClass::RegClass(c) = r.reg
                && both == (r.early || r.input && r.store.is_some())
                && !map[&c].iter().any(|&reg| claim(&mut out, i, r, reg, true))
            {
                return None;
            }
        }
    }
    Some(out)
}

fn x86(reg: InlineAsmReg) -> X86InlineAsmReg {
    let InlineAsmReg::X86(r) = reg else { unreachable!() };
    r
}

/// Name as the assembler expects it: `emit` writes vector registers in LLVM's constraint syntax.
fn reg_name(reg: InlineAsmReg, modifier: Option<char>) -> String {
    let n = x86(reg).name();
    let mut s = String::new();
    match n.split_once("mm") {
        Some((p, index)) if matches!(p, "x" | "y" | "z") => write!(s, "{}mm{index}", modifier.unwrap_or(p.chars().next().unwrap())),
        _ => reg.emit(&mut s, InlineAsmArch::X86_64, modifier),
    }
    .unwrap();
    s
}

/// The register a callee must preserve that overlaps `reg`, with its DWARF number.
fn callee_saved(reg: InlineAsmReg, linux: bool) -> Option<(String, u32)> {
    let mut hit = None;
    reg.overlapping_regs(|r| {
        let n = x86(r).name();
        match n {
            "r12" | "r13" | "r14" | "r15" => hit = Some((n.to_string(), n[1..].parse().unwrap())),
            "si" | "di" if !linux => hit = Some((format!("r{n}"), 0)),
            _ if !linux && n.strip_prefix("xmm").is_some_and(|i| (6..16).contains(&i.parse::<u32>().unwrap())) => hit = Some((n.to_string(), 0)),
            _ => {}
        }
    });
    hit
}

fn mov(reg: InlineAsmReg, at: u32, store: bool) -> String {
    let n = reg_name(reg, None);
    let op = match &n[..1] {
        "x" => "movups",
        "y" | "z" => "vmovups",
        "k" => "kmovq",
        _ => "mov",
    };
    if store { format!("    {op} [rbx + {at}], {n}\n") } else { format!("    {op} {n}, [rbx + {at}]\n") }
}

/// Text of the function `name(state)` that runs one `asm!` block, or `None` if it needs more
/// registers than there are.
pub fn wrapper(
    tcx: TyCtxt<'_>, def: rustc_hir::def_id::DefId, linux: bool, name: &str,
    template: &[InlineAsmTemplatePiece], ops: &[AsmOperand], options: InlineAsmOptions,
) -> Option<String> {
    let regs = allocate(tcx, def, ops)?;
    let (mut gprs, mut vecs): (Vec<(String, u32)>, Vec<String>) = (vec![], vec![]);
    for (n, dwarf) in regs.iter().flatten().filter_map(|&r| callee_saved(r, linux)) {
        if n.starts_with("xmm") {
            if !vecs.contains(&n) {
                vecs.push(n);
            }
        } else if !gprs.iter().any(|g| g.0 == n) {
            gprs.push((n, dwarf));
        }
    }
    let area = 16 * vecs.len() + if gprs.len() % 2 == 0 { 8 } else { 0 };
    let cfi = |s: String| if linux { s } else { String::new() };
    let mut s = String::new();
    if linux {
        write!(s, ".section .text.{name},\"ax\",@progbits\n.globl {name}\n.hidden {name}\n.type {name},@function\n{name}:\n.cfi_startproc\n").unwrap();
    } else {
        write!(s, ".text\n.globl {name}\n.seh_proc {name}\n{name}:\n").unwrap();
    }
    s += ".intel_syntax noprefix\n    push rbp\n";
    s += &cfi(".cfi_def_cfa_offset 16\n.cfi_offset 6, -16\n".into());
    // Linux describes the frame relative to its start, Windows relative to its end.
    s += if linux { "    mov rbp, rsp\n.cfi_def_cfa_register 6\n    push rbx\n" } else { ".seh_pushreg rbp\n    push rbx\n.seh_pushreg rbx\n" };
    s += &cfi(".cfi_offset 3, -24\n".into());
    for (i, (r, dwarf)) in gprs.iter().enumerate() {
        writeln!(s, "    push {r}").unwrap();
        s += &if linux { format!(".cfi_offset {dwarf}, -{}\n", 32 + 8 * i) } else { format!(".seh_pushreg {r}\n") };
    }
    if area > 0 {
        writeln!(s, "    sub rsp, {area}").unwrap();
        if !linux {
            writeln!(s, ".seh_stackalloc {area}").unwrap();
        }
    }
    for (i, r) in vecs.iter().enumerate() {
        writeln!(s, "    movups [rsp + {}], {r}", 16 * i).unwrap();
        if !linux {
            writeln!(s, ".seh_savexmm {r}, {}", 16 * i).unwrap();
        }
    }
    if !linux {
        s += "    mov rbp, rsp\n.seh_setframe rbp, 0\n.seh_endprologue\n";
    }
    // LLVM keeps rbx for itself, so templates cannot name it as an operand.
    writeln!(s, "    mov rbx, {}", if linux { "rdi" } else { "rcx" }).unwrap();
    for (o, r) in ops.iter().zip(&regs) {
        if let (AsmOperand::Reg(o), Some(r)) = (o, r) && let Some(at) = o.load {
            s += &mov(*r, at, false);
        }
    }
    let att = options.contains(InlineAsmOptions::ATT_SYNTAX);
    if att {
        s += ".att_syntax\n";
    }
    let mut labels = vec![];
    for p in template {
        match p {
            InlineAsmTemplatePiece::String(t) => s += t,
            InlineAsmTemplatePiece::Placeholder { operand_idx, modifier, .. } => match &ops[*operand_idx] {
                AsmOperand::Reg(_) => {
                    if att {
                        s.push('%');
                    }
                    s += &reg_name(regs[*operand_idx].unwrap(), *modifier);
                }
                AsmOperand::Text(t) => s += t,
                AsmOperand::Label(i) => {
                    if !labels.contains(i) {
                        labels.push(*i);
                    }
                    write!(s, ".L{name}_{i}").unwrap();
                }
            },
        }
    }
    s += if att { "\n.intel_syntax noprefix\n" } else { "\n" };
    let leave = |s: &mut String, result: usize| {
        for (o, r) in ops.iter().zip(&regs) {
            if let (AsmOperand::Reg(o), Some(r)) = (o, r) && let Some(at) = o.store {
                *s += &mov(*r, at, true);
            }
        }
        writeln!(s, "    mov eax, {result}").unwrap();
        for (i, r) in vecs.iter().enumerate() {
            writeln!(s, "    movups {r}, [rsp + {}]", 16 * i).unwrap();
        }
        if area > 0 {
            writeln!(s, "    add rsp, {area}").unwrap();
        }
        for (r, _) in gprs.iter().rev() {
            writeln!(s, "    pop {r}").unwrap();
        }
        *s += "    pop rbx\n    pop rbp\n    ret\n";
    };
    if options.contains(InlineAsmOptions::NORETURN) {
        s += "    ud2\n";
    } else {
        leave(&mut s, 0);
    }
    for i in labels {
        writeln!(s, ".L{name}_{i}:").unwrap();
        leave(&mut s, i);
    }
    s += &if linux { format!(".cfi_endproc\n.size {name}, .-{name}\n") } else { ".seh_endproc\n".into() };
    s += ".att_syntax\n\n";
    Some(s)
}

impl<'tcx> ModCx<'tcx> {
    /// Text of a `const` or `sym` operand.
    pub fn asm_const(&mut self, value: Scalar, layout: TyAndLayout<'tcx>, span: Span) -> String {
        match value {
            Scalar::Int(i) => asm_const_to_str(span, i, layout),
            Scalar::Ptr(p, _) => {
                let (prov, off) = p.prov_and_relative_offset();
                let Some(s) = self.global_sym(prov.alloc_id()) else { rustc_span::bug!("asm operand {value:?}") };
                let mut t = symbol_ref(&self.m.syms[s as usize].name);
                if off.bytes() != 0 {
                    write!(t, "{:+}", off.bytes() as i64).unwrap();
                }
                t
            }
        }
    }

    /// Fills in the symbols that the assembly refers to.
    pub fn finish_asm(&mut self) {
        if self.m.asm.is_empty() && self.m.shims.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.m.asm);
        let unit = self.m.unit.clone();
        let mut names: FxHashMap<&str, String> = FxHashMap::default();
        let mut out = String::with_capacity(text.len());
        for (i, part) in text.split(['\u{1}', '\u{2}']).enumerate() {
            if i % 2 == 0 {
                out += part;
                continue;
            }
            let count = names.len();
            out += names.entry(part).or_insert_with(|| {
                let sym = self.lookup(part);
                let private = |s: u32| self.m.syms[s as usize].linkage == Linkage::Local;
                let naked = sym.is_some_and(|s| self.private_naked.contains(&s));
                match sym {
                    Some(s) if naked || private(s) => {
                        let alias = format!("gpurust_{unit}_sym{count}");
                        if naked {
                            self.m.syms[s as usize].name = alias.clone();
                            self.m.syms[s as usize].linkage = Linkage::Import;
                        } else {
                            self.alias(s, &alias, Linkage::Export);
                        }
                        alias
                    }
                    _ => escape_symbol_name(self.tcx, part, DUMMY_SP),
                }
            });
        }
        self.m.asm = out;
        let sess = self.tcx.sess;
        let rustc = sess.opts.sysroot.path().join("bin").join(format!("rustc{}", std::env::consts::EXE_SUFFIX));
        self.m.assembler = Some((rustc, sess.opts.target_triple.tuple().to_owned()));
    }
}

/// Source of a type that an LLVM intrinsic can take or return.
fn type_name<'tcx>(cx: &ModCx<'tcx>, l: TyAndLayout<'tcx>) -> Option<String> {
    let ty = l.ty;
    Some(match ty.kind() {
        ty::Bool | ty::Int(_) | ty::Uint(_) | ty::Float(_) => ty.to_string(),
        ty::RawPtr(..) => "*mut u8".into(),
        ty::Tuple(_) => {
            let f: Option<Vec<_>> = (0..l.fields.count()).map(|i| type_name(cx, l.field(cx, i))).collect();
            let f = f?;
            if f.is_empty() { "()".into() } else { format!("({},)", f.join(", ")) }
        }
        ty::Adt(..) if ty.is_simd() => {
            let (n, t) = ty.simd_size_and_type(cx.tcx);
            format!("Simd<{}, {n}>", type_name(cx, cx.layout_of(t))?)
        }
        _ => return None,
    })
}

impl<'tcx> ModCx<'tcx> {
    /// Writes a function `name(state)` that calls an LLVM intrinsic. The result goes to the start of
    /// the state block and argument `i` comes from `size * (i + 1)`, unless it is a constant.
    pub fn intrinsic_shim(
        &mut self, def: rustc_hir::def_id::DefId, name: &str, intrinsic: &str, size: u32,
        args: &[(TyAndLayout<'tcx>, Option<i64>)], retl: TyAndLayout<'tcx>,
    ) -> Option<()> {
        let types: Option<Vec<_>> = args.iter().map(|a| type_name(self, a.0)).collect();
        let (types, ret) = (types?, type_name(self, retl)?);
        // The state as a type. What an item leaves free of its place is a field too.
        let free = |l: TyAndLayout<'tcx>| size as u64 - l.size.bytes();
        let fields: Vec<_> = std::iter::once((ret.as_str(), retl)).chain(types.iter().map(|t| t.as_str()).zip(args.iter().map(|a| a.0)))
            .map(|(t, l)| format!("{t}, [u8; {}]", free(l))).collect();
        let params: Vec<_> = types.iter().enumerate().map(|(i, t)| format!("a{i}: {t}")).collect();
        let values: Vec<_> = args.iter().zip(&types).enumerate().map(|(i, (a, t))| match a.1 {
            Some(v) => format!("{v}i64 as {t}"),
            None => format!("(*(p as *mut State)).{}", 2 * (i + 1)),
        }).collect();
        let features: Vec<_> = self.tcx.codegen_fn_attrs(def).target_features.iter().map(|f| f.name.to_string()).collect();
        let enable = if features.is_empty() { String::new() } else { format!("#[target_feature(enable = \"{}\")]\n", features.join(",")) };
        write!(self.m.shims,
            "#[unsafe(no_mangle)]\n{enable}unsafe extern \"C\" fn {name}(p: *mut u8) {{\n    #[repr(C, packed)]\n    struct State({});\n    unsafe extern \"llvm-intrinsic\" {{\n        \
             #[link_name = \"{intrinsic}\"]\n        fn f({}) -> {ret};\n    }}\n    unsafe {{ (*(p as *mut State)).0 = f({}) }}\n}}\n",
            fields.join(", "), params.join(", "), values.join(", ")).unwrap();
        Some(())
    }
}

impl<'tcx> AsmCodegenMethods<'tcx> for ModCx<'tcx> {
    fn codegen_global_asm(
        &mut self, template: &[InlineAsmTemplatePiece], operands: &[GlobalAsmOperandRef<'tcx>],
        options: InlineAsmOptions, _: &[Span], _: &[String],
    ) {
        let mut s = String::from(if options.contains(InlineAsmOptions::ATT_SYNTAX) { ".att_syntax\n" } else { ".intel_syntax noprefix\n" });
        for p in template {
            match p {
                InlineAsmTemplatePiece::String(t) => s += t,
                InlineAsmTemplatePiece::Placeholder { operand_idx, span, .. } => match operands[*operand_idx] {
                    GlobalAsmOperandRef::Const { value, ty } => {
                        let l = self.layout_of(ty);
                        s += &self.asm_const(value, l, *span);
                    }
                    GlobalAsmOperandRef::SymThreadLocalStatic { def_id } => {
                        s += &symbol_ref(self.tcx.symbol_name(Instance::mono(self.tcx, def_id)).name);
                    }
                },
            }
        }
        s += "\n.att_syntax\n\n";
        self.m.asm += &s;
    }

    fn mangled_name(&self, instance: Instance<'tcx>) -> String {
        symbol_ref(self.tcx.symbol_name(instance).name)
    }
}

/// Assembles the text of a unit into an object file.
pub fn assemble(m: &Module, out: &Path) -> Result<(), String> {
    let (rustc, target) = m.assembler.as_ref().ok_or("no assembler")?;
    // More `#`s than the text contains anywhere after a quote.
    let hashes = "#".repeat(1 + m.asm.split('"').skip(1).map(|p| p.len() - p.trim_start_matches('#').len()).max().unwrap_or(0));
    let asm = format!("global_asm!(r{hashes}\"{}\"{hashes}, options(raw));\n", m.asm);
    // Without `core`, as this may be a part of it.
    let mut source = String::from("#![feature(decl_macro, no_core, rustc_attrs)]\n#![allow(internal_features)]\n#![no_core]\n");
    if !m.shims.is_empty() {
        source += "#![feature(lang_items, link_llvm_intrinsics, repr_simd, f16, f128, simd_ffi, auto_traits)]\n#![allow(improper_ctypes, dead_code)]\n\
            #[lang = \"pointee_sized\"]\ntrait PointeeSized {}\n#[lang = \"meta_sized\"]\ntrait MetaSized: PointeeSized {}\n\
            #[lang = \"sized\"]\ntrait Sized: MetaSized {}\n#[lang = \"copy\"]\ntrait Copy {}\n#[lang = \"freeze\"]\nunsafe auto trait Freeze {}\n\
            impl<T: PointeeSized> Copy for *mut T {}\nimpl<T: Copy, const N: usize> Copy for [T; N] {}\n#[repr(simd)]\nstruct Simd<T, const N: usize>([T; N]);\nimpl<T: Copy, const N: usize> Copy for Simd<T, N> {}\n";
        for t in "bool i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f16 f32 f64 f128".split(' ') {
            source += &format!("impl Copy for {t} {{}}\n");
        }
        source += &m.shims;
    }
    source += "#[rustc_builtin_macro]\n#[rustc_macro_transparency = \"semiopaque\"]\nmacro global_asm() {}\n";
    source += &asm;
    let mut child = Command::new(rustc)
        // Avoids a warning about a jobserver that is not passed on.
        .env_remove("CARGO_MAKEFLAGS")
        .env_remove("MAKEFLAGS")
        .env("RUSTC_ICE", "0")
        .args(["--target", target, "--crate-type", "lib", "--crate-name", "asm", "--emit", "obj", "-Abad_asm_style", "-Ccodegen-units=1", "-o"])
        .arg(out)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run the assembler {}: {e}", rustc.display()))?;
    child.stdin.take().unwrap().write_all(source.as_bytes()).map_err(|e| e.to_string())?;
    let r = child.wait_with_output().map_err(|e| e.to_string())?;
    if r.status.success() { Ok(()) } else { Err(format!("assembler failed:\n{}", String::from_utf8_lossy(&r.stderr))) }
}
