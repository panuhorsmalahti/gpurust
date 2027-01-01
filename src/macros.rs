//! Expands macro_rules macros, on the GPU or with the CPU build of the same code (`kernels/macros.h`). Nothing uses the
//! results yet. `gpurust-expand` checks that they are the same as rustc's.
use crate::cuda::{Gpu, Program, R, SCAN};
use crate::lexer::{END_BYTE, Text, Word};
use std::{collections::HashMap, path::{Path, PathBuf}};

static MACROS: Program = Program {
    name: "macros",
    source: include_str!("../kernels/macros.cu"),
    headers: &[("lexer.h", include_str!("../kernels/lexer.h")), ("items.h", include_str!("../kernels/items.h")), ("syntax.h", include_str!("../kernels/syntax.h")),
        ("macros.h", include_str!("../kernels/macros.h")), SCAN],
    kernels: &["x_sizes", "x_desugar", "x_expand", "r_steps", "r_definitions", "r_macros", "r_find", "r_calls", "r_rooms", "r_cover", "r_plain", "r_sizes",
        "r_copy", "r_place", "r_owner", "r_results", "c_cover", "k_scan_reduce", "k_scan_totals", "k_scan_apply"],
};

unsafe extern "C" {
    fn cpu_desugar(words: *const Word, n: u32, out: *mut Word, room: u32) -> u32;
    fn cpu_cfg(s: *const u8, words: *const Word, n: u32, from: u32, set: *const u8, set_size: u32, out: *mut Word, left: *mut u32) -> u32;
    fn cpu_round(s: *const u8, words: *const Word, n: u32, from: u32, crates: *const Crate, crate_count: u32, known: *const u32, out: *mut Word, room: u32, calls: *mut Expansion, count: *mut u32, first_mark: u32, marks: *mut Mark) -> u32;
    fn cpu_expand(s: *const u8, words: *const Word, n: u32, call: *const Call, out: *mut Word, room: u32, outcome: *mut u32) -> u32;
}

/// Same as in `macros.h`: the brackets around the rules of a macro and around the arguments of a call
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Call { pub rules: u32, pub args: u32, pub edition: u32, pub start: u32 }

/// What is set for conditional compilation, from lines like those of `rustc --print cfg`
pub fn cfg_set<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<u8> {
    lines.into_iter().filter(|l| !l.trim().is_empty()).flat_map(|l| l.trim().bytes().filter(|b| *b != b'"').chain([0])).collect()
}

/// Removes everything from word `from` on that has a false `cfg`. Also returns how many conditions are not supported.
pub fn cfg_cpu(text: &Text, words: &[Word], from: u32, set: &[u8]) -> (Vec<Word>, u32) {
    let (mut out, mut left) = (vec![Word::default(); words.len()], 0);
    let n = unsafe { cpu_cfg(text.bytes.as_ptr(), words.as_ptr(), words.len() as u32, from, set.as_ptr(), set.len() as u32, out.as_mut_ptr(), &mut left) };
    out.truncate(n as usize);
    (out, left)
}

/// A call that a round has replaced: its first word, the brackets of its arguments and of its rules, and as in `expand_cpu`
/// why it was not expanded, or 0. The result has `size` words, without the brackets around it.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Expansion { pub start: u32, pub args: u32, pub rules: u32, pub outcome: u32, pub size: u32 }

/// Rules for macros that are built into rustc, for the end of core and of std
pub const BUILTIN: [&str; 2] = [concat!(include_str!("../kernels/builtin_panic.rs"), include_str!("../kernels/builtin.rs")), include_str!("../kernels/builtin_panic.rs")];

/// The part of the text that is a crate: where it starts, which is with its name, its edition, the size of its name, and whether it uses core instead of std. The first are core (with alloc) and std,
/// and the last is the one that is expanded.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug)]
pub struct Crate { pub start: u32, pub edition: u32, pub name_size: u32, pub no_std: u32 }

/// Same as in `macros.h`: where a word comes from that a macro wrote. Words have its number.
#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Mark { pub old: u32, pub rules: u32, pub rules_mark: u32 }
/// How many numbers each call has
const MARKS: usize = 16;
pub type Round = (Vec<Word>, Vec<Expansion>, Vec<Mark>);

