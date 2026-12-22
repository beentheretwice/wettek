# wettek — DESIGN.md

Token contract (single source: `src/ui_theme.rs`; no raw `Color32`/
`CornerRadius`/`Margin` literals in views). Deviations are logged here.

## Themes

Native engine: `native-theme-egui 0.8` (egui 0.37). `src/native_ui.rs`
builds a `ThemeAtlas` per mode and installs it (`ThemeAtlas::install`) —
fonts, text sizes, spacing, padding, radii, widget states all come from
the theme. Four modes via `ui_theme::UiTheme` (settings `theme`):
`System` (OS-read theme incl. accent, `Theme::from_system_or_default`),
`Win11Light` (`win11`: unmodified Windows11 light preset; both atlas slots
resolve against `ThemeContext::light()`), `Default` (Windows11 light preset
+ pastel palette overlay), `Dark` (Windows11 dark preset). App surfaces
without a native widget equivalent (chat bubbles, banner fills, speaker
colors) read `theme::cur()`, whose palette is converted from the resolved
theme's semantic color roles (`native_ui::convert`). All modes pass the AA
contrast loop in `native_ui::tests`. Role-specific widget styling (inputs, checkboxes,
radios, combos) goes through `native_scope` in `app.rs`
(`input_scoped`/`check_scoped`). Pastel overlay (mode Default):
window/view #FFFFC5 · card #F7EFA8 · text #2B2B2B · muted #544E3C ·
border/divider #E0D58A; accent/selection/link/caret/status stay native.

## Rules

