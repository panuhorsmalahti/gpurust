//! Splits source code into tokens and parses it: on the GPU, many files at once, or with the CPU build of the same
//! code. Nothing uses the results yet. `gpurust-lex` checks that they are the same as rustc's.
use crate::cuda::{DevPtr, Gpu, Program, R, SCAN};

static LEXER: Program = Program {
    name: "lexer",
    source: include_str!("../kernels/lexer.cu"),
    headers: &[("lexer.h", include_str!("../kernels/lexer.h")), ("items.h", include_str!("../kernels/items.h")), ("syntax.h", include_str!("../kernels/syntax.h")), ("chain.h", include_str!("../kernels/chain.h")), SCAN],
    kernels: &["l_masks", "l_next", "l_ends", "l_exits", "l_files", "l_roots", "l_places", "l_follow", "l_entries", "l_starts", "l_list", "l_tokens",
        "b_steps", "b_smallest", "b_partners", "b_closing",
        "i_keep", "i_words", "i_next", "i_real", "i_items", "p_items", "p_parse", "p_parse_deep", "k_scan_reduce", "k_scan_totals", "k_scan_apply"],
};

unsafe extern "C" {
    fn cpu_lex(s: *const u8, n: u32, page: *const u16, flags: *const u8, out: *mut Token) -> u32;
    fn cpu_brackets(tokens: *const Token, n: u32, partner: *mut u32, bad: *mut u32);
    fn cpu_words(s: *const u8, tokens: *const Token, partner: *const u32, n: u32, words: *mut Word) -> u32;
    fn cpu_syntax(s: *const u8, words: *const Word, n: u32, items: *const Item, item_count: u32, nodes: *mut Node, room: u32, bad: *mut u32, group_nodes: *mut u32, groups: *mut u32) -> u32;
    fn cpu_items(words: *const Word, n: u32, items: *mut Item) -> u32;
}

/// Same as in `lexer.h`, which also lists the kinds.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Token { pub start: u32, pub kind: u32, pub suffix: u32 }

/// For every token the other bracket, or `u32::MAX`. `bad` is not 0 for files with brackets that do not match.
#[derive(Debug, PartialEq, Eq)]
pub struct Brackets { pub partner: Vec<u32>, pub bad: Vec<u32> }

/// The next two are the same as in `items.h`.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Word { pub start: u32, pub end: u32, pub code: u32, pub partner: u32, pub mark: u32 }
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Item { pub kind: u32, pub start: u32, pub last: u32, pub name: u32, pub body: u32 }

/// Same as in `syntax.h`, which also lists the kinds.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Node { pub kind: u32, pub start: u32, pub end: u32, pub first: u32 }

/// What is inside of items, level by level. `groups` has the first node of every item, and then of all brackets. `bad` is not 0 for words where something starts that is left to rustc.
#[derive(Debug, PartialEq, Eq)]
pub struct Syntax { pub nodes: Vec<Node>, pub groups: Vec<u32>, pub bad: Vec<u32> }

#[derive(Debug, PartialEq, Eq)]
pub struct Parsed { pub tokens: Vec<Token>, pub brackets: Brackets, pub words: Vec<Word>, pub items: Vec<Item>, pub syntax: Syntax }

pub const END_BYTE: u8 = 0xFF;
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
pub struct Text { pub bytes: Vec<u8>, pub starts: Vec<u32> }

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

pub fn items_cpu(text: &Text, tokens: &[Token], brackets: &Brackets) -> (Vec<Word>, Vec<Item>) {
    let mut words = Vec::with_capacity(tokens.len());
    unsafe {
        let n = cpu_words(text.bytes.as_ptr(), tokens.as_ptr(), brackets.partner.as_ptr(), tokens.len() as u32, words.as_mut_ptr());
        words.set_len(n as usize);
        let items = items_of(&words);
        (words, items)
    }
}

pub fn items_of(words: &[Word]) -> Vec<Item> {
    let mut items = Vec::with_capacity(words.len());
    unsafe {
        let n = cpu_items(words.as_ptr(), words.len() as u32, items.as_mut_ptr());
        items.set_len(n as usize);
    }
    items
}

