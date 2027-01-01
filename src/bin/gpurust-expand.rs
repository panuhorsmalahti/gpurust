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
use rustc_codegen_gpu::{lexer::*, macros::*};
use std::{collections::HashMap, path::{Path, PathBuf}};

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

fn fail(e: impl std::fmt::Display) -> ! { eprintln!("gpurust-expand: {e}"); std::process::exit(1) }

fn concat(text: &Text, w: &[Word]) -> String { w.iter().filter(|w| w.code < 400).map(|w| token_text(text, w)).collect() }

/// A crate to expand
struct Source { name: String, root: PathBuf, edition: u32, set: Vec<u8> }

#[derive(Default)]
struct Counts { files: usize, calls: usize, rounds: usize, left: usize }

/// The macros of other crates, and then the crate that is expanded
struct World { text: Text, builtin: [std::ops::Range<u32>; 2], words: Vec<Word>, crates: Vec<Crate>, gpu: Option<GpuMacros> }

impl World {
    /// library: files with macros, and crates (lib.rs) whose macros have to be expanded
    fn new(library: &[PathBuf], cpu: bool, set: &[u8]) -> World {
        let (roots, files): (Vec<&PathBuf>, Vec<&PathBuf>) = library.iter().partition(|p| p.ends_with("lib.rs"));
        let (std, core): (Vec<&PathBuf>, Vec<&PathBuf>) = files.into_iter().partition(|p| p.components().any(|c| c.as_os_str() == "std"));
        let mut texts: Vec<String> = core.iter().filter_map(|p| read(p)).collect();
        texts.push(BUILTIN[0].into());
        let first = texts.len();
        texts.extend(std.iter().filter_map(|p| read(p)));
        texts.push(BUILTIN[1].into());
        let text = Text::new(&texts.iter().map(|t| &t[..]).collect::<Vec<_>>());
        let start = |k: usize| text.starts.get(k).copied().unwrap_or(text.bytes.len() as u32);
        let builtin = [start(first - 1)..start(first), start(texts.len() - 1)..start(texts.len())];
        let crates = [0, start(first)].map(|start| Crate { start, edition: 2024, ..Default::default() }).to_vec();
        let mut world = World { words: words(&text), text, builtin, crates, gpu: (!cpu).then(|| GpuMacros::new().unwrap_or_else(|e| fail(e))) };
        for root in roots {
            let name = root.ancestors().nth(2).and_then(|p| p.file_name()).map_or(String::new(), |n| n.to_string_lossy().into());
            world.depend(&Source { name, root: root.clone(), edition: 2024, set: set.to_vec() });
        }
        world
    }

    /// Expands all calls of a crate, and those in the results. Returns where its words start. `expanded` gets every call and its result.
    fn expand(&mut self, source: &Source, mut expanded: impl FnMut(String, String)) -> (usize, Counts) {
        let show = std::env::var_os("SHOW_LEFT").is_some();
        let mut modules = Modules::new(&source.root);
        let from = self.words.len();
        let (start, _) = append(&mut self.text, &source.name, |_| vec![]);
        let (_, file) = append(&mut self.text, &read(&source.root).unwrap_or_else(|| fail(format!("{} is missing", source.root.display()))), |t| words(&Text::new(&[t])));
        self.words.extend(file.iter().map(|w| Word { partner: if w.partner == u32::MAX { w.partner } else { w.partner + from as u32 }, ..*w }));
        self.crates.push(Crate { start, edition: source.edition, name_size: source.name.len() as u32, no_std: 0 });
        let mut n = Counts { files: 1, ..Default::default() };
        let mut conditions = 0;
        while n.rounds < 128 {
            // Calls wait until all files are there.
            let (kept, unclear) = cfg_cpu(&self.text, &self.words, from as u32, &source.set);
            if let Some(g) = &self.gpu {
                if g.cfg(&self.text, &self.words, from as u32, &source.set).unwrap_or_else(|e| fail(e)) != (kept.clone(), unclear) { fail("DIFFERENT conditions on the GPU") }
            }
            self.words = kept;
            conditions = conditions.max(unclear);
            // #![no_std]
            let code = |i: usize, c: char| self.words.get(i).is_some_and(|w| w.code == c as u32);
            let inner = (from..self.words.len()).filter(|i| code(*i, '#') && code(i + 1, '!') && code(i + 2, '['));
            let no_std = { inner }.any(|i| token_text(&self.text, &self.words[i + 3]) == "no_std");
            self.crates.last_mut().unwrap().no_std = no_std as u32;
            let loaded = modules.load(&mut self.text, &mut self.words, from, |t| words(&Text::new(&[t])));
            n.files += loaded;
            if loaded > 0 { continue }
            let (next, calls) = round_cpu(&self.text, &self.words, from as u32, &self.crates);
            if let Some(g) = &self.gpu {
                if g.round(&self.text, &self.words, from as u32, &self.crates).unwrap_or_else(|e| fail(e)) != (next.clone(), calls.clone()) { fail("DIFFERENT on the GPU") }
            }
            if calls.is_empty() { break }
            let mut shift = 0;
            for c in &calls {
                let (args, last) = (c.args as usize, self.words[c.args as usize].partner as usize);
                if c.outcome != 0 {
                    n.left += 1;
                    if show { println!("left, {}: {}", c.outcome, concat(&self.text, &self.words[c.start as usize..=last]).chars().take(200).collect::<String>()) }
                    continue;
                }
                let at = (c.start as i64 + shift) as usize + 1;
                shift += c.size as i64 + 2 - (last as i64 - c.start as i64 + 1);
                let rules = self.words[c.rules as usize].start;
                if self.builtin.iter().any(|b| b.contains(&rules)) { continue } // rustc does not show these
                let key = format!("{}!{{{}}}", token_text(&self.text, &self.words[args - 2]), concat(&self.text, &self.words[args + 1..last]));
                expanded(key, concat(&self.text, &next[at..at + c.size as usize]));
                n.calls += 1;
            }
            self.words = next;
            n.rounds += 1;
        }
        n.left += conditions as usize;
        modules.missing.iter().for_each(|m| println!("not found: {}", m.display()));
        (from, n)
    }

