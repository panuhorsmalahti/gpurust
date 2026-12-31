// Inline assembly, module-level assembly and naked functions.
#![feature(asm_goto_with_outputs)]
use std::arch::{asm, global_asm, naked_asm};
use std::hint::black_box as bb;

static SECRET: u64 = 0x1234_5678_9abc;
extern "C" fn callback(x: u64, y: u64) -> u64 {
    println!("callback {x} {y}");
    x * 10 + y
}

global_asm!(
    ".globl read_secret",
    "read_secret:",
    "mov rax, [rip + {s}]",
    "add rax, {k}",
    "ret",
    s = sym SECRET,
    k = const 4 * 25,
);
global_asm!(".globl att_seven", "att_seven:", "movl ${k}, %eax", "retq", k = const 7, options(att_syntax));
unsafe extern "C" {
    fn read_secret() -> u64;
    fn att_seven() -> i32;
}

#[unsafe(naked)]
extern "sysv64" fn naked_sum(_a: u64, _b: u64) -> u64 {
    naked_asm!("lea rax, [rdi + rsi + {}]", "ret", const 1000)
}

#[unsafe(naked)]
extern "sysv64" fn naked_generic<const N: u32>() -> u32 {
    naked_asm!("mov eax, {}", "ret", const N)
}

#[inline(always)]
fn add(a: u64, b: u64) -> (u64, bool) {
    let (r, c): (u64, u8);
    unsafe { asm!("add {0}, {1}", "setc {2}", inout(reg) a => r, in(reg) b, out(reg_byte) c, options(pure, nomem, nostack)) };
    (r, c != 0)
}

fn main() {
    println!("{:?} {:?}", add(bb(3), 4), add(bb(u64::MAX), 1));
    println!("{:#x} {}", unsafe { read_secret() }, unsafe { att_seven() });
    println!("{} {} {}", naked_sum(bb(1), 2), naked_generic::<5>(), naked_generic::<6>());

    unsafe {
        // Explicit and overlapping registers, high bytes, small types.
        let (lo, hi): (u64, u64);
        asm!("mul {}", in(reg) bb(1u64 << 40), inlateout("rax") bb(1u64 << 30) => lo, lateout("rdx") hi);
        println!("{lo} {hi}");
        let mut x = 0x1234u16;
        asm!("xchg {0:l}, {0:h}", inout(reg_abcd) x);
        println!("{x:#x}");
        let y: u8;
        asm!("mov {}, ah", out(reg_byte) y, in("ax") bb(0x5566u16));
        println!("{y:#x}");

        // Many registers at once, including all that a callee must preserve.
        let mut a = [1u64, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
        let [r0, r1, r2, r3, r4, r5, r6, r7, r8, r9, r10] = &mut a;
        asm!(
            "add {0}, {1}", "add {1}, {2}", "add {2}, {3}", "add {3}, {4}", "add {4}, {5}", "add {5}, {6}",
            "add {6}, {7}", "add {7}, {8}", "add {8}, {9}", "add {9}, {10}", "add {10}, {0}",
            inout(reg) *r0, inout(reg) *r1, inout(reg) *r2, inout(reg) *r3, inout(reg) *r4, inout(reg) *r5,
            inout(reg) *r6, inout(reg) *r7, inout(reg) *r8, inout(reg) *r9, inout(reg) *r10,
        );
        println!("{a:?}");

        // Floating point, vectors, memory, the other syntax.
        let mut f = bb(2.25f64);
        asm!("sqrtsd {0}, {0}", inout(xmm_reg) f);
        println!("{f}");
        let v = std::arch::x86_64::_mm_setr_epi32(1, 2, 3, bb(4));
        let mut w: std::arch::x86_64::__m128i;
        asm!("pshufd {}, {}, 0x1b", out(xmm_reg) w, in(xmm_reg) v);
        asm!("paddd {0}, {1}", inout(xmm_reg) w, in(xmm_reg) v, out("xmm6") _, out("xmm15") _);
        println!("{w:?}");
        let mut m = [1u32, 2, 3];
        asm!("addl ${k}, 4({p})", "movl {v:e}, 8({p})", p = in(reg) m.as_mut_ptr(), v = in(reg) 77u32, k = const 40, options(att_syntax));
        println!("{m:?}");

        // Calls out of assembly.
        let r: u64;
        #[cfg(windows)]
        asm!("sub rsp, 32", "call {}", "add rsp, 32", sym callback, in("rcx") 4u64, in("rdx") 2u64, lateout("rax") r, clobber_abi("C"));
        #[cfg(not(windows))]
        asm!("call {}", sym callback, in("rdi") 4u64, in("rsi") 2u64, lateout("rax") r, clobber_abi("C"));
        println!("{r}");

        // Jumps to Rust blocks.
        for i in 0..3u32 {
            let half: u32;
            let mut s = "even";
            asm!(
                "mov {h:e}, {i:e}", "shr {h:e}, 1", "jc {odd}", "test {i:e}, {i:e}", "jz {zero}",
                i = in(reg) i, h = out(reg) half,
                odd = label { s = "odd" }, zero = label { s = "zero" },
            );
            println!("{i} {half} {s:?}");
        }
        let c = std::arch::x86_64::__cpuid(0);
        println!("{}", c.ebx != 0);
        asm!("jmp {}", label { println!("jumped") }, options(noreturn));
    }
}