/// Replaces all calls from word `from` on whose macro is known and that are not inside of others. known: for every word, the rules
/// if such a call starts there. Otherwise, macros are found by their names. marks: how many there are. Also returns the new ones.
pub fn round_cpu(text: &Text, words: &[Word], from: u32, crates: &[Crate], known: Option<&[u32]>, marks: usize) -> Round {
    let mut new = vec![];
    let (mut out, mut calls) = (vec![], vec![Expansion::default(); words.len()]);
    let mut count = 0;
    // Once for the size
    for _ in 0..2 {
        let n = unsafe {
            let (c, n) = (crates.as_ptr(), crates.len() as u32);
            cpu_round(text.bytes.as_ptr(), words.as_ptr(), words.len() as u32, from, c, n, known.map_or(std::ptr::null(), |k| k.as_ptr()), out.as_mut_ptr(), out.len() as u32, calls.as_mut_ptr(), &mut count, marks as u32, new.as_mut_ptr())
        };
        new.resize(count as usize * MARKS, Mark::default());
        out.resize(n as usize, Word::default());
    }
    calls.truncate(count as usize);
    (out, calls, new)
}

/// The words as macros see them, where comments with documentation are attributes
pub fn desugar_cpu(words: &[Word]) -> Vec<Word> {
    let mut out = vec![];
    // Once for the size
    for _ in 0..2 {
        let n = unsafe { cpu_desugar(words.as_ptr(), words.len() as u32, out.as_mut_ptr(), out.len() as u32) };
        out.resize(n as usize, Word::default());
    }
    out
}

/// What a macro call becomes, or why it is not expanded: 1 if no rule fits, 2 if that is left to rustc
pub fn expand_cpu(text: &Text, words: &[Word], call: Call) -> Result<Vec<Word>, u32> {
    let run = |out: &mut Vec<Word>| {
        let mut outcome = 0;
        let n = unsafe { cpu_expand(text.bytes.as_ptr(), words.as_ptr(), words.len() as u32, &call, out.as_mut_ptr(), out.len() as u32, &mut outcome) };
        (n as usize, outcome)
    };
    let (n, outcome) = run(&mut vec![]);
    if outcome != 0 { return Err(outcome) }
    let mut out = vec![Word::default(); n];
    run(&mut out);
    Ok(out)
}

/// Bytes of `Found` in `macros.h`, and how many a call gets (`found_room`)
const FOUND: usize = 32;
fn found_room(words: &[Word], c: &Call) -> usize { 16 * (words[c.args as usize].partner - c.args) as usize + 64 }

pub struct GpuMacros(Gpu);

impl GpuMacros {
    pub fn new() -> R<GpuMacros> { Ok(GpuMacros(Gpu::new(&MACROS)?)) }

    /// Same as `desugar_cpu`, and then `expand_cpu` for every call, whose words are those after `desugar`.
    pub fn expand(&self, text: &Text, plain: &[Word], calls: &[Call]) -> R<(Vec<Word>, Vec<Result<Vec<Word>, u32>>)> {
        let g = &self.0;
        g.start()?;
        let (s, from, at, sum) = (g.alloc(text.bytes.len())?, g.alloc(size_of_val(plain))?, g.zeros(plain.len() + 1)?, g.alloc(4)?);
        g.upload(s, &text.bytes)?;
        g.upload(from, plain)?;
        g.run("x_sizes", plain.len(), &[from, plain.len() as u64, at])?;
        g.scan(at, plain.len() + 1, sum)?;
        let n = g.download::<u32>(sum, 1)?[0] as usize;
        let w = g.alloc(n * size_of::<Word>())?;
        g.run("x_desugar", plain.len(), &[from, plain.len() as u64, at, w])?;
        let words = g.download::<Word>(w, n)?;
        let (mut results, mut rest) = (vec![], calls);
        // As many calls at once as there is memory for
        let room = calls.iter().map(|c| found_room(&words, c)).max().unwrap_or(0).max(8 << 20);
        let found = g.alloc(room * FOUND)?;
        let (call, found_at) = (g.alloc(size_of_val(calls))?, g.alloc(4 * (calls.len() + 1))?);
        while !rest.is_empty() {
            let mut starts = vec![0u32];
            for c in rest {
                let end = *starts.last().unwrap() as usize + found_room(&words, c);
                if end > room { break }
                starts.push(end as u32);
            }
            let (now, later) = rest.split_at(starts.len() - 1);
            rest = later;
            g.upload(call, now)?;
            g.upload(found_at, &starts)?;
            let (out_at, outcome) = (g.zeros(now.len() + 1)?, g.alloc(4 * now.len())?);
            let run = |out| g.run("x_expand", now.len(), &[s, w, n as u64, call, now.len() as u64, found, found_at, out_at, outcome, out, 0, 0]);
            run(0)?;
            g.scan(out_at, now.len() + 1, sum)?;
            let total = g.download::<u32>(sum, 1)?[0] as usize;
            let out = g.alloc((total * size_of::<Word>()).max(1))?;
            run(out)?;
            let (all, at, outcome) = (g.download::<Word>(out, total)?, g.download::<u32>(out_at, now.len() + 1)?, g.download::<u32>(outcome, now.len())?);
            results.extend(outcome.iter().zip(at.windows(2)).map(|(o, a)| if *o == 0 { Ok(all[a[0] as usize..a[1] as usize].to_vec()) } else { Err(*o) }));
        }
        Ok((words, results))
    }

