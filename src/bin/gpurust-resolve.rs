//! `gpurust-resolve [--cpu] <folder>/<name> <standard library>`: resolves the imports of a crate, and compares the names in all its modules
//! with those that rustc finds. The folder has the arguments and `cfg` of every rustc as .args and .cfg files.
//! Names that only derive macros and other proc macros make are missing. `MISSING` is how many there can be.
#![feature(rustc_private)]
extern crate rustc_ast;
extern crate rustc_driver;
extern crate rustc_hir;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;
use rustc_codegen_gpu::{lexer::{GpuLexer, Item, Tables, Word, items_of, syntax_cpu}, lexer_check::*, names::*, world::*};
use rustc_hir::{def::*, def_id::*};
use rustc_middle::ty::{TyCtxt, Visibility};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const SPACES: [&str; 3] = ["type", "value", "macro"];
fn space<T>(res: &Res<T>) -> Option<usize> { res.ns().map(|n| match n { Namespace::TypeNS => 0, Namespace::ValueNS => 1, Namespace::MacroNS => 2 }) }

/// Everything that other crates export, from their metadata
struct Other { all: Foreign, modules: HashMap<DefId, u32>, queue: Vec<DefId>, things: HashMap<Res<!>, u32>, names: Vec<String> }

impl Other {
    fn scope(&mut self, thing: u32) -> u32 {
        let k = self.all.scopes.len() as u32;
        self.all.scopes.push(Scope { parent: NONE, normal: k, thing, vis: PUBLIC });
        k
    }
    fn thing(&mut self, res: Res<!>) -> u32 {
        if let Some(k) = self.things.get(&res) { return *k }
        let k = self.names.len() as u32;
        self.things.insert(res, k);
        self.names.push(format!("{res:?}"));
        self.all.module_of.push(NONE);
        if let Res::Def(DefKind::Mod | DefKind::Enum | DefKind::Trait, id) = res {
            self.all.module_of[k as usize] = self.scope(k);
            self.modules.insert(id, self.all.module_of[k as usize]);
            self.queue.push(id);
        }
        k
    }
    fn add(&mut self, module: u32, name: &str, res: Res<!>) {
        let Some(s) = space(&res) else { return };
        let mut what = [NONE; 3];
        what[s] = self.thing(res);
        self.all.entries.push(Entry { name: name_hash(name), module, kind: 0, vis: PUBLIC, what });
    }
    fn crate_root(&mut self, c: CrateNum) -> u32 { let k = self.thing(Res::Def(DefKind::Mod, c.as_def_id())); self.all.module_of[k as usize] }
}