    /// Expands a crate that others use, and keeps only the macros that it exports.
    fn depend(&mut self, source: &Source) {
        let (from, _) = self.expand(source, |_, _| ());
        let macros = exported(&self.text, &self.words, from, from);
        self.words.truncate(from);
        self.words.extend(macros);
    }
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

/// The crates that were compiled, from files with the arguments of rustc, after the folder where it ran
struct Compiled { args: HashMap<String, Vec<String>>, folder: PathBuf }

impl Compiled {
    /// The names of all crates are name-hash.
    fn read(folder: &Path) -> Compiled {
        let mut args = HashMap::new();
        for f in std::fs::read_dir(folder).unwrap_or_else(|e| fail(e)).flatten().map(|f| f.path()).filter(|f| f.extension().is_some_and(|e| e == "args")) {
            args.insert(f.file_stem().unwrap().to_string_lossy().into_owned(), read(&f).unwrap().lines().map(String::from).collect::<Vec<_>>());
        }
        Compiled { args, folder: folder.into() }
    }
    /// What was compiled to a library of this name
    fn find(&self, file: &str) -> Option<&String> {
        self.args.iter().find(|(_, a)| {
            let value = |p: &str| a.iter().find_map(|a| a.strip_prefix(p)).unwrap_or("").to_string();
            let name = a.iter().position(|a| a == "--crate-name").map_or("", |i| &a[i + 1]);
            file == format!("lib{name}{}.rmeta", value("extra-filename="))
        }).map(|a| a.0)
    }
    fn source(&self, name: &str) -> Source {
        let args = &self.args[name];
        let edition = args.iter().find_map(|a| a.strip_prefix("--edition=")).map_or(2015, |e| e.parse().unwrap());
        let root = args[1..].iter().find(|a| a.ends_with(".rs")).cloned().unwrap_or_else(|| "missing.rs".into());
        let set = read(&self.folder.join(format!("{name}.cfg"))).unwrap_or_default();
        Source { name: args[args.iter().position(|a| a == "--crate-name").unwrap() + 1].clone(), root: Path::new(&args[0]).join(root), edition, set: cfg_set(set.lines()) }
    }
    /// Adds all crates that this one needs before it, but no proc macros.
    fn needs(&self, name: &str, list: &mut Vec<String>) {
        for a in self.args[name].iter().filter(|a| a.ends_with(".rmeta")) {
            let Some(file) = Path::new(a).file_name() else { continue };
            let Some(n) = self.find(&file.to_string_lossy()) else { continue };
            if !list.contains(n) { self.needs(n, list); list.push(n.clone()) }
        }
    }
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
        rounds(&String::from_utf8_lossy(&trace), World::new(&list, cpu, &set), &Source { name: root.file_stem().unwrap().to_string_lossy().into(), root, edition, set })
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