    /// Same as `cfg_cpu`
    pub fn cfg(&self, text: &Text, words: &[Word], from: u32, set: &[u8]) -> R<(Vec<Word>, u32)> {
        let g = &self.0;
        g.start()?;
        let n = words.len();
        let (s, w, sum, c) = (g.alloc(text.bytes.len())?, g.alloc(size_of_val(words))?, g.alloc(4)?, g.alloc(set.len().max(1))?);
        g.upload(s, &text.bytes)?;
        g.upload(w, words)?;
        g.upload(c, set)?;
        let (len, depth, covered, at, left) = (n as u64, g.zeros(n + 1)?, g.zeros(n + 2)?, g.zeros(n + 1)?, g.zeros(1)?);
        g.run("r_steps", n, &[s, w, len, depth])?;
        g.scan(depth, n + 1, sum)?;
        g.run("c_cover", n, &[s, w, len, depth, from as u64, c, set.len() as u64, covered, left])?;
        g.scan(covered, n + 2, sum)?;
        g.run("r_plain", n, &[covered, len, at])?;
        g.scan(at, n + 1, sum)?;
        let size = g.download::<u32>(sum, 1)?[0] as usize;
        let out = g.alloc((size * size_of::<Word>()).max(1))?;
        g.run("r_copy", n, &[w, len, covered, at, out])?;
        Ok((g.download(out, size)?, g.download::<u32>(left, 1)?[0]))
    }

