//! Expands crates with everything that they need, for the tools that compare the results with rustc's.
use crate::{lexer::*, macros::*, names::*};
use std::{collections::HashMap, path::{Path, PathBuf}};

pub fn find(p: &Path, list: &mut Vec<PathBuf>) {
    if p.is_dir() {
        let mut inside: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
        inside.sort();
        inside.iter().for_each(|p| find(p, list));
    } else if p.extension().is_some_and(|e| e == "rs") {
        list.push(p.into());
    }
}

/// As rustc writes the text of documentation
fn raw(t: &str) -> String {
    let mut hashes = 0;
    for part in t.split('"').skip(1) { hashes = hashes.max(1 + part.bytes().take_while(|b| *b == b'#').count()) }
    format!("r{0}\"{t}\"{0}", "#".repeat(hashes))
}

/// The text of a word, where a comment with documentation is an attribute
pub fn token_text<'a>(text: &'a Text, w: &Word) -> std::borrow::Cow<'a, str> {
    let t = std::str::from_utf8(&text.bytes[w.start as usize..w.end as usize]).unwrap_or("");
    if (33..128).contains(&w.code) { return ((w.code as u8) as char).to_string().into() }
    if t.starts_with("//") { return if w.code == 3 { "doc".into() } else { raw(&t[3..]).into() } }
    if t.starts_with("/*") { return if w.code == 3 { "doc".into() } else { raw(&t[3..t.len() - 2]).into() } }
    t.into()
}

pub fn read(p: &Path) -> Option<String> { Some(std::fs::read_to_string(p).ok()?.trim_start_matches('\u{feff}').replace("\r\n", "\n")) }

pub fn words(text: &Text) -> Vec<Word> {
    let tokens = lex_cpu(text, &Tables::new());
    desugar_cpu(&items_cpu(text, &tokens, &brackets_cpu(&tokens, text.starts.len())).0)
}

pub fn fail(e: impl std::fmt::Display) -> ! { eprintln!("error: {e}"); std::process::exit(1) }

pub fn concat(text: &Text, w: &[Word]) -> String { w.iter().filter(|w| w.code < 400).map(|w| token_text(text, w)).collect() }

/// A crate to expand
#[derive(Clone)]
pub struct Source { pub name: String, pub file: String, pub root: PathBuf, pub edition: u32, pub set: Vec<u8> }

#[derive(Default)]
pub struct Counts { pub files: usize, pub calls: usize, pub rounds: usize, pub left: usize, pub by_name: usize }

/// The macros of other crates, and then the crate that is expanded. files: what crates were compiled to, or their names. foreign: what
/// they export. Without it, macros are only found by their names.
pub struct World { pub text: Text, builtin: [std::ops::Range<u32>; 2], pub words: Vec<Word>, pub marks: Vec<Mark>, pub crates: Vec<Crate>, pub files: Vec<String>, gpu: Option<(GpuMacros, GpuNames)>, pub foreign: Option<Foreign> }

impl World {
    /// library: files with macros, and crates (lib.rs) whose macros have to be expanded
    pub fn new(library: &[PathBuf], cpu: bool, set: &[u8]) -> World {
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
        let mut world = World { words: words(&text), marks: vec![Mark::default()], text, builtin, crates, files: vec!["core".into(), "std".into()], foreign: None,
            gpu: (!cpu).then(|| (GpuMacros::new().unwrap_or_else(|e| fail(e)), GpuNames::new().unwrap_or_else(|e| fail(e)))) };
        for root in roots {
            let name = root.ancestors().nth(2).and_then(|p| p.file_name()).map_or(String::new(), |n| n.to_string_lossy().into());
            world.depend(&Source { file: name.clone(), name, root: root.clone(), edition: 2024, set: set.to_vec() });
        }
        world
    }