fn other_crates(tcx: TyCtxt, crates: &[String], edition: u32, no_std: bool) -> Other {
    let mut o = Other { all: Foreign::default(), modules: HashMap::new(), queue: vec![], things: HashMap::new(), names: vec![] };
    let places = [(); 3].map(|_| o.scope(NONE));
    let same = |a: &Path, b: &Path| a.file_name() == b.file_name();
    let mut found: BTreeMap<String, CrateNum> = BTreeMap::new();
    for c in tcx.crates(()) {
        let name = tcx.crate_name(*c).to_string();
        if matches!(&name[..], "std" | "core" | "alloc" | "proc_macro" | "test") || !found.contains_key(&name) { found.insert(name, *c); }
    }
    let known: Vec<&str> = if no_std { vec!["core"] } else { vec!["std", "core"] };
    for name in known { if let Some(c) = found.get(name) { o.add(places[1], name, Res::Def(DefKind::Mod, c.as_def_id())) } }
    for (name, e) in tcx.sess.opts.externs.iter() {
        let files: Vec<PathBuf> = e.files().into_iter().flatten().map(|f| f.original().clone()).collect();
        let c = tcx.crates(()).iter().find(|c| { let s = tcx.used_crate_source(**c); s.paths().any(|p| files.iter().any(|f| same(f, p))) });
        // proc_macro has no file.
        let Some(c) = c.or(found.get(name).filter(|_| files.is_empty())).copied() else { continue }; // or it is not used
        found.insert(name.clone(), c);
        o.add(places[1], name, Res::Def(DefKind::Mod, c.as_def_id()));
    }
    for (name, c) in &found { o.add(places[0], name, Res::Def(DefKind::Mod, c.as_def_id())) }
    for p in rustc_hir::PrimTy::ALL { o.add(places[2], p.name_str(), Res::PrimTy(p)) }
    o.all.crate_root = crates.iter().map(|n| found.get(n).map_or(NONE, |c| o.crate_root(*c))).collect();
    while let Some(id) = o.queue.pop() {
        let module = o.modules[&id];
        let main = tcx.module_children(id).iter();
        for c in main { if c.vis.is_public() { o.add(module, c.ident.as_str(), c.res) } }
    }
    // std::prelude::rust_20xx
    let mut prelude = found.get(if no_std { "core" } else { "std" }).map(|c| c.as_def_id());
    for name in ["prelude", &format!("rust_{edition}")] {
        prelude = prelude.and_then(|p| tcx.module_children(p).iter().find(|c| c.ident.as_str() == name && matches!(c.res, Res::Def(DefKind::Mod, _)))).map(|c| c.res.def_id());
    }
    let prelude = prelude.and_then(|p| o.modules.get(&p).copied()).unwrap_or(places[2]);
    o.all.places = Places { root: 0, all_crates: places[0], extern_prelude: places[1], prelude, primitives: places[2] };
    // rustc adds `extern crate std` or core to every crate. Globs only see it in the 2015 edition.
    let first = if no_std { "core" } else { "std" };
    if let Some(c) = found.get(first).filter(|_| edition == 2015) {
        let root = o.all.scopes.len() as u32;
        o.add(root, first, Res::Def(DefKind::Mod, c.as_def_id()));
        o.all.entries.last_mut().unwrap().vis = root;
    }
    o.all.module_of.push(NONE); // the root of this crate
    o.names.push("crate".into());
    o
}

struct Compare { cpu: bool, base: PathBuf, library: Vec<PathBuf>, result: i32 }

impl rustc_driver::Callbacks for Compare {
    fn after_expansion<'tcx>(&mut self, _: &rustc_interface::interface::Compiler, tcx: TyCtxt<'tcx>) -> rustc_driver::Compilation {
        self.result = self.compare(tcx);
        rustc_driver::Compilation::Stop
    }
}

/// Everything about a name, as text: module, name, space, and what it is. Then who can see it.
type Listed = BTreeMap<(String, String, usize, String), String>;

