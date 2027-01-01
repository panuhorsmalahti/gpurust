//! What rustc's own lexer and parser make of files, to compare the results of `lexer` with.
use crate::lexer::{END, Item, Syntax, Text, Token, Word};
use rustc_ast::NodeId;
use std::collections::HashMap;

/// How rustc's own lexer describes the same token.
fn rustc_kind(t: &rustc_lexer::Token, text: &str) -> (u32, u32) {
    use rustc_lexer::{DocStyle, LiteralKind as L, TokenKind as T};
    let doc = |d: Option<DocStyle>| match d { None => 0, Some(DocStyle::Outer) => 1 << 8, Some(DocStyle::Inner) => 2 << 8 };
    let done = |x: bool| (x as u32) << 10;
    let raw = |n: Option<u8>| n.map_or(0, |n| 1 << 10 | (n as u32) << 16);
    (match t.kind {
        T::LineComment { doc_style } => doc(doc_style),
        T::BlockComment { doc_style, terminated } => 1 | doc(doc_style) | done(terminated),
        T::Whitespace => 2,
        T::Ident => 3,
        T::InvalidIdent => 4,
        T::RawIdent => 5,
        T::ForcedKeywordIdent => 6,
        T::UnknownPrefix => 7,
        T::UnknownPrefixLifetime => 8,
        T::RawLifetime => 9,
        T::GuardedStrPrefix => 10,
        T::Lifetime { starts_with_number } => 11 | done(starts_with_number),
        T::Unknown => 12,
        T::Literal { kind, suffix_start } => return (match kind {
            L::Int { base, empty_int } => 13 | (base as u32) << 16 | done(empty_int),
            L::Float { base, empty_exponent } => 14 | (base as u32) << 16 | done(empty_exponent),
            L::Char { terminated } => 15 | done(terminated),
            L::Byte { terminated } => 16 | done(terminated),
            L::Str { terminated } => 17 | done(terminated),
            L::ByteStr { terminated } => 18 | done(terminated),
            L::CStr { terminated } => 19 | done(terminated),
            L::RawStr { n_hashes } => 20 | raw(n_hashes),
            L::RawByteStr { n_hashes } => 21 | raw(n_hashes),
            L::RawCStr { n_hashes } => 22 | raw(n_hashes),
        }, suffix_start),
        T::Frontmatter { .. } | T::Eof => u32::MAX,
        // The others are one symbol.
        _ => text.as_bytes()[0] as u32,
    }, 0)
}

/// The tokens of `lex_cpu` from rustc's own lexer
pub fn lex_rustc(files: &[&str]) -> Vec<Token> {
    let (mut out, mut at) = (vec![], 0u32);
    for f in files {
        let mut here = 0usize;
        for t in rustc_lexer::tokenize(f, rustc_lexer::FrontmatterAllowed::No) {
            let (kind, suffix) = rustc_kind(&t, &f[here..]);
            out.push(Token { start: at + here as u32, kind, suffix });
            here += t.len as usize;
        }
        at += f.len() as u32;
        out.push(Token { start: at, kind: END, suffix: 0 });
        at += 1;
    }
    out
}

/// An item as both parsers describe it: kind, name, and the bytes it covers
pub type Outline = Vec<(u32, String, u32, u32)>;

fn list(out: &mut Outline, kind: u32, name: Option<rustc_span::Ident>, span: rustc_span::Span, base: u32) {
    out.push((kind, name.map_or(String::new(), |n| n.name.to_string()), span.lo().0 - base, span.hi().0 - base));
}

fn items(list_of: &[Box<rustc_ast::Item>], base: u32, out: &mut Outline) {
    use rustc_ast::{AssocItemKind as A, ForeignItemKind as F, ItemKind as K, ModKind};
    for i in list_of {
        let kind = match &i.kind {
            K::ExternCrate(..) => 2, K::Use(..) => 3, K::Static(..) => 4, K::Const(..) => 5, K::ConstBlock(..) => 6, K::Fn(..) => 7, K::Mod(..) => 8,
            K::ForeignMod(..) => 9, K::TyAlias(..) => 10, K::Enum(..) => 11, K::Struct(..) => 12, K::Union(..) => 13, K::Trait(..) => 14,
            K::TraitAlias(..) => 15, K::Impl(..) => 16, K::MacCall(..) => 17, K::MacroDef(..) => 18,
            _ => 1,
        };
        list(out, kind, if kind == 6 { None } else { i.kind.ident() }, i.span, base);
        match &i.kind {
            K::Mod(_, _, ModKind::Loaded(inside, ..)) => items(inside, base, out),
            K::ForeignMod(m) => for i in &m.items {
                list(out, match &i.kind { F::Static(..) => 4, F::Fn(..) => 7, F::TyAlias(..) => 10, F::MacCall(..) => 17 }, i.kind.ident(), i.span, base)
            },
            _ => {}
        }
        let inside = match &i.kind { K::Trait(t) => &t.items[..], K::Impl(m) => &m.items[..], _ => &[] };
        for i in inside {
            list(out, match &i.kind { A::Const(..) => 5, A::Fn(..) => 7, A::Type(..) => 10, A::MacCall(..) => 17, _ => 1 }, i.kind.ident(), i.span, base)
        }
    }
}