    /// Same as `round_cpu`
    pub fn round(&self, text: &Text, words: &[Word], from: u32, crates: &[Crate], known: Option<&[u32]>, marks: usize) -> R<Round> {
        let g = &self.0;
        g.start()?;
        let n = words.len();
        let (s, w, sum) = (g.alloc(text.bytes.len())?, g.alloc(size_of_val(words))?, g.alloc(4)?);
        g.upload(s, &text.bytes)?;
        g.upload(w, words)?;
        let total = |v, n: usize| -> R<usize> { g.scan(v, n + 1, sum)?; Ok(g.download::<u32>(sum, 1)?[0] as usize) };
        let (len, depth, is) = (n as u64, g.zeros(n + 1)?, g.zeros(n + 1)?);
        g.run("r_steps", n, &[s, w, len, depth])?;
        g.scan(depth, n + 1, sum)?;
        g.run("r_definitions", n, &[s, w, len, depth, is])?;
        let count = total(is, n)?;
        let macros = g.alloc(24 * count.max(1))?;
        g.run("r_macros", n, &[s, w, len, is, macros])?;
        let crate_list = g.alloc(size_of_val(crates))?;
        g.upload(crate_list, crates)?;
        let (rules, is) = (g.alloc(4 * n)?, g.zeros(n + 1)?);
        let known = match known { Some(k) => { let p = g.alloc(4 * n)?; g.upload(p, k)?; p } None => 0 };
        g.run("r_find", n, &[s, w, len, depth, from as u64, crate_list, crates.len() as u64, macros, count as u64, known, rules, is])?;
        let count = total(is, n)?;
        if count == 0 { return Ok((words.to_vec(), vec![], vec![])) }
        let calls = g.alloc(count * size_of::<Call>())?;
        g.run("r_calls", n, &[w, rules, len, is, crate_list, crates.len() as u64, calls])?;

        let found_at = g.zeros(count + 1)?;
        g.run("r_rooms", count, &[w, calls, count as u64, found_at])?;
        total(found_at, count)?;
        let starts = g.download::<u32>(found_at, count + 1)?;
        let (outcome, size_at) = (g.alloc(4 * count)?, g.zeros(count + 1)?);
        let room = starts.windows(2).map(|a| a[1] - a[0]).max().unwrap().max(8 << 20);
        let found = g.alloc(room.min(starts[count]) as usize * FOUND)?;
        let new = g.zeros(3 * MARKS * count)?;
        // As many calls at once as there is memory for
        let run = |out: u64| -> R<()> {
            let mut k = 0;
            while k < count {
                let end = starts.partition_point(|x| *x <= starts[k] + room) - 1;
                let (o, base) = (4 * k as u64, starts[k] as u64 * FOUND as u64);
                let args = [s, w, len, calls + k as u64 * size_of::<Call>() as u64, (end - k) as u64, found.wrapping_sub(base), found_at + o, size_at + o, outcome + o, out, (marks + k * MARKS) as u64, new + (k * MARKS * size_of::<Mark>()) as u64];
                g.run("x_expand", end - k, &args)?;
                k = end;
            }
            Ok(())
        };
        run(0)?;
        let made = total(size_at, count)?;
        let results = g.alloc((made * size_of::<Word>()).max(1))?;
        run(results)?;

        let (c, covered, at) = (count as u64, g.zeros(n + 2)?, g.zeros(n + 1)?);
        g.run("r_cover", count, &[w, calls, c, outcome, covered])?;
        g.scan(covered, n + 2, sum)?;
        g.run("r_plain", n, &[covered, len, at])?;
        g.run("r_sizes", count, &[calls, c, outcome, size_at, at])?;
        let size = total(at, n)?;
        let (out, owner) = (g.alloc(size * size_of::<Word>())?, g.alloc(4 * made.max(1))?);
        g.run("r_copy", n, &[w, len, covered, at, out])?;
        g.run("r_place", count, &[w, calls, c, outcome, size_at, at, out])?;
        if made > 0 {
            g.run("r_owner", made, &[size_at, c, made as u64, owner])?;
            g.run("r_results", made, &[results, owner, made as u64, calls, size_at, at, out])?;
        }
        let (list, outcome, sizes) = (g.download::<Call>(calls, count)?, g.download::<u32>(outcome, count)?, g.download::<u32>(size_at, count + 1)?);
        let list = list.iter().enumerate().map(|(k, x)| Expansion { start: x.start, args: x.args, rules: x.rules, outcome: outcome[k], size: sizes[k + 1] - sizes[k] });
        Ok((g.download(out, size)?, list.collect(), g.download(new, MARKS * count)?))
    }
}

/// Adds a file to the text. Returns where it starts, and its words with their places in the text, but partners in the file.
pub fn append(text: &mut Text, file: &str, read: impl Fn(&str) -> Vec<Word>) -> (u32, Vec<Word>) {
    let base = text.bytes.len() as u32;
    text.starts.push(base);
    text.bytes.extend(file.as_bytes());
    text.bytes.push(END_BYTE);
    (base, read(file).iter().map(|w| Word { start: w.start + base, end: w.end + base, ..*w }).collect())
}

/// The macros that other crates can use, each like a file of its own, for words that come after `at` others
pub fn exported(text: &Text, words: &[Word], from: usize, at: usize) -> Vec<Word> {
    let is = |i: usize, t: &str| words.get(i).is_some_and(|w| &text.bytes[w.start as usize..w.end as usize] == t.as_bytes());
    let code = |i: usize| words.get(i).map_or(0, |w| w.code);
    let (mut out, mut i) = (vec![], from);
    while i < words.len() {
        let open = match () {
            _ if is(i, "macro_rules") && code(i + 1) == '!' as u32 => i + 3,
            _ if code(i) == '!' as u32 && i > from && code(i - 1) != '#' as u32 => i + 1, // a call that is left
            _ => { i += 1; continue }
        };
        let last = words.get(open).map_or(u32::MAX, |w| w.partner);
        if last == u32::MAX || (last as usize) < open { i += 1; continue } // or the type !, before a closing bracket
        let (mut start, mut public) = (i, false);
        while open == i + 3 && start > from + 1 && code(start - 1) == ']' as u32 {
            let k = words[start - 1].partner as usize;
            if k <= from || code(k - 1) != '#' as u32 { break }
            public |= is(k + 1, "macro_export");
            start = k - 1;
        }
        if public {
            let here = (at + out.len()) as u32;
            out.extend(words[start..=last as usize].iter().map(|w| Word { partner: if w.partner == u32::MAX { w.partner } else { w.partner - start as u32 + here }, ..*w }));
            out.push(Word { start: words[last as usize].end, end: words[last as usize].end, code: END, partner: u32::MAX, mark: 0 });
        }
        i = last as usize + 1;
    }
    out
}
/// The code of the word at the end of a file
pub const END: u32 = 255;
/// The code of the invisible bracket before what a macro became (`G_RESULT`)
const RESULT: u32 = 424;