impl Compare {
    /// Compares the syntax tree of the expanded crate with rustc's. Returns how many items differ.
    fn syntax(&self, theirs: Vec<Branch>, world: &World, from: usize) -> usize {
        let (_, words) = world.words.split_at(from);
        // As if there was nothing before the crate
        let words: Vec<Word> = words.iter().map(|w| Word { partner: if w.partner == NONE { NONE } else { w.partner - from as u32 }, ..*w }).collect();
        let time = std::time::Instant::now();
        let items: Vec<Item> = items_of(&words);
        let syntax = syntax_cpu(&world.text, &words, &items);
        let on_cpu = time.elapsed();
        if !self.cpu {
            let g = GpuLexer::new(Tables::new()).unwrap_or_else(|e| fail(e));
            let run = || g.parse_words(&world.text, &words).unwrap_or_else(|e| fail(e));
            run();
            let time = std::time::Instant::now();
            let gpu = run();
            println!("Syntax: CPU {:.1} ms, GPU {:.1} ms", on_cpu.as_secs_f64() * 1e3, time.elapsed().as_secs_f64() * 1e3);
            if gpu.0 != items || gpu.1 != syntax { fail("DIFFERENT syntax on the GPU") }
        }
        let mut left = 0;
        for (w, _) in syntax.bad.iter().enumerate().filter(|b| *b.1 != 0) { left += 1; println!("no syntax: {}", concat(&world.text, &words[w..(w + 60).min(words.len())])); }
        let mut count: HashMap<String, (i32, Vec<u32>)> = HashMap::new();
        let mut nodes = 0;
        let (mut only_ours, mut only_theirs) = (vec![], vec![]);
        for (b, w) in branches(&world.text, &words, &syntax, &items) { nodes += b.size(); let c = count.entry(b.to_string()).or_default(); c.0 += 1; c.1.push(w); only_ours.push((b, w)); }
        for b in theirs { match count.get_mut(&b.to_string()) { Some(c) if c.0 > 0 => c.0 -= 1, _ => only_theirs.push(b) } }
        only_ours.retain(|b| { let c = count.get_mut(&b.0.to_string()).unwrap(); c.0 -= 1; c.0 >= 0 });
        for (i, (b, w)) in only_ours.iter().enumerate() {
            let close = only_theirs.get(i).map_or("nothing".into(), |t| b.difference(t));
            println!("different syntax: {} IN {}", close.chars().take(400).collect::<String>(), concat(&world.text, &words[*w as usize..(*w as usize + 60).min(words.len())]));
        }
        println!("{nodes} nodes in {} items, {left} groups without syntax: {} items only by rustc, {} only here", items.len(), only_theirs.len(), only_ours.len());
        left + only_ours.len().max(only_theirs.len())
    }
    fn compare(&self, tcx: TyCtxt) -> i32 {
        let tree = branches_rustc(&tcx.resolver_for_lowering().1.borrow()); // other queries remove it
        // What rustc found
        let local = |id: DefId| {
            let path = tcx.def_path(id).to_string_no_crate_verbose();
            // Without numbers of things with the same path
            format!("crate{}", path.split("::").filter(|p| !p.starts_with("{extern")).map(|p| p.split_once('#').map_or(p, |x| if p.starts_with('{') { p } else { x.0 })).collect::<Vec<_>>().join("::"))
        };
        let (mut theirs, mut unclear): (Listed, BTreeSet<(String, String)>) = Default::default();
        let resolutions = tcx.resolutions(());
        let text_of = |res: Res<!>| match res.opt_def_id() {
            Some(id) if id.is_local() => local(id),
            _ => format!("{res:?}"),
        };
        for m in tcx.iter_local_def_id() {
            // Not those inside of functions
            let mut around = m;
            while let Some(p) = tcx.opt_local_parent(around) { around = p; if tcx.def_kind(p) != DefKind::Mod { break } }
            if around.to_def_id() != CRATE_DEF_ID.to_def_id() { continue }
            for c in resolutions.module_children.get(&m).into_iter().flatten() {
                let Some(s) = space(&c.res).filter(|_| c.ident.as_str() != "_") else { continue };
                let vis = match c.vis { Visibility::Public => "pub".into(), Visibility::Restricted(m) => local(m.to_def_id()) };
                theirs.insert((local(m.to_def_id()), c.ident.name.to_string(), s, text_of(c.res)), vis);
            }
            for c in resolutions.ambig_module_children.get(&m).into_iter().flatten() { unclear.insert((local(m.to_def_id()), c.main.ident.name.to_string())); }
        }

        // The same here
        let crates = Compiled::read(self.base.parent().unwrap());
        let (name, mut needed) = (self.base.file_name().unwrap().to_string_lossy(), vec![]);
        let source = crates.source(&name);
        let mut world = World::new(&self.library, true, &source.set);
        crates.needs(&name, &mut needed);
        for n in &needed { world.depend(&crates.source(n)) }
        let (from, _) = world.expand(&source, |_, _| ());
        let syntax = self.syntax(tree, &world, from);
        let mut names: Vec<String> = ["core", "std"].map(String::from).into();
        names.extend(world.crates[2..world.crates.len() - 1].iter().map(|c| String::from_utf8_lossy(&world.text.bytes[c.start as usize..][..c.name_size as usize]).into_owned()));
        let other = other_crates(tcx, &names, source.edition, world.crates.last().unwrap().no_std != 0);
        let word = |w: u32| { let w = world.words[w as usize]; std::str::from_utf8(&world.text.bytes[w.start as usize..w.end as usize]).unwrap().trim_start_matches("r#").to_string() };
        let mut asked: Vec<(u32, String)> = vec![];
        let time = std::time::Instant::now();
        let resolved = resolve_cpu(&world.text, &world.words, from, &world.crates, &other.all, &mut |r| {
            // Every name that a module could have: its own, and those of the modules that it has glob imports of
            let root = other.all.scopes.len();
            let mut own: Vec<BTreeSet<u64>> = vec![BTreeSet::new(); r.scopes.len()];
            for e in r.entries.iter().filter(|e| e.kind != 2) { own[e.module as usize].insert(e.name); }
            let mut spelled: HashMap<u64, String> = HashMap::new();
            for w in &world.words[from..] { let t = std::str::from_utf8(&world.text.bytes[w.start as usize..w.end as usize]).unwrap_or(""); spelled.entry(name_hash(t)).or_insert_with(|| t.trim_start_matches("r#").into()); }
            for (_, name, _, _) in theirs.keys() { spelled.entry(name_hash(name)).or_insert_with(|| name.clone()); }
            loop {
                let mut more = false;
                for (e, m) in r.entries.iter().zip(&r.meanings).filter(|(e, m)| e.kind == 2 && m.res[0] != NONE) {
                    let to = r.module_of(m.res[0], &other.all);
                    if to == NONE || to == e.module { continue }
                    let new: Vec<u64> = own[to as usize].difference(&own[e.module as usize]).copied().collect();
                    more |= !new.is_empty();
                    own[e.module as usize].extend(new);
                }
                if !more { break }
            }
            for m in root..r.scopes.len() { for n in &own[m] { asked.push((m as u32, spelled.get(n).cloned().unwrap_or_else(|| "?".into()))) } }
            asked.iter().map(|(m, n)| Query { name: name_hash(n), module: *m, pad: 0 }).collect()
        });
        let on_cpu = time.elapsed();
        let Some(r) = resolved else { println!("left to rustc"); return 1 };
        if !self.cpu {
            let queries: Vec<Query> = asked.iter().map(|(m, n)| Query { name: name_hash(n), module: *m, pad: 0 }).collect();
            let g = GpuNames::new().unwrap_or_else(|e| fail(e));
            let run = || g.resolve(&world.text, &world.words, from, &world.crates, &other.all, &queries).unwrap_or_else(|e| fail(e));
            run();
            let time = std::time::Instant::now();
            let gpu = run();
            println!("Names: CPU {:.1} ms with the questions, GPU {:.1} ms", on_cpu.as_secs_f64() * 1e3, time.elapsed().as_secs_f64() * 1e3);
            let Some(g) = gpu else { fail("left to rustc on the GPU") };
            for (what, same) in [("items", g.items == r.items), ("modules", g.scopes == r.scopes && g.item_scope == r.item_scope && g.own_scope == r.own_scope), ("entries", g.entries == r.entries),
                ("imports", g.meanings == r.meanings), ("names", g.answers == r.answers), ("rounds", g.rounds == r.rounds)] { if !same { fail(format!("DIFFERENT {what} on the GPU")) } }
        }
        let mut path = vec![String::from("?"); r.scopes.len()];
        path[other.all.scopes.len()] = "crate".into();
        let things = other.names.len() as u32;
        let mut called: HashMap<u32, String> = HashMap::new();
        for (i, item) in r.items.iter().enumerate() {
            if r.item_scope[i] == NONE || item.name == NONE { continue }
            let p = format!("{}::{}", path[r.item_scope[i] as usize], word(item.name));
            if r.own_scope[i] != NONE { path[r.own_scope[i] as usize] = p.clone() }
            called.insert(things + 2 * item.name, p);
        }
        for e in &r.entries[other.all.entries.len()..] {
            if e.kind != 0 { continue }
            for w in e.what.into_iter().filter(|w| *w != NONE) {
                let w = (w - things) / 2;
                called.entry(things + 2 * w).or_insert_with(|| format!("{}::{}", path[e.module as usize], word(w)));
            }
        }
        let what = |t: u32| if t < things { other.names[t as usize].clone() } else if (t - things) % 2 == 1 { format!("{}::{{constructor#0}}", called.get(&(t - 1)).map_or("?", |s| s)) } else { called.get(&t).cloned().unwrap_or_else(|| format!("? {}", word((t - things) / 2))) };
        let (mut ours, mut also): (Listed, BTreeSet<(String, String)>) = Default::default();
        for ((m, name), (a, several)) in asked.iter().zip(&r.answers) {
            for s in 0..3 {
                if a.res[s] == NONE { continue }
                if several >> s & 1 != 0 { also.insert((path[*m as usize].clone(), name.clone())); }
                ours.insert((path[*m as usize].clone(), name.clone(), s, what(a.res[s])), if a.vis[s] == PUBLIC { "pub".into() } else { path[a.vis[s] as usize].clone() });
            }
        }
        for name in ["std", "core"] { theirs.retain(|k, _| (&k.0[..], &k.1[..], k.2) != ("crate", name, 0) || ours.contains_key(k)) }
        let clear = |k: &(String, String, usize, String)| !unclear.contains(&(k.0.clone(), k.1.clone()));
        let (mut missing, mut extra, mut vis) = (0, 0, 0);
        for (m, n) in unclear.symmetric_difference(&also) { extra += 1; println!("not clear only {}: {n} in {m}", if also.contains(&(m.clone(), n.clone())) { "here" } else { "for rustc" }) }
        let show = |who: &str, k: &(String, String, usize, String), v: &str| println!("{who}: {} in {}, {}: {} ({v})", k.1, k.0, SPACES[k.2], k.3);
        for (k, v) in theirs.iter().filter(|(k, _)| clear(k)) {
            match ours.get(k) { None => { missing += 1; show("only rustc", k, v) } Some(o) if o != v => { vis += 1; show(&format!("visible in {o}"), k, v) } _ => () }
        }
        for (k, v) in ours.iter().filter(|(k, _)| clear(k)) { if !theirs.contains_key(k) { extra += 1; show("only here", k, v) } }
        let imports = r.entries.iter().filter(|e| e.kind != 0).count();
        println!("{} names in {} modules, {imports} imports in {} rounds: {missing} only by rustc, {extra} only here, {vis} with another visibility; {} stand for several things",
            theirs.len(), r.scopes.len() - other.all.scopes.len(), r.rounds, unclear.len());
        (syntax > 0 || extra > 0 || vis > 0 || theirs.is_empty() || missing > std::env::var("MISSING").ok().and_then(|m| m.parse().ok()).unwrap_or(0)) as i32
    }
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let cpu = args.next_if(|a| a == "--cpu").is_some();
    let full = |p: String| std::path::absolute(p).unwrap();
    let base = full(args.next().expect("crate"));
    let mut library = vec![];
    args.for_each(|a| find(&full(a), &mut library));
    let compiled = Compiled::read(base.parent().unwrap()).args.remove(&*base.file_name().unwrap().to_string_lossy()).expect("arguments of the crate");
    std::env::set_current_dir(&compiled[0]).unwrap_or_else(|e| fail(e));
    let args: Vec<String> = ["rustc".to_string()].into_iter().chain(compiled[1..].iter().cloned()).collect();
    let mut compare = Compare { cpu, base, library, result: 1 };
    let _ = rustc_driver::catch_with_exit_code(|| rustc_driver::compiler_entrypoint(&args, &mut compare));
    std::process::exit(compare.result);
}
