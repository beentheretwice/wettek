# wettek — coding conventions (binding)

These are decided. Don't re-litigate them in reviews or plans; follow them.

## Architecture: functional core, imperative shell

- **Pure core**: parsing, merging, labeling, formatting, state transitions live in
  modules with NO I/O, NO threads, NO GUI imports (`transcript.rs`, the
  parse/assign half of `diarize.rs`). Everything in the core is unit-testable
  with plain `#[test]`.
- **Thin shell**: WASAPI, files, processes, egui live at the edges
  (`audio.rs`, `writer.rs`, `transcribe.rs` runners, `app.rs`). Shells
  translate I/O into core calls and back; they contain no decisions worth testing.
- Module map (SRP): `audio`=capture · `writer`=encode/mux · `recorder`=session
  state machine + thread lifecycle · `session`=on-disk format ·
  `transcript`/`diarize`(parse/assign)=pure logic · `transcribe`/`diarize`
  (runners)=external process orchestration · `app`=rendering glue only.

## Supply-chain policy (company, 2026-12-04)

**Never download executables.** Libraries are OK: crates.io crates, pip
packages, native *libraries* fetched by the build (e.g. ONNX Runtime DLL via
`ort`), and model/data files (ONNX, ggml). If a tool only ships as an exe,
find its library form or reimplement the piece in Rust. Owner-approved
exception (2026-12-08): first-run setup may install CPython via winget from
the official python.org package. Setup downloads use officially vetted
sources with exact version pins only: python.org (via winget manifest),
PyPI (requirements.txt pins), Hugging Face Systran weights, k2-fsa release
assets, nuget.org Microsoft.ML.OnnxRuntime. Artifact integrity is
TOFU-pinned per machine in %LOCALAPPDATA%\WettekNotes\cache\checksums.json
(never hardcode checksums in code — upstream rotation must not brick setup).

## Rust-first rule (owner directive 2026-12-04)

The product is a Rust project. A non-Rust component is allowed ONLY when it is
demonstrably best-in-class for its job (today: faster-whisper for local ASR,
sherpa-onnx binaries for diarization) — and always behind a process boundary
(audio in → files out), never linked into the app. Anything that can be Rust
without a quality/feasibility loss IS Rust.

## Dependency rule (DIP) — without trait-object ceremony

- Seams are **channels, process boundaries, and pure functions** — not
  `Box<dyn Trait>` injection. No `mockall`, no hand-written fakes for things an
  e2e can test for real (SAPI-synthesized speech + real models > mocks).
- Introduce a trait ONLY when a second real implementation exists
  (OCP-on-demand, YAGNI until then). When that day comes: small focused traits
  (ISP) + one shared contract test suite all implementations must pass (LSP).
- Closed sets = enums + `match` (`TrackKind`, `Event`, `State`). Never a trait
  for a fixed set.

## Error handling

- `thiserror` typed errors in modules; `String` only after crossing into UI events.
- No `unwrap`/`expect`/`panic!` outside tests and CLI arg validation.
- Threads never panic: failures become `Event`s; one dead track must not kill
  the other; every exit path finalizes files (Ogg EOS page, atomic
  `meta.json` tmp+rename).

## Responsiveness

- The UI thread never does disk I/O, WASAPI, encoding, or blocking waits.
- Background work reports through the event channel; audio path uses bounded
  channels (drop + count, never block capture).
- Repaint only while something is moving; idle = zero repaints.

## TDD workflow

- Pure logic: red-green — failing test first, minimal code, refactor.
- Bug fixes start with a failing reproduction test.
- `cargo test` stays hermetic: no Python, models, network, or ffmpeg. Anything
  needing real tools is `#[ignore]`d e2e, run explicitly
  (`cargo test -- --ignored`).
- Test the line: state machines, parsers, merge/label logic, format conversion
  = heavy unit tests. Pixel layout, window creation, OS dialogs = thin glue,
  verified by compile + screenshot, not unit tests.
- GUI widgets stay dumb: if a widget needs logic, extract it to the core first.

## GUI specifics (egui)

- No font glyphs outside egui default coverage (● ▶ 📂 render as tofu) — text
  labels + `painter()` shapes.
- Long dynamic strings (device names) get truncated before they break layouts.

## Feature maps (mandatory across the UI lifecycle)

- Every user-facing surface (view, window, popup, menu, control cluster) has
  exactly one file in `feature-map/` — user path, deterministic UIA selectors,
  proof criteria — indexed in `feature-map/INDEX.md`.
- Birth: a new surface ships its map file **in the same commit**. Change:
  renamed/moved/removed controls update the map **in the same commit** as the
  code. Death: deleting a surface deletes its map file with it.
- Verification drives the app FROM the maps (`verify-cli drive --uia-name` or
  UIA scripts), never from guessed selectors. A selector that fails live means
  map or code is stale — fix the drift in the commit that found it.
- Public snapshot pushes (rule below) include a live selector re-verification
  pass. Method + crawl checklist: the `maintain-feature-map` skill.

## Scripted patches

- When applying multi-site edits via a script (python `replace`, sed), the
  call MUST verify each anchor landed (grep for every new call site) — silent
  no-op anchors shipped a dead filter once (2026-12-07).

## Comment discipline (owner-mandated, 2026-12-07)

No inline comments or suppressions in committed code. Survivors: API docs
(`///`, `//!`), `// SAFETY:`, `// EXTERNAL:`. The `check-comments` gate runs
at pre-commit — never `--no-verify`. Knowledge lives in DESIGN.md, this
file, and the `rust-win-audio` skill — not in code comments.

## Commits & repo hygiene

- `feat:` / `fix:` / `chore:` / `docs:` prefixes; commit per plan task.
- Never commit: `recordings/`, `tools/diarize/`, `tools/models/`, `__pycache__`,
  `vocab.txt` / `vocab.local.txt` (personal ASR bias lists, untracked;
  transcribe.py auto-appends both when present).
- Windows-only for now: gate platform code with `cfg(windows)` rather than
  pretending to be portable.
- Public pushes to GitHub go through an orphan snapshot branch (single
  squashed commit from sanitized master) — never push local master directly.
  Repo git identity is `beentheretwice` + GitHub noreply (repo-local config;
  do not revert to a personal email — GitHub attributes commits by email).
  Never push master directly: pre-sanitization history contains
  house/employer terms and real transcript fragments. Audit before every snapshot: no keys (runtime reads
  `~/.pi/agent/auth.json`), no real meeting content in fixtures, no ASR
  vocab files (both are personal, untracked).