/// What is inside of items: kind (as in `syntax.h`) and the bytes it covers, sorted
pub type Tree = Vec<(u32, u32, u32)>;

/// A tree where the order of what is inside does not matter. What macros became has no positions that could be compared.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Branch { pub label: String, pub inside: Vec<Branch> }

impl Branch {
    pub fn new(label: String, mut inside: Vec<Branch>) -> Branch { inside.sort(); Branch { label, inside } }
    pub fn size(&self) -> usize { 1 + self.inside.iter().map(Branch::size).sum::<usize>() }
    /// Where two of them differ first
    pub fn difference(&self, other: &Branch) -> String {
        if self.label != other.label { return format!("{self} or {other}") }
        let (a, b): (Vec<_>, Vec<_>) = (self.inside.iter().filter(|x| !other.inside.contains(x)).collect(), other.inside.iter().filter(|x| !self.inside.contains(x)).collect());
        match (&a[..], &b[..]) {
            ([a], [b]) => format!("{}: {}", self.label, a.difference(b)),
            _ => { let all = |v: &[&Branch]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" "); format!("{}: [{}] or [{}]", self.label, all(&a), all(&b)) }
        }
    }
}

impl std::fmt::Display for Branch {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.label)?;
        if self.inside.is_empty() { return Ok(()) }
        write!(f, "(")?;
        for (i, b) in self.inside.iter().enumerate() { write!(f, "{}{b}", if i > 0 { " " } else { "" })? }
        write!(f, ")")
    }
}

/// Collects nodes with what they cover, or as one Branch per item that is not inside of others' code, if `deep`.
/// numbers: the variables and labels, by their order in the item, and its parameters, where those in `where` have their own numbers. means: what the path of a node stands for
#[derive(Default)]
struct Nodes<'a> { base: u32, out: Tree, deep: bool, open: Vec<Vec<Branch>>, body: u32, items: Vec<Branch>, numbers: HashMap<NodeId, String>, count: [usize; 3], in_where: bool, means: Option<&'a Means<'a>> }
type Means<'a> = dyn Fn(NodeId, &HashMap<NodeId, String>) -> String + 'a;

/// What a literal is, or the result of macros that are built into rustc and do not format anything: mostly literals, too
pub const LITERAL: &str = "literal";

/// The name of the last macro that this came from
fn made_by(span: rustc_span::Span) -> Option<(rustc_span::MacroKind, String)> {
    match span.ctxt().outer_expn_data().kind {
        rustc_span::ExpnKind::Macro(kind, name) => Some((kind, name.as_str().rsplit("::").next().unwrap().to_string())),
        rustc_span::ExpnKind::AstPass(_) => Some((rustc_span::MacroKind::Attr, String::new())),
        _ => None,
    }
}

const BUILT_IN: [&str; 15] = ["concat", "concat_bytes", "env", "option_env", "include_str", "include_bytes", "asm", "naked_asm", "global_asm", "stringify", "cfg", "module_path", "line", "column", "file"];

fn path(p: &rustc_ast::Path, from: usize) -> String { p.segments[from..].iter().map(|s| s.ident.name.to_string()).filter(|s| s != "{{root}}").collect::<Vec<_>>().join("::") }
fn path_of(q: &Option<Box<rustc_ast::QSelf>>, p: &rustc_ast::Path) -> String { path(p, q.as_ref().map_or(0, |q| q.position)) }

