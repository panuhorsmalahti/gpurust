//! The `llvm.x86.*` intrinsics behind `core::arch`, as machine instructions.
use crate::gmir::vec;

/// How to encode an instruction that works on whole vectors.
pub struct Insn {
    pub opcode: u8,
    /// Static part of the record's `imm`; operand sizes and the immediate are still missing.
    pub bits: i64,
    /// The operands are given to LLVM in the opposite order.
    pub swap: bool,
}

/// Name without `llvm.x86.<feature>.` and size suffix, encoding, and flags: `u` unary, `s` swapped
/// operands, `i` immediate, `v` VEX only, `w` 64-bit variant, `g` integer result, `G` integer
/// operands and result, `c` third operand in xmm0, `l` explicit
/// string lengths, `x` result in ecx, `m` result in xmm0, and a hex digit after `?` for a condition.
const TABLE: &[(&str, &str, &str)] = &[
    ("pavg.b", "66 0F E0", ""), ("pavg.w", "66 0F E3", ""), ("pmadd.wd", "66 0F F5", ""),
    ("pmulh.w", "66 0F E5", ""), ("pmulhu.w", "66 0F E4", ""), ("psad.bw", "66 0F F6", ""),
    ("psll.w", "66 0F F1", ""), ("psll.d", "66 0F F2", ""), ("psll.q", "66 0F F3", ""),
    ("psra.w", "66 0F E1", ""), ("psra.d", "66 0F E2", ""),
    ("psrl.w", "66 0F D1", ""), ("psrl.d", "66 0F D2", ""), ("psrl.q", "66 0F D3", ""),
    ("packsswb", "66 0F 63", ""), ("packssdw", "66 0F 6B", ""), ("packuswb", "66 0F 67", ""), ("packusdw", "66 0F38 2B", ""),
    ("min.ss", "F3 0F 5D", ""), ("min.ps", "0F 5D", ""), ("min.sd", "F2 0F 5D", ""), ("min.pd", "66 0F 5D", ""),
    ("max.ss", "F3 0F 5F", ""), ("max.ps", "0F 5F", ""), ("max.sd", "F2 0F 5F", ""), ("max.pd", "66 0F 5F", ""),
    ("cmp.ss", "F3 0F C2", "i"), ("cmp.ps", "0F C2", "i"), ("cmp.sd", "F2 0F C2", "i"), ("cmp.pd", "66 0F C2", "i"),
    ("rcp.ss", "F3 0F 53", "u"), ("rcp.ps", "0F 53", "u"), ("rsqrt.ss", "F3 0F 52", "u"), ("rsqrt.ps", "0F 52", "u"),
    ("cvtps2dq", "66 0F 5B", "u"), ("cvt.ps2dq", "66 0F 5B", "u"), ("cvttps2dq", "F3 0F 5B", "u"), ("cvtt.ps2dq", "F3 0F 5B", "u"),
    ("cvtpd2dq", "F2 0F E6", "u"), ("cvt.pd2dq", "F2 0F E6", "u"), ("cvttpd2dq", "66 0F E6", "u"), ("cvtt.pd2dq", "66 0F E6", "u"),
    ("cvtsd2ss", "F2 0F 5A", ""),
    ("cvtss2si", "F3 0F 2D", "ug"), ("cvttss2si", "F3 0F 2C", "ug"), ("cvtsd2si", "F2 0F 2D", "ug"), ("cvttsd2si", "F2 0F 2C", "ug"),
    ("cvtss2si64", "F3 0F 2D", "ugw"), ("cvttss2si64", "F3 0F 2C", "ugw"), ("cvtsd2si64", "F2 0F 2D", "ugw"), ("cvttsd2si64", "F2 0F 2C", "ugw"),
    ("pshuf.b", "66 0F38 00", ""), ("pmadd.ub.sw", "66 0F38 04", ""), ("pmul.hr.sw", "66 0F38 0B", ""),
    ("psign.b", "66 0F38 08", ""), ("psign.w", "66 0F38 09", ""), ("psign.d", "66 0F38 0A", ""),
    ("insertps", "66 0F3A 21", "i"), ("dppd", "66 0F3A 41", "i"), ("dpps", "66 0F3A 40", "i"), ("dp.ps", "66 0F3A 40", "i"),
    ("round.ps", "66 0F3A 08", "ui"), ("round.pd", "66 0F3A 09", "ui"), ("round.ss", "66 0F3A 0A", "i"), ("round.sd", "66 0F3A 0B", "i"),
    ("phminposuw", "66 0F38 41", "u"), ("mpsadbw", "66 0F3A 42", "i"), ("ptestnzc", "66 0F38 17", "?7"),
    ("vtestz.ps", "66 0F38 0E", "v?4"), ("vtestc.ps", "66 0F38 0E", "v?2"), ("vtestnzc.ps", "66 0F38 0E", "v?7"),
    ("vtestz.pd", "66 0F38 0F", "v?4"), ("vtestc.pd", "66 0F38 0F", "v?2"), ("vtestnzc.pd", "66 0F38 0F", "v?7"),
    ("pcmpestrm", "66 0F3A 60", "ilm"), ("pcmpestri", "66 0F3A 61", "ilx"), ("pcmpestriz", "66 0F3A 61", "il?4"), ("pcmpestric", "66 0F3A 61", "il?2"),
    ("pcmpestris", "66 0F3A 61", "il?8"), ("pcmpestrio", "66 0F3A 61", "il?0"), ("pcmpestria", "66 0F3A 61", "il?7"),
    ("pcmpistrm", "66 0F3A 62", "im"), ("pcmpistri", "66 0F3A 63", "ix"), ("pcmpistriz", "66 0F3A 63", "i?4"), ("pcmpistric", "66 0F3A 63", "i?2"),
    ("pcmpistris", "66 0F3A 63", "i?8"), ("pcmpistrio", "66 0F3A 63", "i?0"), ("pcmpistria", "66 0F3A 63", "i?7"),
    ("crc32.32.8", "F2 0F38 F0", "G"), ("crc32.32.32", "F2 0F38 F1", "G"), ("crc32.64.64", "F2 0F38 F1", "Gw"),
    ("psllv.d", "66 0F38 47", "v"), ("psllv.q", "66 0F38 47", "vw"), ("psrav.d", "66 0F38 46", "v"),
    ("psrlv.d", "66 0F38 45", "v"), ("psrlv.q", "66 0F38 45", "vw"),
    ("permd", "66 0F38 36", "vs"), ("permps", "66 0F38 16", "vs"),
    ("vpermilvar.ps", "66 0F38 0C", "v"), ("vpermilvar.pd", "66 0F38 0D", "v"),
    ("pclmulqdq", "66 0F3A 44", "i"), ("aesni.aesenc", "66 0F38 DC", ""), ("aesni.aesenclast", "66 0F38 DD", ""),
    ("aesni.aesdec", "66 0F38 DE", ""), ("aesni.aesdeclast", "66 0F38 DF", ""), ("aesni.aesimc", "66 0F38 DB", "u"),
    ("aesni.aeskeygenassist", "66 0F3A DF", "ui"),
    ("sha1msg1", "0F38 C9", ""), ("sha1msg2", "0F38 CA", ""), ("sha1nexte", "0F38 C8", ""), ("sha1rnds4", "0F3A CC", "i"),
    ("sha256msg1", "0F38 CC", ""), ("sha256msg2", "0F38 CD", ""), ("sha256rnds2", "0F38 CB", "c"),
    ("bmi.bextr.32", "0F38 F7", "Gvs"), ("bmi.bextr.64", "0F38 F7", "Gvsw"), ("bmi.bzhi.32", "0F38 F5", "Gvs"), ("bmi.bzhi.64", "0F38 F5", "Gvsw"),
    ("bmi.pdep.32", "F2 0F38 F5", "Gv"), ("bmi.pdep.64", "F2 0F38 F5", "Gvw"), ("bmi.pext.32", "F3 0F38 F5", "Gv"), ("bmi.pext.64", "F3 0F38 F5", "Gvw"),
];

