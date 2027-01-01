//! Splits source code into tokens: on the GPU, many files at once, or with the CPU build of the same
//! code. Nothing uses the tokens yet. `gpurust-lex` checks that they are the same as rustc's.
use crate::cuda::{DevPtr, Gpu, Program, R, SCAN};

static LEXER: Program = Program {
    name: "lexer",
    source: include_str!("../kernels/lexer.cu"),
    headers: &[("lexer.h", include_str!("../kernels/lexer.h")), SCAN],
    kernels: &["l_masks", "l_next", "l_ends", "l_exits", "l_files", "l_roots", "l_places", "l_follow", "l_entries", "l_starts", "l_list", "l_tokens",
        "b_steps", "b_smallest", "b_partners", "b_closing", "k_scan_reduce", "k_scan_totals", "k_scan_apply"],
};

unsafe extern "C" {
    fn cpu_lex(s: *const u8, n: u32, page: *const u16, flags: *const u8, out: *mut Token) -> u32;
    fn cpu_brackets(tokens: *const Token, n: u32, partner: *mut u32, bad: *mut u32);
}

/// Same as in `lexer.h`, which also lists the kinds.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Token { pub start: u32, pub kind: u32, pub suffix: u32 }

/// For every token the other bracket, or `u32::MAX`. `bad` is not 0 for files with brackets that do not match.
#[derive(Debug, PartialEq, Eq)]
pub struct Brackets { pub partner: Vec<u32>, pub bad: Vec<u32> }

const END_BYTE: u8 = 0xFF;
pub const END: u32 = 255;

/// Unicode properties of characters, as pages of 256. Equal pages are stored once.
pub struct Tables { page: Vec<u16>, flags: Vec<u8> }

impl Tables {
    pub fn new() -> Tables {
        use rustc_unicode::unicode_properties::UnicodeEmoji;
        let (mut page, mut flags) = (vec![], vec![]);
        let mut known = std::collections::HashMap::new();
        for p in 0..0x1100u32 {
            let one: Vec<u8> = (0..256).map(|i| char::from_u32(p << 8 | i).map_or(0, |c| {
                rustc_lexer::is_id_start(c) as u8 | (rustc_lexer::is_id_continue(c) as u8) << 1 | (!c.is_ascii() && c.is_emoji_char()) as u8 * 4
            })).collect();
            page.push(*known.entry(one).or_insert_with_key(|one| { flags.extend(one); (flags.len() / 256 - 1) as u16 }));
        }
        Tables { page, flags }
    }
}

/// Files one after the other, each with an end, and where they start.
pub struct Text { bytes: Vec<u8>, starts: Vec<u32> }

impl Text {
    /// The text must be valid UTF-8, without a shebang or frontmatter.
    pub fn new(files: &[&str]) -> Text {
        let mut t = Text { bytes: vec![], starts: vec![] };
        for f in files {
            t.starts.push(t.bytes.len() as u32);
            t.bytes.extend(f.as_bytes());
            t.bytes.push(END_BYTE);
        }
        assert!(t.bytes.len() < 1 << 31, "too much source code at once");
        t
    }
}

/// The tokens of all files, with one of the kind `END` after each file.
pub fn lex_cpu(text: &Text, tables: &Tables) -> Vec<Token> {
    let mut out = Vec::with_capacity(text.bytes.len());
    unsafe {
        let n = cpu_lex(text.bytes.as_ptr(), text.bytes.len() as u32, tables.page.as_ptr(), tables.flags.as_ptr(), out.as_mut_ptr());
        out.set_len(n as usize);
    }
    out
}

pub fn brackets_cpu(tokens: &[Token], files: usize) -> Brackets {
    let mut b = Brackets { partner: vec![0; tokens.len()], bad: vec![0; files] };
    unsafe { cpu_brackets(tokens.as_ptr(), tokens.len() as u32, b.partner.as_mut_ptr(), b.bad.as_mut_ptr()) }
    b
}

pub struct GpuLexer { gpu: Gpu, tables: Tables }

