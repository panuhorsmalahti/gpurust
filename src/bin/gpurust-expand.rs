//! `gpurust-expand [--cpu] [--all-known] [--rounds] <trace> <files and folders>`: expands macro calls and compares the results with those of rustc.
//! With `--all-known`, it fails if it leaves any of them to rustc.
//! With `--rounds`, the first file is a program. Everything that rustc expanded in it has to be expanded here, and nothing else.
//! The environment variable `CFG` has the lines of `rustc --print cfg`.
//! The trace is the output of `rustc -Ztrace-macros --error-format=json`. The files have the definitions of the macros.
#![feature(rustc_private)]
// The library and this program must share one copy of the compiler.
extern crate rustc_driver;
use rustc_codegen_gpu::{lexer::*, macros::*};
use std::path::{Path, PathBuf};

fn find(p: &Path, list: &mut Vec<PathBuf>) {
    if p.is_dir() {
        let mut inside: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
        inside.sort();
        inside.iter().for_each(|p| find(p, list));
    } else if p.extension().is_some_and(|e| e == "rs") {
        list.push(p.into());
    }
}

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
/// As rustc writes the text of documentation
fn raw(t: &str) -> String {
    let mut hashes = 0;
    for part in t.split('"').skip(1) { hashes = hashes.max(1 + part.bytes().take_while(|b| *b == b'#').count()) }
    format!("r{0}\"{t}\"{0}", "#".repeat(hashes))
}

/// The text of a word, where a comment with documentation is an attribute
fn token_text<'a>(text: &'a Text, w: &Word) -> std::borrow::Cow<'a, str> {
    let t = std::str::from_utf8(&text.bytes[w.start as usize..w.end as usize]).unwrap_or("");
    if (33..128).contains(&w.code) { return ((w.code as u8) as char).to_string().into() }
    if t.starts_with("//") { return if w.code == 3 { "doc".into() } else { raw(&t[3..]).into() } }
    if t.starts_with("/*") { return if w.code == 3 { "doc".into() } else { raw(&t[3..t.len() - 2]).into() } }
    t.into()
}

fn read(p: &Path) -> Option<String> { Some(std::fs::read_to_string(p).ok()?.trim_start_matches('\u{feff}').replace("\r\n", "\n")) }

fn words(text: &Text) -> Vec<Word> {
    let tokens = lex_cpu(text, &Tables::new());
    desugar_cpu(&items_cpu(text, &tokens, &brackets_cpu(&tokens, text.starts.len())).0)
}