pub fn syntax_cpu(text: &Text, words: &[Word], items: &[Item]) -> Syntax {
    let room = 8 * words.len() + 16;
    let (mut nodes, mut bad) = (Vec::with_capacity(room), vec![0; words.len()]);
    // Every pair of brackets is in at most one group, and in parts of at least 64 words.
    let (mut groups, mut count) = (Vec::with_capacity(2 * words.len() + items.len()), 0);
    unsafe {
        let n = cpu_syntax(text.bytes.as_ptr(), words.as_ptr(), words.len() as u32, items.as_ptr(), items.len() as u32, nodes.as_mut_ptr(), room as u32, bad.as_mut_ptr(),
            groups.as_mut_ptr(), &mut count);
        assert!(n != u32::MAX, "more syntax than expected");
        nodes.set_len(n as usize);
        groups.set_len(count as usize);
    }
    Syntax { nodes, groups, bad }
}

pub struct GpuLexer { gpu: Gpu, tables: Tables }

impl GpuLexer {
    pub fn new(tables: Tables) -> R<GpuLexer> { Ok(GpuLexer { gpu: Gpu::new(&LEXER)?, tables }) }

    /// The items of an expanded program and what is inside of them, like `items_of` and `syntax_cpu`
    pub fn parse_words(&self, text: &Text, words: &[Word]) -> R<(Vec<Item>, Syntax)> {
        let g = &self.gpu;
        g.start()?;
        let n = words.len();
        let (s, word, next, starts) = (g.alloc(text.bytes.len().max(1))?, g.alloc(size_of_val(words).max(1))?, g.alloc(4 * n.max(1))?, g.zeros(1)?);
        g.upload(s, &text.bytes)?;
        g.upload(word, words)?;
        g.run("i_next", n, &[word, n as u64, next])?;
        let (list, items) = chain(g, next, n, starts, 1, n, |start| g.run("i_real", n, &[word, n as u64, start]))?;
        let item = g.alloc(size_of::<Item>() * items.max(1))?;
        g.run("i_items", items, &[word, n as u64, list, items as u64, item])?;
        let syntax = parse_items(g, s, word, n, item, items)?;
        Ok((g.download(item, items)?, syntax))
    }

    /// Same as the functions for the CPU.
    pub fn parse(&self, text: &Text) -> R<Parsed> {
        let g = &self.gpu;
        g.start()?;
        let n = text.bytes.len();
        if n == 0 { return Ok(Parsed { tokens: vec![], brackets: Brackets { partner: vec![], bad: vec![] }, words: vec![], items: vec![], syntax: Syntax { nodes: vec![], groups: vec![], bad: vec![] } }) }
        let len = n as u64;
        let put = |bytes: &[u8]| -> R<DevPtr> { let p = g.alloc(bytes.len())?; g.upload(p, bytes)?; Ok(p) };
        let (s, flags) = (g.alloc(n.next_multiple_of(64))?, put(&self.tables.flags)?);
        g.upload(s, &text.bytes)?;
        let (page, starts) = (g.alloc(2 * self.tables.page.len())?, g.alloc(4 * text.starts.len())?);
        g.upload(page, &self.tables.page)?;
        g.upload(starts, &text.starts)?;
        let sum = g.alloc(4)?;

        let next = g.alloc(4 * n)?;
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
        // No file has more blocks between its start and its end.
        let longest = text.starts.windows(2).map(|w| w[1] - w[0]).chain([n as u32 - text.starts.last().unwrap()]).max().unwrap() as usize;
        let (list, tokens) = chain(g, next, n, starts, text.starts.len(), longest, |_| Ok(()))?;
        let out = g.alloc(size_of::<Token>() * tokens)?;
        g.run("l_tokens", tokens, &[s, page, flags, list, tokens as u64, out, mask, skip, groups as u64])?;

        // Brackets
        let (depth, file) = (g.zeros(tokens + 1)?, g.zeros(tokens + 1)?);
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

        // Items
        let keep = g.zeros(tokens + 1)?;
        g.run("i_keep", tokens, &[out, tokens as u64, keep])?;
        g.scan(keep, tokens + 1, sum)?;
        let words = g.download::<u32>(sum, 1)?[0] as usize;
        let (word, first) = (g.alloc(size_of::<Word>() * words)?, g.zeros(text.starts.len() + 1)?);
        g.run("i_words", tokens, &[s, out, partner, keep, file, tokens as u64, word, first])?;
        let next = g.alloc(4 * words)?;
        g.run("i_next", words, &[word, words as u64, next])?;
        let (list, items) = chain(g, next, words, first, text.starts.len(), longest.min(words), |start| g.run("i_real", words, &[word, words as u64, start]))?;
        let item = g.alloc(size_of::<Item>() * items)?;
        g.run("i_items", items, &[word, words as u64, list, items as u64, item])?;

        let syntax = parse_items(g, s, word, words, item, items)?;
        Ok(Parsed {
            tokens: g.download(out, tokens)?,
            brackets: Brackets { partner: g.download(partner, tokens)?, bad: g.download(bad, text.starts.len())? },
            words: g.download(word, words)?,
            items: g.download(item, items)?,
            syntax,
        })
    }
}

