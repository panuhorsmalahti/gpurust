//! `-Cinstrument-coverage`: counters in the generated code, and the tables with which `llvm-cov` maps
//! them to the source code. rustc decides where to count. The formats are LLVM's, as its tools and its
//! runtime library read them: https://llvm.org/docs/CoverageMappingFormat.html
use rustc_data_structures::fx::{FxHashSet, FxIndexMap};
use rustc_hir::def_id::DefId;
use rustc_middle::mir::{
    StatementKind,
    coverage::{BasicCoverageBlock, CovTerm, CoverageKind, MappingKind, Op},
};
use rustc_middle::mono::{CodegenUnit, MonoItem};
use rustc_middle::ty::{self, Instance, TyCtxt};
use rustc_span::{BytePos, FileName, RemapPathScopeComponents, SourceFile, SourceFileHash, SourceFileHashAlgorithm, Span, StableSourceFileId};

use crate::{eh::uleb, lower::ModCx, module::*};

/// Version 7 of the format, which LLVM 18 and later write.
const VERSION: u32 = 6;
const SCOPE: RemapPathScopeComponents = RemapPathScopeComponents::COVERAGE;

/// What LLVM's tools know names and lists of files by.
fn hash(bytes: &[u8]) -> u64 {
    let md5 = SourceFileHash::new_in_memory(SourceFileHashAlgorithm::Md5, bytes);
    u64::from_le_bytes(md5.hash_bytes()[..8].try_into().unwrap())
}

/// The mapping of one function, except for the number of its file.
struct Mapped<'tcx> {
    name: &'tcx str,
    source_hash: u64,
    file: StableSourceFileId,
    path: String,
    /// What follows the list of files.
    bytes: Vec<u8>,
}

/// First and last position as line, column. Columns count bytes, and everything starts at 1.
fn position(tcx: TyCtxt<'_>, file: &SourceFile, span: Span) -> Option<[(u32, u32); 2]> {
    let find = |at: BytePos| {
        let at = file.relative_position(at);
        let line = file.lookup_line(at)?;
        let shown = tcx.sess.source_map().doctest_offset_line(&file.name, line + 1);
        Some((shown as u32, (at - file.lines()[line]).0 + 1))
    };
    let (from, to) = (find(span.lo())?, find(span.hi())?);
    // The tools reject the whole file if something is wrong.
    (from <= to && from.0 > 0 && to.1 >> 31 == 0).then_some([from, to])
}

/// Without `used`, all counts are zero.
fn map<'tcx>(tcx: TyCtxt<'tcx>, i: Instance<'tcx>, used: bool) -> Option<Mapped<'tcx>> {
    let info = tcx.instance_mir(i.def).coverage_mir_info.as_deref()?;
    let counts = tcx.coverage_codegen_info(i.def)?;
    let file = tcx.sess.source_map().lookup_source_file(info.mappings.first()?.span.lo());
    // The kind is in the lowest bits. Expressions have a kind for each operation.
    let term = |t: CovTerm| match t {
        CovTerm::Zero => 0,
        CovTerm::Counter(id) => id.as_u32() << 2 | 1,
        CovTerm::Expression(id) => id.as_u32() << 2 | if counts.expressions[id].op == Op::Subtract { 2 } else { 3 },
    };
    let count = |bcb: BasicCoverageBlock| if used { term(counts.term_for_bcb[bcb].expect("a mapping without a count")) } else { 0 };
    let mut regions = vec![];
    if !tcx.sess.coverage_options().discard_all_spans_in_codegen {
        for m in &info.mappings {
            let Some(at) = position(tcx, &file, m.span) else { continue };
            regions.push(match m.kind {
                MappingKind::Code { bcb } => (at, vec![count(bcb)]),
                MappingKind::Branch { true_bcb, false_bcb } => (at, vec![4 << 3, count(true_bcb), count(false_bcb)]),
            });
        }
    }
    if regions.is_empty() {
        return None;
    }
    // In the order of their starts, and code before branches.
    regions.sort_by_key(|(at, what)| (at[0], what.len()));
    let mut bytes = vec![];
    let expressions = if used { &counts.expressions.raw[..] } else { &[] };
    uleb(&mut bytes, expressions.len() as u32);
    for e in expressions {
        uleb(&mut bytes, term(e.lhs));
        uleb(&mut bytes, term(e.rhs));
    }
    uleb(&mut bytes, regions.len() as u32);
    let mut line = 0;
    for ([from, to], what) in regions {
        for x in what.into_iter().chain([from.0 - line, from.1, to.0 - from.0, to.1]) {
            uleb(&mut bytes, x);
        }
        line = from.0;
    }
    let path = match &file.name {
        FileName::Real(real) => real.embeddable_name(SCOPE).1.to_string_lossy().into_owned(),
        other => other.display(SCOPE).to_string_lossy().into_owned(),
    };
    Some(Mapped { name: tcx.symbol_name(i).name, source_hash: if used { info.function_source_hash } else { 0 }, file: file.stable_id, path, bytes })
}