impl GpuLexer {
    pub fn new(tables: Tables) -> R<GpuLexer> { Ok(GpuLexer { gpu: Gpu::new(&LEXER)?, tables }) }

    /// Same as `lex_cpu` and `brackets_cpu`.
    pub fn lex(&self, text: &Text) -> R<(Vec<Token>, Brackets)> {
        let g = &self.gpu;
        g.start()?;
        let n = text.bytes.len();
        if n == 0 { return Ok((vec![], Brackets { partner: vec![], bad: vec![] })) }
        let (len, files) = (n as u64, text.starts.len() as u64);
        let put = |bytes: &[u8]| -> R<DevPtr> { let p = g.alloc(bytes.len())?; g.upload(p, bytes)?; Ok(p) };
        let (s, flags) = (g.alloc(n.next_multiple_of(64))?, put(&self.tables.flags)?);
        g.upload(s, &text.bytes)?;
        let (page, starts) = (g.alloc(2 * self.tables.page.len())?, g.alloc(4 * text.starts.len())?);
        g.upload(page, &self.tables.page)?;
        g.upload(starts, &text.starts)?;
        let sum = g.alloc(4)?;

        let (next, exit, at) = (g.alloc(4 * n)?, g.alloc(4 * n)?, g.zeros(n + 1)?);
        let groups = n.div_ceil(64);
        let all = 6 * groups;
        let (mask, has, skip) = (g.alloc(8 * all)?, g.zeros(all + 1)?, g.alloc(4 * all)?);
        g.run("l_masks", groups, &[s, len, groups as u64, mask, has])?;
        g.scan(has, all + 1, sum)?;
        let found = g.download::<u32>(sum, 1)?[0] as u64;
        let list = g.alloc(4 * found as usize)?;
        g.run("l_list", all, &[has, all as u64, list])?;
        g.run("l_next", all, &[has, list, all as u64, found, skip])?;

        g.run("l_ends", n, &[s, len, page, flags, next, mask, skip, groups as u64])?;
        g.run("l_exits", n, &[next, len, exit, at])?;
        g.run("l_files", text.starts.len(), &[starts, files, at])?;
        g.scan(at, n + 1, sum)?;
        let places = g.download::<u32>(sum, 1)?[0] as usize;
        let (place, mut to, mut further, real) = (g.alloc(4 * places)?, g.alloc(4 * places)?, g.alloc(4 * places)?, g.zeros(places)?);
        g.run("l_places", n + 1, &[at, exit, len, place, to])?;
        g.run("l_roots", text.starts.len(), &[starts, files, at, real])?;
        // No file has more blocks between its start and its end.
        let longest = text.starts.windows(2).map(|w| w[1] - w[0]).chain([n as u32 - text.starts.last().unwrap()]).max().unwrap();
        for _ in 0..(longest / 256 + 2).ilog2() + 1 {
            g.run("l_follow", places, &[to, places as u64, real, further])?;
            (to, further) = (further, to);
        }
        let start = g.zeros(n + 1)?;
        g.run("l_entries", places, &[place, real, places as u64, len, start])?;
        g.run("l_starts", n, &[next, len, start])?;
        g.scan(start, n + 1, sum)?;
        let tokens = g.download::<u32>(sum, 1)?[0] as usize;
        let (list, out) = (g.alloc(4 * tokens)?, g.alloc(size_of::<Token>() * tokens)?);
        g.run("l_list", n, &[start, len, list])?;
        g.run("l_tokens", tokens, &[s, page, flags, list, tokens as u64, out, mask, skip, groups as u64])?;

        // Brackets
        let (depth, file) = (g.alloc(4 * (tokens + 1))?, g.alloc(4 * (tokens + 1))?);
        let (partner, bad) = (g.alloc(4 * tokens)?, g.zeros(text.starts.len())?);
        g.fill(partner, u32::MAX, tokens)?;
        g.run("b_steps", tokens, &[out, tokens as u64, depth, file])?;
        g.scan(depth, tokens + 1, sum)?;
        g.scan(file, tokens + 1, sum)?;
        // Where each level starts in the tree. The first is the depths themselves.
        let (mut level, mut size) = (vec![0u32, tokens as u32], tokens as u32);
        while size > 16 { size = size.div_ceil(16); level.push(level.last().unwrap() + size) }
        let tree = g.alloc(4 * *level.last().unwrap() as usize)?;
        for w in level.windows(3) {
            let below = if w[0] == 0 { depth + 4 } else { tree + 4 * w[0] as u64 };
            g.run("b_smallest", (w[2] - w[1]) as usize, &[below, (w[1] - w[0]) as u64, tree + 4 * w[1] as u64])?;
        }
        let levels = g.alloc(4 * level.len())?;
        g.upload(levels, &level)?;
        g.run("b_partners", tokens, &[out, depth, file, tokens as u64, levels, tree, level.len() as u64 - 1, partner, bad])?;
        g.run("b_closing", tokens, &[out, file, partner, tokens as u64, bad])?;
        Ok((g.download(out, tokens)?, Brackets { partner: g.download(partner, tokens)?, bad: g.download(bad, text.starts.len())? }))
    }
}