/// What is inside of items, one level of brackets after the other
pub(crate) fn parse_items(g: &Gpu, s: DevPtr, word: DevPtr, words: usize, item: DevPtr, items: usize) -> R<Syntax> {
    let bad_syntax = g.zeros(words)?;
    let (mut group, mut count) = (g.alloc(16 * items)?, items);
    g.run("p_items", items, &[item, items as u64, group])?;
    let (mut levels, mut node_base, mut group_base) = (vec![], 0, 0);
    while count > 0 {
        let (node_at, group_at, deep, sums) = (g.zeros(count + 1)?, g.zeros(count + 1)?, g.zeros(count + 1)?, g.alloc(8)?);
        let level = [s, word, words as u64, group, count as u64, node_at, group_at, bad_syntax, deep];
        let parse = |kernel, rest: [u64; 4]| g.run(kernel, count, &[&level[..], &rest].concat());
        parse("p_parse", [0; 4])?;
        let any_deep = g.download::<u32>(deep + 4 * count as u64, 1)?[0] != 0;
        if any_deep { parse("p_parse_deep", [0; 4])? }
        g.scan(node_at, count + 1, sums)?;
        g.scan(group_at, count + 1, sums + 4)?;
        let found = g.download::<u32>(sums, 2)?;
        let (nodes, inside) = (found[0] as usize, found[1] as usize);
        let (node, later) = (g.alloc(size_of::<Node>() * nodes)?, g.alloc(16 * inside)?);
        let write = [node, later, node_base, group_base + count as u64];
        parse("p_parse", write)?;
        if any_deep { parse("p_parse_deep", write)? }
        levels.push((node, nodes, node_at, count, node_base as u32));
        node_base += nodes as u64;
        group_base += count as u64;
        (group, count) = (later, inside);
    }
    let mut syntax = Syntax { nodes: Vec::with_capacity(node_base as usize), groups: Vec::with_capacity(group_base as usize), bad: g.download(bad_syntax, words)? };
    for (node, nodes, node_at, count, base) in levels {
        syntax.nodes.extend(g.download::<Node>(node, nodes)?);
        syntax.groups.extend(g.download::<u32>(node_at, count)?.iter().map(|at| at + base));
    }
    Ok(syntax)
}

/// Every one of `n` places has a later one in `next`, up to `n`. Gives the places on the ways from `starts`,
/// except for those that `only` removes.
pub(crate) fn chain(g: &Gpu, next: DevPtr, n: usize, starts: DevPtr, files: usize, longest: usize, only: impl FnOnce(DevPtr) -> R<()>) -> R<(DevPtr, usize)> {
    let len = n as u64;
    let (exit, at, sum) = (g.alloc(4 * n)?, g.zeros(n + 1)?, g.alloc(4)?);
    g.run("l_exits", n, &[next, len, exit, at])?;
    g.run("l_files", files, &[starts, files as u64, at])?;
    g.scan(at, n + 1, sum)?;
    let places = g.download::<u32>(sum, 1)?[0] as usize;
    let (place, mut to, mut further, real) = (g.alloc(4 * places)?, g.alloc(4 * places)?, g.alloc(4 * places)?, g.zeros(places)?);
    g.run("l_places", n + 1, &[at, exit, len, place, to])?;
    g.run("l_roots", files, &[starts, files as u64, at, real])?;
    for _ in 0..(longest / 256 + 2).ilog2() + 1 {
        g.run("l_follow", places, &[to, places as u64, real, further])?;
        (to, further) = (further, to);
    }
    let start = g.zeros(n + 1)?;
    g.run("l_entries", places, &[place, real, places as u64, len, start])?;
    g.run("l_starts", n, &[next, len, start])?;
    only(start)?;
    g.scan(start, n + 1, sum)?;
    let found = g.download::<u32>(sum, 1)?[0] as usize;
    let list = g.alloc(4 * found)?;
    g.run("l_list", n, &[start, len, list])?;
    Ok((list, found))
}
