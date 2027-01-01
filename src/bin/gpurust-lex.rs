//! `gpurust-lex [--cpu] [--items] [--all-known] [--random <files>] <files and folders>`: splits all Rust files into tokens,
//! compares them with those of rustc's lexer, matches brackets, and prints how long both took. Random files consist of
//! pieces that are hard to tell apart. With `--items`, it also compares the items, and the
//! syntax inside of them, with those of rustc's parser. With `--all-known`, it fails if rustc accepts a file with items that are unknown here,
//! or more than a few files with other syntax that is.
#![feature(rustc_private)]
// The library and this program must share one copy of the compiler.
extern crate rustc_driver;
use rustc_codegen_gpu::{lexer::*, lexer_check::*};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn find(p: &Path, list: &mut Vec<PathBuf>) {
    if p.is_dir() {
        let mut inside: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
        inside.sort();
        inside.iter().for_each(|p| find(p, list));
    } else if p.extension().is_some_and(|e| e == "rs") {
        list.push(p.into());
    }
}

const PIECES: &[&str] = &[
    "/", "/", "*", "*", "/*", "*/", "//", "///", "////", "//!", "/**", "/***", "/*!", "/**/", "!", "\n", "\n", "\n", " ", "  ", "\t", "\r\n", "\r", "\u{b}",
    "\"", "\"", "\"", "\\", "\\\\", "\\\"", "'", "'", "'", "\\'", "#", "#", "##", "###", "r", "r#", "r#\"", "\"#", "\"##", "r##\"", "r\"", "b", "b'", "b\"", "br#\"", "br", "c", "c\"", "cr#\"",
    "cr\"", "r###\"", "\"###", "br###\"", "r#####\"", "\"#####", "k#", "k", "x", "abc", "_", "a1", "'a", "'a'", "'static ", "'r#a", "'1", "'ab'", "e", "E", "0", "1", "0x", "0b", "0o", "0b12", "0xfe", "1.", "1.0", "1e", "1e+", "1E-5", ".", "..", "1_000u32", "1._",
    "-", "---", "+", "=", "<", ">", "&", "|", "^", "%", "~", "?", ":", ";", ",", "@", "$", "(", ")", "[", "]", "{", "}", "\0", "\u{1}", "\u{8}", "\u{e}", "\u{1f}", "`",
    "ä", "é'", "'é'", "ß1", "文字", "\u{301}", "😀", "x😀", "'😀", "'😀'", "1😀", "❤", "©", "\u{a0}", "\u{85}", "\u{200e}", "\u{2028}", "\u{2029}", "\u{200f}", "\u{feff}", "𝒳", "·", "ª", "\u{10ffff}", "\u{1f1e6}", "\u{200d}",
];

/// Parts of items, some of them wrong in most places
const ITEMS: &[&str] = &[
    "fn f() {}", "fn g<const N: usize = { 1 }>() -> A<{ N }> where B: C<D = E> { let x = 1 < 2; }", "fn h();", "fn k<F: Fn(u8) -> A<{ 1 }>>(f: F) -> u8 {}", "impl<F: Fn() -> A<{ 1 }>> B for F {", "pub ", "pub(crate) ", "pub(in a::b) ", "const ", "async ",
    "unsafe ", "extern ", "\"C\" ", "safe ", "default ", "final ", "static X: u8 = 1;", "static mut Y: [u8; { 2 }] = [1; 2];", "const _: () = { fn f() {} };", "const Z: bool = 1 > 2;",
    "const { }", "struct S;", "struct S(u8);", "struct S<F: Fn() -> u8, const N: usize = { 1 }>(F);", "struct S<T = { 1 }> where T: U { a: u8 }", "union U { a: u8 }", "union!{}", "union::a!();", "enum E { A, B(u8), C {} }", "trait T { fn f(); type A; const B: u8 = 1; }",
    "auto trait T {}", "trait T = A + B;", "trait T: A<{ 1 }> {", "impl T {", "impl<T> A<{ 1 }> for B<T> where C: D {", "impl(crate) trait T {", "impl !A for B {}", "mod m {", "mod m;", "extern \"C\" {", "extern {",
    "extern crate a;", "extern crate a as b;", "use a::{b, c::*};", "use a;", "type A = B;", "type A<T>: C where D: E = F;", "macro m($a:tt) { $a }", "macro m { () => {} }", "macro_rules! m { () => {} }", "macro_rules! m(() => {});",
    "m! { a }", "m!(a);", "m![a];", "::a::b::c! {}", "crate::m!();", "#[a]", "#[a(b = \"}\")]", "#![a]", "/// a\n", "//! a\n", "// a\n", "/** a */", "}", "}", "}", "}", "}", "{", "(", ")", "[", "]", ";", "<", ">", "->", "=>", "::", "=", "!", "r#fn ", "a ", "self ",
];

