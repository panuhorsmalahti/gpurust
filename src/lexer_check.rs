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

/// The items of every file, as far as rustc can parse it without errors in any edition.
pub fn items_rustc(files: &[&str]) -> Vec<Option<Outline>> {
    use rustc_session::parse::ParseSess;
    use rustc_span::{FileName, edition::Edition};
    let mut all: Vec<Option<Outline>> = vec![None; files.len()];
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
                Some(out)
            })).unwrap_or(None);
        }
    }
    all
}