impl Nodes<'_> {
    fn meaning(&self, id: NodeId) -> String { self.means.map_or(String::new(), |m| m(id, &self.numbers)) }
    fn number(&mut self, id: NodeId, name: &str) { self.numbered(id, name, 0) }
    fn numbered(&mut self, id: NodeId, name: &str, kind: usize) { self.count[kind] += 1; self.numbers.insert(id, format!("{name}#{}{}", ["", "p", "w"][kind], self.count[kind])); }
    fn add(&mut self, kind: u32, span: rustc_span::Span, name: String, walk: impl FnOnce(&mut Self)) {
        if !self.deep { self.out.push((kind, span.lo().0 - self.base, span.hi().0 - self.base)); return walk(self) }
        self.open.push(vec![]);
        walk(self);
        let inside = self.open.pop().unwrap();
        self.put(Branch::new(if name.is_empty() { kind.to_string() } else { format!("{kind} {name}") }, inside));
    }
    fn put(&mut self, b: Branch) { if let Some(o) = self.open.last_mut() { o.push(b) } }
    fn item(&mut self, span: rustc_span::Span, walk: impl FnOnce(&mut Self)) {
        if !self.deep { return self.add(97, span, String::new(), walk) }
        // From derive macros and the like
        if made_by(span).is_some_and(|m| m.0 != rustc_span::MacroKind::Bang) { return }
        if self.body > 0 { return self.add(97, span, String::new(), walk) }
        let around = std::mem::replace(&mut self.open, vec![vec![]]);
        let count = std::mem::take(&mut self.count);
        walk(self);
        self.count = count;
        let inside = std::mem::replace(&mut self.open, around).pop().unwrap();
        self.items.push(Branch::new("97".into(), inside));
    }
}

