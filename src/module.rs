//! Everything about a codegen unit: the records for the GPU, and what goes around the machine code.
use crate::gmir::*;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Linkage {
    Import,
    Export,
    Local,
    /// Defined here, but a definition elsewhere takes precedence.
    Weak,
    /// Many objects define the same, and the linker keeps one.
    Shared,
    /// Null if no other object defines it.
    WeakImport,
}

pub struct Symbol {
    pub name: String,
    pub linkage: Linkage,
    pub tls: bool,
}

/// A call record, and where its caller continues if the callee unwinds.
#[derive(Copy, Clone)]
pub struct CallSite {
    pub op: u32,
    /// First record of the landing pad, or `u32::MAX` to keep unwinding. On Windows, cleanups start
    /// at a `THUNK` record.
    pub pad: u32,
    pub action: PadAction,
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum PadAction {
    /// Runs destructors, then resumes unwinding.
    Cleanup,
    /// Stops the unwinding.
    Catch,
    /// Unwinding is not allowed here: the landing pad aborts.
    Terminate,
}

pub struct Data {
    pub sym: u32,
    /// Other symbols with the same contents.
    pub aliases: Vec<u32>,
    pub bytes: Vec<u8>,
    pub align: u32,
    pub writable: bool,
    pub section: Option<String>,
    /// The linker must keep it even if nothing refers to it.
    pub retain: bool,
    /// (offset, target symbol); the addend is already stored in `bytes`.
    pub relocs: Vec<(u32, u32)>,
    /// (offset, target symbol): 64 bits that say how far the target is from the start of the data.
    pub relative: Vec<(u32, u32)>,
}

/// One codegen unit, ready to be sent to the GPU.
#[derive(Default)]
pub struct Module {
    /// Name of the unit, usable in symbols.
    pub unit: String,
    /// Linux (ELF, System V) rather than Windows (COFF, Win64).
    pub linux: bool,
    /// The compiler, as noted in ELF objects.
    pub producer: String,
    /// Linux: whether to give every function a section of its own, and which tables to add.
    pub function_sections: bool,
    pub unwind_tables: bool,
    pub stack_sizes: bool,
    pub ops: Vec<Op>,
    pub locals: Vec<Local>,
    pub funcs: Vec<Func>,
    /// Symbol of each function, parallel to `funcs`.
    pub func_syms: Vec<u32>,
    /// Requested alignment of each function, parallel to `funcs`.
    pub func_align: Vec<u32>,
    /// Requested section of each function, parallel to `funcs`.
    pub func_section: Vec<Option<String>>,
    /// Which functions to merge into their callers, parallel to `funcs`.
    pub inline: Vec<Inline>,
    /// Where each statement starts: first record, and the scope of its slots.
    pub statements: Vec<(u32, u32)>,
    /// Windows: the `FUNCLET` record of each function with cleanup code, or `u32::MAX`; parallel to
    /// `funcs`. Everything from there to the end of the function is cleanup code.
    pub funclets: Vec<u32>,
    /// Windows: the functions that decide whether to stop at a `Catch` and at a `Terminate` pad.
    pub filters: Option<(u32, u32)>,
    /// Every call that may unwind, in record order. Empty with panic=abort.
    pub calls: Vec<CallSite>,
    /// Symbol of the function that interprets the exception tables, if any landing pad exists.
    pub personality: Option<u32>,
    pub syms: Vec<Symbol>,
    /// (new symbol, symbol it is another name of)
    pub aliases: Vec<(u32, u32)>,
    pub data: Vec<Data>,
    /// Where the code comes from, if debug info was requested.
    pub debug: Option<crate::debug::Debug>,
    /// Linux: names and contents of scripts that GDB should run.
    pub gdb_scripts: Vec<u8>,
    /// Assembly that goes into an object file of its own.
    pub asm: String,
    /// Rust source that goes into the same object file: calls to rare LLVM intrinsics.
    pub shims: String,
    /// The rustc that assembles it, and the target to pass.
    pub assembler: Option<(std::path::PathBuf, String)>,
}

impl Module {
    /// Windows looks at the code after a call to find out whether a function is at its end already, in
    /// which case it ignores the function's landing pads. So a call that has one needs something else
    /// before the end.
    pub fn separate_epilogues(&mut self) {
        if self.linux {
            return;
        }
        for c in self.calls.iter().filter(|c| c.pad != u32::MAX) {
            // Records in between may not need any code.
            let (call, after) = self.ops[c.op as usize..].split_first_mut().unwrap();
            if after.iter().take(8).any(|o| matches!(o.op, op::RET | op::FUNCRET | op::TAIL)) {
                call.w = 1;
            }
        }
    }

    /// A function that the optimizer needs.
    pub fn symbol(&mut self, name: &str) -> u32 {
        let found = self.syms.iter().position(|s| s.name == name);
        found.unwrap_or_else(|| {
            self.syms.push(Symbol { name: name.into(), linkage: Linkage::Import, tls: false });
            self.syms.len() - 1
        }) as u32
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Never,
    Small,
    /// `#[inline]`
    Medium,
    /// `#[inline(always)]`
    Large,
}