/// What random code consists of: E is an expression, B a block, T a type, P a pattern, G a generic argument, S a statement, and N a name.
const RULES: &[(char, &[&str])] = &[
    ('E', &["N", "N", "1", "2.5", "\"s\"", "true", "E + E", "E * E - E", "E == E", "E < E", "E && E || E", "E as T", "E = E", "E += E", "E >>= E", "E | E", "E ^ E & E", "E << E", "-E", "!E", "*E", "&E", "&mut E", "&&E", "&raw const E",
        "(E)", "(E, E)", "(E,)", "()", "[E, E]", "[E; E]", "E(E, E)", "N(E)", "E[E]", "E.N", "E.0", "E.0.1", "E.N(E)", "E.N::<G>()", "E?", "E.await", "E..E", "E..", "..E", "..=E", "E..=E", "..", "N { N: E, N }", "N { ..E }", "N::N",
        "N::<G>::N", "<T as N>::N(E)", "|P| E", "|P: T, P| -> T B", "move || E", "|| E", "async move B", "async B", "if E B", "if E B else B", "if let P = E B else if E B else B", "if let P = E && E B", "while E B", "while let P = E B", "for P in E B",
        "'a: loop B", "'a: B", "loop B", "match E { P => E, P if E => B P | P => E }", "B", "unsafe B", "const B", "return E", "return", "break", "break 'a E", "continue 'a", "N!(E)", "N![E]", "#[a] E", "_"]),
    ('B', &["{}", "{ E }", "{ S E }", "{ S S }", "{ S }"]),
    ('S', &["let P = E;", "let P: T = E;", "let P;", "let P = E else B;", "E;", "E;", "if E B", "match E {}", "B", "N! { E }", "N!(E);", "fn N(P: T) -> T B", "use a::{b, c as d, e::*};", ";", "#[a] E;", "#[a] let P = E;", "const N: T = E;", "struct N<N: N>(T);",
        "impl<N> N for T where T: N + 'a { fn N(&self, N: T) B }", "while E B", "B.N();", "unsafe B"]),
    ('T', &["N", "N", "N<G>", "N<G, G>", "&T", "&'a mut T", "*const T", "[T]", "[T; E]", "(T, T)", "(T)", "(T,)", "()", "!", "_", "fn(T, N: T) -> T", "unsafe extern \"C\" fn(T, ...)", "for<'a> fn(&'a T)", "impl N<G> + 'a", "dyn N + N", "dyn Fn(T) -> T", "<T as N<G>>::N", "N::N", "N!(T)"]),
    ('G', &["T", "T", "'a", "1", "-1", "{ E }", "N = T", "N: N + N", "N<G> = T", "true"]),
    ('P', &["N", "N", "_", "mut N", "ref mut N", "N @ P", "(P, P)", "(P)", "(..)", "(P, ..)", "[P, .., P]", "&P", "&mut P", "1", "-1", "1..=2", "1..", "..=N::N", "'a'..='z'", "N(P, P)", "N::N", "N { N, N: P, .. }", "N { ref N, mut N }", "(P | P)", "\"s\"", "N!()"]),
    ('N', &["a", "b", "Foo", "r#fn", "union", "x1", "raw", "auto", "default"]),
];