/// Functions that could be counted, but that no generated code contains. They should show up as not
/// covered.
fn unused<'tcx>(tcx: TyCtxt<'tcx>) -> Vec<Instance<'tcx>> {
    let items = tcx.collect_and_partition_mono_items(());
    let (mut seen, mut inlined, mut lost) = (FxHashSet::default(), FxHashSet::default(), FxHashSet::<DefId>::default());
    for item in items.codegen_units.iter().flat_map(|u| u.items().keys()) {
        let MonoItem::Fn(i) = item else { continue };
        if !seen.insert(i.def_id()) {
            continue;
        }
        let body = tcx.instance_mir(i.def);
        let mut own = false;
        for s in body.basic_blocks.iter().flat_map(|b| &b.statements).filter(|s| matches!(s.kind, StatementKind::Coverage(_))) {
            match s.source_info.scope.inlined_instance(&body.source_scopes) {
                Some(from) => _ = inlined.insert(from.def_id()),
                None => own = true,
            }
        }
        if !own && body.coverage_mir_info.is_some() {
            lost.insert(i.def_id());
        }
    }
    let list = tcx.mir_keys(()).iter().copied().filter(|&local| {
        let d = local.to_def_id();
        tcx.is_eligible_for_coverage(local) && (!items.all_mono_items.contains(&d) || lost.contains(&d)) && !inlined.contains(&d)
    });
    list.map(|local| {
        let args = ty::GenericArgs::for_item(tcx, local.to_def_id(), |p, _| match p.kind {
            ty::GenericParamDefKind::Lifetime => tcx.lifetimes.re_erased.into(),
            _ => tcx.mk_param_from_def(p),
        });
        Instance::new_raw(local.to_def_id(), args)
    }).collect()
}

impl<'tcx> ModCx<'tcx> {
    /// The symbol of the counters of a function, and which one a statement increments.
    pub fn counter(&mut self, i: Instance<'tcx>, kind: &CoverageKind) -> Option<(u32, u32)> {
        // Code from other crates can have counters even if this crate should not.
        if !self.tcx.sess.instrument_coverage() {
            return None;
        }
        let CoverageKind::VirtualCounter { bcb } = kind else { return None };
        self.tcx.instance_mir(i.def).coverage_mir_info.as_ref()?;
        let id = *self.tcx.coverage_codegen_info(i.def)?.phys_counter_for_node.get(bcb)?;
        if let Some(&s) = self.counters.get(&i) {
            return Some((s, id.as_u32()));
        }
        let s = self.coverage_sym(format!("__profc_{}", self.tcx.symbol_name(i).name));
        self.counters.insert(i, s);
        Some((s, id.as_u32()))
    }

    fn coverage_sym(&mut self, name: String) -> u32 {
        let s = self.sym(&name);
        self.m.syms[s as usize].linkage = Linkage::Local;
        s
    }

    fn coverage_data(&mut self, name: String, section: (&str, &str), bytes: Vec<u8>, align: u32, writable: bool) -> &mut Data {
        let sym = self.coverage_sym(name);
        let section = Some(if self.m.linux { section.0 } else { section.1 }.to_owned());
        self.m.data.push(Data { sym, bytes, align, writable, section, retain: true, aliases: vec![], relocs: vec![], relative: vec![] });
        self.m.data.last_mut().unwrap()
    }