/// Expands all calls of a program, and those in the results, and compares them with everything that rustc expanded.
fn rounds(trace: &str, mut files: Vec<PathBuf>, cpu: bool, edition: u32) -> ! {
    // The program goes last, so that it can use the macros of the others.
    files.rotate_left(1);
    let mut modules = Modules::new(files.last().unwrap());
    let texts: Vec<String> = files.iter().filter_map(|p| read(p)).collect();
    let mut text = Text::new(&texts.iter().map(|t| &t[..]).collect::<Vec<_>>());
    let mut now = words(&text);
    let begin = *text.starts.last().unwrap();
    let gpu = (!cpu).then(|| GpuMacros::new().unwrap_or_else(|e| { eprintln!("gpurust-expand: {e}"); std::process::exit(1) }));
    let concat = |text: &Text, w: &[Word]| w.iter().filter(|w| w.code < 400).map(|w| token_text(text, w)).collect::<String>();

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
    let parts: Vec<Vec<&Word>> = listed.split(|w| w.code == 255).map(|w| w.iter().collect()).collect();
    let join = |w: &[&Word]| w.iter().map(|w| token_text(&theirs, w)).collect::<String>();
    while k + 1 < flat.len() {
        // Only the last part of the path: name!{ .. }
        let Some(bang) = parts[k].iter().position(|w| w.code == '!' as u32) else { k += 2; continue }; // an attribute
        *all.entry((join(&parts[k][bang - 1..]), join(&parts[k + 1]))).or_default() += 1;
        k += 2;
    }
    let show = std::env::var_os("SHOW_LEFT").is_some();
    let set = cfg_set(std::env::var("CFG").unwrap_or_default().lines());
    let (mut count, mut failed, mut round, mut conditions, mut files_read) = (0, 0, 0, 0, 1);
    let from = now.partition_point(|w| w.start < begin); // the files before stay as they are
    while round < 128 {
        // Calls wait until all files are there.
        let (kept, unclear) = cfg_cpu(&text, &now, from as u32, &set);
        if let Some(g) = &gpu {
            let same = g.cfg(&text, &now, from as u32, &set).unwrap_or_else(|e| { eprintln!("gpurust-expand: {e}"); std::process::exit(1) });
            if same != (kept.clone(), unclear) { println!("DIFFERENT conditions on the GPU"); std::process::exit(1) }
        }
        now = kept;
        conditions = conditions.max(unclear);
        let loaded = modules.load(&mut text, &mut now, from, |t| words(&Text::new(&[t])));
        files_read += loaded;
        if loaded > 0 { continue }
        let (next, calls) = round_cpu(&text, &now, from as u32, edition);
        if let Some(g) = &gpu {
            let same = g.round(&text, &now, from as u32, edition).unwrap_or_else(|e| { eprintln!("gpurust-expand: {e}"); std::process::exit(1) });
            if same != (next.clone(), calls.clone()) { println!("DIFFERENT on the GPU"); std::process::exit(1) }
        }
        if calls.is_empty() { break }
        let (mut moved, mut shift) = (vec![], 0i64);
        for c in &calls {
            let last = now[c.args as usize].partner;
            if c.outcome == 0 {
                moved.push((c, (c.start as i64 + shift) as usize + 1));
                shift += c.size as i64 + 2 - (last - c.start + 1) as i64;
            } else {
                failed += 1;
                let a = &now[c.start as usize..=last as usize];
                if show { println!("left, {}: {}", c.outcome, concat(&text, a).chars().take(200).collect::<String>()) }
            }
        }
        for (c, at) in moved {
            let a = &now[c.args as usize..=now[c.args as usize].partner as usize];
            let key = format!("{}!{{{}}}", token_text(&text, &now[c.args as usize - 2]), concat(&text, &a[1..a.len() - 1]));
            *all.entry((key, concat(&text, &next[at..at + c.size as usize]))).or_default() -= 1;
            count += 1;
        }
        now = next;
        round += 1;
    }
    // Those of the standard library need name resolution and the macros that are built into rustc.
    let own: std::collections::HashSet<_> = text.starts.iter().filter(|s| **s >= begin).flat_map(|s| {
        let file = text.bytes[*s as usize..].split(|b| *b == 255).next().unwrap();
        let file = Text::new(&[std::str::from_utf8(file).unwrap()]);
        words(&file).windows(3).filter(|w| w[1].code == '!' as u32 && token_text(&file, &w[0]) == "macro_rules").map(|w| token_text(&file, &w[2]).to_string()).collect::<Vec<_>>()
    }).collect();
    let (mut missing, mut extra, mut others) = (0, 0, 0);
    for ((from, to), n) in &all {
        if *n == 0 { continue }
        if *n > 0 && !own.contains(from.split('!').next().unwrap()) { others += n; continue }
        if *n > 0 { missing += n } else { extra -= n }
        let cut = |t: &str| t.chars().take(150).collect::<String>().replace('\n', " ");
        println!("{} {}: {}\n    to {}", n.abs(), if *n > 0 { "only by rustc" } else { "only here" }, cut(from), cut(to));
    }
    modules.missing.iter().for_each(|m| println!("not found: {}", m.display()));
    println!("{files_read} files, {count} calls expanded in {round} rounds: {extra} only here, {missing} only by rustc, and {others} of other crates; {} are left to rustc", failed + conditions);
    std::process::exit((extra + missing + (failed + conditions) as i32 > 0 || count + others == 0 && !pairs.is_empty()) as i32);
}

trait Encode { fn encode(self) -> Vec<u16>; }
impl Encode for u16 { fn encode(self) -> Vec<u16> { vec![self] } }

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let cpu = args.next_if(|a| a == "--cpu").is_some();
    let all_known = args.next_if(|a| a == "--all-known").is_some();
    let all_rounds = args.next_if(|a| a == "--rounds").is_some();
    let trace = std::fs::read(args.next().expect("trace")).expect("trace");
    let edition = std::env::var("EDITION").ok().and_then(|e| e.parse().ok()).unwrap_or(2021);
    let mut list = vec![];
    args.for_each(|a| find(Path::new(&a), &mut list));
    if all_rounds { rounds(&String::from_utf8_lossy(&trace), list, cpu, edition) }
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

    let mut macros: std::collections::HashMap<String, Vec<u32>> = Default::default();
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