/// The value of a string, or of concat! and env! with strings
fn string_of(words: &[&str]) -> Option<String> {
    match words {
        [s] => s.strip_prefix('"')?.strip_suffix('"').map(String::from),
        ["env", "!", _, name, _] => std::env::var(name.trim_matches('"')).ok(),
        ["concat", "!", _, inside @ .., _] => {
            let (mut all, mut from, mut depth) = (String::new(), 0, 0);
            for (i, w) in inside.iter().chain([&","]).enumerate() {
                match *w { "(" | "[" | "{" => depth += 1, ")" | "]" | "}" => depth -= 1, _ => () }
                if *w != "," || depth > 0 { continue }
                if from < i { all += &string_of(&inside[from..i])? }
                from = i + 1;
            }
            Some(all)
        }
        _ => None,
    }
}

/// The files of a program: `mod name;` becomes the contents of its file, in brackets.
pub struct Modules {
    /// For brackets around files, which have the start of their text: where their modules are, and the file itself
    files: HashMap<u32, (PathBuf, PathBuf)>,
    /// Those that were not found
    pub missing: Vec<PathBuf>,
}

impl Modules {
    pub fn new(root: &Path) -> Modules {
        let dir = root.parent().unwrap_or(Path::new("")).to_path_buf();
        Modules { files: HashMap::from([(u32::MAX, (dir.clone(), dir))]), missing: vec![] }
    }

