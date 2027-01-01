//! `gpurust-resolve [--cpu] <folder>/<name> <standard library>`: resolves the imports of a crate, and compares the names in all its modules
//! with those that rustc finds. The folder has the arguments and `cfg` of every rustc as .args and .cfg files.
//! Names that only derive macros and other proc macros make are missing. `MISSING` is how many there can be.
#![feature(rustc_private)]
extern crate rustc_ast;
extern crate rustc_data_structures;
extern crate rustc_driver;
extern crate rustc_hir;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;
use rustc_codegen_gpu::{lexer::{GpuLexer, Item, Tables, Word, Syntax, items_of, syntax_cpu}, lexer_check::*, names::*, world::*};
use rustc_hir::{def::*, def_id::*};
use rustc_middle::ty::{TyCtxt, Visibility};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const SPACES: [&str; 3] = ["type", "value", "macro"];
fn space<T>(res: &Res<T>) -> Option<usize> { res.ns().map(|n| match n { Namespace::TypeNS => 0, Namespace::ValueNS => 1, Namespace::MacroNS => 2 }) }

/// Everything that other crates export, from their metadata
struct Other { all: Foreign, macros: Vec<(u32, u32, String)>, modules: HashMap<DefId, u32>, queue: Vec<DefId>, things: HashMap<Res<!>, u32>, names: Vec<String> }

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
        self.all.macro_word.push(NONE);
        self.all.constant.push(matches!(res, Res::Def(DefKind::Const { .. } | DefKind::AssocConst { .. } | DefKind::Ctor(_, CtorKind::Const), _)) as u32);
        if let Res::Def(DefKind::Mod | DefKind::Enum | DefKind::Trait, id) = res {
            self.all.module_of[k as usize] = self.scope(k);
            // Names that enums and traits do not have need types.
            if !matches!(res, Res::Def(DefKind::Mod, _)) { self.all.scopes.last_mut().unwrap().normal = NONE }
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

/// crates: the files that they were compiled to, or for those of the standard library their names
fn other_crates(tcx: TyCtxt, crates: &[String], edition: u32, no_std: bool) -> Other {
    let mut o = Other { all: Foreign::default(), modules: HashMap::new(), queue: vec![], things: HashMap::new(), names: vec![], macros: vec![] };
    let places = [(); 4].map(|_| o.scope(NONE));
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
    let compiled: Vec<Option<CrateNum>> = crates.iter().map(|n| {
        let from_file = tcx.crates(()).iter().find(|c| tcx.used_crate_source(**c).paths().any(|p| p.file_name().is_some_and(|f| f.to_string_lossy() == n[..])));
        from_file.or(found.get(n)).copied()
    }).collect();
    o.all.crate_root = compiled.iter().map(|c| c.map_or(NONE, |c| o.crate_root(c))).collect();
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
    for (res, k) in &o.things {
        let Res::Def(DefKind::Macro(..), id) = res else { continue };
        // alloc is part of core here.
        let c = if tcx.crate_name(id.krate).as_str() == "alloc" { Some(0) } else { compiled.iter().position(|c| *c == Some(id.krate)) };
        if let Some(c) = c { o.macros.push((*k, c as u32, tcx.item_name(*id).to_string())) }
    }
    o.all.module_of.push(NONE); // the root of this crate
    o.all.macro_word.push(NONE);
    o.all.constant.push(0);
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
    /// Parses the expanded crate: its words, items and syntax tree
    fn parse(&self, world: &World, from: usize) -> (Vec<Word>, Vec<Item>, Syntax) {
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
        (words, items, syntax)
    }
    /// Compares the syntax tree of the expanded crate, and what its paths stand for, with rustc's. Returns how many items differ.
    fn syntax(&self, theirs: Vec<Branch>, world: &World, (words, items, syntax): &(Vec<Word>, Vec<Item>, Syntax), means: &dyn Fn(u32) -> String) -> usize {
        let mut left = 0;
        for (w, _) in syntax.bad.iter().enumerate().filter(|b| *b.1 != 0) { left += 1; println!("no syntax: {}", concat(&world.text, &words[w..(w + 60).min(words.len())])); }
        let mut count: HashMap<String, (i32, Vec<u32>)> = HashMap::new();
        let mut nodes = 0;
        let (mut only_ours, mut only_theirs) = (vec![], vec![]);
        for (b, w) in branches(&world.text, words, syntax, items, means) { nodes += b.size(); let c = count.entry(b.to_string()).or_default(); c.0 += 1; c.1.push(w); only_ours.push((b, w)); }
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
        // Names of things inside of bodies, where the path does not tell which one it is
        let in_body = |id: DefId| { let mut p = id; while let Some(up) = tcx.opt_parent(p) { p = up; if matches!(tcx.def_kind(p), DefKind::Fn | DefKind::AssocFn | DefKind::Const | DefKind::AssocConst | DefKind::Static { .. } | DefKind::AnonConst | DefKind::Closure) { return true } } false };
        let owner = |id: DefId| match tcx.def_kind(id) { DefKind::Impl { .. } => "impl".into(), _ => tcx.opt_item_name(id).map_or("?".into(), |n| n.to_string()) };
        // Other queries remove the tree.
        let (tree, no_std) = {
            let (resolver, krate) = (tcx.resolver_for_lowering().0.borrow(), tcx.resolver_for_lowering().1.borrow());
            let labels: rustc_data_structures::unord::UnordMap<_, _> = resolver.owners.items().flat_map(|(_, o)| o.label_res_map.items().map(|(a, b)| (*a, *b))).collect();
            let lifetimes: rustc_data_structures::unord::UnordMap<_, _> = resolver.owners.items().flat_map(|(_, o)| o.lifetimes_res_map.items().map(|(a, b)| (*a, *b))).collect();
            let params: rustc_data_structures::unord::UnordMap<_, _> = resolver.owners.items().flat_map(|(_, o)| o.node_id_to_def_id.items().map(|(a, b)| (b.to_def_id(), *a))).collect();
            // The item that has a parameter
            let around = |id| {
                let mut of = tcx.parent(id);
                while matches!(tcx.def_kind(of), DefKind::Closure | DefKind::AnonConst | DefKind::OpaqueTy | DefKind::Field | DefKind::Variant) { of = tcx.parent(of) }
                owner(of)
            };
            let param_name = |id, numbers: &HashMap<_, String>| params.get(&id).and_then(|p| numbers.get(p)).cloned().unwrap_or("?".into());
            let means = |id, numbers: &HashMap<_, String>| {
                if let Some(to) = labels.get(&id) { return format!("={}", numbers.get(to).map_or("?", |s| s)) }
                match lifetimes.get(&id) {
                    Some(rustc_middle::middle::resolve::LifetimeRes::Static) => return "=static+0".into(),
                    Some(rustc_middle::middle::resolve::LifetimeRes::Param { param, .. }) => {
                        return format!("={} of {}+0", param_name(param.to_def_id(), numbers), around(param.to_def_id()))
                    }
                    _ => {}
                }
                let Some(r) = resolver.partial_res_map.get(&id) else { return String::new() };
                let what = match r.base_res() {
                    Res::Local(id) => numbers.get(&id).cloned().unwrap_or("self".into()),
                    Res::Def(DefKind::TyParam | DefKind::ConstParam, id) => format!("{} of {}", param_name(id, numbers), around(id)),
                    Res::SelfTyParam { trait_ } => format!("Self of {}", owner(trait_)),
                    Res::SelfTyAlias { alias_to, .. } => format!("Self of {}", owner(alias_to)),
                    Res::SelfCtor(of) => format!("constructor of {}", owner(of)),
                    Res::Def(DefKind::Ctor(..), id) if id.is_local() && in_body(id) => format!("in a body: {}()", tcx.item_name(tcx.parent(id))),
                    Res::Def(DefKind::Mod, id) if id == CRATE_DEF_ID.to_def_id() && r.unresolved_segments() > 0 => "type".into(),
                    Res::Def(_, id) if id.is_local() && in_body(id) => format!("in a body: {}", tcx.item_name(id)),
                    Res::Def(kind, id) => text_of(Res::Def(kind, id)),
                    Res::PrimTy(p) => text_of(Res::PrimTy(p)),
                    other => format!("{other:?}"),
                };
                format!("={what}+{}", r.unresolved_segments())
            };
            (branches_rustc(&krate, &means), krate.attrs.iter().any(|a| a.has_name(rustc_span::sym::no_std)))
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
        let mut world = World::new(&self.library, self.cpu, &source.set);
        crates.needs(&name, &mut needed);
        for n in &needed { world.depend(&crates.source(n)) }
        let mut other = other_crates(tcx, &world.files, source.edition, no_std);
        let known = world.macros();
        for (thing, c, name) in &other.macros { if let Some(w) = known.get(&(*c, name.clone())) { other.all.macro_word[*thing as usize] = *w } }
        world.foreign = Some(other.all.clone());
        let (from, counts) = world.expand(&source, |_, _| ());
        let parsed = self.parse(&world, from);
        let starts: BTreeSet<u32> = parsed.2.nodes.iter().filter(|n| n.kind == 97).map(|n| n.start + from as u32).collect();
        let bodies = Bodies { syntax: &parsed.2, marks: &world.marks };
        let word = |w: u32| { let w = world.words[w as usize]; std::str::from_utf8(&world.text.bytes[w.start as usize..w.end as usize]).unwrap().trim_start_matches("r#").to_string() };
        let mut asked: Vec<(u32, String)> = vec![];
        let resolved = resolve_cpu(&world.text, &world.words, from, &world.crates, &other.all, Some(&bodies), &mut |r| {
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
            // Not those in blocks
            let mut in_block = vec![false; r.scopes.len()];
            for m in root + 1..r.scopes.len() { in_block[m] = r.scopes[m].thing == NONE || in_block[r.scopes[m].parent as usize] }
            for m in (root..r.scopes.len()).filter(|m| !in_block[*m]) { for n in &own[m] { asked.push((m as u32, spelled.get(n).cloned().unwrap_or_else(|| "?".into()))) } }
            asked.iter().map(|(m, n)| Query { name: name_hash(n), module: *m, pad: 0 }).collect()
        });
        let Some(r) = resolved else { println!("left to rustc"); return 1 };
        // Those in bodies are found without the parser.
        let mut syntax = 0;
        let found: BTreeSet<u32> = r.items.iter().filter(|i| !matches!(i.kind, 0 | 1 | 19 | 20)).map(|i| i.start).collect();
        for w in found.symmetric_difference(&starts) { syntax += 1; println!("item only {}: {}", if found.contains(w) { "without the parser" } else { "from the parser" }, concat(&world.text, &world.words[*w as usize..(*w as usize + 20).min(world.words.len())])) }
        if !self.cpu {
            let queries: Vec<Query> = asked.iter().map(|(m, n)| Query { name: name_hash(n), module: *m, pad: 0 }).collect();
            let g = GpuNames::new().unwrap_or_else(|e| fail(e));
            let run = || g.resolve(&world.text, &world.words, from, &world.crates, &other.all, Some(&bodies), &queries).unwrap_or_else(|e| fail(e));
            let gpu = run();
            let time = std::time::Instant::now();
            resolve_cpu(&world.text, &world.words, from, &world.crates, &other.all, Some(&bodies), &mut |_| vec![]);
            let on_cpu = time.elapsed();
            let time = std::time::Instant::now();
            g.resolve(&world.text, &world.words, from, &world.crates, &other.all, Some(&bodies), &[]).unwrap_or_else(|e| fail(e));
            println!("Names: CPU {:.1} ms, GPU {:.1} ms", on_cpu.as_secs_f64() * 1e3, time.elapsed().as_secs_f64() * 1e3);
            let Some(g) = gpu else { fail("left to rustc on the GPU") };
            for (what, same) in [("items", g.items == r.items), ("modules", g.scopes == r.scopes && g.item_scope == r.item_scope && g.own_scope == r.own_scope), ("entries", g.entries == r.entries),
                ("imports", g.meanings == r.meanings), ("names", g.answers == r.answers), ("macros", g.rules == r.rules), ("variables", g.bindings == r.bindings), ("paths", g.bodies == r.bodies), ("rounds", g.rounds == r.rounds)] { if !same { fail(format!("DIFFERENT {what} on the GPU")) } }
        }
        let mut path = vec![String::from("?"); r.scopes.len()];
        path[other.all.scopes.len()] = "crate".into();
        let things = other.names.len() as u32;
        let mut called: HashMap<u32, String> = HashMap::new();
        for (i, item) in r.items.iter().enumerate() {
            if item.kind == 20 { // a block, as its function
                let f = r.items[..i].iter().rposition(|f| f.kind == 7 && f.last >= item.last);
                let around = path[r.item_scope[i] as usize].clone();
                path[r.own_scope[i] as usize] = f.filter(|f| r.item_scope[*f] == r.item_scope[i]).map_or(around.clone(), |f| format!("{around}::{}", word(r.items[f].name)));
            }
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
        // What the paths of nodes stand for
        let root = other.all.scopes.len();
        let mut in_block = vec![false; r.scopes.len()];
        for m in root + 1..r.scopes.len() { in_block[m] = r.scopes[m].thing == NONE || in_block[r.scopes[m].parent as usize] }
        let in_body: BTreeSet<u32> = r.entries[other.all.entries.len()..].iter().filter(|e| e.kind == 0 && in_block[e.module as usize]).flat_map(|e| e.what).collect();
        let nodes = &parsed.2.nodes;
        let item_name = |i: &Item| if i.kind == 16 { "impl".into() } else { word(i.name) };
        let item_of: HashMap<u32, &Item> = r.items.iter().filter(|i| i.kind != 20).map(|i| (i.start, i)).collect();
        let owner_of: HashMap<u32, u32> = r.bindings.iter().filter(|b| b.kind != 0 && b.item != NONE).map(|b| (b.word, b.item)).collect();
        // Variables and labels are counted in each item with a tree of its own.
        let mut numbers: HashMap<u32, String> = HashMap::new();
        let tops: BTreeSet<u32> = parsed.1.iter().map(|i| i.start).collect();
        // Whether a parameter is in a `where`: nothing between them can have braces.
        let in_where = |w: u32| {
            let mut k = w as usize + from;
            while k > from {
                k -= 1;
                let x = world.words[k];
                if x.partner < k as u32 { k = x.partner as usize; if world.words[k].code == '{' as u32 { return false } continue }
                if x.code == '{' as u32 || x.code == ';' as u32 { return false }
                if token_text(&world.text, &x) == "where" { return true }
            }
            false
        };
        // Kind of number, place, the word that it is known by, and for labels the node
        let mut names: Vec<(usize, u32, u32, u32)> = nodes.iter().enumerate().filter_map(|(j, n)| match n.kind {
            71 => { let mut w = n.start; while matches!(&word(w + from as u32)[..], "mut" | "ref") { w += 1 } Some((0, w, w + from as u32, 0)) }
            12 | 13 | 14 | 17 if word(n.start + from as u32).starts_with('\'') => Some((0, n.start, n.start + from as u32, j as u32 + 1)),
            96 => Some((if in_where(n.start) { 2 } else { 1 }, n.start, n.start + from as u32, 0)),
            _ => None,
        }).collect();
        names.sort();
        let mut label: HashMap<u32, u32> = HashMap::new();
        let (mut top, mut k) = (None, 0);
        for (kind, at, w, node) in names {
            let t = Some((kind, tops.range(..=at).next_back()));
            if t != top { top = t; k = 0 }
            k += 1;
            numbers.insert(w, format!("{}#{}{k}", word(w), ["", "p", "w"][kind]));
            if node > 0 { label.insert(node - 1, w); }
        }
        let means = |j: u32| {
            let a = r.bodies[j as usize];
            let what_is = match a.kind {
                0 => return String::new(),
                1 if in_body.contains(&a.value) => format!("in a body: {}{}", word((a.value - things) / 2), if (a.value - things) % 2 == 1 { "()" } else { "" }),
                1 => what(a.value),
                2 => numbers.get(&a.value).cloned().unwrap_or("self".into()),
                3 => format!("{} of {}", numbers[&a.value], owner_of.get(&a.value).map_or("?".into(), |o| item_name(item_of[&(nodes[*o as usize].start + from as u32)]))),
                4 => format!("Self of {}", item_name(&r.items[a.value as usize])),
                5 => format!("constructor of {}", item_name(&r.items[a.value as usize])),
                6 => "type".into(),
                8 => "static".into(),
                _ => return format!("={}", numbers[&label[&a.value]]),
            };
            format!("={what_is}+{}", a.rest)
        };
        syntax += self.syntax(tree, &world, &parsed, &means);
        println!("{} paths", r.bodies.iter().filter(|a| a.kind != 0).count());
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
        (syntax > 0 || counts.by_name > 0 || extra > 0 || vis > 0 || theirs.is_empty() || missing > std::env::var("MISSING").ok().and_then(|m| m.parse().ok()).unwrap_or(0)) as i32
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
