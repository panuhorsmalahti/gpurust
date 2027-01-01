//! `gpurust-expand [--cpu] [--all-known] [--rounds] <trace> <files and folders>`: expands macro calls and compares the results with those of rustc.
//! With `--all-known`, it fails if it leaves any of them to rustc.
//! With `--rounds`, the first file is a program. Everything that rustc expanded in it has to be expanded here, and nothing else.
//! `MISSING` is how many calls it may miss.
//! `gpurust-expand [--cpu] --crate <folder>/<name> <standard library>` does the same for a crate, with the macros of those that it needs.
//! The folder has the output, arguments and `cfg` of every rustc as .json, .args and .cfg files.
//! The environment variable `CFG` has the lines of `rustc --print cfg`.
//! The trace is the output of `rustc -Ztrace-macros --error-format=json`. The files have the definitions of the macros.
#![feature(rustc_private)]
// The library and this program must share one copy of the compiler.
extern crate rustc_driver;
use rustc_codegen_gpu::{lexer::*, macros::*, world::*};
use std::{collections::HashMap, path::{Path, PathBuf}};

/// The JSON string at the start of `s`
fn string(s: &str) -> String {
    let (mut out, mut c) = (vec![], s.chars());
    while let Some(x) = c.next() {
        out.extend(match x {
            '"' => break,
            '\\' => match c.next().unwrap() {
                'n' => '\n' as u16, 't' => '\t' as u16, 'r' => '\r' as u16, 'b' => 8, 'f' => 12,
                'u' => u16::from_str_radix(&c.by_ref().take(4).collect::<String>(), 16).unwrap(),
                x => x as u16,
            }.encode(),
            x => { let mut b = [0; 2]; x.encode_utf16(&mut b).to_vec() }
        });
    }
    String::from_utf16_lossy(&out)
}
/// Expands a program and compares it with everything that rustc expanded.
fn rounds(trace: &str, mut world: World, source: &Source) -> ! {
    // Every call with its result, and how often it is there: rustc's minus ours
    let mut all: std::collections::BTreeMap<(String, String), i32> = Default::default();
    let mut pairs = vec![];
    for line in trace.lines().filter(|l| l.contains("\"message\":\"trace_macro\"")) {
        for part in line.split("\"message\":\"expanding `").skip(1) {
            let Some(to) = part.find("\"message\":\"to `") else { continue };
            let (from, to) = (string(part), string(&part[to + 15..]));
            pairs.push((from[..from.len() - 1].to_string(), to[..to.len() - 1].to_string()));
        }
    }
    let flat: Vec<&str> = pairs.iter().flat_map(|p| [&p.0[..], &p.1[..]]).collect();
    let (theirs, mut k) = (Text::new(&flat), 0);
    let listed = words(&theirs);
    let parts: Vec<Vec<&Word>> = listed.split(|w| w.code == rustc_codegen_gpu::macros::END).map(|w| w.iter().collect()).collect();
    let join = |w: &[&Word]| w.iter().map(|w| token_text(&theirs, w)).collect::<String>();
    while k + 1 < flat.len() {
        // Only the last part of the path: name!{ .. }
        let Some(bang) = parts[k].iter().position(|w| w.code == '!' as u32) else { k += 2; continue }; // an attribute
        *all.entry((join(&parts[k][bang - 1..]), join(&parts[k + 1]))).or_default() += 1;
        k += 2;
    }
    let (_, n) = world.expand(source, |from, to| *all.entry((from, to)).or_default() -= 1);
    let (mut missing, mut extra) = (0, 0);
    for ((from, to), n) in &all {
        if *n == 0 { continue }
        if *n > 0 { missing += n } else { extra -= n }
        let cut = |t: &str| t.chars().take(150).collect::<String>().replace('\n', " ");
        println!("{} {}: {}\n    to {}", n.abs(), if *n > 0 { "only by rustc" } else { "only here" }, cut(from), cut(to));
    }
    println!("{} files, {} calls expanded in {} rounds: {extra} only here, {missing} only by rustc; {} are left to rustc", n.files, n.calls, n.rounds, n.left);
    std::process::exit((extra > 0 || n.left > 0 || n.calls == 0 && missing > 0 || missing > std::env::var("MISSING").ok().and_then(|m| m.parse().ok()).unwrap_or(0)) as i32);
}