    /// Loads all files that are missing in the program, which starts at word `from`, and then those that are missing in them only
    /// in the next call, after conditions were evaluated. `read` returns the words of some text, as macros see them. Returns how
    /// many files were loaded.
    pub fn load(&mut self, text: &mut Text, words: &mut Vec<Word>, from: usize, read: impl Fn(&str) -> Vec<Word>) -> usize {
        let code = |i: usize| words.get(i).map_or(0, |w| w.code);
        let source = |text: &Text, i: usize| String::from_utf8_lossy(&text.bytes[words[i].start as usize..words[i].end as usize]).into_owned();
        let opens = |c: u32| [b'(', b'[', b'{'].contains(&(c as u8)) && c < 128;
        let mut around = vec![(words.len(), self.files[&u32::MAX].clone())]; // where it ends, and as in `files`
        let mut new: Vec<(std::ops::Range<usize>, Vec<Word>)> = vec![]; // what replaces these words
        // #[path = ".."] of the module whose `mod` is at k, before pub or pub(..)
        let path_of = |text: &Text, mut k: usize| {
            let mut path = None;
            if k > 0 && code(k - 1) == ')' as u32 { k = words[k - 1].partner as usize }
            if k > 0 && source(text, k - 1) == "pub" { k -= 1 }
            while k > 0 && code(k - 1) == ']' as u32 {
                let open = words[k - 1].partner as usize;
                if source(text, open + 1) == "path" && code(open + 2) == '=' as u32 { path = Some(source(text, open + 3).trim_matches('"').to_string()) }
                k = open - 1;
            }
            path
        };
        let mut i = from;
        while i < words.len() {
            while around.len() > 1 && around.last().unwrap().0 <= i { around.pop(); }
            let w = words[i];
            // The arguments of calls and the rules of macros are not part of the program yet.
            let include = i >= 2 && code(i - 1) == '!' as u32 && source(text, i - 2) == "include" && opens(w.code) && w.partner != u32::MAX;
            let parts: Vec<String> = if include { (i + 1..w.partner as usize).map(|k| source(text, k)).collect() } else { vec![] };
            if let Some(p) = string_of(&parts.iter().map(|p| &p[..]).collect::<Vec<_>>()) {
                let p = around.last().unwrap().1.1.join(p);
                match std::fs::read_to_string(&p) {
                    Ok(t) => {
                        let parent = p.parent().unwrap().to_path_buf();
                        let all = self.splice(text, &t, (parent.clone(), parent), [RESULT, RESULT + 1], &read);
                        let end = w.partner as usize + 1;
                        new.push((i - 2..end + (code(end) == ';' as u32) as usize, all));
                    }
                    Err(_) if !self.missing.contains(&p) => self.missing.push(p),
                    Err(_) => (),
                }
            }
            if opens(w.code) && w.partner != u32::MAX && i >= 2 && (code(i - 1) == '!' as u32 && code(i - 2) != '#' as u32 || i >= 3 && code(i - 2) == '!' as u32 && source(text, i - 3) == "macro_rules") {
                i = w.partner as usize + 1;
                continue;
            }
            if (w.code == '{' as u32 || w.code == RESULT) && w.partner != u32::MAX {
                if let Some(f) = self.files.get(&w.start).filter(|_| w.start == w.end) { around.push((w.partner as usize, f.clone())) }
                else if w.code != RESULT && i >= 2 && source(text, i - 2) == "mod" {
                    let here = around.last().unwrap();
                    let (dir, file) = here.1.clone();
                    let inside = match path_of(text, i - 2) {
                        Some(p) => { let d = if self.in_file(here) { file.join(p) } else { dir.join(p) }; (d.clone(), d) }
                        None => (dir.join(source(text, i - 1).trim_start_matches("r#")), file),
                    };
                    around.push((w.partner as usize, inside));
                }
            }
            if w.code == ';' as u32 && i >= 2 && source(text, i - 2) == "mod" {
                let name = source(text, i - 1).trim_start_matches("r#").to_string();
                let (dir, file) = &around.last().unwrap().1;
                let path = path_of(text, i - 2);
                let tries = match &path {
                    // In a module that is not a file, it is relative to the directory of that one.
                    Some(p) => vec![if self.in_file(around.last().unwrap()) { file.join(p) } else { dir.join(p) }],
                    None => vec![dir.join(format!("{name}.rs")), dir.join(&name).join("mod.rs")],
                };
                let Some((found, t)) = tries.iter().find_map(|p| Some((p.clone(), std::fs::read_to_string(p).ok()?))) else {
                    if !self.missing.contains(&tries[0]) { self.missing.push(tries[0].clone()) }
                    i += 1;
                    continue;
                };
                let parent = found.parent().unwrap().to_path_buf();
                let inside = if path.is_some() || found.ends_with("mod.rs") { parent.clone() } else { dir.join(&name) };
                let all = self.splice(text, &t, (inside, parent), ['{' as u32, '}' as u32], &read);
                new.push((i..i + 1, all));
            }
            i += 1;
        }
        if new.is_empty() { return 0 }
        let (mut at, mut count) = (Vec::with_capacity(words.len()), 0);
        let (mut next, mut skip) = (new.iter().peekable(), 0);
        for i in 0..words.len() {
            at.push(count);
            if let Some((r, a)) = next.next_if(|n| n.0.start == i) { count += a.len() as u32; skip = r.end }
            count += (i >= skip) as u32;
        }
        let (mut out, mut next, mut skip) = (Vec::with_capacity(count as usize), new.iter().peekable(), 0);
        let moved = |w: &Word, by: &dyn Fn(u32) -> u32| Word { partner: if w.partner == u32::MAX { w.partner } else { by(w.partner) }, ..*w };
        for (i, w) in words.iter().enumerate() {
            if let Some((r, a)) = next.next_if(|n| n.0.start == i) { out.extend(a.iter().map(|w| moved(w, &|p| p + at[i]))); skip = r.end }
            if i >= skip { out.push(moved(w, &|p| at[p as usize])) }
        }
        *words = out;
        new.len()
    }

    /// Whether this place (as in `load`) is directly in a file, and not in a module inside of it
    fn in_file(&self, place: &(usize, (PathBuf, PathBuf))) -> bool { self.files.values().any(|f| f.0 == place.1.0) }
    /// The words of a file, in brackets. dirs: as in `files`
    fn splice(&mut self, text: &mut Text, t: &str, dirs: (PathBuf, PathBuf), brackets: [u32; 2], read: impl Fn(&str) -> Vec<Word>) -> Vec<Word> {
        let t = t.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let (base, mut list) = append(text, &t, read);
        self.files.insert(base, dirs);
        list.pop(); // the end of the file
        let mut all = vec![Word { start: base, end: base, code: brackets[0], partner: list.len() as u32 + 1, mark: 0 }];
        all.extend(list.iter().map(|w| Word { partner: if w.partner == u32::MAX { w.partner } else { w.partner + 1 }, ..*w }));
        let end = text.bytes.len() as u32 - 1;
        all.push(Word { start: end, end, code: brackets[1], partner: 0, mark: 0 });
        all
    }
}
