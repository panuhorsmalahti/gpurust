//! `gpurust-lex [--cpu] [--random <files>] <files and folders>`: splits all Rust files into tokens,
//! compares them with those of rustc's lexer, matches brackets, and prints how long both took. Random files consist of
//! pieces that are hard to tell apart.
#![feature(rustc_private)]
// The library and this program must share one copy of the compiler.
extern crate rustc_driver;
use rustc_codegen_gpu::lexer::*;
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

fn random(count: usize) -> Vec<(PathBuf, String)> {
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let mut next = |n: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 20) as usize % n };
    (0..count).map(|i| {
        let mut s = String::new();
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
    let (mut list, mut cpu, mut made) = (vec![], false, vec![]);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match &a[..] {
            "--cpu" => cpu = true,
            "--random" => made = random(args.next().and_then(|n| n.parse().ok()).expect("number of files")),
            _ => find(Path::new(&a), &mut list),
        }
    }
    // rustc refuses other files before it gets to tokens.
    let mut files: Vec<(PathBuf, String)> = list.into_iter().filter_map(|p| { let s = std::fs::read_to_string(&p).ok()?; Some((p, s)) }).collect();
    files.extend(made);
    let tables = Tables::new();
    let gpu = (!cpu).then(|| GpuLexer::new(Tables::new()).unwrap_or_else(|e| { eprintln!("gpurust-lex: {e}"); std::process::exit(1) }));
    let (mut bytes, mut tokens, mut bad, mut unmatched) = (0, 0, 0, 0);
    let mut times = [0.0; 3];
    let mut rest = &files[..];
    while !rest.is_empty() {
        // As much as surely fits into the memory of the GPU
        let (mut n, mut size) = (0, 0);
        while n < rest.len() && (n == 0 || size + rest[n].1.len() < 32 << 20) { size += rest[n].1.len() + 1; n += 1 }
        let (now, later) = rest.split_at(n);
        rest = later;
        let texts: Vec<&str> = now.iter().map(|f| &f.1[..]).collect();
        let time = |k: usize, times: &mut [f64; 3], f: &dyn Fn() -> (Vec<Token>, Option<Brackets>)| { let t = Instant::now(); let r = f(); times[k] += t.elapsed().as_secs_f64(); r };
        let right = time(0, &mut times, &|| (lex_rustc(&texts), None)).0;
        let brackets = brackets_cpu(&right, now.len());
        unmatched += brackets.bad.iter().filter(|b| **b != 0).count();
        let mut all = vec![("CPU", time(1, &mut times, &|| (lex_cpu(&Text::new(&texts), &tables), None)))];
        if let Some(g) = &gpu {
            g.lex(&Text::new(&texts[..1])).ok();
            all.push(("GPU", time(2, &mut times, &|| g.lex(&Text::new(&texts)).map(|(t, b)| (t, Some(b))).unwrap_or_else(|e| { eprintln!("gpurust-lex: {e}"); std::process::exit(1) }))));
        }
        for (name, (tokens, found)) in &all {
            if *tokens == right && let Some(b) = found && *b != brackets {
                bad += 1;
                println!("{name}: different brackets, first at token {:?}, bad files {}", b.partner.iter().zip(&brackets.partner).position(|(x, y)| x != y), b.bad == brackets.bad);
            }
            if *tokens == right { continue }
            bad += 1;
            let i = (0..).find(|i| tokens.get(*i) != right.get(*i)).unwrap();
            let file = right[..i.min(right.len())].iter().filter(|t| t.kind == END).count();
            let start = right[..i.min(right.len())].iter().rev().find(|t| t.kind == END).map_or(0, |t| t.start + 1);
            println!("{name}: different token in {}: {:x?} instead of {:x?}, at {}", now.get(file).map_or("?".into(), |f| f.0.display().to_string()), tokens.get(i), right.get(i),
                right.get(i).map_or(0, |t| t.start - start));
        }
        bytes += size;
        tokens += right.len();
    }
    let speed = |t: f64| if t > 0.0 { format!("{:.0} ms ({:.0} MB/s)", t * 1e3, bytes as f64 / 1e6 / t) } else { "-".into() };
    println!("{} files, {:.1} MB, {tokens} tokens, {unmatched} files with unmatched brackets: {}", files.len(), bytes as f64 / 1e6, if bad == 0 { "the same as rustc's" } else { "DIFFERENT" });
    println!("rustc_lexer {}, CPU {}, GPU {}", speed(times[0]), speed(times[1]), speed(times[2]));
    std::process::exit((bad > 0) as i32);
}