trait Encode { fn encode(self) -> Vec<u16>; }
impl Encode for u16 { fn encode(self) -> Vec<u16> { vec![self] } }

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let cpu = args.next_if(|a| a == "--cpu").is_some();
    let all_known = args.next_if(|a| a == "--all-known").is_some();
    if args.next_if(|a| a == "--crate").is_some() {
        let base = PathBuf::from(args.next().expect("crate"));
        let mut library = vec![];
        args.for_each(|a| find(Path::new(&a), &mut library));
        let (crates, name) = (Compiled::read(base.parent().unwrap()), base.file_name().unwrap().to_string_lossy());
        let (mut world, mut needed) = (World::new(&library, cpu, &crates.source(&name).set), vec![]);
        crates.needs(&name, &mut needed);
        for n in &needed { world.depend(&crates.source(n)) }
        rounds(&read(&base.with_extension("json")).unwrap_or_default(), world, &crates.source(&name))
    }
    let all_rounds = args.next_if(|a| a == "--rounds").is_some();
    let trace = std::fs::read(args.next().expect("trace")).expect("trace");
    let edition = std::env::var("EDITION").ok().and_then(|e| e.parse().ok()).unwrap_or(2021);
    let mut list = vec![];
    args.for_each(|a| find(Path::new(&a), &mut list));
    if all_rounds {
        let root = list.remove(0);
        let set = cfg_set(std::env::var("CFG").unwrap_or_default().lines());
        rounds(&String::from_utf8_lossy(&trace), World::new(&list, cpu, &set), &Source { file: String::new(), name: root.file_stem().unwrap().to_string_lossy().into(), root, edition, set })
    }
    let mut texts: Vec<String> = list.iter().filter_map(|p| read(p)).collect();
    let first = texts.len();
    // Only the first expansion of every call is certain to have arguments that are in the source like that. The
    // others can contain what variables stand for, whose bounds are not visible in the text.
    let mut seen = std::collections::HashSet::new();
    for line in String::from_utf8_lossy(&trace).lines().filter(|l| l.contains("\"message\":\"trace_macro\"")) {
        let part = |what: &str| line.find(what).map(|i| string(&line[i + 11..]));
        let (Some(from), Some(to)) = (part("\"message\":\"expanding `"), part("\"message\":\"to `")) else { continue };
        let (from, to) = (&from["expanding `".len()..from.len() - 1], &to["to `".len()..to.len() - 1]);
        if seen.insert((from.to_string(), to.to_string())) { texts.push(from.into()); texts.push(to.into()) }
    }
    let texts: Vec<&str> = texts.iter().map(|t| &t[..]).collect();
    let text = Text::new(&texts);
    let tokens = lex_cpu(&text, &Tables::new());
    let brackets = brackets_cpu(&tokens, texts.len());
    let plain = items_cpu(&text, &tokens, &brackets).0;
    let words = desugar_cpu(&plain);
    let source = |w: &Word| token_text(&text, w);
    let start_of = |file: usize| text.starts.get(file).map_or(words.len(), |s| words.partition_point(|w| w.start < *s));

    let mut macros: HashMap<String, Vec<u32>> = Default::default();
    for (i, w) in words[..start_of(first)].windows(4).enumerate() {
        if source(&w[0]) == "macro_rules" && w[1].code == '!' as u32 && w[3].partner != u32::MAX { macros.entry(source(&w[2]).into()).or_default().push(i as u32 + 3) }
    }
    let mut cases = vec![];
    let mut calls = vec![];
    let (mut same, mut left, mut different, mut unknown) = (0, 0, 0, 0);
    for file in (first..texts.len()).step_by(2) {
        let (from, to) = (start_of(file), start_of(file + 1));
        let end = if file + 2 < texts.len() { start_of(file + 2) } else { words.len() };
        // The last part of the path is the name.
        let Some(bang) = (from..to).find(|i| words[*i].code == '!' as u32) else { unknown += 1; continue };
        let Some(rules) = macros.get(&*source(&words[bang - 1])) else { unknown += 1; continue };
        if words[bang + 1].partner == u32::MAX { unknown += 1; continue }
        let right: Vec<_> = words[to..end - 1].iter().map(source).collect();
        cases.push((file, right, calls.len()..calls.len() + rules.len()));
        calls.extend(rules.iter().map(|r| Call { rules: *r, args: bang as u32 + 1, edition, start: 0 }));
    }
    let start = std::time::Instant::now();
    let all: Vec<_> = calls.iter().map(|c| expand_cpu(&text, &words, *c)).collect();
    println!("{} expansions on the CPU in {:.1} ms", calls.len(), start.elapsed().as_secs_f64() * 1e3);
    for w in all.iter().flatten() {
        let mut open = vec![];
        for (i, x) in w.iter().enumerate() {
            let (opens, closes) = ([40, 91, 123].contains(&x.code) || x.code >= 400 && x.code % 2 == 0, [41, 93, 125].contains(&x.code) || x.code >= 400 && x.code % 2 == 1);
            if opens { open.push(i) }
            let partner = if closes { open.pop().unwrap() } else { u32::MAX as usize };
            assert!(if opens { w[x.partner as usize].partner as usize == i && x.partner as usize > i } else { x.partner as usize == partner }, "wrong partner of word {i}");
        }
        assert!(open.is_empty());
    }
    if !cpu {
        let g = GpuMacros::new().unwrap_or_else(|e| { eprintln!("gpurust-expand: {e}"); std::process::exit(1) });
        g.expand(&text, &plain, &calls[..1.min(calls.len())]).ok();
        let start = std::time::Instant::now();
        let gpu = g.expand(&text, &plain, &calls).unwrap_or_else(|e| { eprintln!("gpurust-expand: {e}"); std::process::exit(1) });
        println!("on the GPU in {:.1} ms, with copying", start.elapsed().as_secs_f64() * 1e3);
        if gpu.0 != words || gpu.1 != all { println!("DIFFERENT on the GPU"); std::process::exit(1) }
    }
    for (file, right, range) in cases {
        let results: Vec<_> = all[range].iter().map(|r| r.as_ref().map(|w| w.iter().filter(|w| w.code < 400).map(source).collect::<Vec<_>>()).map_err(|e| *e)).collect();
        // rustc sometimes prints two words without a space between them.
        if results.iter().any(|r| r.as_ref().is_ok_and(|r| r.concat() == right.concat())) { same += 1 }
        else if results.iter().any(|r| *r == Err(2)) { left += 1; if std::env::var_os("SHOW_LEFT").is_some() { println!("left to rustc: {}", texts[file].replace('\n', " ")) } }
        else {
            different += 1;
            println!("different: {}", texts[file].chars().take(200).collect::<String>().replace('\n', " "));
            for r in &results {
                let Ok(r) = r else { println!("  ours: no rule fits"); continue };
                let at = (0..).find(|i| r.get(*i) != right.get(*i)).unwrap_or(0);
                let part = |t: &[std::borrow::Cow<str>]| t[at.saturating_sub(5).min(t.len())..(at + 10).min(t.len())].join(" ");
                println!("  ours: {}\n  rustc's: {}", part(r), part(&right));
            }
        }
    }
    println!("{same} calls expand to the same as with rustc, {different} to something else; {left} are left to rustc; {unknown} use macros that are not in the files");
    std::process::exit((different > 0 || same == 0 || all_known && left > 0) as i32);
}