    /// Writes the tables, when all functions of the unit are known.
    pub fn coverage_tables(&mut self, unit: &CodegenUnit<'tcx>) {
        let tcx = self.tcx;
        if !tcx.sess.instrument_coverage() {
            return;
        }
        let mut counters: Vec<_> = std::mem::take(&mut self.counters).into_iter().map(|(i, s)| (tcx.symbol_name(i).name, i, s)).collect();
        counters.sort_by_key(|c| c.0);
        let mut names: Vec<&str> = counters.iter().map(|c| c.0).collect();
        let mut mapped: Vec<_> = counters.iter().filter_map(|c| map(tcx, c.1, true)).collect();
        if unit.is_code_coverage_dead_code_cgu() {
            let mut list: Vec<_> = unused(tcx).into_iter().filter_map(|i| map(tcx, i, false)).collect();
            list.sort_by_key(|m| m.name);
            names.extend(list.iter().map(|m| m.name));
            mapped.extend(list);
        }

        for &(name, i, counter) in &counters {
            let n = tcx.coverage_codegen_info(i.def).unwrap().num_counters;
            let source_hash = tcx.instance_mir(i.def).coverage_mir_info.as_ref().unwrap().function_source_hash;
            self.coverage_data(format!("__profc_{name}"), ("__llvm_prf_cnts", ".lprfc$M"), vec![0; 8 * n as usize], 8, true);
            let mut b = vec![0; 72];
            b[..8].copy_from_slice(&hash(name.as_bytes()).to_le_bytes());
            b[8..16].copy_from_slice(&source_hash.to_le_bytes());
            b[56..60].copy_from_slice(&n.to_le_bytes());
            self.coverage_data(format!("__profd_{name}"), ("__llvm_prf_data", ".lprfd$M"), b, 8, true).relative.push((16, counter));
        }
        if !names.is_empty() {
            let text = names.join("\x01");
            let mut b = vec![];
            uleb(&mut b, text.len() as u32);
            b.push(0); // not compressed
            b.extend_from_slice(text.as_bytes());
            self.coverage_data("__llvm_prf_nm".into(), ("__llvm_prf_names", ".lprfn$M"), b, 1, false);
        }
        // Also without any counter, the program should write a profile.
        let name = self.sym("__llvm_profile_filename");
        self.m.syms[name as usize].linkage = Linkage::Shared;
        let bytes = b"default_%m_%p.profraw\0".to_vec();
        self.m.data.push(Data { sym: name, bytes, align: 1, writable: false, section: None, retain: false, aliases: vec![], relocs: vec![], relative: vec![] });
        if !self.m.linux {
            // Makes the linker take the runtime from its library. Elsewhere, rustc asks for it.
            let runtime = self.sym("__llvm_profile_runtime");
            let sym = self.coverage_sym("__llvm_profile_runtime_user".into());
            self.m.data.push(Data { sym, bytes: vec![0; 8], align: 8, writable: false, section: None, retain: true, aliases: vec![], relocs: vec![(0, runtime)], relative: vec![] });
        }

        // The tools cannot read a list of files without functions.
        if mapped.is_empty() {
            return;
        }
        let mut files: FxIndexMap<StableSourceFileId, String> = Default::default();
        for m in &mut mapped {
            files.entry(m.file).or_insert_with(|| std::mem::take(&mut m.path));
        }
        // Number 0 is the folder that the others are relative to.
        let folder = tcx.sess.source_map().working_dir().path(SCOPE).to_string_lossy().into_owned();
        let mut list = vec![];
        for name in std::iter::once(&folder).chain(files.values()) {
            uleb(&mut list, name.len() as u32);
            list.extend_from_slice(name.as_bytes());
        }
        let mut table = vec![];
        for n in [files.len() as u32 + 1, list.len() as u32, 0] {
            uleb(&mut table, n); // the last is the compressed size
        }
        table.extend(list);
        let files_hash = hash(&table);

        for m in &mapped {
            let mut mapping = vec![];
            uleb(&mut mapping, 1);
            uleb(&mut mapping, files.get_index_of(&m.file).unwrap() as u32 + 1);
            mapping.extend_from_slice(&m.bytes);
            let id = hash(m.name.as_bytes());
            let mut b = vec![];
            b.extend_from_slice(&id.to_le_bytes());
            b.extend_from_slice(&(mapping.len() as u32).to_le_bytes());
            b.extend_from_slice(&m.source_hash.to_le_bytes());
            b.extend_from_slice(&files_hash.to_le_bytes());
            b.extend(mapping);
            self.coverage_data(format!("__covrec_{id:X}"), ("__llvm_covfun", ".lcovfun$M"), b, 8, false);
        }
        let mut b = vec![];
        for n in [0, table.len() as u32, 0, VERSION] {
            b.extend_from_slice(&n.to_le_bytes());
        }
        b.extend(table);
        self.coverage_data("__llvm_coverage_mapping".into(), ("__llvm_covmap", ".lcovmap$M"), b, 8, false);
    }
}
