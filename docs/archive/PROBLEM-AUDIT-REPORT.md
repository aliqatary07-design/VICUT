# VICUT Problem Audit Report

**Date:** 2026-12-11
**Scope:** entire repository — Rust workspace (`crates/core`, `crates/cli`, `crates/plugin`, `crates/media-intelligence`, `apps/desktop`), web app (`apps/web`), API (`apps/api`), scripts, CI, configs.
**Method:** four parallel read-only audits (every source file in each area) plus direct verification of the highest-severity claims in this session.
**No code was changed.** This report only records problems.

**Evidence legend**

| Mark | Meaning |
|---|---|
| ✅ | Reproduced directly in this session (command run or code read here) |
| ◐ | Read-verified by an auditor against the exact file/lines, not re-run here |
| ○ | Static-analysis/reasoning finding; needs a runtime repro to confirm |

Automated checks that pass today: `cargo check -p vicut-core`, `tsc --noEmit` on the web app, and the web test suite (600 tests per the repository's own reports; not re-run here).

---

## 1. Executive summary

| Area | State | Worst problem |
|---|---|---|
| `crates/core` | Compiles ✅, but runtime bugs | `split_clip` can silently lose the second half of a clip |
| `crates/cli` | **Does not compile** ✅ (51 errors) | No CLI command is usable |
| `crates/plugin` | **Does not compile** ✅ (375 errors) | Plugin platform unusable; registry self-deadlocks |
| `apps/desktop` | **Does not compile** ◐ (GPUI toolchain unavailable here) | Build blockers + three unsaved-work loss paths |
| `apps/web` engine | Compiles, tests pass | ffmpeg filter graph uses wrong input indices; planar audio bug |
| `apps/web` UI | Compiles | Seek slider jumps to 0 then to project end |
| `apps/api` | Compiles | Auth middleware never executes → every endpoint public |
| `crates/media-intelligence` | Orphaned | Outside workspace, broken path dependency |

**The ten most serious problems**

1. **API is fully public** — auth/permission hooks are Elysia local plugins, so they never run for the routes (`apps/api/src/index.ts:41-58, 93-96`). A hardcoded all-permission key ships in source (`index.ts:13-32`).
2. **`vicut-cli` does not compile** — 51 errors (private imports, removed enum variants, wrong module path).
3. **`vicut-plugin` does not compile** — 375 errors.
4. **`PluginRegistry` self-deadlocks** on install/uninstall/enable/update/set_config (RwLock write guard re-acquires a read lock).
5. **Desktop app does not compile** (read-verified): missing `Keyframe` import, `gpui::Into`, wrong `observe_window_appearance` receiver/arity.
6. **Desktop can lose unsaved work three ways** — open, close/quit, and non-atomic save that truncates the previous file.
7. **ffmpeg export plan is invalid for any multi-input timeline** ✅ (`ffmpeg-plan.ts:400/462/666/684`).
8. **Exported stereo audio is scrambled** ✅ (`export-mp4-webcodecs.ts:296-310` declares planar, writes interleaved).
9. **`split_clip` data loss** (`crates/core/src/project.rs:1112-1119`) plus speed ignored when advancing `source_in`.
10. **Transport seek slider is broken** ✅: drag start seeks to 0, release seeks to project end.

---

## 2. Build and compile status

| Crate | Command | Result |
|---|---|---|
| `vicut-core` | `cargo check -p vicut-core` | ✅ passes |
| `vicut-cli` | `cargo check -p vicut-cli` | ✅ **fails: 51 errors, 11 warnings** |
| `vicut-plugin` | `cargo check -p vicut-plugin` | ✅ **fails: 375 errors, 16 warnings** |
| `vicut-desktop` | not run | ◐ toolchain unavailable; four concrete compile errors found by reading |
| `vicut-media-intelligence` | not run | not a workspace member; its `vicut-media` path dep has no `Cargo.toml` |

### 2.1 CLI compile errors (critical)
`crates/cli`:
- `project_io.rs:53` calls `parse_frame_rate(doc.get("fps"))` with an `Option<&Value>`; the only definition is `main.rs:175 fn parse_frame_rate(s: &str)` (and it is not in scope).
- `main.rs:4`, `project_io.rs:6` import `ClipTransform`, `ClipTimeMap`, `CaptionCue`, `ClipTransition`, `TransitionType`, `TransitionDirection` from `vicut_core::project`; `project.rs:13-25` imports them privately, not `pub use`.
- `main.rs:588-589`, `project_io.rs:648-650` use `TransitionDirection::Forward/Reverse`; only `Left/Right/Up/Down` exist (`transitions.rs:25-31`).
- `main.rs:627`, `project_io.rs:723` use `TrackSource::Auto`; only `Manual/Detector` exist (`advanced.rs:261-266`).
- `main.rs:580-586` matches `transition.kind` without the `Fade` arm (six variants → non-exhaustive).
- `commands/export.rs:4,43`, `commands/edl.rs:4`, `commands/render_plan.rs:4` reference `crate::render_plan`, but the module is `crate::render` (`main.rs:8`).
- Also `project_io.rs:102,134`: `unwrap_or(&vec![])` borrows a dropped temporary (E0716).

### 2.2 Plugin compile errors (critical)
`crates/plugin`:
- `lib.rs:18-33` re-exports `McpCapabilities`, `McpTool`, `McpResource`, `McpPrompt` from `api`, which defines none of them (they are in `mcp.rs`).
- `lib.rs:19` and `:42` both export `PluginResult` → duplicate definition.
- `lib.rs:42-44` exports `compute_checksum`, `copy_dir_all`, which are private.
- `sandbox.rs:411-417` calls `PluginWorker::spawn` (3 params) with 4 args and the wrong type.
- `sandbox.rs:124-154` moves `call_counter`, `pending_calls`, `running`, `last_heartbeat` into a closure and uses them again.
- `sandbox.rs:335,342` match `TryRecvError` against `recv_timeout` (returns `RecvTimeoutError`).
- `sandbox.rs:390` `impl Plugin for NoopPlugin {}` while `api.rs:663-681` has no default methods.
- `sandbox.rs:434-436` `.cloned()` on `Option<&PluginWorker>` where the worker is not `Clone`.
- `sandbox.rs:493` implements `PluginApi` without its supertraits; `sandbox.rs:724-729` uses `?` in a `fn` returning `()`.
- `lifecycle.rs:147-151,322-326` pass `Arc<dyn PluginApi + Send + Sync>` where `Box<dyn PluginApi + Send>` is expected, and touch the private `PluginHost::api_impl`.
- `lifecycle.rs:210-238` uses `current` after the `installed` guard is dropped.
- `render.rs:9-11` references nonexistent `vicut_core::RenderPlan` / `vicut_core::render_plan`; `render.rs:58-59` reads `kf.id`/`kf.prop` which `KeyframeView` lacks; `render.rs:104-109` passes `MediaTime` to `from_ticks(i64)`; `render.rs:116-128` calls `.as_str()` on core enums.

### 2.3 Desktop compile errors (critical, read-verified)
`apps/desktop`:
- `project_file.rs:802` uses `Keyframe` without importing it (E0412).
- `main.rs:145-146` calls `cx.observe_window_appearance(...)` where `cx` is `&mut App`; in GPUI 0.2.2 it is a `Window` method and the callback takes 2 params, not 3.
- `timeline.rs:258` uses `gpui::Into::into(...)`; GPUI exposes `IntoElement`, not `Into`.
- `render_plan.rs:583-605` tests use `MediaTime` without it being in scope.

---

## 3. API (`apps/api`) — security

| ID | Sev | Location | Problem | Status |
|---|---|---|---|---|
| A1 | **Critical** | `index.ts:41-58,93-96`; `auth.ts:31-39`; all route files | Auth and `requirePermission` are anonymous Elysia plugins. In Elysia 1.x, hooks in an anonymous plugin are local to it unless `.as("global")`; mounted as siblings on the root app they never run. **Every `/projects`, `/media`, `/render` endpoint is public** with no `Authorization` header. | ◐ reproduced against installed Elysia 1.4.30 |
| A2 | **High** | `index.ts:13-32` | Hardcoded all-permission key `vicut_dev_key_123` in source, no env/secret indirection. | ✅ read here |
| A3 | **High** | `index.ts:62-70`; `auth.ts:71-76` | CORS headers are never emitted (same plugin-scoping issue), and `Access-Control-Allow-Origin: *` with `Allow-Credentials: true` is invalid per Fetch spec. | ◐ |
| A4 | Medium | `index.ts:98-110` | `onError` is registered after the routes, so validation errors return Elysia's default 422 schema dump, not the documented `{success:false,error:"VALIDATION_ERROR"}`. | ◐ reproduced |
| A5 | Medium | `index.ts:35-38`; `routes/projects.ts:110,263,296,319`; `routes/render.ts:49,90` | No ownership/tenancy checks; `projectAccess` always returns true and is never called; render job ids are guessable (`render_${Date.now()}_${random}`). | ◐ |
| A6 | Medium | `auth.ts:49-68` | Rate limiter implemented but never mounted. | ◐ |
| A7 | Medium | `routes/render.ts:65,199-241` | Render jobs are fire-and-forget simulations (`processRenderJob` not awaited/stored), 10 ms timer per frame; the floating promise can be killed with the request isolate. | ◐ |
| A8 | Medium | `routes/projects.ts:87,93-94`; `validation.ts:194,215,68-82` | `t.Any()` arrays pass schemas, then validation calls `clip.name.trim()` on `{}` → `TypeError` → 500. No max length on project `id`/`name`; `name` is interpolated into `Content-Disposition`. | ◐ |
| A9 | Low | `routes/media.ts:35-37`; `routes/render.ts:143-145` | Pagination not validated (`NaN`/negative slices return empty pages). | ◐ |
| A10 | Low | `renderPlan.ts:391-399` | 32-bit FNV-1a hash used as plan identity (collision-prone). | ◐ |
| A11 | Low | `apps/api/package.json:12,16,18` | `"elysia": "latest"`, `"wrangler": "latest"`, `"@cloudflare/workers-types": "latest"`; no `bun.lock`. | ◐ |
| A12 | Low | `auth.ts:22-25,71-76`; `package.json:13` | Dead `defaultAuthConfig`, `corsConfig`; `zod` declared but never imported. | ◐ |

---

## 4. Web editor engine (`apps/web/src/lib/editor`)

### Critical / High

| ID | Sev | Location | Problem | Status |
|---|---|---|---|---|
| W1 | **Critical** | `ffmpeg-plan.ts:400,462,666,684` | `idx = inputs.length` where `inputs` is the flat argv array, then emitted as `[${idx}:v]`/`[${idx}:a]`. First input is 0 by accident; every later input references a nonexistent stream index (an image input adds 8 argv entries). Any multi-input export is rejected by ffmpeg. Tests only assert filter substrings, never indices. | ✅ code read here |
| W2 | **High** | `export-mp4-webcodecs.ts:296-310` | Buffer is written interleaved (L,R,L,R…) but `AudioData` is declared `format: "f32-planar"`. Exported stereo audio is garbled. The test fake never inspects `data`. | ✅ code read here |
| W3 | **High** | `audioengine.ts:499-629` | `play()` is async but writes shared globals (`liveSources`, `startCtxTime`, `startTicks`) at the end; callers don't await (`store.ts:809`, `PreviewPanel.tsx:135/145/199`). Overlapping plays interleave and the playhead can jump. No generation token/guard. | ◐ |
| W4 | **High** | `compound.ts:34-51,254-274` | Packing a compound drops `transform`, `timeMap`, `audioFx` (fields do not exist in `CompoundChild`); expand cannot restore them → silent data loss. | ◐ |
| W5 | **High** | `scripting.ts:45-60,136` | `new Function` with a regex denylist "sandbox" (`while(true)`, `eval(`…). `while(1)`, recursion, or `api.constructor.constructor(...)` bypass it; user code has full page privileges and can hang the tab. | ◐ |

### Medium

| ID | Sev | Location | Problem | Status |
|---|---|---|---|---|
| W6 | Medium | `compound.ts:296-331,342-411,135-213` | Compound child keyframes are not rebased on trim/split/clamp; expand can throw (`keyframe time must be 0..duration`) or animate the wrong media. | ◐ |
| W7 | Medium | `project.ts:1179,1309` vs `:1810` | `trimClipStart`/`splitClip` advance `sourceIn` by `delta` while `rippleTrimStart` uses `delta * speed` → for 2× clips the second half repeats content. | ◐ |
| W8 | Medium | `timemap.ts:630-638` | For clips without a time map the buffer duration uses the timeline span, not the source span; `speed ≠ 1` audio is cut short or silent at the end (preview and export). | ◐ |
| W9 | Medium | `export-mp4-webcodecs.ts:223-229,243-249` | Encoder/muxer error callbacks `throw` asynchronously instead of rejecting the export promise → uncaught exception, job can hang. | ◐ |
| W10 | Medium | `export-webm.ts:189-209`; `export-mp4-recorder.ts:172-210` | Error paths skip `await stopped` and track stop; possible unhandled rejection and leaked capture stream. | ◐ |
| W11 | Medium | `render-job.ts:186-281` | Worker `cancel()` terminates the worker, so the promise never settles; a pre-aborted signal is ignored and the render runs anyway. | ◐ |
| W12 | Medium | `export-mp4-run.ts:160-174` | "Run-time" revalidation uses the enqueue-time snapshots, so it can never detect edits made while queued. | ◐ |
| W13 | Medium | `project.ts:890-898` vs `:1066-1087` | `addClip` does not enforce lane/type compatibility (text/adjustment/multicam on an audio lane); `validateProject` misses it. | ◐ |
| W14 | Medium | `ffmpeg-plan.ts:604-609` | xfade offset is `durA`, not `durA − D/2`, so the cross is not centered on the cut as `transitions.ts` defines. A test pins the wrong value. | ◐ |
| W15 | Medium | `ffmpeg-plan.ts:426-449,511-534` | ffmpeg geometry diverges from the painter: x/y not scaled by `k`, anchor ignored, text opacity dropped. | ◐ |
| W16 | Medium | `export-mp4.ts:130-133` | Width/height clamped independently → distorted aspect ratio for large canvases; ffmpeg path bypasses the validation gate. | ◐ |
| W17 | Medium | `templates.ts:547-565` | Multicam angle ids are remapped but `activeAngleId` is not → templates with multicam fail validation. | ◐ |
| W18 | Medium | `assets.ts:643-670` | `relinkAsset` replaces bytes before metadata; if the metadata write fails the asset is permanently corrupt (no rollback, unlike `importMediaFile`). | ◐ |
| W19 | Medium | `voiceover.ts:186-203` | `recorder.start()` outside the try/catch can leak the mic stream; no `onerror` leaves `stop()` pending forever. | ◐ |

### Low

- `shortcuts.ts:71-79,84` — `?` and unmodified `+` are unreachable because Shift is consumed by an earlier branch.
- `mediacache.ts:209-217` — in-flight waveform decode keyed only by asset id; concurrent callers with different bucket counts share the wrong result.
- `renderer.ts:328,360`; `compositor.ts:341-350`; `export-painter.ts:569-572` — repeated O(n) scans in per-frame paths (plan segments, adjustments).
- `store.ts:877-896` — `updateAsset` can replace `objectUrl` without revoking the old one (latent).
- `ui-store.ts:132-136,308-315` — responsive dock collapse latches off after the first manual toggle.
- `captions.ts:158-166` — millisecond rounding breaks exact SRT/VTT round-trip for sub-millisecond cues.
- `store.ts:304-311` + `history.ts:47-63` — no-op edits still create undo entries.
- `theme.ts:86` vs `preferences.ts:43` — default storage key mismatch (latent).
- `i18n.ts:80-83` — sequential interpolation can substitute inside already-inserted values.
- `export-mp4.ts:278-290` — stale-plan detection skips clips deleted after the plan was built.
- `audioengine.ts:356-375` — concurrent decodes of the same asset are not deduplicated.

### Test-coverage gaps (web engine)
`ffmpeg-plan.test.ts` never asserts `[N:v]` indices; the `AudioData` fake ignores `format`/`data`; render-job cancellation only covers `createRenderJob`; no compound pack/expand round-trip tests; shortcut tests don't feed realistic Shift events.

---

## 5. Web UI, routes, state

| ID | Sev | Location | Problem | Status |
|---|---|---|---|---|
| U1 | **High** | `TransportBar.tsx:176`; `PreviewPanel.tsx:149-157` | Seek slider: drag start calls `seek(0)`, release calls `seek(projectDuration)`, ignoring the committed value. Playhead always jumps to 0/end. | ✅ code read here |
| U2 | Medium | `AudioPanel.tsx:56/69`; `TransitionsPanel.tsx:18/20`; `EffectsPanel.tsx:24/37`; `ColorPanel.tsx:54/67` | Rules-of-Hooks violations: hooks after conditional `return null`. Latent React crash and blocks hook refactors. | ◐ |
| U3 | Medium | `styles.css:153-154,344-348`; `theme.ts:64-70` | "System" theme can never render light: `data-theme="system"` still matches `:root:not([data-theme='light'])` (dark tokens). `verify-ui.mjs` asserts the buggy selector. | ◐ |
| U4 | Medium | `routes/editor.tsx:239-269,162-195`; `persistence.ts:329-339` | Durable autosave is cancelled on unmount while load prefers IDB → last edits can be lost and overwritten by the stale IDB copy. | ◐ |
| U5 | Medium | `routes/index.tsx:216-220`; `persistence.ts:196-213,346` | Deleting a project on the home screen removes only the localStorage copy; the IDB copy remains and the project can be reopened. | ◐ |
| U6 | Medium | `routes/__root.tsx:83-93`; `package.json:23-27` | TanStack devtools shell mounted unconditionally in production; devtools packages are runtime `dependencies`. | ◐ |
| U7 | Medium | `TimelinePanel.tsx:1174` vs comment `:1168-1173` | The whole timeline panel re-renders at 60 Hz during playback (`TrackLane`, `TrackHeader`, ruler not memoized), contradicting its documented invariant. | ◐ |
| U8 | Medium | `PreviewCanvas.tsx:98`; `previewClock.ts:68-96` | `detectPreviewCapabilities()` runs on every render (creates a `<video>` element 60×/s during playback). | ◐ |
| U9 | Medium-Low | `routes/editor.tsx:310,313-317`; `shell/Toaster.tsx:52-56` | Export progress toasts use `ttlMs: 0` and never auto-dismiss; stale toasts remain after export. | ◐ |

Additional low-severity UI issues: download object URLs never revoked (`ExportMp4Panel.tsx:202-208,325-335`); play/pause race (`PreviewPanel.tsx:96-114`); `loadImage` fallback unreachable (`ExportMp4Panel.tsx:57-78`); offline decode always resamples to 44.1 kHz (`ExportMp4Panel.tsx:135-145`); `zoom-fit` just zooms 1.25× (`routes/editor.tsx:681-683`); nudge uses a fixed 24 fps (`:708,728`); a11y gaps (tablists without tabpanels/arrow keys, ruler/lane pointer-only, palette `aria-activedescendant` out of range, preferences dialog without focus trap); `LiveNotice message={null}` (`routes/editor.tsx:994`); duplicated context-menu entries (`EditorContextMenus.tsx:181-186,224-229`); identical `Splitter` ternary branches (`Splitter.tsx:64`).

---

## 6. Desktop app (`apps/desktop`)

### Critical (compile) — see §2.3

### High

| ID | Sev | Location | Problem |
|---|---|---|---|
| D1 | **High** | `dialogs.rs:98-130`; `editor.rs:170-186` | Opening a project discards unsaved edits with no confirmation (`dirty` is only read for the status dot). |
| D2 | **High** | `main.rs:57-170`; `editor.rs:663` | Closing the window/quitting discards unsaved edits; no close/quit guard of any kind. |
| D3 | **High** | `editor.rs:200-207` | Save uses `fs::write` directly (truncates first). Disk-full/crash destroys the previous good file. No temp+rename, no backup, no validation before save. |

### Medium

| ID | Sev | Location | Problem |
|---|---|---|---|
| D4 | Medium | `editor.rs:120-126,313-340,…` | Failed edits pop the undo snapshot but never restore the redo stack; `split_clip_at` can leave a half-split document that Undo cannot recover. |
| D5 | Medium | `editor.rs:264-311` | `add_clip_for_asset` checkpoints before fallible work; failure leaves a no-op undo entry and `dirty` stays false even if a track was added. |
| D6 | Medium | `dialogs.rs:112-118,136-150,198-203,225`; `editor.rs:188-207` | Blocking file IO on the UI thread (`App::spawn` runs on the main thread); no file-size cap. |
| D7 | Medium | `timeline.rs:125-137` | Click-to-seek treats window x as lane-local and subtracts a fixed 12,800 ticks (only correct at 900 px/s, above max zoom). |
| D8 | Medium | `timeline.rs:90-99,125-138` | Clicking a clip also moves the playhead (no `stop_propagation`). |
| D9 | Medium | `preview_model.rs:128-144` | Preview ignores `clip.time_map` (freeze/reverse/ramp/remap) though core `source_offset_for` exists and the web uses it. |
| D10 | Medium | `preview_model.rs:120,133,142`; `render_plan.rs:324` | `f32` tick arithmetic loses precision beyond ~139 s. |
| D11 | Medium | `render_plan.rs:423-426,456-578` | Plan JSON drops transition kind/direction; EDL omits transitions and diverges from the web format (effects, keys, captions, adjustments, text, blend, audioFx, ducking, empty-timeline marker, trailing newline). README claims parity. |
| D12 | Medium | `render_plan.rs:148,203-224`; `preview_model.rs:111-123` | Plan/preview ignore `DocExtras` (audioFx, ducking) and compound-child keyframes/effects/text/fades. |
| D13 | Medium | `project_file.rs:670-671`; `timeline_state.rs:127,202-211`; `editor.rs:599` | Crafted project with `start` near `i64::MAX` or a huge duration → overflow panic / unbounded ruler loop (hang/OOM). |
| D14 | Medium | `project_file.rs:928-955,1501-1526,1618-1657` | Unknown fields inside nested objects (effects, captions, transitions, keyframes…) are silently dropped on save, contradicting "Nothing is ever silently dropped". |

### Low
Undo/redo marks the document dirty (`editor.rs:148,162`); frame step doesn't snap (`timeline_state.rs:81-84`); snap is a no-op (`timeline_state.rs:22,53`); clip hue out of GPUI range 0..1 (`timeline.rs:26-34`); no horizontal timeline scroll (`timeline.rs:124,267`); many model features and components unwired (move/trim/rename/multi-select/overlay tracks/markers/transitions/captions/text clips/solo; `ResizablePanelGroup`, `ContextMenu`, `Separator` never instantiated); inspector swallows errors (`.ok()` at `inspector.rs:75,94,120`); stale docs/dead computations (`actions.rs:3`, `shell.rs:1-4`, `timeline.rs:144`, `preview.rs:90`); ticker ~1 % fast and never exits (`main.rs:152-167`); macOS-only accelerators (`main.rs:109-129`); stale export snapshot (`dialogs.rs:210-219`); `with_extension` replaces instead of appends (`dialogs.rs:56-64`); import status overwritten (`editor.rs:216-223`); grade count ignores solo (`preview_model.rs:172-182`); thin and currently unbuildable tests (`scripts/verify-desktop26.mjs` hand-writes JSON); no read size cap; bin cleared on open leaving dangling clips with no relink UI; silent parser coercions (`project_file.rs:1074,1284,1455`); button advertises tab stop without keyboard activation (`button.rs:188`); cross-client hash can never match (UTF-8 serde vs UTF-16).

---

## 7. Rust core (`crates/core`)

| ID | Sev | Location | Problem |
|---|---|---|---|
| C1 | **High** | `project.rs:1081-1120` | `split_clip` clones all keyframes/time-map keys into the second half without rebasing; `validate_fields` can reject the second half **after** the first half was already truncated → silent loss of the clip tail. Even on success both halves replay the full key sequence, and `source_in` advances by `delta` not `delta * speed`. |
| C2 | Medium-High | `project.rs:1051-1052` (trim start), `:1109` (split) | `source_in` advanced without multiplying by `speed`; every other edit (`ripple_trim_start:1243`, `roll_edit:1313`, `slip:1358`, `slide:1409`) does scale. |
| C3 | Medium-High | `project.rs:1243,1313-1315,1358,1409-1411`; `advanced.rs:78`; `motion.rs:175-179,300-304,345,370-376` | Tick math through `f32` (`source_in as f32 + delta as f32 * speed`), exact only to ~140 s at 120 kHz → frame drift on long media. |
| C4 | Medium | `project.rs:906-921` | `rename_marker` mutates the marker before validating; a rejected name leaves the project invalid. |
| C5 | Medium | `captions.rs:115-117,124` | SRT/VTT timestamp arithmetic can overflow `i64` and panic in debug (unbounded hours × 3,600,000). |
| C6 | Medium | `captions.rs:143-168,175,218-225` | Splits only on `"\n\n"` (whitespace-only separators merge cues); `parse_srt` aborts on a malformed block while `parse_vtt` silently skips → inconsistent, lossy. |
| C7 | Medium | `text.rs:267-275` | `strip_caption_tags` removes anything between `<` and `>` (literal `2 < 3 > 1` → `2 1`) and stops early for long lines. |
| C8 | Medium | `time.rs:78-81,149-153` | Public `FrameRate` fields allow `numerator: 0`; `ticks_per_frame` divides by it → panic. Project validation already anticipates this value. |
| C9 | Medium | `transitions.rs:202`; `advanced.rs:61-65,165`; `project.rs:1403-1404` | Raw `i64` addition on project-supplied ticks can overflow (debug panic/release wrap). |
| C10 | Medium | `project.rs:1725-1756`, `:212-214`, `:497-521`, `:523-560` | Validation gaps: transitions only leniently checked (direction vs kind, overlap, video lane); no `fade_in+fade_out <= duration`; no crop-extent check; negative time-map sources allowed; Bezier handles unchecked (NaN/inf). |
| C11 | Low-Medium | `text.rs:220-229` | `font_family_css` quotes only on space/quote/comma; `Inter;background:url(x)` is injected unquoted into CSS. |

Other low-severity core issues: timecode drift for fractional fps (`time.rs:162-174`); `saturating_sub` clamps at 0; `snap_to_frame` truncates toward zero for negative times; `from_seconds` maps NaN to 0; caption byte-length limit rejects CJK; SRT/VTT serializers don't escape `-->`/blank lines; duplicated `is_hex_color`; dead `_ticks_hint`; `add_track(Main)` silently renames; misleading `TrackNotFound`; unsorted tracking samples assumed; invalid multicam angle silently falls back.

Missing tests: speed≠1 trim/split, split with keyframes/time maps, `rename_marker` failure, malformed SRT/VTT, zero-numerator `FrameRate`, fade/crop bounds, transitions from a loaded document, overflow paths.

---

## 8. Plugin system (`crates/plugin`)

Compile failure is §2.2. Runtime design problems:

| ID | Sev | Location | Problem |
|---|---|---|---|
| P1 | **Critical** | `lifecycle.rs:58,72,87,97-115,157-161,243-245,333-336` | `PluginRegistry` re-acquires a read lock while holding the write guard (non-reentrant `RwLock`) → **permanent deadlock** on install/uninstall/enable/update/set_config. |
| P2 | **High** | `lifecycle.rs:178-184` | `disable` shuts down an arbitrary worker (`loaded.keys().next()`); workers are keyed only by UUID with no plugin-id mapping. |
| P3 | **High** | `mcp.rs:466-470` | `has_capabilities` always returns true; every MCP tool/resource/prompt check passes regardless of grants (including add-clip, render, export). |
| P4 | High-Medium | `mcp.rs:537,584-592` | Malformed project/render handles silently become handle `0`, which is valid → operations can hit an unrelated project. |
| P5 | Medium-High | `api.rs:210-221,313-323` vs `mcp.rs:647-654,697-700,502` | Schemas advertise snake_case but serde expects camelCase (`trackId`, `sourceInTicks`…); calls made to the published schema fail. `timeline_remove_clip` reads snake_case directly. |
| P6 | Medium | `mcp.rs:735-752` vs `:390-392` | Templated resource URIs are advertised but reads match exact strings, so real URIs never resolve. |
| P7 | Medium | `render.rs:90-100,46,69,161` | Plugin render conversion drops fades, compound, multicam, transform, time map, text; unknown effects/props/easings silently map to Blur/Opacity/Linear. |
| P8 | Medium | `sandbox.rs:166-170,308` | `pending_calls` entries are never removed (success, error, timeout) → unbounded growth; timed-out responses go to dropped receivers. |
| P9 | Medium | `sandbox.rs:224-249,262-265` | Shutdown joins without timeout (can hang forever); `terminate` just detaches the thread. |
| P10 | Medium | `sandbox.rs:444-451,425-431` | Workers mutex held across blocking calls/joins → one slow plugin serializes all. |
| P11 | Medium | `sandbox.rs:335-347` | Watchdog can never fire (heartbeat reset each iteration); `running` not cleared when the loop exits. |
| P12 | Medium | `lifecycle.rs:270-287` | Capability grants are never persisted (index saved before default grants). |
| P13 | Medium | `lifecycle.rs:364-380,449-462` | Index trusted without manifest re-validation; `install_path` used for recursive delete; `copy_dir_all` follows symlinked dirs (bundle can copy outside the tree); no rollback. |
| P14 | Medium | `manifest.rs:276-319,352-430` | Fields documented optional are required by serde; entry-point `module` paths unchecked (`../../` escape); max/min host versions never compared; API version unchecked; second schema compile `.unwrap()`. |
| P15 | Low-Medium | `sandbox.rs:494-496`; `api.rs` | `CapabilityEnforcer` compares Debug strings; FS/network APIs never validate paths/URLs (SSRF, `../../`), project handles are plain `u64` with no ownership. |
| P16 | Low-Medium | `lifecycle.rs:143-144` | TOCTOU `unwrap()` in `enable`. |

Low: MCP ignores request ids, fixes protocol version `2024-11-05`, ignores prompt arguments, inspect capability mismatch; `PluginWorker::terminate` doesn't terminate; `PluginRuntime::Native` can't round-trip (`#[serde(skip)]`); `dep_cache` unused; `NoopPlugin` always returned (no plugin code ever runs); unsolicited `call_id: 0` response.

---

## 9. CLI (`crates/cli`)

Compile failure is §2.1.

| ID | Sev | Location | Problem |
|---|---|---|---|
| L1 | Medium-High | `commands/validate.rs:7-10`; `project_io.rs:84-87` | `load_project` already bails on any validation error, so `validate` can never report an invalid project (`--format json` always `"valid": true`); inspect/edl/render-plan/export also refuse any project with one warning. |
| L2 | Medium | `commands/export.rs:6-56` | `export` is a stub: prints settings, writes only `.plan.json` and `.edl`, never invokes ffmpeg (`// TODO` at :35), ignores resolution/fps/bitrate, exits success with no video. |
| L3 | Medium | `project_io.rs:300-301` | Malformed effect mask/params are silently discarded (`.ok()`), hiding corrupt files. |
| L4 | Medium | `project_io.rs:25-37` | Project envelope version is read and discarded; unknown future versions parse as current. |
| L5 | Medium-Low | `project_io.rs:639-646` | `Fade` transitions cannot round-trip (no parser arm; serializer match also lacks it). |
| L6 | Low-Medium | `project_io.rs:775,780,345,522,567` | `u64 as i64` wraps; LUT `size` truncated to `u32`; `fontWeight` wraps to `u16`. |
| L7 | Low | `main.rs:160,168,175-197` | `new` hardcodes project id `proj_1`, silently falls back to 30 fps for `"0"`, overwrites output without warning. |
| L8 | Low | `validate.rs:12-20`, `inspect.rs:10-43`, `render_plan.rs:42-44` | Inconsistent unknown-`--format` handling; `render-plan` supports `hash` despite help saying json/text. |
| L9 | Low-Medium | `tests/cli_tests.rs:12-40` | Tests need a prebuilt binary (panic otherwise), unused `TEST_PROJECTS_DIR`; no coverage of invalid JSON, missing files, export, output files, bad fps, fade/multicam/compound round-trips. |

---

## 10. Config, CI, dependencies, media

| ID | Sev | Location | Problem |
|---|---|---|---|
| G1 | **High** | `scripts/verify-ui.mjs:44,82-91`; `shell/MonitorHeader.tsx:85-90` | Filter uses raw path `f` instead of `relOf(f)`: on Windows it checks 3 files (passes despite `📺`); on POSIX it checks all shell files and fails the emoji assertion. `vicut-phase0.yml:35` runs it on ubuntu. |
| G2 | **High** | `.github/workflows/vicut-phase0.yml:39` | `npx --prefix apps/web tsc --noEmit`: `--prefix` changes package resolution, not cwd; from the repo root tsc prints help and exits non-zero. Typecheck checks nothing. |
| G3 | Medium | `apps/web/moon.yml:36-39`; `apps/api/moon.yml:21-24`; `bun-ci.yml:37` | `deploy` tasks lack `runInCI: false`; `moon ci` runs on every push/PR → attempted `wrangler deploy` without credentials (and would deploy from PRs if present). |
| G4 | Medium | `.github/workflows/vicut-phase0.yml:16-18` | Desktop `cargo check`/`cargo test` in CI without GPUI's Linux GUI dependencies. |
| G5 | Medium | `Cargo.toml:3-8`; `crates/media-intelligence/Cargo.toml:15` | `media-intelligence` is outside the workspace and depends on `vicut-media = { path = "../media" }`, but `crates/media` has no `Cargo.toml` → cannot build, never checked. |
| G6 | Medium | `.moon/toolchains.yml`; `bunfig.toml`; `.prototools` vs `apps/*/package-lock.json`; CI | Two package managers (bun locally, npm in CI), no `bun.lock`; dependency resolution can differ. |
| G7 | Medium-Low | `apps/web/package.json:24-28` | TanStack packages skewed (router ^1.170 vs router-plugin ^1.132; devtools/ssr-query ^1.167). |

Low-severity config issues: `media-deps.yml` references nonexistent `crates/media/setup/pin.ts`; `setup.ts` documents wrong paths; `ffmpeg.json` lacks macOS entries despite macOS CI builds; `.gitignore:7-16` `!docs/` re-includes everything, defeating "docs/ stays ignored"; `.vscode/settings.json` `tsdk` points at a nonexistent root `node_modules` and configured formatters aren't installed; `pnpm.onlyBuiltDependencies` in a bun repo; 45/56 `components/ui` files unused and curve editors duplicated 3×; generic Ultracite/Next.js `copilot-instructions.md`; two overlapping CI workflows with different toolchains; README lacks an install step before `moon run`.

Positive: all `scripts/verify-*.mjs` perform real assertions (19-56 each), unlike the coverage gap in G1.

---

## 11. What is healthy

- `crates/core` compiles and its model/validation design is sound; no `unsafe` anywhere in core/cli/plugin.
- The web editor architecture is good: four-slice vanilla store with `useSyncExternalStore`, structural sharing, memoized/virtualized timeline, and a pure `composeFrame` shared by preview and export.
- Web typecheck passes and 600 web tests pass per the project's reports; `e2e-stress.test.ts` covers realistic journeys.
- Persistence has atomic-ish writes and recovery paths on the web side.
- The repository itself is now clean: 389 tracked files, no build artifacts or `node_modules` tracked, MIT licensing with upstream notice preserved.
- The verify scripts assert rather than print.

---

## 12. Suggested priority order

1. **API security** (A1-A5): make auth global (`.as("global")` or mount properly), remove the hardcoded key, fix CORS, add ownership checks.
2. **Compile the workspace** (CLI, plugin, desktop): nothing in those areas can be tested or shipped until they build.
3. **Desktop data safety** (D1-D3): dirty-guard on open/close, atomic save.
4. **Export correctness** (W1, W2, W14-W16): invalid ffmpeg graphs and scrambled audio make exports unusable.
5. **Core edit correctness** (C1-C3): split data loss and speed/precision bugs corrupt projects.
6. **Plugin runtime** (P1-P3): deadlock and no-op capability checks.
7. **CI truthfulness** (G1-G2): the current pipeline either fails spuriously or checks nothing.
8. Then the medium-severity UI/state and persistence issues (U2-U9, W6-W19, D4-D14).

---

*Findings marked ◐/○ were produced by static audits of the exact files cited; they were not all reproduced at runtime in this session. The API auth scoping claim was reproduced by the auditor against the installed Elysia version, and the code shape (`new Elysia().derive(...)` mounted as a sibling plugin) was re-read here.*