| Rule | Value |
|---|---|
| Widget metrics | native (Windows11 preset / OS theme) — no app overrides after install |
| App geometry | bubbles pad 10 · field margin (10,12) · cards (12,10) · banner (6,4) |
| Type scale | native theme typography; hierarchy via `TextStyle::Heading` + strong |
| Radii | native per widget role (square-corners directive retired 2026-12-09, full-native decision) |
| Touch floor | native (44dp mandate retired 2026-12-09, full-native decision) |
| Window geometry | phi: 633.6dp fixed width (528 × 1.2, min 547.2dp) · y on 38.2% axis · phi-centered; eframe persistence + first-frame off-screen clamp |
| Settings dialog | 547.2dp content width (456 × 1.2) · centered in viewport (anchor CENTER_CENTER + constrain_to content_rect; scroll reset to App on open) · inner margin L28/R20/T14/B12 · categories ordered App → You → Recording → Transcription → Summaries · category bodies indented via `ui.indent` |
| Top InfoBar | `egui::Panel::top` above List/Detail · `bg_info` (light: 9% accent over white #E7F1FF; dark: 19% accent over window) + 3dp `border_info` left bar · bold title + message + stacked action buttons (1 primary) · status banners use 9% `tint_over` surfaces + `ensure_contrast` AA text, auto-dismiss 4 s |
| Numerals | live numbers Monospace (`fmt_duration` always `.monospace()`) |
| Linked parts | 60-min rejoin match () →  on new part only; library parent row +  painter-triangle pill + indented child rows (same ); detail / toggle (default This part), gap-skipped timeline + scrubber ticks + part dividers; combined summary in  +  (originals untouched) |
| Player bar | pinned bottom of session detail · full-width painter scrubber (`accent` fill + 4–5.5dp thumb, `separator` track, `is_scrubbing` guard) · Play/Pause + −5 s/+15 s + tabular `elapsed / total` + right-aligned mute/slider (popover <130dp free width) · volume persisted in `settings.player_volume` |
| User chat bubbles | flush-right of the 0.618 bubble column in detail + live preview;  (accent darkened to >=6:1 vs white),  (white),  (#FFE58F search hits) |
| Synced transcript | active turn = `tint_over(accent, bg_card, 28)` + 1dp `accent` stroke · turn change smooth-scrolls bubble to 25% viewport height over 280 ms `ease_out_cubic` · wheel pauses follow + `Follow playback` chip · per-message clip play (+150 ms tail) via `cpal` + `opus_pure` |
| Motion | view transition 220 ms ease-out · REC pulse 1.6 s; gated on `SPI_GETCLIENTAREAANIMATION` |
| Scrollbars | `VisibleWhenNeeded` on every `ScrollArea` |
| Layout | single-pane List ↔ Detail; narrow mode (<600dp): vertical stacking per proportional-layout-system §2 |
| Window state | eframe `persistence` restores size+position |
| Density | `egui::Grid` for key/value rows; one overflow menu ("•••") |
| Manual hit tests | any click outside egui's own `Response` system must pass `click_on_top_layer` (layer-stack guard) before firing |
| Tray & background | `tray-icon` 0.26 on GUI main thread + dedicated `MenuEvent` pump thread → `TrayCommand` channel + `ctx.request_repaint()`; X hides to tray only when `launch_at_startup` is true (`CancelClose` + `Visible(false)`); restore via `Visible(true)`/`Focus` + Win32 `SW_RESTORE`; 1:1 Teams call trigger = WASAPI per-process peak (all ms-teams.exe PIDs, >=0.0005 for 2 ticks) + 30 s audio-silence end; diagnostics in %APPDATA%\WettekNotes\observer.log; call-end watch during recording = 1 s targeted HWND check (HangupDebounce 2 misses) → 15 s silence + 15 s warn (30 s grace), rejoin cancels; autostart = HKCU Run `"<exe>" --autostart` (zero admin); single GUI instance via `Local\WettekNotes.GUI.SingleInstance` mutex + focus handoff |
| Verification | any UI change runs desktop-ui-verify verify-cli + 10-point checklist; artifacts under `.pi/artifacts/` |

## Phi exceptions (stated per proportional-layout-system §4 UX-first override)

| Rule | Exception | Reason |
|---|---|---|
| Default width = 0.618 × work area | fixed 633.6dp (owner 2026-12-10: +20% over 528dp) | utility recorder form factor |
| Min size 640×400 | 547.2×460 | 640 min-width breaks the single-pane narrow layout |
| Media/cards at h = w/1.618 | cards are content-height | no media cards; rows/lists size to content |
| Focal points on 38.2/61.8 axes | full-width primary CTA | single-column narrow mode; one primary action per surface |
| Wayland placement fallback | N/A | Windows-only (`cfg(windows)`), per AGENTS.md |
| Adaptive two-pane & date filter | `W >= 1024dp`: left library pane `(W * 0.382).clamp(360, 440)` holds Notes header, record card, filter chips + grouped date dropdown (`All/1w/2w/1m/3m/6m`, calendar months via `chrono::Months`, persisted in `settings.library_filter`), full-pane search, and virtualized list with accent selected-row highlight; right pane shows selected `detail_view` (no `< Retour`) or centered waveform placeholder. `W < 1024dp`: single column with `< Retour`. Record panel collapsed by default (`unwrap_or(false)`); `[Démarrer] [refresh]` always visible when idle, refresh hidden while recording. |
| Empty-state logo | vector Notes pen mark (`paint_notes_logo`, 94dp rounded tile `bg_card` + `separator` stroke, `label` nib + `logo_tip` #5A3A1E light / #D4A57A dark) replacing audio-waveform bars; copy is note-first ("Select a note"/"Sélectionnez une note") |
| Record panel collapse & 50/50 actions | collapsed hides ALL controls (pickers + Start + refresh); expanded shows Microphone, Audio system, then 50/50 Start + framed refresh-icon button below the second picker (Pause/Stop also true 50/50) |
| Checkbox & radio scopes | egui 0.37 `WidgetState` has no Checked state; `native-theme-egui` stores the checked fill/mark in `RoleVariant::Selected`. `check_scoped(ui, checked, ...)` MUST pass the bound bool (`RoleVariant::Selected` when true, `Normal` when false; radio groups use `Normal`) — never hardcode `Normal` for checkboxes. |
| Recording collapse + Whisper pipe | recording panel collapsible via same `record-panel-open` key; collapsed header keeps pulsing REC/PAUSED dot + monospace elapsed timer on the right; Space pause/resume stays active when collapsed. faster-whisper worker pipes read via `read_pipe_lines` (raw bytes + lossy UTF-8, never drop pipe on CP1252 bytes); `transcribe.py` reconfigures stdout/stderr UTF-8 + writes binary UTF-8 JSONL. |
| Whisper tuning & Auto-tune | Settings → Transcription exposes `whisper_model` (`small` default), `whisper_cpu_threads` (`0` = auto), `whisper_beam_size` (`5` default), `whisper_batch_size` (`1` = off; `>1` = `BatchedInferencePipeline`). `tune::default_candidates` / `tune::pick_best` (≤2% WER drift vs beam 5, ≤25% RAM budget, max 4 GB) drive `tools/tune_whisper.py` via the `Optimiser pour ce PC…` background action (blocked while jobs run). |
| Hidden autostart + safe tuning | window starts hidden when `--autostart` OR `settings.launch_at_startup` is true (visible fallback if tray init fails). `TuneSample.dropped_spans` rejects any Whisper config that introduces >12s speech gaps vs beam-5 baseline (BatchedInferencePipeline + VAD clipped 30–48s spans on full 37-min FR audio; defaults stay `beam=5, batch=1`). |
| Test instance isolation | `--instance-suffix <name>` sets `WETTEK_INSTANCE_SUFFIX` before threads spawn: suffixed single-instance mutex (`Local\WettekNotes.GUI.SingleInstance.<name>`), settings + recordings redirected to `%TEMP%\WettekNotes-test-<name>` (seeded once from real settings.json), tray icon + meeting observer + auto-record + setup probe + ASR prewarm disabled, window shown on the (hidden) desktop. Enables `hidden_verify.py launch --exe ... --arg=--instance-suffix --arg=uitest` without touching the live tray app. |
| No telemetry / phone-home | `ort::init_from(...).with_telemetry(false)` disables ONNX Runtime ETW telemetry for Nemotron + Sortformer; `proc::harden_no_telemetry` sets `HF_HUB_DISABLE_TELEMETRY=1`, `DO_NOT_TRACK=1`, `ANONYMIZED_TELEMETRY=False`, `CACTUS_TELEMETRY=0`, `PIP_DISABLE_PIP_VERSION_CHECK=1` on all Python/pip spawns; `transcribe.py` & `tune_whisper.py` use `HF_HUB_OFFLINE=1` + `local_files_only=True` when the model is cached; Cactus benchmark loads `libcactus.dll` directly (0 URLs/telemetry symbols in binary) with `CACTUS_TELEMETRY=0`. |
| Recording tags + delete modal + LLM profiles | `SessionMeta.tags` (normalized via `session::normalize_tags`, max 12×32 chars), `settings.library_tag` filter (`search::tag_matches` / `collect_tags`), detail inline tag editor. Delete uses `egui::Modal` + `Surface::Dialog` + `Role::Dialog` + `Palette::danger_button_bg` (`accent_surface_for_white(red)` ≥6:1 white text); Setup/Copy/Citations windows use `Surface::Dialog`. Named `LlmProfile`s (`settings.llm_profiles`, `active_llm_profile`, default `kimi`) mirror into legacy `llm_*` on switch/Save. |
| Library toolbar rhythm | 3 aligned rows: (1) status chips left + borderless `effacer` right (visible only when chips/date/tag/query active; resets all), (2) left-aligned `Étiquettes` + date filter dropdowns (8dp gap, active value in accent_text), (3) full-width search with 28dp left gutter + painted magnifier (4dp / 6dp vertical gaps). Add/Edit LLM profile uses `egui::Modal` (`Surface::Dialog`, 400dp) over a read-only active-profile summary card. |
| Settings window chrome | uses `Surface::Window` + `Surface::WindowTitleBar` + inner `Role::Dialog` (never raw `Frame::window(ui.style())`, which bypasses theme window fill/title bar); verified across all 4 themes (`window_surface_matches_theme_window_background`). |
| In-place transcript/summary editing | Click a transcript bubble or summary line (incl. Action-Items tasks) to edit in place: single editor at a time, commit on blur / Ctrl+Enter (Enter for single-line), Esc cancels. Transcript edits key by merged-turn start-ms in `meta.json.transcript_edits` (overlay applied post-`merge_turns`; `transcript.json` stays generated; `transcript.md` rebuilt on commit; cleared on re-transcription). Summary edits are raw-line-index replacements in `summary.md`; `summary.generated.md` + `citations.generated.json` are immutable snapshots written at generation (backfilled on open for older sessions). A modified item shows a 22dp revert chip (`ITEM_CHIP`/`CHIP_ARC_*`) fading in at the item's end on hover (egui `animate_bool`); revert restores that item only and re-syncs tasks (done-state carried by parsed position). Edited lines drop their citation (truthfulness); revert restores it from the snapshot. Disabled when `parts.len() > 1` (linked full-meeting view). |
| Chromeless in-place editor | The editing TextEdit uses `egui::Frame::NONE` (no fill, no stroke, zero margin) with the item's own text color (`user_bubble_fg` in user bubbles, `label`/`label_secondary` on summary rows), so it occupies exactly the label's box with zero layout shift. Any primary click outside the editor rect commits (`editor_rect` tracked per frame); blur/Ctrl+Enter/Enter commit, Esc cancels. Summary/task labels render inline markdown via `md_segments`/`markdown_job` (CommonMark flanking rules: `**strong**` → accent color, `*em*` → italics, `` `code` `` → monospace+accent; unmatched delimiters stay literal). Revert chip fills `bg_card` so it blends with card/bubble surfaces. |