/// How rustc's own lexer describes the same token.
fn rustc_kind(t: &rustc_lexer::Token, text: &str) -> (u32, u32) {
    use rustc_lexer::{DocStyle, LiteralKind as L, TokenKind as T};
    let doc = |d: Option<DocStyle>| match d { None => 0, Some(DocStyle::Outer) => 1 << 8, Some(DocStyle::Inner) => 2 << 8 };
    let done = |x: bool| (x as u32) << 10;
    let raw = |n: Option<u8>| n.map_or(0, |n| 1 << 10 | (n as u32) << 16);
    (match t.kind {
        T::LineComment { doc_style } => doc(doc_style),
        T::BlockComment { doc_style, terminated } => 1 | doc(doc_style) | done(terminated),
        T::Whitespace => 2,
        T::Ident => 3,
        T::InvalidIdent => 4,
        T::RawIdent => 5,
        T::ForcedKeywordIdent => 6,
        T::UnknownPrefix => 7,
        T::UnknownPrefixLifetime => 8,
        T::RawLifetime => 9,
        T::GuardedStrPrefix => 10,
        T::Lifetime { starts_with_number } => 11 | done(starts_with_number),
        T::Unknown => 12,
        T::Literal { kind, suffix_start } => return (match kind {
            L::Int { base, empty_int } => 13 | (base as u32) << 16 | done(empty_int),
            L::Float { base, empty_exponent } => 14 | (base as u32) << 16 | done(empty_exponent),
            L::Char { terminated } => 15 | done(terminated),
            L::Byte { terminated } => 16 | done(terminated),
            L::Str { terminated } => 17 | done(terminated),
            L::ByteStr { terminated } => 18 | done(terminated),
            L::CStr { terminated } => 19 | done(terminated),
            L::RawStr { n_hashes } => 20 | raw(n_hashes),
            L::RawByteStr { n_hashes } => 21 | raw(n_hashes),
            L::RawCStr { n_hashes } => 22 | raw(n_hashes),
        }, suffix_start),
        T::Frontmatter { .. } | T::Eof => u32::MAX,
        // The others are one symbol.
        _ => text.as_bytes()[0] as u32,
    }, 0)
}

/// The tokens of `lex_cpu` from rustc's own lexer
pub fn lex_rustc(files: &[&str]) -> Vec<Token> {
    let (mut out, mut at) = (vec![], 0u32);
    for f in files {
        let mut here = 0usize;
        for t in rustc_lexer::tokenize(f, rustc_lexer::FrontmatterAllowed::No) {
            let (kind, suffix) = rustc_kind(&t, &f[here..]);
            out.push(Token { start: at + here as u32, kind, suffix });
            here += t.len as usize;
        }
        at += f.len() as u32;
        out.push(Token { start: at, kind: END, suffix: 0 });
        at += 1;
    }
    out
}
