//! What rustc's own lexer and parser make of files, to compare the results of `lexer` with.
use crate::lexer::{END, Token};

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

struct Nodes { base: u32, out: Tree }

impl Nodes {
    fn add(&mut self, kind: u32, span: rustc_span::Span) { self.out.push((kind, span.lo().0 - self.base, span.hi().0 - self.base)) }
}

impl<'a> rustc_ast::visit::Visitor<'a> for Nodes {
    fn visit_attribute(&mut self, _: &'a rustc_ast::Attribute) {}
    fn visit_expr(&mut self, e: &'a rustc_ast::Expr) {
        use rustc_ast::ExprKind as K;
        self.add(match &e.kind {
            K::Array(..) => 1, K::ConstBlock(..) => 2, K::Call(..) => 3, K::MethodCall(..) => 4, K::Tup(..) => 5, K::Binary(..) => 6, K::Unary(..) => 7,
            K::Lit(..) => 8, K::Cast(..) => 9, K::Let(..) => 10, K::If(..) => 11, K::While(..) => 12, K::ForLoop(..) => 13, K::Loop(..) => 14,
            K::Match(..) => 15, K::Closure(..) => 16, K::Block(..) => 17, K::Gen(..) => 18, K::Await(..) => 19, K::TryBlock(..) => 20, K::Assign(..) => 21,
            K::AssignOp(..) => 22, K::Field(..) => 23, K::Index(..) => 24, K::Range(..) => 25, K::Underscore => 26, K::Path(..) => 27, K::AddrOf(..) => 28,
            K::Break(..) => 29, K::Continue(..) => 30, K::Ret(..) => 31, K::MacCall(..) => 32, K::Struct(..) => 33, K::Repeat(..) => 34, K::Paren(..) => 35,
            K::Try(..) => 36, K::Yield(..) => 37, K::Become(..) => 38, K::Yeet(..) => 39,
            _ => 0,
        }, e.span);
        rustc_ast::visit::walk_expr(self, e)
    }
    fn visit_ty(&mut self, t: &'a rustc_ast::Ty) {
        use rustc_ast::TyKind as K;
        self.add(match &t.kind {
            K::Slice(..) => 50, K::Array(..) => 51, K::Ptr(..) => 52, K::Ref(..) => 53, K::FnPtr(..) => 54, K::Never => 55, K::Tup(..) => 56, K::Path(..) => 57,
            K::TraitObject(..) => 58, K::ImplTrait(..) => 59, K::Paren(..) => 60, K::Infer => 61, K::MacCall(..) => 62, K::CVarArgs => 63,
            _ => 0,
        }, t.span);
        rustc_ast::visit::walk_ty(self, t)
    }
    fn visit_pat(&mut self, p: &'a rustc_ast::Pat) {
        use rustc_ast::PatKind as K;
        self.add(match &p.kind {
            K::Missing => return,
            K::Wild => 70, K::Ident(..) => 71, K::Struct(..) => 72, K::TupleStruct(..) => 73, K::Or(..) => 74, K::Path(..) => 75, K::Tuple(..) => 76, K::Ref(..) => 77,
            K::Expr(..) => 78, K::Range(..) => 79, K::Slice(..) => 80, K::Rest => 81, K::Never => 82, K::Paren(..) => 83, K::MacCall(..) => 84,
            _ => 0,
        }, p.span);
        rustc_ast::visit::walk_pat(self, p)
    }
    fn visit_block(&mut self, b: &'a rustc_ast::Block) { self.add(90, b.span); rustc_ast::visit::walk_block(self, b) }
    fn visit_local(&mut self, l: &'a rustc_ast::Local) { self.add(91, l.span); rustc_ast::visit::walk_local(self, l) }
    fn visit_arm(&mut self, a: &'a rustc_ast::Arm) { self.add(92, a.span); rustc_ast::visit::walk_arm(self, a) }
    fn visit_param(&mut self, p: &'a rustc_ast::Param) {
        self.add(93, p.span);
        // Types that are not written
        if p.is_self() {
            if p.ty.span.lo() > p.pat.span.lo() && !p.ty.kind.is_implicit_self() && p.ty.span.lo() >= p.pat.span.hi() { self.visit_ty(&p.ty) }
            return
        }
        self.visit_pat(&p.pat);
        if !(matches!(p.ty.kind, rustc_ast::TyKind::Infer) && !matches!(p.pat.kind, rustc_ast::PatKind::Missing) && p.ty.span.lo() < p.pat.span.hi()) { self.visit_ty(&p.ty) }
    }
    fn visit_field_def(&mut self, f: &'a rustc_ast::FieldDef) { self.add(94, f.span); rustc_ast::visit::walk_field_def(self, f) }
    fn visit_variant(&mut self, v: &'a rustc_ast::Variant) { self.add(95, v.span); rustc_ast::visit::walk_variant(self, v) }
    fn visit_generic_param(&mut self, p: &'a rustc_ast::GenericParam) { self.add(96, p.ident.span); rustc_ast::visit::walk_generic_param(self, p) }
    fn visit_item(&mut self, i: &'a rustc_ast::Item) { self.add(97, i.span); rustc_ast::visit::walk_item(self, i) }
    fn visit_foreign_item(&mut self, i: &'a rustc_ast::ForeignItem) { self.add(97, i.span); rustc_ast::visit::walk_item(self, i) }
    fn visit_assoc_item(&mut self, i: &'a rustc_ast::AssocItem, c: rustc_ast::visit::AssocCtxt) { self.add(97, i.span); rustc_ast::visit::walk_assoc_item(self, i, c) }
    fn visit_stmt(&mut self, s: &'a rustc_ast::Stmt) {
        if let rustc_ast::StmtKind::MacCall(m) = &s.kind { self.add(98, m.mac.span()) }
        rustc_ast::visit::walk_stmt(self, s)
    }
    fn visit_use_tree(&mut self, u: &'a rustc_ast::UseTree) {
        use rustc_ast::UseTreeKind as K;
        let hi = match &u.kind { K::Simple(Some(name)) => name.span, K::Simple(None) => u.prefix.span, K::Nested { span, .. } | K::Glob(span) => *span };
        self.add(99, if u.prefix.segments.is_empty() { hi } else { u.prefix.span.to(hi) });
        rustc_ast::visit::walk_use_tree(self, u)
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
                let mut nodes = Nodes { base, out: vec![] };
                krate.items.iter().for_each(|i| rustc_ast::visit::Visitor::visit_item(&mut nodes, i));
                nodes.out.sort();
                Some((out, (edition != Edition::Edition2015).then_some(nodes.out)))
            })).unwrap_or(None);
        }
    }
    all
}