fn generate(out: &mut String, rule: &str, depth: usize, next: &mut dyn FnMut(usize) -> usize) {
    for c in rule.chars() {
        let Some((_, all)) = RULES.iter().find(|r| r.0 == c) else { out.push(c); continue };
        // The first ones are the simplest.
        let n = if depth == 0 { 1 } else { all.len() };
        generate(out, all[next(n)], depth.saturating_sub(1), next);
    }
}

fn random(count: usize) -> Vec<(PathBuf, String)> {
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let mut next = |n: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 20) as usize % n };
    (0..count).map(|i| {
        let mut s = String::new();
        if i % 3 == 1 && i % 2 == 0 {
            s += "fn f() {\n";
            for _ in 0..1 + next(3) { let depth = 1 + next(5); generate(&mut s, "S\n", depth, &mut next) }
            s += "}";
            // Sometimes with a mistake
            if next(4) == 0 {
                let chars: Vec<char> = s.chars().collect();
                let (from, n) = (next(chars.len()), 1 + next(4));
                s = chars[..from].iter().chain(chars[(from + n).min(chars.len())..].iter()).collect();
            }
            return (format!("random file {i}").into(), s);
        }
        if i % 3 == 0 {
            for _ in 0..next(40) { s += ITEMS[next(ITEMS.len())]; if next(3) == 0 { s.push(' ') } }
            return (format!("random file {i}").into(), s);
        }
        // Most files use only some of the pieces, which makes rare combinations likely.
        let some: Vec<&str> = (0..3 + next(20)).map(|_| PIECES[next(PIECES.len())]).collect();
        for _ in 0..next(if i % 50 == 0 { 3000 } else { 60 }) {
            let piece = if i % 4 == 0 { PIECES[next(PIECES.len())] } else { some[next(some.len())] };
            // Sometimes many of them, to cross the blocks that the GPU works on.
            for _ in 0..if next(40) == 0 { next(400) } else { 1 } { s.push_str(piece) }
        }
        // rustc has a limit of 255.
        if i % 1000 == 0 { let n = "#".repeat(250 + next(10)); s = format!("r{n}\"{s}\"{n}x{s}") }
        (format!("random file {i}").into(), s)
    }).collect()
}

