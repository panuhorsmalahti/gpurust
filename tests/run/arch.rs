// `core::arch`: vector instructions, each on a few pseudo-random inputs.
use std::arch::x86_64::*;

static TABLE: [i32; 64] = { let mut t = [0; 64]; let mut i = 0; while i < 64 { t[i] = (i * i + 1) as i32; i += 1; } t };

fn random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn show<T>(name: &str, v: T) {
    let b: Vec<u8> = (0..size_of::<T>()).map(|i| unsafe { *(&raw const v as *const u8).add(i) }).collect();
    println!("{name}: {b:02x?}");
}
macro_rules! call { ($name:ident $feature:tt $t:ident, $s:expr) => { if is_x86_feature_detected!($feature) { let v = [random($s), random($s), random($s), random($s), random($s), random($s), random($s), random($s)]; let n = [random($s) % 24, 0u64]; unsafe { let p = v.as_ptr(); $name(p.cast::<$t>().read_unaligned(), p.add(4).cast::<$t>().read_unaligned(), n.as_ptr().cast::<__m128i>().read_unaligned()) } } else { println!("no {}", $feature) } } }

#[target_feature(enable = "sse2")]
unsafe fn t_sse2(a: __m128i, b: __m128i, n: __m128i) {
    let _ = n;
    show("_mm_avg_epu8", _mm_avg_epu8(a, b));
    show("_mm_avg_epu16", _mm_avg_epu16(a, b));
    show("_mm_madd_epi16", _mm_madd_epi16(a, b));
    show("_mm_mulhi_epi16", _mm_mulhi_epi16(a, b));
    show("_mm_mulhi_epu16", _mm_mulhi_epu16(a, b));
    show("_mm_sad_epu8", _mm_sad_epu8(a, b));
    show("_mm_sll_epi16", _mm_sll_epi16(a, n));
    show("_mm_sll_epi32", _mm_sll_epi32(a, n));
    show("_mm_sll_epi64", _mm_sll_epi64(a, n));
    show("_mm_sra_epi16", _mm_sra_epi16(a, n));
    show("_mm_sra_epi32", _mm_sra_epi32(a, n));
    show("_mm_srl_epi16", _mm_srl_epi16(a, n));
    show("_mm_srl_epi32", _mm_srl_epi32(a, n));
    show("_mm_srl_epi64", _mm_srl_epi64(a, n));
    show("_mm_packs_epi16", _mm_packs_epi16(a, b));
    show("_mm_packs_epi32", _mm_packs_epi32(a, b));
    show("_mm_packus_epi16", _mm_packus_epi16(a, b));
    show("_mm_slli_epi32::<5>", _mm_slli_epi32::<5>(a));
    show("_mm_srli_si128::<3>", _mm_srli_si128::<3>(a));
    show("_mm_shuffle_epi32::<0x1b>", _mm_shuffle_epi32::<0x1b>(a));
    show("_mm_unpacklo_epi8", _mm_unpacklo_epi8(a, b));
    show("_mm_cmpgt_epi8", _mm_cmpgt_epi8(a, b));
    show("_mm_max_epu8", _mm_max_epu8(a, b));
    show("_mm_subs_epi8", _mm_subs_epi8(a, b));
    show("_mm_adds_epu16", _mm_adds_epu16(a, b));
    show("_mm_mul_epu32", _mm_mul_epu32(a, b));
    show("_mm_andnot_si128", _mm_andnot_si128(a, b));
    show("_mm_movemask_epi8", _mm_set1_epi32(_mm_movemask_epi8(a)));
    show("_mm_cvtpd_ps", _mm_castps_si128(_mm_cvtpd_ps(_mm_cvtepi32_pd(a))));
    show("_mm_cvtps_epi32", _mm_cvtps_epi32(_mm_mul_ps(_mm_cvtepi32_ps(b), _mm_set1_ps(0.001))));
    show("_mm_cvttps_epi32", _mm_cvttps_epi32(_mm_cvtepi32_ps(b)));
    show("_mm_cvtpd_epi32", _mm_cvtpd_epi32(_mm_cvtepi32_pd(a)));
    show("_mm_cvttpd_epi32", _mm_cvttpd_epi32(_mm_cvtepi32_pd(a)));
    show("_mm_min_ps", _mm_castps_si128(_mm_min_ps(_mm_cvtepi32_ps(a), _mm_cvtepi32_ps(b))));
    show("_mm_max_sd", _mm_castpd_si128(_mm_max_sd(_mm_cvtepi32_pd(a), _mm_cvtepi32_pd(b))));
    show("_mm_cmple_ps", _mm_castps_si128(_mm_cmple_ps(_mm_cvtepi32_ps(a), _mm_cvtepi32_ps(b))));
    show("_mm_cmpunord_sd", _mm_castpd_si128(_mm_cmpunord_sd(_mm_cvtepi32_pd(a), _mm_cvtepi32_pd(b))));
    show("_mm_sqrt_ps", _mm_castps_si128(_mm_sqrt_ps(_mm_cvtepi32_ps(b))));
    show("_mm_cvtsd_si32", _mm_set1_epi32(_mm_cvtsd_si32(_mm_cvtepi32_pd(a))));
    show("_mm_cvttsd_si64", _mm_set1_epi64x(_mm_cvttsd_si64(_mm_cvtepi32_pd(b))));
    show("_mm_cvtsd_ss", _mm_castps_si128(_mm_cvtsd_ss(_mm_cvtepi32_ps(b), _mm_cvtepi32_pd(a))));
    show("_mm_comilt_ss", _mm_set1_epi32(_mm_comilt_ss(_mm_cvtepi32_ps(a), _mm_cvtepi32_ps(b))|_mm_ucomineq_sd(_mm_cvtepi32_pd(a), _mm_cvtepi32_pd(b))<<1));
}

