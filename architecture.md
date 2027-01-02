# A Rust compiler on the GPU: architecture plan

Status: M1 is in progress. Ordinary `std` programs compile with GPU-generated machine code (section 15). Performance statements are hypotheses until a milestone gate confirms them.

## 1. Summary

**Goal:** compile real Rust crates to x86-64 object files with as much of the pipeline as possible on the GPU, optimizing for debug-build latency rather than `-O2` output quality.

**Approach:** build it back to front.

1. Start as a **codegen backend for rustc**. rustc does parsing, type checking and borrow checking on the CPU. The GPU turns MIR into machine code.
2. Move earlier stages to the GPU one at a time: monomorphization, then lexing and parsing, then name resolution, then type checking.
3. Use rustc throughout as both the **test oracle** and the **fallback**.

This order gives us real crates to test on early, and leaves the riskiest stage (trait solving) until the infrastructure is proven. The cost is that early speedups are capped by the CPU frontend (section 8).

**Non-goals:** replacing rustc's diagnostics, matching LLVM's optimizer, incremental compilation, and running proc macros on the GPU.

## 2. What carries over from gpucc

[gpucc](https://github.com/kklemon/gpucc) compiles C on the GPU, including a bootable Linux kernel. Its main lessons:

- **Use two execution modes.** Use all lanes for regular work such as scans, sorts and lexing. For branchy work, run **one active lane per warp**, so each warp acts as a small independent CPU and cannot diverge.
- **Functions are the unit of parallelism.** Workers pull them from a shared queue, largest first.
- **Use flat data.** Arenas, integer IDs and fixed-size IR records, with no pointer graphs.
- **Batch and stay resident.** A daemon hides GPU startup, which gpucc puts at about 150-300 ms.

### Where Rust differs from C

| Area | Compared with C | Consequence |
|---|---|---|
| Preprocessor | Easier: no textual includes | gpucc's largest component has no direct equivalent |
| Parsing | Easier: does not depend on type names | Files parse independently |
| Delimiters | Easier: token trees must balance | Bodies can be skipped using a match table |
| Function signatures | Easier: explicit on items | Most bodies can be checked independently |
| Lexing | Harder: nested comments, raw strings, `'a` vs `'a'` | A plain finite-state lexer is not enough |
| Macros | Harder: expansion and name resolution are interdependent | Needs a fixpoint loop |
| Proc macros, `build.rs` | New: arbitrary native code | Must run on the CPU |
| Types and traits | Much harder: inference plus trait search | Main research risk |
| Generics | Harder: monomorphization multiplies code | More parallel work, but more memory |
| Unoptimized output | Worse: iterators and closures become many tiny calls | Some inlining is needed even in debug builds |

## 3. System overview

```text
 cargo
   |
   v
 rustc driver (CPU, pinned nightly)          <- shrinks at each milestone
   |  parse, expand, resolve, typeck, borrowck, build MIR
   v
 Exporter: rustc MIR -> GMIR (flat buffers)
   |
   |  one bulk copy
   v
 GPU daemon
   1. Load and validate GMIR
   2. Monomorphize      frontier BFS + hash table
   3. Simplify          copy propagation, small-function inlining
   4. Lower to LIR      one function per warp
   5. Register allocation and x86-64 encoding
   6. Emit ELF .o       parallel layout + scatter
   |
   v
 CPU: merge fallback objects, link (mold/lld), write to disk

 Unsupported functions -> CPU fallback -> merged at link time
```

### Components

| Component | Language | Role |
|---|---|---|
| `rustc_codegen_gpu` | Rust, `rustc_private` | rustc backend plugin; exports GMIR |
| `gmir` | Rust + generated C header | Format definition, validator, text dumper |
| `gpu-daemon` | Rust + CUDA runtime | Memory pools, scheduling, kernel launches |
| `kernels` | CUDA C++ | All GPU stages |
| `cpu-ref` | Rust | Simple CPU version of each GPU stage, for differential testing |

**Why CUDA C++ for kernels:** it has the most mature profiler and primitives (CUB), and gpucc is a working MIT-licensed reference. The host stays in Rust because it links against rustc.

## 4. GMIR: the central interface

GMIR is a flat, versioned form of MIR. It is the contract between the CPU and GPU, and it lets each stage move across independently.

- Structure of arrays, 32-bit IDs, no pointers. A buffer can be copied to the GPU or written to disk unchanged.
- Tables: types, layouts, constants, function ABIs, symbols, bodies, blocks, statements, and impls.
- Types are **hash-consed**: equal types have equal IDs, so type equality is an integer comparison.
- Layouts and function ABIs are **computed by rustc** at first. Rust's ABI is unspecified, and we must match it exactly to link against the prebuilt standard library.
- Anything unsupported is marked explicitly, never silently dropped.

**Determinism:** parallel insertion makes ID assignment racy. IDs must therefore never affect output. Symbols and section order are sorted by a stable content hash before emission.

## 5. Backend stages (built first)

### 5.1 Monomorphization

This is a graph search from the crate's roots:

1. Workers take instances (`function + concrete type arguments`) from the current frontier.
2. Each scans its body for calls, drops, vtables and constants, and substitutes type arguments.
3. Trait method calls resolve to a specific impl. Types are concrete here, so this is far simpler than full trait solving.
4. New instances go into a lock-free hash table. Only the first inserter adds one to the next frontier.
5. Repeat until the frontier is empty.

Risk: memory explosion. Use a counting pass to size each frontier, and split it when it exceeds the budget.

**Staging:** M1 uses rustc's own collected instance list. M2 moves collection to the GPU and checks that both sets match.

### 5.2 Simplification

Unoptimized Rust is unusually slow, so a few cheap passes are worthwhile:

- copy propagation and dead-store removal
- splitting small structs into scalars
- inlining small leaf functions, processed bottom-up by call-graph level
- branch folding on constants

Each pass is local to a function, except inlining, which only reads already finished callees.

**Implemented** in `src/opt.rs` and `src/values.rs`, for builds with optimizations only, and on the CPU so far. After inlining, these passes repeat until nothing changes:

- follow constants and the addresses of variables through variables that are written once, which turns most loads and stores into copies
- read constants like vtables at compile time, which makes calls through known function pointers direct, so they can be inlined as well
- replace small `memcpy` calls with a load and a store
- split structs that no record needs as a whole
- read the source of a copy instead of the copy, and fold added constants into addresses
- compute when each variable is needed; remove unread results, give unrelated values separate variables, and merge both sides of a copy
- replace a branch that only chooses a value by a conditional move, and test the original value instead of a bool or number made from it, also through the `Option<Ordering>` of a comparison
- load a value before a loop instead of in every round, and reuse values that were already computed or loaded, as far as the promises of Rust's references show that nothing changes them
- remove cleanup code that does nothing, also if it calls functions without any effect
- where a path already decides the next test, like after returning `Some`, go to the outcome directly
- remove comparisons that an earlier branch has decided, like most bounds checks in `while i < v.len()`
- fill and copy large values where they end up, instead of in temporary variables

Small recursive functions are inlined into themselves twice, so that one call does several levels. Private functions and constants that nothing uses any more are dropped.

Last, blocks are ordered so that loops test their condition at the end and code that panics is out of the way, and variables get registers. Unlike the allocator for debug builds (section 15), this one knows exactly when each variable is needed. It also uses registers that calls change, for variables that no call interrupts, and vector registers for floating point and 16-byte vectors. Array indexes become part of the address, and divisions by constants become multiplications or shifts. Variables that stay in memory share it with others that are never needed at the same time.

**On the GPU, these passes need another design.** They walk through a function from start to end, so the simple port is one GPU thread per function. A prototype of one pass, on the 34,301 functions (1.7 million records) of a release build of `tests/crates`, took on a GTX 1060:

| Functions given to the GPU at once | Time |
|---|---:|
| All of them | 11 ms |
| 8 codegen units | 112 ms |
| One codegen unit, as builds do it | 201 ms |
| For comparison: all of them on one CPU core | about 53 ms |

A unit has about 170 functions, and its largest one alone determines the time. So the port would make builds slower. Passes that work on all records of a unit at once, like the kernels of section 5.3, could avoid that, but have to be invented for data flow. Until then the passes stay on the CPU, where they take 5 of about 55 CPU-seconds of such a build.

### 5.3 Code generation

- LIR uses fixed 16-byte records.
- Linear-scan register allocation, one function per warp.
- Encode in two passes: compute sizes, prefix-sum the offsets, then write bytes and relocations.
- Identical functions are merged after encoding. This should suit generic code well.

**Rust-specific requirements:** overflow and bounds checks, drop glue and drop flags, vtables, fat pointers, enum niches, 128-bit integers, atomics, and `#[track_caller]`.

**Panics:** start with `panic=abort`. Unwinding needs landing pads plus `.eh_frame` and LSDA tables, and comes later. The abort-only stage needs a standard library built the same way (`-Zbuild-std`).

**CPU fallback at first:** inline assembly, most SIMD intrinsics, and coroutine edge cases.

## 6. Frontend stages (built second)

### 6.1 Lexing

**Implemented** in `kernels/lexer.h`, `kernels/lexer.cu` and `src/lexer.rs`, but nothing uses the tokens yet, as the parser comes next.

Rust tokens are not a regular language: block comments nest, and raw strings must match their number of `#`. A finite-state scan like gpucc's would need a slow path for such files. This design has none:

1. For every byte, find the end of the token that would start there. This is ordinary code that follows `rustc_lexer` exactly, and the CPU reference shares it.
2. From the first byte of a file, these ends form a chain that visits exactly the real starts. Within blocks of 256 bytes, pointer doubling finds where each chain leaves the block. Nearly all chains meet, so there is little more than one such place per block.
3. Pointer doubling over these places marks the real ones, and then each block marks the starts in it.
4. A prefix sum numbers the tokens, and each start writes its token.

A thread would take long to step through a long token: one test of Rust's suite has a token of 8 MB, which took 4.5 seconds. So bit masks tell for every 64 bytes where a scan could stop, like at quotes or line ends, and where the next 64 bytes with such a stop are.

**Checked** with `tests/lexer.sh`: the tokens are identical to those of `rustc_lexer` for 35,794 files (332 MB, 86 million tokens: Rust's test suite, compiler and standard library, and popular crates), and for random files made of pieces that are hard to tell apart.

**Speed** for 36 MB of the compiler's source, on a GTX 1060: 54 ms for the kernels, and about 120 ms with copying the source to the GPU and the tokens back. `rustc_lexer` also takes 120 ms, on one core. So the lexer pays off only once the parser on the GPU reads the tokens there, and even then lexing and parsing are 0.2% of a build (section 8).

Shebangs and frontmatter are not handled: whoever calls the lexer has to skip them.

### 6.2 Parsing

**Implemented so far:** matching the brackets, in `kernels/lexer.cu`. The nesting depth of every token is a prefix sum. The partner of an opening bracket is the first later token after which the depth is back to what it was, which a tree of minimums over groups of 16 finds in a few steps. Files where a bracket has no partner or the wrong one are marked, so that they can go to rustc for its error messages. `tests/lexer.sh` compares all of this with a stack on the CPU.

Also implemented, in `kernels/items.h`: **the items of a file**, with their kind, name and extent, including those in modules, traits, implementations and extern blocks. For every token, the GPU finds where the next item would start if one started there. For a module that is its first item, and for a closing bracket the token after it. So the items of a file are one chain in the order of the source, and the same kernels as for tokens (section 6.1) find the real ones. No file, module or nesting depth has to wait for another.

`tests/lexer.sh` compares them with the syntax tree of rustc's parser. They are identical for all 34,450 files that rustc accepts and that only have supported items (1.5 million items). Items it does not know are marked, so that rustc can take over such a file: 145 files of Rust's test suite, with the experimental `reuse` and contracts.

Also implemented, in `kernels/syntax.h`: **everything inside of items**, which is signatures, types, patterns, statements and expressions, as a flat syntax tree:

- Every pair of brackets is parsed by its own thread. The thread of the brackets around it says what to expect there, like arguments, match arms or fields. So the GPU goes through one level of brackets after the other, first to count the nodes and then to write them.
- Long lists are split into parts first, at places where an element surely ends, like a `;` in a block. Otherwise everything on a level would wait for the longest one.
- Inside of a pair, all other pairs are only single steps. What remains is rarely nested deeply: operators, generic arguments, and chains like `if a {} else if b {}`.
- Threads on a GPU have little space for recursion (and none in Metal), so the parser has none. Its routines are written like functions that call each other, but keep their variables on a small stack of their own. Groups that need more than its 64 entries are parsed again by threads with 256. Whatever is nested even deeper is left to rustc.
- A node has a kind, the bytes that it covers, and its first inner node. Inner nodes come before outer ones.

`tests/lexer.sh` compares kinds and positions of all nodes with rustc's syntax tree, also for random code. They are identical for the same files, except for about 170 more files of Rust's test suite that are left to rustc, mostly because of experimental syntax: 18.5 million nodes. Code that is only valid in the 2015 edition is not compared.

Not done yet:

- **Errors.** Most files with errors are noticed and left to rustc, but not all: 165 files of Rust's test suite are not. Examples are wrong escapes in strings and keywords in the wrong order. Builds need this before they can use the parser.
- **Speed.** The kernels take about 250 ms for the source of rustc (36 MB), longer than the 180 ms of one core of the CPU. Threads next to each other parse different things, so they mostly wait for each other.

### 6.3 Macro expansion and name resolution

Imports can expose macros, and macros can create imports, so these run as rounds:

1. Resolve all currently resolvable imports and macro paths in parallel.
2. Expand all resolved `macro_rules!` calls in parallel.
3. Send proc-macro calls to the CPU as one batch.
4. Parse the results and repeat until nothing changes.

**Implemented so far:** step 2, in `kernels/macros.h`. Every call is expanded by its own thread: it tries the rules in order like rustc's matcher, where several ways to match can be open at once, and uses the parser of section 6.2 for fragments like `$x:expr`. What the variables matched goes into a list, and a count and a write pass produce the new tokens. Comments with documentation become attributes first, as macros see them. Experimental syntax like `${concat(..)}` and ambiguous calls are left to rustc. Builds do not use any of this yet.

What a variable stands for gets invisible brackets, like in rustc. So `$a * 2` stays right if `$a` is `1 + 1`, and the parser and later macros see which kind of fragment it is.

Also implemented: **the rounds**. A round finds the macros and the calls, looks up the macro of each call, expands all of them, and puts the results in their places. Calls in the arguments of other calls wait for a later round, which a prefix sum over their brackets tells. All words stay in the order of the source, so the scope of a macro is a range of words, also if another macro defined it. The last one before a call that is in scope counts.

**Macros of other crates** come before the words of the program, as rustc has them in its metadata: each crate is expanded first, and the macros that it exports are kept. So `$crate` knows which crate it means, and the rules of a macro follow the edition of its own crate. Each round also resolves all names as described below, and a call follows its path and imports like they do. If its macro is not known yet, it waits until the others are expanded, as they can bring the import or the macro. Where rustc's metadata of other crates is missing, as in `gpurust-expand`, macros are found by their names only.

**Macros that are built into rustc** have rules as well, in `kernels/builtin.rs`. `panic!`, `unreachable!` and `assert!` become what rustc's code makes of them, depending on the edition. Others, like `format_args!(..)`, become `builtin # format_args(..)`, syntax that rustc's parser has for some of them. As these are not calls any more, calls in their arguments are expanded in the next round. Those without calls in their arguments, such as `stringify!`, `line!` and `cfg!`, are left as they are.

**Conditional compilation** runs before each round. Every `#[cfg(..)]` and `#[cfg_attr(..)]` is evaluated by its own thread, which also finds where the thing that it belongs to ends: an item, statement, field, match arm, argument and so on. Everything that is removed disappears in one step, like calls in a round. `#[test]` functions go in the same way.

**Modules in other files** are loaded after that, because conditions decide which ones exist. The CPU reads them and puts their words in the place of `mod name;`. Macros can make such modules, so this is also done again after each round. `include!("..")` works in the same way.

`tests/macros.sh` compares the results with those that `rustc -Ztrace-macros` prints, in two ways. The first takes every call on its own. Checked by hand with more code:

| Calls in | Same as rustc's | Different | Left to rustc | Not compared |
|---|---|---|---|---|
| The crates of `tests/crates` | 7,417 | 0 | 0 | 423 |
| 4 folders of Rust's UI tests | 1,024 | 2 | 67 | 122 |

- The comparison has no name resolution. It tries all macros with the name of the call, and one of them has to give rustc's result. Calls are not compared if the files have no macro of that name.
- The 2 differences are calls of macros that were written by other macros, whose real definition is not in the files.
- It compares the text of the tokens. Whether symbols are joined, which tokens form an invisible group, and hygiene are not checked here.

The second way expands whole programs in rounds. Everything that rustc expanded has to be there, equally often, and nothing else. `tests/macros.sh` does this for the programs in `tests/run`, `tests/macros.rs`, `tests/macros_cfg.rs`, and `tests/macros_user.rs`, which uses macros of another crate. With more code, checked by hand:

| Programs | All calls are there | Calls | Only expanded here | Only by rustc |
|---|---|---|---|---|
| The crates of `tests/crates`, and what they need | 95 of 96 | 63,174 | 0 | 4 |
| 4 folders of Rust's UI tests | 162 of 181 | 1,334 | 1 | 137 |

The crates are expanded together with everything that they depend on, except for proc macros. The 4 missing calls are made by derive macros. The tests need experimental syntax, attributes and derives made with `macro_rules!`, macros that are renamed by `use`, and calls in the arguments of `include_str!` and similar macros before these are evaluated. One expanded to something wrong, because it needs hygiene, which came later.

Speed: the GPU is slower so far, with about 390 ms to match and count the 25,736 expansions of the first row, where one core of the CPU needs 200 ms for everything.

**What macros became is parsed** by the parser of section 6.2, as one more kind of brackets. What is expected in them depends on the place of the call: an expression, a type, a pattern, statements or items. `m!(..);` and `m! {..}` become any number of statements, as rustc decides that before it expands them. Nodes refer to words instead of bytes, because the same bytes of a macro can become many things.

`tests/names.sh` compares the syntax trees of expanded crates with rustc's: the kinds of all nodes, what is inside of what, and the names in paths, patterns and fields. For the 96 crates of `tests/crates`, all 1,630,149 nodes are the same. Most UI tests that differ need macro features that are missing here, or `reuse`.

Speed: the GPU is slower here too, as every level of brackets takes about 1 ms, and macros add levels. `tokio` takes 42 ms, and 10 ms on one core of the CPU.

**Modules and imports** are resolved in `kernels/resolve.h`, in every round of the expansion and once after it:

1. The items of the program are found as in section 6.2, now in the expanded words. Items in the bodies of functions are found by the words before and at their start, without parsing the bodies, and braces with such items are modules without a name. A tree with the largest ends of 16, 256 and so on items finds the module around each one.
2. Every item adds its names to its module, for types, values and macros, with what can see them. Names are 64-bit hashes of their text, which are assumed to differ.
3. Every import is looked up by its own thread, with what the last round found for the others, until nothing changes. This takes 6 rounds at most in the crates below. Each round starts from scratch, so there are no wrong results to take back when a name turns out to hide one of a glob import.

A lookup follows the glob imports of a module, instead of copying all names into every module that has one. What other crates export comes from rustc's metadata.

`tests/names.sh` also compares all names in all modules with rustc's: what each one is, from which crate, and who can see it. With more code, checked by hand:

| Programs | Same as rustc | Names | Imports | Only found here | Only by rustc |
|---|---|---|---|---|---|
| The crates of `tests/crates`, and what they need | 96 of 96 | 151,228 | 12,449 | 0 | 0 |
| 18 folders of Rust's UI tests | 1,173 of 1,206 | 10,713 | | | |

- Most of the 33 tests need experimental syntax, above all `reuse` (16), or hygiene. Others do not get to this step in rustc either. Two are about names that rustc itself warns about.
- Names of items in function bodies are not compared here, but below.
- No macro call in these crates and tests had to be found by its name only.

**Paths in code** are resolved in `kernels/bodies.h` after the last round. A usual compiler walks through a function and keeps a stack of what is visible. Here, every node of the syntax tree with a path gets its answer on its own:

1. Nodes tell those inside of them who is around them.
2. Each variable, label and parameter, also of `for<'a>`, becomes a name and an interval of words where it is visible: a `let` from its end to the end of the block, `if let` in the rest of the condition and the block, and so on. A name in a pattern can also be a constant, so those are looked up first.
3. Each path looks for the interval around it with its first name that starts last. Blocks with items of that name come in between, and then the module follows as for imports. The rest of a path goes through modules, enums and traits. What is left needs types, like `len` in `Vec::len`.

**Hygiene** is a number per word, its mark: which call wrote it, and which mark the word had in the macro. Variables and labels have to have the same mark as their uses. If a name that a macro wrote has no such variable, it is looked up again from the place where the macro is defined, with the mark that it had there.

`tests/names.sh` compares what each path, variable, label and lifetime stands for with rustc's, including traits in bounds, as part of the syntax trees. For the 96 crates above, all 679,113 are the same, and all trees of 1,121 of the 1,206 UI tests. Three tests differ only here: two need the hygiene of `macro` instead of `macro_rules!`, and one has an import that rustc warns about.

| All names, paths and imports once | GPU | One core of the CPU |
|---|---|---|
| `tokio` | **32 ms** | 41 ms |
| `windows-sys` | **25 ms** | **25 ms** |
| `rayon` | **14 ms** | 15 ms |
| `zerocopy` | **40 ms** | 49 ms |

Not done yet: variables in the text of `format!("{x}")`, evaluating macros that are built into rustc, proc macros (step 3), and hygiene of `macro`.

Crates that rely heavily on proc macros pay one CPU-GPU round trip per round, so batching matters.

### 6.4 Type checking

First collect all item signatures, then check bodies in parallel, one per warp:

- Each worker has its own union-find table for inference variables.
- Impl tables are shared, read-only, and indexed by `(trait, simplified self type)`.
- Trait goals use an explicit stack, not recursion, with strict depth and step limits.
- Solved goals **without inference variables** go into a shared cache.
- A body exceeding any limit is sent to rustc.

**Tasks.** Done means that it runs on the GPU and gives the same results as rustc for the 96 crates of section 6.3:

- [x] Names, paths, variables, labels and lifetimes that types and bodies use ([6.3](#63-macro-expansion-and-name-resolution))
- [x] Types in signatures: fields, constants, functions, aliases and impls
- [x] `T::Name` through bounds and the traits that they need
- [x] Conditions of `where` and other bounds
- [x] Defaults, aliases and needed traits of other crates, from rustc's metadata
- [x] Tables of all impls, with those of other crates and the derives of the standard library
- [x] Trait solving: which types have which traits, and what associated types are
- [x] What `impl Trait` and `async fn` promise: their bounds
- [ ] The type behind `impl Trait`, and its auto traits (needs bodies)
- [ ] Remembering answers per type: long searches, such as `Send` for the types of syn, still run on the CPU and take most of the time there
- [x] Evaluating constants in types, such as array lengths: arithmetic, casts, `size_of`, and names of other constants
- [ ] Constants in types that need more, such as a `const fn`
- [x] Bodies: inference variables, literals, operators, patterns, fields, method calls, `Type::name`, `?` and control flow
- [x] Comparing the types of all expressions and patterns with rustc's
- [x] Bodies: closures, `async` blocks, `.await`, functions as values, coercions to `dyn`, and what the body of a function with `impl Trait` in its result returns
- [x] Bodies: assignments to patterns, `const` blocks, and names in associated types
- [ ] Bodies: `gen` blocks and `async` closures, and variables in the text of `format!`
- [x] Bodies on the GPU. Of 63,334 in the 96 crates, about 440 need more time or memory than a GPU thread gets and go to the CPU
- [ ] Making it faster than one core of the CPU, which it is not yet
- [ ] Impls and bodies that derive macros and proc macros make
- [x] Checks of items: missing, unknown and duplicate items of impls, impls for types and traits of other crates, unconstrained and unused parameters, numbers of arguments for types and traits, names that are there twice, and overlapping impls
- [x] Names in paths that stand for nothing, for something else, or for something private
- [ ] Other checks that reject invalid code: lifetimes in arguments, visibility, `unsafe`, exhaustive `match`, and errors in bodies
- [ ] Using the results in builds, with rustc for what exceeds a limit

Borrow checking is separate ([6.5](#65-borrow-checking-and-const-evaluation)).

**Implemented so far:** the signatures, in `kernels/types.h`: the types of fields, constants, functions, aliases and impls, and the conditions of `where` and other bounds, all without lifetimes. Builds do not use them yet. A usual compiler converts a type when something asks for it, and then everything that this one needs. Here, that takes two steps in which no thread waits for another:

1. Every node of the syntax tree with a type makes its own *terms*. A term can name those of other nodes by their number before they exist. An alias like `io::Result<T>` is the term of its definition and a list of what its parameters are, and nothing is replaced yet. The same goes for defaults of parameters and for `Self`.
2. Every signature is written out by its own thread, which replaces parameters on the way, with a stack and limits. Two that are the same are then equal word for word.

`T::Item` needs more: a thread looks through the bounds of `T`, then through the traits that those need, until one has a type with this name. Bounds count only inside of the item that they are written for. In `dyn Trait`, types that are fixed by other traits that it needs are added as well.

What other crates have, such as defaults, aliases and the traits that a trait needs, comes from rustc's metadata in the same form.

`tests/names.sh` compares all signatures with rustc's `type_of`, `fn_sig` and `impl_trait_ref`, and the conditions with `explicit_clauses_of` and `explicit_item_bounds`. For the 96 crates of section 6.3, all 108,177 signatures and 23,533 conditions are the same, on the GPU as well. In 1,206 UI tests, 7,087 and 1,748 were compared. Apart from tests with syntax or macros that are missing here, the 5 tests that differ use `dyn` with trait aliases or `checked_type_aliases`, which are experimental. Constants in types are evaluated if they are made of numbers, arithmetic, casts, `size_of` and other constants, where values and sizes of other crates come from rustc. 109 of these signatures have constants that need more, such as a `const fn`; they are only compared without the value. Not compared: the values of large constants, the type behind `impl Trait`, and conditions that rustc adds on its own, like `T: Sized`.

| Names, paths, imports and signatures | GPU | One core of the CPU |
|---|---|---|
| `tokio` | **38 ms** | 51 ms |
| `rayon` | **22 ms** | **22 ms** |
| `zerocopy` | **58 ms** | 74 ms |

**Traits** are solved in `kernels/solve.h`. Impls of this and other crates are in one table by trait and type, and `#[derive(Clone)]` adds to it without being expanded. Each thread has its own room for terms, variables and goals:

1. A goal is `Vec<T>: Clone`, or `<I as Iterator>::Item` with the type that it has to be. Goals are in a list that is gone through until nothing changes. A goal with one candidate is replaced by what that needs.
2. With several candidates, each is tried with a list of its own, and undone. rustc's rules then decide between those that are left.
3. Automatic traits such as `Send` follow all fields, and types can have each other as fields. A goal that is already in the list is not added again.
4. GPU threads get little room and 500 steps for each question. Types that need more go to the CPU, which runs the same code with 20,000 steps, since one GPU thread is much slower at a long search. What exceeds that has no answer.

Nothing in the kernels may call itself: the compiler then reserves too little stack without a warning, and threads fault, sometimes only when the GPU's memory is nearly full.

`tests/names.sh` asks for every type in every signature which of 33 traits it has, such as `Copy`, `Send` and `Iterator`, and what its associated types are. For the 96 crates, the 2.7 million pairs of a type and a trait are the same as rustc's, on the GPU and on the CPU. 1,309 questions have no answer, 11 of them because of limits, and the others mostly since they depend on the type behind `impl Trait`. 278 types are left out, such as those with constants that are not evaluated.

**Bodies** are checked in `kernels/infer.h`. It follows the order of rustc, as types can depend on it: each node with its expected type, conversions at the same places, and goals for the solver that wait until enough is known. Nothing calls itself; each node being checked has a frame.

What is not implemented yet gets the type "not known". That spreads to all variables that it meets, and an integer that could have got its type from there does not become `i32`. So a type is either what rustc finds or left open, and never a guess. Of the 570,036 types of expressions and patterns in the 96 crates that are written in the source (not those from macros, or of closures and functions), 568,860 (99.8%) are found, and the others are left open. None are different. In 49,317 of the 49,567 bodies (99%), none of these is left open. Another 31,735 types have closures or functions in them and are not compared, and neither is what macros make. Bodies where a search for a trait takes more than 20,000 steps are given up, which mostly happens in `zerocopy`, in what its macros make.

Closures, async blocks and functions have types of their own, which only exist while a body is checked. What a closure gets and returns comes from the goals about its type that are still waiting, such as `F: FnMut(T) -> U`, so closures are checked after the other arguments of a call, as in rustc. Whether a closure is `Send` or `Copy` depends on what it captures, and has no answer yet.

On the GPU, workers take bodies from a list, and each has about 200 KB for its types, variables, goals and frames:

- There is one worker for each group of 32 threads (a warp). Such a group runs one instruction at a time, and threads that check different bodies take turns. With a worker in each thread, one long body held up 31 others.
- A body that takes more than about 0.15 seconds or needs more room is left to the CPU. That runs the same code, with a copy of the tables that the GPU has made. The screen can use the same GPU, and the driver stops what runs for too long.
- Large functions of the kernels must not be inlined. Otherwise the kernel compiler needed more than 11 GB and did not finish in ten minutes.

The tests compare the types of all 962,509 nodes, also those from macros, between the GPU and the CPU, and there are no differences. This meets the gate of M5 for these crates, as far as types of expressions go: rejecting invalid code is still missing. But it is no faster yet: names, signatures, traits and bodies of `tokio` together take 2.0 seconds, and 1.3 seconds on one core of the CPU.

Methods are looked up in rustc's order: for each type that automatic dereferencing gives, by value, `&` and `&mut`, and each time first the methods of impls without a trait and of bounds, then those of traits in scope. For this there are tables of functions and constants by name, and of traits by module.

Known dependencies between bodies: `impl Trait` return types, auto-trait leakage through them, and constants used in types. These need ordering or deferral.

I found no published GPU implementation of comparable type checking, so **this is research**. Even rustc's own next-generation trait solver took [nearly four years](https://blog.rust-lang.org/2026/08/21/enabling-next-solver-on-nightly) and has had exponential slowdowns in some cases.

### 6.5 Borrow checking and const evaluation

- **Borrow checking:** per-function dataflow over bitsets, which suits all-lanes execution. Closures are processed before their parents.
- **Const evaluation:** a MIR interpreter with step and memory limits, falling back to the CPU.

### 6.6 Errors

The GPU only needs to detect that a crate **might** be invalid. It then reruns rustc on the CPU for proper diagnostics. Rejecting valid code is therefore only slow, but **accepting invalid code is a correctness bug**. Until the GPU checker is trusted, `cargo check` in CI remains authoritative.

## 7. Memory and scheduling

- One arena per stage, freed in bulk. No general-purpose allocator in kernels.
- Prefer count, prefix sum, write. Where sizes are unpredictable, use a bump allocator with overflow detection and retry.
- Work is split into waves that fit in VRAM.
- Sort jobs by estimated size, and split giant functions only if they are shown to dominate.
- Dependency crates stay cached in VRAM as GMIR, keyed by content hash.
- Kernels have step limits, so a compiler bug cannot hang the GPU.

## 8. Performance model

Moving only the backend has a hard ceiling. If the backend is a fraction `p` of build time and becomes `s` times faster:

```text
speedup = 1 / ((1 - p) + p / s)
```

| Backend share | Best case, with an infinitely fast GPU |
|---:|---:|
| 40% | 1.7x |
| 60% | 2.5x |
| 80% | 5x |

The shares above are illustrative. The real split [varies by crate](https://kobzol.github.io/rust/rustc/2024/03/15/rustc-what-takes-so-long.html), and M0 measures it. Linking also stays on the CPU.

**Measured on 2027-01-01** with `scripts/bench.sh`: debug builds of `tests/crates` and its dependencies on 8 hardware threads, without incremental compilation. Best of three, in seconds:

| Backend | All crates | Last crate and linking |
|---|---:|---:|
| LLVM | 14.6 | 1.33 |
| Cranelift | 13.5 | 1.42 |
| gpurust, GPU | 13.5 | 1.26 |
| gpurust, CPU encoder | **13.4** | **1.22** |

Where the 55 CPU-seconds of such a build go (the build scripts and proc macros, built with LLVM, are included):

| Phase | Seconds |
|---|---:|
| Type checking | 16.1 |
| Borrow checking and other MIR checks | 11.1 |
| Trait coherence | 6.1 |
| Writing metadata | 5.3 |
| Macro expansion | 4.1 |
| Code generation | 3.9 |
| Linking and archives | 3.2 |
| Collecting monomorphizations | 2.9 |
| Parsing | 0.1 |

- **The backend share is well below the table above**, so the M0 gate ("backend share justifies the work") fails for debug builds of ordinary crates.
- **Batch size matters.** The GTX 1060 encodes 25 million records per second in large batches, about six times one CPU core. Units of ordinary crates have about 3,500 records, where fixed costs of about 2 ms per batch cancel that.
- **The next planned stages would gain little.** Monomorphization is 5% of the time, and parsing 0.2%. Only type and borrow checking are large, and those are the main research risk (M5, M6).
- rustc's parallel frontend (`-Zthreads`) and LLD gained at most 3% here.

**Release builds** of the same crates, where LLVM's optimizer takes about half of the CPU time:

| Backend | All crates | Last crate and linking |
|---|---:|---:|
| LLVM | 21.4 | 1.63 |
| Cranelift | **14.3** | **1.23** |
| gpurust, GPU | 15.7 | 1.51 |
| gpurust, CPU encoder | 15.5 | 1.54 |

What the generated code then achieves, in milliseconds (`-O`):

| Benchmark | LLVM | gpurust | gpurust before section 5.2 |
|---|---:|---:|---:|
| Sieve | **10.1** | 11.0 | 52.0 |
| Matrix product | **0.5** | 0.8 | 4.2 |
| Integer loop | **42.5** | 42.9 | 44.3 |
| Sorting | **4.6** | 6.4 | 64.3 |
| Hash map | **1.6** | 2.6 | 35.2 |
| Recursive calls | 10.3 | **10.1** | 29.1 |

The optimizations were developed with these six programs, so they look better here than elsewhere. `scripts/programs.sh` measures nine others. They were written afterwards, but some optimizations have come from studying the `VecDeque`, the moving bodies and the `BinaryHeap` since:

| Program | LLVM | gpurust | Ratio |
|---|---:|---:|---:|
| CRC of bytes | **3.4** | **3.4** | 1.0 |
| Parsing and evaluating expressions | **5.8** | 6.3 | 1.1 |
| Sorting strings | **7.1** | 7.9 | 1.1 |
| Counting words in a `BTreeMap` | **5.5** | 6.1 | 1.1 |
| Formatting numbers | **6.8** | 8.4 | 1.2 |
| Shortest paths with a `BinaryHeap` | **2.5** | 4.2 | 1.6 |
| Movement of bodies, in floating point | **1.4** | 3.1 | 2.3 |
| Iterator chain over bytes | **0.7** | 2.4 | 3.6 |
| `VecDeque` as a queue | **0.7** | 2.8 | 4.3 |

**Fair baselines:** `rustc` debug with LLVM, `rustc` with Cranelift, and both with the parallel frontend. Report cold and warm times, and end-to-end `cargo build` time. Beating Cranelift is the real test.

**Best fit:** large clean builds with many monomorphized functions. **Poor fit:** small incremental edits, where little parallel work exists.

## 9. Development environment

The current machine constrains the project:

| Item | Found | Impact |
|---|---|---|
| GPU | GTX 1060 3 GB (compute capability 6.1) | Usable for correctness work, not for performance claims |
| CUDA | No `nvcc` found | NVRTC 12.9 in `.toolchain/` compiles the kernels at runtime, so no toolkit install is needed. CUDA 13 dropped this GPU generation |
| Rust | Stable 1.98.1 | Needs a pinned nightly for `rustc_private` |
| OS | Windows 11, WSL2 not wanted | Develop natively; run Linux programs in CI (section 16) |

At gpucc's density of about 20 warps per SM, this card offers roughly 180 workers, against about 1,600 on an RTX 3090. It may well lose to the local CPU. Benchmarks need a rented or newer GPU with at least 12 GB.

This GPU also predates independent thread scheduling, so locks between lanes of one warp can deadlock. Use lock-free structures only.

### CUDA and GPU support policy

- Kernels must build with both **CUDA 12.x and 13.x**.
- The minimum architecture is **`sm_61`** (Pascal) for now, so development works on the current machine. CUDA 13 builds start at `sm_75` (Turing).
- Newer hardware features are optional fast paths, never requirements.
- If Pascal support becomes a burden, raise the minimum to `sm_75`, which is also gpucc's stated minimum.

## 10. Milestones

Each milestone ends in a gate. If a gate fails, stop and reconsider rather than continuing.

| | Deliverable | Gate |
|---|---|---|
| **M0** | Profile rustc on ~10 crates; GMIR draft; exporter; CPU reference backend | Backend share justifies the work; `hello world` runs via `cpu-ref` |
| **M1** | GPU codegen for monomorphized MIR, `panic=abort` | Small `no_std` programs, then `std` programs, match rustc's output |
| **M2** | GPU monomorphization, simplification, function merging | Instance set matches rustc; **backend stages beat Cranelift on a modern GPU** |
| **M3** | Unwinding, wider coverage, fallback merging, daemon | `ripgrep` and `regex` build and pass their tests |
| **M4** | GPU lexing, parsing, `macro_rules!`, name resolution | AST and resolutions match rustc on the top 100 crates |
| **M5** | GPU type checking prototype | At least 90% of bodies checked without fallback, with no disagreements with rustc |
| **M6** | GPU borrow checking, const evaluation, MIR building | End-to-end build with rustc used only for fallback |

**M2 is the main go/no-go point.** M5 is the main research risk. M0-M3 remain a useful product if M5 fails.

## 11. Testing

**Final acceptance gate:** pass the tests in [`rust-lang/rust/tests`](https://github.com/rust-lang/rust/tree/main/tests). Suites that inspect another backend's internals, such as `codegen-llvm`, cannot apply to any non-LLVM backend. Every exclusion must be listed with a reason, and nothing may be skipped silently. 
**Status on 2027-01-01:** met, in CPU mode on Linux and Windows. All tests that apply pass. For the executable tests in `tests/ui`:

| | Debug | With `--optimize` (`-Copt-level=2`) |
|---|---:|---:|
| Linux, CPU mode | 4,170 of 4,170 | 4,169 of 4,169 |
| Windows | 4,131 of 4,131 | 4,130 of 4,130 |

About 200 more on each are skipped with a reason. Some cannot be judged because they also fail with LLVM under `tests/ui.py`: 10 on Windows, and 12 or 13 on Linux. Tests that only check compiler errors are not counted: they never reach code generation.

`tests/ui.py` prints the current list, and `.github/workflows/ui.yml` runs it on eight machines in about two minutes.

`tests/incremental` rebuilds changed programs with a shared cache, and checks which codegen units were reused. `tests/incremental.py` runs it: on Windows, 171 of 171 pass. Four more expect LLVM's separate step for link-time optimization, three are for other platforms, and two cannot be judged because they also fail with LLVM under this runner.

`tests/run-make` uses the compiler like a build system does, and checks the files it makes. `tests/run_make.py` runs it: on Windows, 331 of 331 pass. Another 49 do not apply: 31 ask for LLVM IR or bitcode, 13 for code for another target, and 5 for LLVM's profiling or its list of passes. For 73 there is no baseline, mostly because rustc's distribution lacks what they need, such as Enzyme, clang and FileCheck. The rest are for other platforms.

`tests/run-make-cargo` and `tests/build-std` run Cargo, mostly to build the standard library from source. `tests/run_make.py --cargo` runs them: 6 of 6 pass on both platforms, among them building `std` with each panic strategy. The test that builds `core` for all tier 1 targets is limited to the two that gpurust generates code for. Of the others, 8 need another target or LLVM, and 2 cannot be judged because they need more of the Rust repository.

`tests/ui-fulldeps` has programs that use the compiler as a library. `tests/ui.py --suite ui-fulldeps` runs it: on Windows, 49 of 49 pass, also with `--optimize`.

`tests/debuginfo` drives a debugger and checks what it prints. `tests/debuginfo.py` runs it with GDB on Linux, where 132 of 132 pass, and with CDB on Windows, where 39 of 39 pass. Without CDB, it builds a small replacement from `tests/cdb.cpp`, which runs the commands in the debugger engine that comes with Windows. Three tests are excluded: `opt/dead_refs.rs` needs variables in optimized builds, and both variants of `macro-stepping.rs` expect `next` to stop twice in one `println!`, which comes from how LLVM orders blocks. `pretty-std/main.rs` on Linux and `type-names.rs` on Windows also fail with LLVM under this runner. Others need another platform, or a newer or older debugger.

On Linux, `tests/incremental` passes 174 of 174, `tests/ui-fulldeps` 50 of 50, and `tests/run-make` 375 of 375.

`tests/codegen-units` checks which functions the compiler generates code for, and how it divides them. `tests/codegen_units.py` runs it: 47 of 47 pass on Linux and 46 of 46 on Windows, as one is only for Linux.

`tests/coverage` builds programs with `-Cinstrument-coverage` and checks the report of LLVM's `llvm-cov`. `tests/coverage.py` runs it, together with `coverage-run-rustdoc`: 121 of 121 pass on Linux and 119 of 119 on Windows, as two are not for Windows. Two more have nothing to run.

The other suites do not apply:

| Suite | Reason |
|---|---|
| `codegen-llvm`, `assembly-llvm`, `assembly-gcc` | Compare the output of another backend |
| `mir-opt`, `pretty` | Check rustc before code generation |
| `rustdoc-*` | Check rustdoc, which generates no code |
| `crashes` | Known compiler bugs that should still crash |
| The `.cov-map` files of `coverage` | Describe LLVM IR |

- **Differential, per stage:** compare every GPU stage with `cpu-ref` or rustc.
- **End to end:** run rustc's run-pass UI tests, then the test suites of popular crates.
- **Negative tests:** rustc's compile-fail tests must be rejected from M5 onward.
- **Fuzzing:** generate random MIR with [Rustlantis](https://github.com/cbeuw/rustlantis) and compare program behaviour.
- **Determinism:** build twice with different worker counts and require identical objects.
- **Fallback rate:** track it as a headline metric, so silent CPU work cannot flatter results.

## 12. Main risks

| Risk | Mitigation |
|---|---|
| Trait solving does not fit GPU workers | Leave until M5; limits plus fallback; M0-M3 stand alone |
| CPU frontend hides backend gains | Measure in M0 before building |
| rustc internals change constantly | Pin a nightly; confine all `rustc_private` use to the exporter |
| Monomorphization exhausts VRAM | Counting passes, waves, early deduplication |
| Miscompilation | Differential testing and fuzzing from M1 |
| Export and copy cost cancels gains | Measure the exporter in M0; write GMIR directly into pinned memory |

## 13. Decisions

1. **Goal:** practical faster builds of real crates, not a research demonstration on a Rust subset.
2. **Vendor support:** NVIDIA only for now. Apple GPUs may follow after Linux (section 16).
3. **Performance measurement:** deferred. M0 and M1 can proceed on the current GPU. The M2 gate still needs a newer GPU with at least 12 GB; the card is not chosen yet.
4. **CUDA versions:** 12.x and 13.x, with `sm_61` as the initial minimum (section 9).

## 14. Next steps

The measurements in section 8 fail the gate for debug builds: the stages planned next (M2, M4) cover 5% and 0.2% of the time. Release builds gain the most. The order of what follows:

1. **Better release builds** (section 5.2): more inlining, smaller stack frames, and a data-parallel design for the passes.
2. **Type checking** (M5), which is where most of the time goes. High risk.
3. **Linux support** (section 16): test on a Linux machine with an NVIDIA GPU. This needs hardware.

## 15. Current implementation

| Path | Role |
|---|---|
| `src/lower.rs` | CPU: monomorphized MIR to GMIR |
| `src/opt.rs`, `src/values.rs` | CPU: optimizations on GMIR for release builds |
| `src/gpu.rs` | Chooses between the GPU and the CPU reference |
| `src/cuda.rs` | Loads CUDA and NVRTC, runs the kernels |
| `src/batch.rs` | The thread that owns the GPU; compiles waiting units together |
| `src/server.rs` | Lets the compiler processes of a build use the GPU context of `cargo gpurust` |
| `src/abi.rs` | CPU: assigns arguments to registers and stack slots, for Win64 and System V |
| `src/x86.rs` | CPU: table of vector instructions |
| `src/asm.rs` | CPU: inline and global assembly, and rare LLVM intrinsics |
| `src/debug.rs` | CPU: collects lines, inlined calls and variables for the debug info |
| `src/types.rs` | CPU: describes types for the debug info |
| `src/dwarf.rs`, `src/codeview.rs` | CPU: write the debug info for Linux and for Windows |
| `src/coverage.rs` | CPU: counters and tables for `-Cinstrument-coverage`, in LLVM's format |
| `src/eh.rs` | CPU: Linux unwind and exception tables, from the record offsets the GPU computes |
| `src/coff.rs`, `src/elf.rs` | CPU: object file writers; the first also makes the Windows unwind tables |
| `kernels/codegen.h` | x86-64 encoder, shared by the GPU and the CPU reference |
| `kernels/kernels.cu` | Registers, frame layout, sizing, encoding |
| `kernels/scan.h` | Prefix sums |
| `kernels/lexer.h`, `kernels/lexer.cu`, `src/lexer.rs` | The lexer, and the matching of brackets (sections 6.1 and 6.2), not used by builds yet |
| `kernels/items.h` | Finds the items of a file (section 6.2) |
| `kernels/syntax.h` | Parses what is inside of items (section 6.2) |
| `kernels/macros.h`, `kernels/macros.cu`, `src/macros.rs` | Expands macro calls (section 6.3) |
| `kernels/builtin.rs`, `kernels/builtin_panic.rs` | What macros that are built into rustc become, as rules |
| `kernels/resolve.h`, `kernels/names.cu` | Modules and imports (section 6.3) |
| `kernels/types.h` | Types in signatures (section 6.4) |
| `kernels/chain.h` | Finds the real tokens and items among all possible ones, for every program on the GPU that needs them |
| `src/world.rs`, `src/bin/gpurust-expand.rs` | Expand crates with what they need, and compare the macros with those of rustc |
| `src/names.rs`, `src/bin/gpurust-resolve.rs` | Resolve imports, and compare the names in all modules with those of rustc |
| `src/lexer_check.rs`, `src/bin/gpurust-lex.rs` | Compare tokens, items and syntax with those of rustc |

**What runs on the GPU:** register allocation, stack frame layout, instruction selection, encoding, branch resolution and relocation generation. **What does not yet:** everything up to and including MIR lowering, and object file writing.

**Difference from section 5.3:** the GPU encodes one GMIR record **per lane** instead of one function per warp, and branches have a fixed size. Values get registers as follows:

- Every record adds its references to a count per slot, weighted by loop depth, and extends the range of records in which the slot is in use. Loop depth is a prefix sum over backward jumps.
- Each function then gives callee-saved registers (5 on Linux, 7 on Windows) to its most used scalars. Slots that are in use at different times share one. Slots whose address is taken stay in memory. This is the only step that runs per function.
- Pairs of scalars have two slots, so that each half can have a register.
- A record takes its operand straight from the previous record's result if possible, and a branch uses the flags of the comparison before it.
- Frame offsets are prefix sums over the slots. Temporaries of different statements share memory.

Threads exchange records within a block before encoding, so that neighbouring lanes encode the same kind.

**Unwinding.** Linux uses the usual `.eh_frame` and exception tables; cleanup code continues in the frame of its function. Windows runs cleanup code on top of the stack of the code that panicked, so there it is a separate function (`FUNCLET`) that reaches its parent's slots through `rbp`. Its tables are for `__C_specific_handler` rather than the C++ handler that LLVM uses. That handler destroys the exception when a `catch_unwind` stops it, so a filter function moves the panic payload to the catching frame first.

**LLVM's remaining roles.** The installed `rustc` assembles inline assembly, and compiles calls to LLVM intrinsics that `src/x86.rs` has no instruction for.

**Not supported yet:** debug info for variables in optimized builds, 128-bit atomics, LTO (ignored with a warning), stack protectors on Windows (ignored with a warning), sanitizers, and the calling conventions of interrupts and of other languages' runtimes.

**Usage:** see [README.md](README.md). `gpurust` and `cargo gpurust` wrap `rustc` and `cargo` with the backend flags. `GPURUST_BACKEND` selects `gpu` (default), `cpu`, or `verify`, which runs both and requires identical output. `tests/run.sh` compares program behaviour with LLVM builds.

## 16. Platforms

**Linux on x86-64 with NVIDIA is the top priority.** Windows and Linux both stay supported.

| Platform | Status |
|---|---|
| Windows x86-64, NVIDIA | Works |
| Linux x86-64, NVIDIA | The main target, because build servers and cloud GPUs mostly run it. Generated programs work in CI. Running the kernels on a Linux machine's GPU is untested |
| macOS on Apple Silicon | Later. Needs Metal kernels, an AArch64 encoder and Mach-O output |

The output format and calling convention follow the **compilation target**, not the host. A Windows machine can therefore generate Linux object files, and the same kernels serve both.

| Layer | Windows | Linux |
|---|---|---|
| Object files | COFF | ELF |
| Calling convention | Win64 | System V |
| CUDA library | `nvcuda.dll` | `libcuda.so.1` |
| Testing | Local GPU | GitHub Actions runs programs in CPU mode; the local GPU generates Linux code on Windows and compares it with the CPU encoder |