fn main() {
    let (mut list, mut cpu, mut outline, mut all_known, mut made) = (vec![], false, false, false, vec![]);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match &a[..] {
            "--cpu" => cpu = true,
            "--items" => outline = true,
            "--all-known" => all_known = true,
            "--random" => made = random(args.next().and_then(|n| n.parse().ok()).expect("number of files")),
            _ => find(Path::new(&a), &mut list),
        }
    }
    // rustc refuses other files before it gets to tokens.
    let mut files: Vec<(PathBuf, String)> = list.into_iter().filter_map(|p| { let s = std::fs::read_to_string(&p).ok()?; Some((p, s)) }).collect();
    files.extend(made);
    // rustc does that before it parses a file.
    if outline { for f in &mut files { f.1 = f.1.trim_start_matches('\u{feff}').replace("\r\n", "\n") } }
    let tables = Tables::new();
    let fail = |e| -> ! { eprintln!("gpurust-lex: {e}"); std::process::exit(1) };
    let gpu = (!cpu).then(|| GpuLexer::new(Tables::new()).unwrap_or_else(|e| fail(e)));
    let (mut bytes, mut tokens, mut bad, mut unmatched, mut items, mut compared, mut unknown) = (0, 0, 0, 0, 0, 0, 0);
    let (mut left_count, mut nodes, mut accepted) = (0, 0, 0);
    let show = std::env::var_os("SHOW_UNKNOWN").is_some();
    let mut times = [0.0; 4];
    fn timed<T>(sum: &mut f64, f: impl FnOnce() -> T) -> T { let t = Instant::now(); let r = f(); *sum += t.elapsed().as_secs_f64(); r }
    let mut rest = &files[..];
    while !rest.is_empty() {
        // As much as surely fits into the memory of the GPU
        let (mut n, mut size) = (0, 0);
        while n < rest.len() && (n == 0 || size + rest[n].1.len() < 32 << 20) { size += rest[n].1.len() + 1; n += 1 }
        let (now, later) = rest.split_at(n);
        rest = later;
        let texts: Vec<&str> = now.iter().map(|f| &f.1[..]).collect();
        let right = timed(&mut times[0], || lex_rustc(&texts));
        let cpu = timed(&mut times[1], || {
            let text = Text::new(&texts);
            let tokens = lex_cpu(&text, &tables);
            let brackets = brackets_cpu(&tokens, texts.len());
            let (words, items) = items_cpu(&text, &tokens, &brackets);
            Parsed { tokens, brackets, words, items, syntax: Syntax { nodes: vec![], groups: vec![], bad: vec![] } }
        });
        let syntax = timed(&mut times[3], || syntax_cpu(&Text::new(&texts), &cpu.words, &cpu.items));
        if cpu.tokens != right {
            bad += 1;
            let i = (0..).find(|i| cpu.tokens.get(*i) != right.get(*i)).unwrap();
            let file = right[..i.min(right.len())].iter().filter(|t| t.kind == END).count();
            let start = right[..i.min(right.len())].iter().rev().find(|t| t.kind == END).map_or(0, |t| t.start + 1);
            println!("different token in {}: {:x?} instead of {:x?}, at {}", now.get(file).map_or("?".into(), |f| f.0.display().to_string()), cpu.tokens.get(i), right.get(i),
                right.get(i).map_or(0, |t| t.start - start));
        }
        if let Some(g) = &gpu {
            g.parse(&Text::new(&texts[..1])).ok();
            let gpu = timed(&mut times[2], || g.parse(&Text::new(&texts))).unwrap_or_else(|e| fail(e));
            for (what, same) in [("tokens", gpu.tokens == cpu.tokens), ("brackets", gpu.brackets == cpu.brackets), ("words", gpu.words == cpu.words), ("items", gpu.items == cpu.items), ("syntax", gpu.syntax == syntax)] {
                if !same { bad += 1; println!("different {what} on the GPU") }
            }
        }
        if outline {
            // rustc's parser is recursive.
            let parts: Vec<&[&str]> = texts.chunks(texts.len().div_ceil(8)).collect();
            let theirs: Vec<Option<(Outline, Option<Tree>)>> = std::thread::scope(|s| {
                let all: Vec<_> = parts.iter().map(|p| std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, || items_rustc(p)).unwrap()).collect();
                all.into_iter().flat_map(|t| t.join().unwrap()).collect()
            });
            let text = Text::new(&texts);
            let mut next = cpu.items.iter().peekable();
            let file_of = |byte: u32| text.starts.partition_point(|s| *s <= byte) - 1;
            let (mut trees, mut left) = (vec![Tree::new(); texts.len()], vec![None; texts.len()]);
            // Without the lists of what is in brackets
            for n in syntax.nodes.iter().filter(|n| n.kind != 100) {
                let (words, last) = (&cpu.words, n.end as usize);
                // x.0 of x.0.1
                let half = n.kind == 23 && words[last - 1].code == '.' as u32;
                let end = if half { words[last].start + text.bytes[words[last].start as usize..].iter().position(|b| *b == b'.').unwrap() as u32 } else { words[last - 1].end };
                let n = Node { start: words[n.start as usize].start, end, ..*n };
                let k = file_of(n.start);
                trees[k].push((n.kind, n.start - text.starts[k], n.end - text.starts[k]));
            }
            for (w, _) in syntax.bad.iter().enumerate().filter(|b| *b.1 != 0) { let b = cpu.words[w].start; let k = file_of(b); left[k].get_or_insert(b - text.starts[k]); }
            for (k, theirs) in theirs.into_iter().enumerate() {
                let (from, to) = (text.starts[k], text.starts.get(k + 1).copied().unwrap_or(u32::MAX));
                let mut ours: Outline = vec![];
                while let Some(i) = next.next_if(|i| cpu.words[i.start as usize].start < to) {
                    let word = |w: u32| cpu.words[w as usize];
                    let name = if i.name == u32::MAX { "" } else { let w = word(i.name); std::str::from_utf8(&text.bytes[w.start as usize..w.end as usize]).unwrap() };
                    ours.push((i.kind, name.trim_start_matches("r#").into(), word(i.start).start - from, word(i.last).end - from));
                }
                let line = |byte: u32| 1 + texts[k][..byte as usize].matches('\n').count();
                let part = |from: u32, to: u32| texts[k][from as usize..to as usize].chars().take(300).collect::<String>().replace('\n', " ");
                let Some((theirs, tree)) = theirs else {
                    let known = ours.iter().all(|i| i.0 != 1) && left[k].is_none() && cpu.brackets.bad[k] == 0;
                    if known { accepted += 1; if show { println!("rustc finds an error: {} {}", now[k].0.display(), part(0, texts[k].len() as u32)) } }
                    continue
                };
                // These stay with rustc.
                if ours.iter().any(|i| i.0 == 1) { unknown += 1; if all_known { bad += 1; println!("unknown item in {}", now[k].0.display()) } continue }
                compared += 1;
                if let Some(at) = left[k] {
                    left_count += 1;
                    if show { println!("left to rustc: {}:{} {}{}", now[k].0.display(), line(at), part(at, texts[k].len() as u32), if texts[k].len() < 300 { format!(" IN {}", part(0, texts[k].len() as u32)) } else { String::new() }) }
                } else if let Some(tree) = tree {
                    trees[k].sort();
                    nodes += trees[k].len();
                    if trees[k] != tree {
                        bad += 1;
                        if bad < 20 {
                            let (a, b): (std::collections::BTreeSet<_>, std::collections::BTreeSet<_>) = (trees[k].iter().copied().collect(), tree.iter().copied().collect());
                            println!("different syntax in {} {}", now[k].0.display(), if texts[k].len() < 500 { part(0, texts[k].len() as u32) } else { String::new() });
                            for (who, n) in a.difference(&b).take(2).map(|n| ("ours", n)).chain(b.difference(&a).take(2).map(|n| ("rustc's", n))) { println!("  {who}: {} {}: {}", n.0, line(n.1), part(n.1, n.2)) }
                        }
                    }
                }
                if ours != theirs {
                    bad += 1;
                    let i = (0..).find(|i| ours.get(*i) != theirs.get(*i)).unwrap();
                    if bad < 20 { println!("different item in {}: {:?} instead of {:?}", now[k].0.display(), ours.get(i), theirs.get(i)) }
                }
            }
        }
        bytes += size;
        tokens += right.len();
        items += cpu.items.len();
        unmatched += cpu.brackets.bad.iter().filter(|b| **b != 0).count();
    }
    let speed = |t: f64| if t > 0.0 { format!("{:.0} ms ({:.0} MB/s)", t * 1e3, bytes as f64 / 1e6 / t) } else { "-".into() };
    println!("{} files, {:.1} MB, {tokens} tokens, {items} items, {unmatched} files with unmatched brackets: {}", files.len(), bytes as f64 / 1e6, if bad == 0 { "the same as rustc's" } else { "DIFFERENT" });
    if all_known && left_count * 500 > compared { bad += 1; println!("too many files are left to rustc") }
    if outline { println!("items compared with rustc's in {compared} files; {unknown} files have items that only rustc knows");
        println!("{nodes} nodes of syntax inside of items; {left_count} files have syntax that is left to rustc, and {accepted} have errors that only rustc finds; CPU {}", speed(times[3])) }
    println!("rustc_lexer {}, CPU {}, GPU {}", speed(times[0]), speed(times[1]), speed(times[2]));
    std::process::exit((bad > 0) as i32);
}
