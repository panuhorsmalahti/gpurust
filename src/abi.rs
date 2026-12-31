//! Assigns arguments to registers and stack slots. The GPU encoder only sees the result, so it
//! does not depend on the calling convention.

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Loc {
    Gpr(u8),
    Xmm(u8),
    /// Byte offset from the start of the stack argument area.
    Stack(u32),
}

pub const WIN64: [u8; 4] = [1, 2, 8, 9]; // rcx rdx r8 r9
pub const SYSV: [u8; 6] = [7, 6, 2, 1, 8, 9]; // rdi rsi rdx rcx r8 r9

pub struct Assign {
    sysv: bool,
    pub ints: usize,
    pub floats: usize,
    stack: u32,
}

impl Assign {
    pub fn new(sysv: bool) -> Self {
        // Win64 callers always reserve 32 bytes of shadow space for the register arguments.
        Assign { sysv, ints: 0, floats: 0, stack: if sysv { 0 } else { 32 } }
    }

    /// Places one value of at most 8 bytes, or a 16-byte vector.
    pub fn next(&mut self, size: u64, float: bool) -> Loc {
        if !self.sysv {
            // Integers and floats share one sequence of positions.
            let i = self.ints;
            self.ints += 1;
            return match WIN64.get(i) {
                Some(_) if float => Loc::Xmm(i as u8),
                Some(&r) => Loc::Gpr(r),
                None => self.on_stack(8, 8),
            };
        }
        if float && self.floats < 8 {
            self.floats += 1;
            return Loc::Xmm(self.floats as u8 - 1);
        }
        if !float && let Some(&r) = SYSV.get(self.ints) {
            self.ints += 1;
            return Loc::Gpr(r);
        }
        self.on_stack(size, size)
    }

    /// Places the two halves of a 128-bit integer. System V never splits one between registers
    /// and the stack, and leaves a skipped register available for later arguments.
    pub fn pair(&mut self) -> [Loc; 2] {
        if self.sysv && self.ints + 2 > SYSV.len() {
            let o = self.stack_offset(16, 16);
            return [Loc::Stack(o), Loc::Stack(o + 8)];
        }
        [self.next(8, false), self.next(8, false)]
    }

    pub fn stack_offset(&mut self, size: u64, align: u64) -> u32 {
        let at = self.stack.next_multiple_of(align.max(8) as u32);
        self.stack = at + size.next_multiple_of(8) as u32;
        at
    }
    fn on_stack(&mut self, size: u64, align: u64) -> Loc {
        Loc::Stack(self.stack_offset(size, align))
    }

    /// Bytes the caller must reserve.
    pub fn area(&self) -> u32 {
        self.stack
    }
}