    /// Expands all calls of a crate, and those in the results. Returns where its words start. `expanded` gets every call and its result.
    pub fn expand(&mut self, source: &Source, mut expanded: impl FnMut(String, String)) -> (usize, Counts) {
        let show = std::env::var_os("SHOW_LEFT").is_some();
        let mut modules = Modules::new(&source.root);
        let from = self.words.len();
        let (start, _) = append(&mut self.text, &source.name, |_| vec![]);
        let (_, file) = append(&mut self.text, &read(&source.root).unwrap_or_else(|| fail(format!("{} is missing", source.root.display()))), |t| words(&Text::new(&[t])));
        self.words.extend(file.iter().map(|w| Word { partner: if w.partner == u32::MAX { w.partner } else { w.partner + from as u32 }, ..*w }));
        self.crates.push(Crate { start, edition: source.edition, name_size: source.name.len() as u32, no_std: 0 });
        self.files.push(source.file.clone());
        let mut n = Counts { files: 1, ..Default::default() };
        let mut conditions = 0;
        while n.rounds < 128 {
            // Calls wait until all files are there.
            let (kept, unclear) = cfg_cpu(&self.text, &self.words, from as u32, &source.set);
            if let Some(g) = &self.gpu {
                if g.0.cfg(&self.text, &self.words, from as u32, &source.set).unwrap_or_else(|e| fail(e)) != (kept.clone(), unclear) { fail("DIFFERENT conditions on the GPU") }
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
            // Calls wait as long as there are others whose macro is known, as these can make it known.
            let known = self.foreign.as_ref().and_then(|foreign| {
                let r = resolve_cpu(&self.text, &self.words, from, &self.crates, foreign, None, &mut |_| vec![]).map(|r| r.rules);
                if let Some(g) = &self.gpu {
                    if g.1.resolve(&self.text, &self.words, from, &self.crates, foreign, None, &[]).unwrap_or_else(|e| fail(e)).map(|r| r.rules) != r { fail("DIFFERENT macros of calls on the GPU") }
                }
                r.filter(|r| r.iter().any(|r| *r != NONE))
            });
            let (next, calls, marks) = round_cpu(&self.text, &self.words, from as u32, &self.crates, known.as_deref(), self.marks.len());
            if let Some(g) = &self.gpu {
                if g.0.round(&self.text, &self.words, from as u32, &self.crates, known.as_deref(), self.marks.len()).unwrap_or_else(|e| fail(e)) != (next.clone(), calls.clone(), marks.clone()) { fail("DIFFERENT on the GPU") }
            }
            if calls.is_empty() { break }
            if self.foreign.is_some() && known.is_none() { for c in &calls { n.by_name += 1; println!("found by name: {}", concat(&self.text, &self.words[c.start as usize..c.args as usize])) } }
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
            self.marks.extend(marks);
            n.rounds += 1;
        }
        n.left += conditions as usize;
        modules.missing.iter().for_each(|m| println!("not found: {}", m.display()));
        (from, n)
    }

    /// The macros of all crates so far: the word of their name, by crate and name
    pub fn macros(&self) -> HashMap<(u32, String), u32> {
        let text = |k: usize| self.words.get(k).map_or("", |w| std::str::from_utf8(&self.text.bytes[w.start as usize..w.end as usize]).unwrap_or(""));
        let open = |k: usize| self.words.get(k).is_some_and(|w| matches!(w.code as u8, b'(' | b'[' | b'{') && w.code < 128 && w.partner != NONE);
        let (mut all, mut i) = (HashMap::new(), 0);
        while i < self.words.len() {
            let name = if text(i) == "macro_rules" && text(i + 1) == "!" { i + 2 } else if text(i) == "macro" { i + 1 } else { i += 1; continue };
            if !open(name + 1) { i += 1; continue }
            let start = self.words[name].start;
            // Those without rules are in builtin.rs as well.
            let built_in = (0..i).rev().take(40).take_while(|k| !matches!(text(*k), "}" | ";")).any(|k| text(k) == "rustc_builtin_macro");
            let c = self.crates.partition_point(|c| c.start <= start) as u32 - 1;
            if !built_in { all.insert((c, text(name).trim_start_matches("r#").into()), name as u32); }
            i = self.words[name + 1].partner as usize + 1;
        }
        all
    }

    /// Expands a crate that others use, and keeps only the macros that it exports.
    pub fn depend(&mut self, source: &Source) {
        let (from, _) = self.expand(source, |_, _| ());
        let macros = exported(&self.text, &self.words, from, from);
        self.words.truncate(from);
        self.words.extend(macros);
    }
}

/// The crates that were compiled, from files with the arguments of rustc, after the folder where it ran
pub struct Compiled { pub args: HashMap<String, Vec<String>>, folder: PathBuf }

impl Compiled {
    /// The names of all crates are name-hash.
    pub fn read(folder: &Path) -> Compiled {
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
    pub fn source(&self, name: &str) -> Source {
        let args = &self.args[name];
        let edition = args.iter().find_map(|a| a.strip_prefix("--edition=")).map_or(2015, |e| e.parse().unwrap());
        let root = args[1..].iter().find(|a| a.ends_with(".rs")).cloned().unwrap_or_else(|| "missing.rs".into());
        let set = read(&self.folder.join(format!("{name}.cfg"))).unwrap_or_default();
        let crate_name = args[args.iter().position(|a| a == "--crate-name").unwrap() + 1].clone();
        let extra = args.iter().find_map(|a| a.strip_prefix("extra-filename=")).unwrap_or("");
        Source { file: format!("lib{crate_name}{extra}.rmeta"), name: crate_name, root: Path::new(&args[0]).join(root), edition, set: cfg_set(set.lines()) }
    }
    /// Adds all crates that this one needs before it, but no proc macros.
    pub fn needs(&self, name: &str, list: &mut Vec<String>) {
        for a in self.args[name].iter().filter(|a| a.ends_with(".rmeta")) {
            let Some(file) = Path::new(a).file_name() else { continue };
            let Some(n) = self.find(&file.to_string_lossy()) else { continue };
            if !list.contains(n) { self.needs(n, list); list.push(n.clone()) }
        }
    }
}