#[target_feature(enable = "ssse3")]
unsafe fn t_ssse3(a: __m128i, b: __m128i, n: __m128i) {
    let _ = n;
    show("_mm_shuffle_epi8", _mm_shuffle_epi8(a, b));
    show("_mm_maddubs_epi16", _mm_maddubs_epi16(a, b));
    show("_mm_mulhrs_epi16", _mm_mulhrs_epi16(a, b));
    show("_mm_sign_epi8", _mm_sign_epi8(a, b));
    show("_mm_sign_epi16", _mm_sign_epi16(a, b));
    show("_mm_sign_epi32", _mm_sign_epi32(a, b));
    show("_mm_alignr_epi8::<5>", _mm_alignr_epi8::<5>(a, b));
    show("_mm_abs_epi8", _mm_abs_epi8(a));
    show("_mm_hadd_epi16", _mm_hadd_epi16(a, b));
    show("_mm_hsubs_epi16", _mm_hsubs_epi16(a, b));
}

#[target_feature(enable = "sse4.1")]
unsafe fn t_sse41(a: __m128i, b: __m128i, n: __m128i) {
    let _ = n;
    show("_mm_packus_epi32", _mm_packus_epi32(a, b));
    show("_mm_minpos_epu16", _mm_minpos_epu16(a));
    show("_mm_mpsadbw_epu8::<5>", _mm_mpsadbw_epu8::<5>(a, b));
    show("_mm_testnzc_si128", _mm_set1_epi32(_mm_testnzc_si128(a, b)+2*_mm_testz_si128(a, b)+4*_mm_testc_si128(a, a)));
    show("_mm_blendv_epi8", _mm_blendv_epi8(a, b, n));
    show("_mm_blend_epi16::<0x5a>", _mm_blend_epi16::<0x5a>(a, b));
    show("_mm_round_ps::<9>", _mm_castps_si128(_mm_round_ps::<9>(_mm_mul_ps(_mm_cvtepi32_ps(a), _mm_set1_ps(1e-7)))));
    show("_mm_round_sd::<10>", _mm_castpd_si128(_mm_round_sd::<10>(_mm_cvtepi32_pd(a), _mm_cvtepi32_pd(b))));
    show("_mm_dp_ps::<0xf5>", _mm_castps_si128(_mm_dp_ps::<0xf5>(_mm_cvtepi32_ps(a), _mm_cvtepi32_ps(b))));
    show("_mm_insert_ps::<0x9c>", _mm_castps_si128(_mm_insert_ps::<0x9c>(_mm_cvtepi32_ps(a), _mm_cvtepi32_ps(b))));
    show("_mm_cvtepu8_epi32", _mm_cvtepu8_epi32(a));
    show("_mm_mullo_epi32", _mm_mullo_epi32(a, b));
    show("_mm_max_epi8", _mm_max_epi8(a, b));
}

#[target_feature(enable = "sse4.2")]
unsafe fn t_sse42(a: __m128i, b: __m128i, n: __m128i) {
    let _ = n;
    show("_mm_cmpestri::<0>", _mm_set1_epi32(_mm_cmpestri::<0>(a, 7, b, 12)));
    show("_mm_cmpestrm::<0x40>", _mm_cmpestrm::<0x40>(a, 9, b, 16));
    show("_mm_cmpistri::<0x18>", _mm_set1_epi32(_mm_cmpistri::<0x18>(a, b)));
    show("_mm_cmpistrm::<0x48>", _mm_cmpistrm::<0x48>(a, b));
    show("_mm_cmpistrc::<0>", _mm_set1_epi32(_mm_cmpistrc::<0>(a, b)+2*_mm_cmpistrz::<0>(a, b)+4*_mm_cmpestrs::<0>(a, 3, b, 16)+8*_mm_cmpestra::<0>(a, 3, b, 16)+16*_mm_cmpistro::<0>(a, b)));
    show("_mm_crc32_u8", _mm_set1_epi32(_mm_crc32_u8(_mm_cvtsi128_si32(a) as u32, 200) as i32));
    show("_mm_crc32_u32", _mm_set1_epi32(_mm_crc32_u32(7, _mm_cvtsi128_si32(b) as u32) as i32));
    show("_mm_crc32_u64", _mm_set1_epi64x(_mm_crc32_u64(9, _mm_cvtsi128_si64(b) as u64) as i64));
    show("_mm_cmpgt_epi64", _mm_cmpgt_epi64(a, b));
}