impl<'a> rustc_ast::visit::Visitor<'a> for Nodes<'_> {
    fn visit_attribute(&mut self, _: &'a rustc_ast::Attribute) {}
    fn visit_expr(&mut self, e: &'a rustc_ast::Expr) {
        use rustc_ast::ExprKind as K;
        if self.deep {
            if let K::FormatArgs(f) = &e.kind { return self.add(40, e.span, String::new(), |s| f.arguments.explicit_args().iter().for_each(|a| s.visit_expr(&a.expr))) }
            if matches!(e.kind, K::Lit(..) | K::IncludedBytes(..) | K::InlineAsm(..)) || made_by(e.span).is_some_and(|m| BUILT_IN.contains(&&m.1[..])) { return self.put(Branch::new(LITERAL.into(), vec![])) }
        }
        if let K::While(_, _, Some(l)) | K::Loop(_, Some(l), _) | K::Block(_, Some(l)) = &e.kind { self.number(e.id, l.ident.as_str()) }
        // rustc has the number of the block.
        if let K::Block(b, Some(_)) = &e.kind { let n = self.numbers[&e.id].clone(); self.numbers.insert(b.id, n); }
        if let K::ForLoop(f) = &e.kind && let Some(l) = &f.label { self.number(e.id, l.ident.as_str()) }
        let name = match &e.kind {
            K::Path(q, p) => path_of(q, p) + &self.meaning(e.id),
            K::Struct(..) | K::Break(..) | K::Continue(..) => self.meaning(e.id),
            K::Field(_, n) => n.name.to_string(), _ => String::new()
        };
        self.add(match &e.kind {
            K::Array(..) => 1, K::ConstBlock(..) => 2, K::Call(..) => 3, K::MethodCall(..) => 4, K::Tup(..) => 5, K::Binary(..) => 6, K::Unary(..) => 7,
            K::Lit(..) => 8, K::Cast(..) => 9, K::Let(..) => 10, K::If(..) => 11, K::While(..) => 12, K::ForLoop(..) => 13, K::Loop(..) => 14,
            K::Match(..) => 15, K::Closure(..) => 16, K::Block(..) => 17, K::Gen(..) => 18, K::Await(..) => 19, K::TryBlock(..) => 20, K::Assign(..) => 21,
            K::AssignOp(..) => 22, K::Field(..) => 23, K::Index(..) => 24, K::Range(..) => 25, K::Underscore => 26, K::Path(..) => 27, K::AddrOf(..) => 28,
            K::Break(..) => 29, K::Continue(..) => 30, K::Ret(..) => 31, K::MacCall(..) => 32, K::Struct(..) => 33, K::Repeat(..) => 34, K::Paren(..) => 35,
            K::Try(..) => 36, K::Yield(..) => 37, K::Become(..) => 38, K::Yeet(..) => 39,
            _ => 0,
        }, e.span, name, |s| { s.body += 1; rustc_ast::visit::walk_expr(s, e); s.body -= 1 })
    }
    fn visit_ty(&mut self, t: &'a rustc_ast::Ty) {
        use rustc_ast::TyKind as K;
        let name = match &t.kind { K::Path(q, p) => path_of(q, p) + &self.meaning(t.id), _ => String::new() };
        self.add(match &t.kind {
            K::Slice(..) => 50, K::Array(..) => 51, K::Ptr(..) => 52, K::Ref(..) => 53, K::FnPtr(..) => 54, K::Never => 55, K::Tup(..) => 56, K::Path(..) => 57,
            K::TraitObject(..) => 58, K::ImplTrait(..) => 59, K::Paren(..) => 60, K::Infer => 61, K::MacCall(..) => 62, K::CVarArgs => 63,
            _ => 0,
        }, t.span, name, |s| rustc_ast::visit::walk_ty(s, t))
    }
    fn visit_pat(&mut self, p: &'a rustc_ast::Pat) {
        use rustc_ast::PatKind as K;
        if let K::Ident(_, n, _) = &p.kind { self.number(p.id, n.as_str()) }
        let name = match &p.kind { K::Ident(_, n, _) => n.name.to_string() + &self.meaning(p.id), K::Path(q, x) | K::Struct(q, x, ..) | K::TupleStruct(q, x, ..) => path_of(q, x) + &self.meaning(p.id), _ => String::new() };
        self.add(match &p.kind {
            K::Missing => return,
            K::Wild => 70, K::Ident(..) => 71, K::Struct(..) => 72, K::TupleStruct(..) => 73, K::Or(..) => 74, K::Path(..) => 75, K::Tuple(..) => 76, K::Ref(..) => 77,
            K::Expr(..) => 78, K::Range(..) => 79, K::Slice(..) => 80, K::Rest => 81, K::Never => 82, K::Paren(..) => 83, K::MacCall(..) => 84,
            _ => 0,
        }, p.span, name, |s| rustc_ast::visit::walk_pat(s, p))
    }
    fn visit_block(&mut self, b: &'a rustc_ast::Block) { self.add(90, b.span, String::new(), |s| { s.body += 1; rustc_ast::visit::walk_block(s, b); s.body -= 1 }) }
    fn visit_local(&mut self, l: &'a rustc_ast::Local) { self.add(91, l.span, String::new(), |s| rustc_ast::visit::walk_local(s, l)) }
    fn visit_arm(&mut self, a: &'a rustc_ast::Arm) { self.add(92, a.span, String::new(), |s| rustc_ast::visit::walk_arm(s, a)) }
    fn visit_param(&mut self, p: &'a rustc_ast::Param) {
        self.add(93, p.span, String::new(), |s| {
            // Types that are not written
            if p.is_self() {
                if let rustc_ast::TyKind::Ref(Some(l), t, _) | rustc_ast::TyKind::PinnedRef(Some(l), t, _) = &p.ty.kind && t.kind.is_implicit_self() { s.visit_lifetime(l, rustc_ast::visit::LifetimeCtxt::Ref) }
                if p.ty.span.lo() > p.pat.span.lo() && !p.ty.kind.is_implicit_self() && p.ty.span.lo() >= p.pat.span.hi() { s.visit_ty(&p.ty) }
                return
            }
            s.visit_pat(&p.pat);
            if !(matches!(p.ty.kind, rustc_ast::TyKind::Infer) && !matches!(p.pat.kind, rustc_ast::PatKind::Missing) && p.ty.span.lo() < p.pat.span.hi()) { s.visit_ty(&p.ty) }
        })
    }
    fn visit_field_def(&mut self, f: &'a rustc_ast::FieldDef) { self.add(94, f.span, String::new(), |s| rustc_ast::visit::walk_field_def(s, f)) }
    fn visit_variant(&mut self, v: &'a rustc_ast::Variant) { self.add(95, v.span, String::new(), |s| rustc_ast::visit::walk_variant(s, v)) }
    fn visit_where_predicate(&mut self, p: &'a rustc_ast::WherePredicate) { let x = std::mem::replace(&mut self.in_where, true); rustc_ast::visit::walk_where_predicate(self, p); self.in_where = x }
    fn visit_generic_param(&mut self, p: &'a rustc_ast::GenericParam) {
        self.numbered(p.id, p.ident.as_str(), if self.in_where { 2 } else { 1 });
        self.add(96, p.ident.span, p.ident.name.to_string(), |s| rustc_ast::visit::walk_generic_param(s, p)) }
    fn visit_item(&mut self, i: &'a rustc_ast::Item) { self.item(i.span, |s| rustc_ast::visit::walk_item(s, i)) }
    fn visit_foreign_item(&mut self, i: &'a rustc_ast::ForeignItem) { self.item(i.span, |s| rustc_ast::visit::walk_item(s, i)) }
    fn visit_assoc_item(&mut self, i: &'a rustc_ast::AssocItem, c: rustc_ast::visit::AssocCtxt) { self.item(i.span, |s| rustc_ast::visit::walk_assoc_item(s, i, c)) }
    fn visit_stmt(&mut self, s: &'a rustc_ast::Stmt) {
        if let rustc_ast::StmtKind::MacCall(m) = &s.kind { self.add(98, m.mac.span(), String::new(), |_| ()) }
        rustc_ast::visit::walk_stmt(self, s)
    }
    fn visit_trait_ref(&mut self, t: &'a rustc_ast::TraitRef) { self.add(101, t.path.span, path(&t.path, 0) + &self.meaning(t.ref_id), |s| rustc_ast::visit::walk_trait_ref(s, t)) }
    fn visit_lifetime(&mut self, l: &'a rustc_ast::Lifetime, _: rustc_ast::visit::LifetimeCtxt) { self.add(102, l.ident.span, l.ident.name.to_string() + &self.meaning(l.id), |_| ()) }
    fn visit_use_tree(&mut self, u: &'a rustc_ast::UseTree) {
        use rustc_ast::UseTreeKind as K;
        let hi = match &u.kind { K::Simple(Some(name)) => name.span, K::Simple(None) => u.prefix.span, K::Nested { span, .. } | K::Glob(span) => *span };
        self.add(99, if u.prefix.segments.is_empty() { hi } else { u.prefix.span.to(hi) }, String::new(), |s| rustc_ast::visit::walk_use_tree(s, u))
    }
}

/// What is inside of every item of an expanded crate, but not of items in modules, traits and impls: these have their own.
/// means: what the path of a node stands for. Gets the names of variables and labels.
pub fn branches_rustc<'a>(krate: &rustc_ast::Crate, means: &'a Means<'a>) -> Vec<Branch> {
    let mut nodes = Nodes { deep: true, ..Default::default() };
    krate.items.iter().for_each(|i| rustc_ast::visit::Visitor::visit_item(&mut nodes, i));
    let mut nodes = Nodes { deep: true, numbers: nodes.numbers, means: Some(means), ..Default::default() };
    krate.items.iter().for_each(|i| rustc_ast::visit::Visitor::visit_item(&mut nodes, i));
    nodes.items
}

/// The same from our nodes. The second part is the first word of each item. means: for each node, if it has a path
pub fn branches(text: &Text, words: &[Word], syntax: &Syntax, items: &[Item], means: &dyn Fn(u32) -> String) -> Vec<(Branch, u32)> {
    let b = Builder { text, words, syntax, means };
    // I_GROUP has nothing of its own.
    (0..items.len()).filter(|i| items[*i].kind != 19).map(|i| (Branch::new("97".into(), b.group(i).into_iter().flat_map(|b| b.inside).collect()), items[i].start)).collect()
}

struct Builder<'a> { text: &'a Text, words: &'a [Word], syntax: &'a Syntax, means: &'a dyn Fn(u32) -> String }

impl Builder<'_> {
    fn word(&self, w: u32) -> &str { let w = self.words[w as usize]; std::str::from_utf8(&self.text.bytes[w.start as usize..w.end as usize]).unwrap_or("").trim_start_matches("r#") }
    fn is(&self, w: u32, c: char) -> bool { self.words.get(w as usize).is_some_and(|w| w.code == c as u32) }
    fn group(&self, k: usize) -> Vec<Branch> {
        let g = &self.syntax.groups;
        self.inside(g[k], g.get(k + 1).copied().unwrap_or(self.syntax.nodes.len() as u32))
    }
    fn inside(&self, from: u32, to: u32) -> Vec<Branch> {
        let (mut out, mut k) = (vec![], to);
        while k > from {
            k -= 1;
            let n = self.syntax.nodes[k as usize];
            if n.kind == 100 { out.extend(self.group(n.first as usize)); continue }
            let mut inside = self.inside(n.first, k);
            let means = if matches!(n.kind, 27 | 29 | 30 | 33 | 57 | 71 | 72 | 73 | 75 | 101 | 102) { (self.means)(k) } else { String::new() };
            k = n.first;
            let name = match n.kind {
                8 => LITERAL.into(),
                32 | 98 => { inside.clear(); LITERAL.into() }
                84 => { inside = vec![Branch::new(LITERAL.into(), vec![])]; "78".into() }
                40 if self.word(n.start + 2).contains("format_args") => { if let Some(x) = inside.iter().position(|b| b.label == LITERAL) { inside.remove(x); } "40".into() }
                40 => LITERAL.into(),
                23 if self.words[n.end as usize - 1].code == '.' as u32 => format!("23 {}", self.word(n.end).split('.').next().unwrap()),
                23 => format!("23 {}", self.word(n.end - 1).rsplit('.').next().unwrap()),
                27 | 57 | 72 | 73 | 75 | 101 => { let p = self.path(n.start, n.end) + &means; if p.is_empty() { n.kind.to_string() } else { format!("{} {p}", n.kind) } }
                71 => { let mut w = n.start; while matches!(&self.text.bytes[self.words[w as usize].start as usize..self.words[w as usize].end as usize], b"mut" | b"ref") { w += 1 } format!("71 {}{means}", self.word(w)) }
                29 | 30 | 33 if !means.is_empty() => format!("{} {means}", n.kind),
                102 => format!("102 {}{means}", self.word(n.start)),
                96 => format!("96 {}", self.word(n.start)),
                _ => n.kind.to_string(),
            };
            out.push(Branch::new(name, inside));
        }
        out
    }
    /// The names of a path, without arguments and what is before `>::`
    fn path(&self, mut k: u32, end: u32) -> String {
        let mut names: Vec<&str> = vec![];
        let skip = |mut k: u32| {
            let mut depth = 0;
            while k < end {
                let w = self.words[k as usize];
                if w.code == '<' as u32 { depth += 1 }
                if w.code == '>' as u32 && !(self.is(k - 1, '-') && self.words[k as usize - 1].end == w.start) { depth -= 1; if depth == 0 { return k + 1 } }
                k = if w.partner != u32::MAX && w.partner > k { w.partner + 1 } else { k + 1 };
            }
            k
        };
        if self.is(k, '<') { k = skip(k) }
        while k < end {
            let w = self.words[k as usize];
            if w.code >= 400 && w.code < 450 { k += 1; continue } // invisible
            if w.code == ':' as u32 { k += 1; continue }
            if w.code == '<' as u32 { k = skip(k); continue }
            if w.code >= 33 && w.code < 128 { break }
            names.push(self.word(k));
            k += 1;
        }
        names.join("::")
    }
}

/// The items of every file and what is in them (not if it is only valid in the 2015 edition, where
/// `async` and others are names), as far as rustc can parse it without errors in any edition.
pub fn items_rustc(files: &[&str]) -> Vec<Option<(Outline, Option<Tree>)>> {
    use rustc_session::parse::ParseSess;
    use rustc_span::{FileName, edition::Edition};
    let mut all: Vec<Option<(Outline, Option<Tree>)>> = vec![None; files.len()];
    for edition in [Edition::Edition2024, Edition::Edition2021, Edition::Edition2015] {
        for (text, result) in files.iter().zip(&mut all) {
            if result.is_some() { continue }
            *result = std::panic::catch_unwind(|| rustc_span::create_session_globals_then(edition, &[], None, || {
                let dcx = rustc_errors::DiagCtxt::new(Box::new(rustc_errors::emitter::SilentEmitter));
                let psess = ParseSess::with_dcx(dcx, std::sync::Arc::new(rustc_span::source_map::SourceMap::new(rustc_span::source_map::FilePathMapping::empty())));
                let name = FileName::Custom("file".into());
                let mut parser = match rustc_parse::new_parser_from_source_str(&psess, name, text.to_string(), rustc_parse::lexer::StripTokens::Nothing) {
                    Ok(p) => p,
                    Err(errors) => { errors.into_iter().for_each(|e| e.cancel()); return None }
                };
                let krate = match parser.parse_crate_mod() { Ok(k) => k, Err(e) => { e.cancel(); return None } };
                if psess.dcx().has_errors().is_some() { return None }
                let base = psess.source_map().files()[0].start_pos.0;
                let mut out = vec![];
                items(&krate.items, base, &mut out);
                let mut nodes = Nodes { base, ..Default::default() };
                krate.items.iter().for_each(|i| rustc_ast::visit::Visitor::visit_item(&mut nodes, i));
                nodes.out.sort();
                Some((out, (edition != Edition::Edition2015).then_some(nodes.out)))
            })).unwrap_or(None);
        }
    }
    all
}