/// Removes the feature and size parts of an intrinsic name.
pub fn base_name(name: &str) -> &str {
    let n = name.strip_prefix("llvm.x86.").unwrap_or(name);
    let n = ["sse.", "sse2.", "sse3.", "ssse3.", "sse41.", "sse42.", "avx.", "avx2."].iter().find_map(|p| n.strip_prefix(p)).unwrap_or(n);
    n.strip_suffix(".128").or(n.strip_suffix(".256")).or(n.strip_suffix("128").filter(|n| n.starts_with("pcmp"))).unwrap_or(n)
}

pub fn lookup(name: &str) -> Option<Insn> {
    let &(_, enc, flags) = TABLE.iter().find(|r| r.0 == base_name(name))?;
    let has = |c| flags.contains(c);
    let mut r = Insn { opcode: 0, bits: 0, swap: has('s') };
    let (prefixes, opcode) = enc.rsplit_once(' ').unwrap();
    r.opcode = u8::from_str_radix(opcode, 16).unwrap();
    for part in prefixes.split(' ') {
        match part {
            "66" => r.bits |= 1 << vec::PFX,
            "F3" => r.bits |= 2 << vec::PFX,
            "F2" => r.bits |= 3 << vec::PFX,
            "0F" => r.bits |= 1 << vec::MAP,
            "0F38" => r.bits |= 2 << vec::MAP,
            "0F3A" => r.bits |= 3 << vec::MAP,
            _ => unreachable!("{enc}"),
        }
    }
    for (c, bit) in [('u', vec::UNARY), ('i', vec::HASIMM), ('v', vec::VEX), ('w', vec::W), ('c', vec::HASC), ('l', vec::LENS)] {
        r.bits |= (has(c) as i64) << bit;
    }
    if has('G') {
        r.bits |= 1 << vec::AGPR | 1 << vec::BGPR;
    }
    let cond = flags.split_once('?').map(|(_, c)| i64::from_str_radix(c, 16).unwrap());
    r.bits |= match cond {
        Some(c) => vec::RES_FLAGS << vec::RES | c << vec::COND,
        None if has('x') => vec::RES_ECX << vec::RES,
        None if has('m') => vec::RES_XMM0 << vec::RES,
        None if has('g') || has('G') => vec::RES_GPR << vec::RES,
        None => 0,
    };
    Some(r)
}