#[target_feature(enable = "pclmulqdq")]
unsafe fn t_pclmulqdq(a: __m128i, b: __m128i, n: __m128i) {
    let _ = n;
    show("_mm_clmulepi64_si128::<0x10>", _mm_clmulepi64_si128::<0x10>(a, b));
}

#[target_feature(enable = "aes")]
unsafe fn t_aes(a: __m128i, b: __m128i, n: __m128i) {
    let _ = n;
    show("_mm_aesenc_si128", _mm_aesenc_si128(a, b));
    show("_mm_aesenclast_si128", _mm_aesenclast_si128(a, b));
    show("_mm_aesdec_si128", _mm_aesdec_si128(a, b));
    show("_mm_aesdeclast_si128", _mm_aesdeclast_si128(a, b));
    show("_mm_aesimc_si128", _mm_aesimc_si128(a));
    show("_mm_aeskeygenassist_si128::<4>", _mm_aeskeygenassist_si128::<4>(a));
}

#[target_feature(enable = "sha")]
unsafe fn t_sha(a: __m128i, b: __m128i, n: __m128i) {
    let _ = n;
    show("_mm_sha1msg1_epu32", _mm_sha1msg1_epu32(a, b));
    show("_mm_sha1rnds4_epu32::<2>", _mm_sha1rnds4_epu32::<2>(a, b));
    show("_mm_sha256msg1_epu32", _mm_sha256msg1_epu32(a, b));
    show("_mm_sha256msg2_epu32", _mm_sha256msg2_epu32(a, b));
    show("_mm_sha256rnds2_epu32", _mm_sha256rnds2_epu32(a, b, n));
}

#[target_feature(enable = "bmi2")]
unsafe fn t_bmi2(a: __m128i, b: __m128i, n: __m128i) {
    let _ = n;
    show("_pdep_u64", _mm_set1_epi64x(_pdep_u64(_mm_cvtsi128_si64(a) as u64, _mm_cvtsi128_si64(b) as u64) as i64));
    show("_pext_u32", _mm_set1_epi32(_pext_u32(_mm_cvtsi128_si32(a) as u32, _mm_cvtsi128_si32(b) as u32) as i32));
    show("_bzhi_u32", _mm_set1_epi32(_bzhi_u32(_mm_cvtsi128_si32(a) as u32, 11) as i32));
}

#[target_feature(enable = "bmi1")]
unsafe fn t_bmi1(a: __m128i, b: __m128i, n: __m128i) {
    let _ = n;
    show("_bextr_u32", _mm_set1_epi32(_bextr_u32(_mm_cvtsi128_si32(a) as u32, 3, 9) as i32));
    show("_andn_u32", _mm_set1_epi32(_andn_u32(_mm_cvtsi128_si32(a) as u32, _mm_cvtsi128_si32(b) as u32) as i32));
}

#[target_feature(enable = "avx2")]
unsafe fn t_avx2(a: __m256i, b: __m256i, n: __m128i) {
    let _ = n;
    show("_mm256_avg_epu8", _mm256_avg_epu8(a, b));
    show("_mm256_madd_epi16", _mm256_madd_epi16(a, b));
    show("_mm256_maddubs_epi16", _mm256_maddubs_epi16(a, b));
    show("_mm256_mpsadbw_epu8::<3>", _mm256_mpsadbw_epu8::<3>(a, b));
    show("_mm256_mulhi_epu16", _mm256_mulhi_epu16(a, b));
    show("_mm256_packs_epi16", _mm256_packs_epi16(a, b));
    show("_mm256_packus_epi32", _mm256_packus_epi32(a, b));
    show("_mm256_sad_epu8", _mm256_sad_epu8(a, b));
    show("_mm256_sign_epi16", _mm256_sign_epi16(a, b));
    show("_mm256_sll_epi16", _mm256_sll_epi16(a, n));
    show("_mm256_sra_epi32", _mm256_sra_epi32(a, n));
    show("_mm256_sllv_epi32", _mm256_sllv_epi32(a, _mm256_srli_epi32::<27>(b)));
    show("_mm256_srlv_epi64", _mm256_srlv_epi64(a, _mm256_srli_epi64::<58>(b)));
    show("_mm256_srav_epi32", _mm256_srav_epi32(a, _mm256_srli_epi32::<27>(b)));
    show("_mm256_shuffle_epi8", _mm256_shuffle_epi8(a, b));
    show("_mm256_permutevar8x32_epi32", _mm256_permutevar8x32_epi32(a, b));
    show("_mm256_permute2x128_si256::<0x21>", _mm256_permute2x128_si256::<0x21>(a, b));
    show("_mm256_movemask_epi8", _mm256_set1_epi32(_mm256_movemask_epi8(a)));
    show("_mm256_round_ps::<9>", _mm256_castps_si256(_mm256_round_ps::<9>(_mm256_mul_ps(_mm256_cvtepi32_ps(a), _mm256_set1_ps(1e-7)))));
    show("_mm256_cmp_ps::<14>", _mm256_castps_si256(_mm256_cmp_ps::<14>(_mm256_cvtepi32_ps(a), _mm256_cvtepi32_ps(b))));
    show("_mm256_max_pd", _mm256_castpd_si256(_mm256_max_pd(_mm256_castsi256_pd(_mm256_srli_epi64::<2>(a)), _mm256_castsi256_pd(_mm256_srli_epi64::<2>(b)))));
    show("_mm256_cvtps_epi32", _mm256_cvtps_epi32(_mm256_cvtepi32_ps(b)));
    show("_mm256_testnzc_si256", _mm256_set1_epi32(_mm256_testnzc_si256(a, b)+2*_mm256_testz_ps(_mm256_castsi256_ps(a), _mm256_castsi256_ps(b))));
    show("_mm256_permutevar_ps", _mm256_castps_si256(_mm256_permutevar_ps(_mm256_castsi256_ps(a), b)));
    show("_mm256_i32gather_epi32::<4>", _mm256_i32gather_epi32::<4>(TABLE.as_ptr(), _mm256_srli_epi32::<26>(a)));
    show("_mm256_mask_i32gather_epi32::<4>", _mm256_mask_i32gather_epi32::<4>(a, TABLE.as_ptr(), _mm256_srli_epi32::<26>(b), b));
    show("_mm256_cvttpd_epi32", _mm256_castsi128_si256(_mm256_cvttpd_epi32(_mm256_cvtepi32_pd(n))));
}

// Wider vectors than the backend encodes itself.
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn t_avx512(a: __m512i, b: __m512i) {
    show("_mm512_madd_epi16", _mm512_madd_epi16(a, b));
    show("_mm512_permutexvar_epi32", _mm512_permutexvar_epi32(a, b));
    show("_mm512_ternarylogic_epi32", _mm512_ternarylogic_epi32::<0x96>(a, b, a));
    show("_mm512_cmpgt_epi8_mask", _mm512_cmpgt_epi8_mask(a, b));
    show("_mm512_maskz_compress_epi32", _mm512_maskz_compress_epi32(0x5a5a, a));
}

fn main() {
    let s = &mut 0x9E3779B97F4A7C15;
    for _ in 0..4 {
        call!(t_sse2 "sse2" __m128i, s);
        call!(t_ssse3 "ssse3" __m128i, s);
        call!(t_sse41 "sse4.1" __m128i, s);
        call!(t_sse42 "sse4.2" __m128i, s);
        call!(t_pclmulqdq "pclmulqdq" __m128i, s);
        call!(t_aes "aes" __m128i, s);
        call!(t_sha "sha" __m128i, s);
        call!(t_bmi2 "bmi2" __m128i, s);
        call!(t_bmi1 "bmi1" __m128i, s);
        call!(t_avx2 "avx2" __m256i, s);
    }
    if is_x86_feature_detected!("avx512f") && is_x86_feature_detected!("avx512bw") {
        let v: [u64; 16] = std::array::from_fn(|_| random(s));
        unsafe { t_avx512(v.as_ptr().cast::<__m512i>().read_unaligned(), v.as_ptr().add(8).cast::<__m512i>().read_unaligned()) }
    }
    unsafe {
        println!("{}", _rdtsc() != 0);
        let mut x = 0;
        let c = _addcarry_u64(1, u64::MAX, 5, &mut x);
        let mut y = 0;
        println!("{c} {x} {} {y}", _subborrow_u32(1, 3, 3, &mut y));
        _mm_mfence();
        _mm_lfence();
        _mm_sfence();
        let mut buf = [0u8; 20];
        _mm_maskmoveu_si128(_mm_set1_epi8(7), _mm_setr_epi8(-1, 0, -1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -1), buf.as_mut_ptr().add(2).cast());
        println!("{buf:?}");
    }
}
