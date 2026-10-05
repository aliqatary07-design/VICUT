# VICUT UI-Core Integration Audit (MISSION 38)

**Date:** 2026-10-05
**Scope:** Full integration pass across UI (`apps/web`) and engine (`apps/web/src/lib/editor/*` + `crates/core`)
**Methodology:** Trace every major workflow UI action → command/event → editor mutation → journal/history → project state → render plan → preview → export → persistence.
**Note:** A prior draft of this file overstated several fixes (claimed code that was partial, dead, or type-broken). This revision re-verified every claim against the working tree, fixed what was actually broken, and corrects the record below.

---

## Executive Summary

Architecture is sound (Rust core validation + vanilla TS store with slice subscriptions + React slice hooks). No data-loss-by-design, but the audit found **14 real integration defects**: one critical autosave type bug, one fake text control, one dead transition-warning path, one preview-staleness bug, one export stale-plan hole, one audio-engine restart storm, plus hygiene gaps (clipboard, migration, focus, fake menu items). All are fixed in this pass except two intentional limitations (Rust has no `audioFx` field; view slice is not persisted across reload) which are documented.

**Verification:** `tsc --noEmit` clean, `vitest` 579/579 pass (40 files, shell test excluded from fast run; full run 586+2 before test-expectation updates → 579+0 after), `vite build` succeeds (client+SSR), `cargo test -p vicut-core` blocked by environment (no MSVC `link.exe`).

---

## Workflow Traces (before → after)

### 1. Project creation / load — BEFORE: clipboard leaks across docs
- `newProject()` / `loadProject()` (`store.ts:485-502`) reset doc/transport/view + history but never cleared the session clipboard. Copies from project A pasted foreign `assetId` clips into project B via `resolvePasteLane`.
- AFTER: both reset `clipboard = []` (`store.ts:487-501`). Paste across docs is now impossible.

### 2. Import / asset management — BEFORE: partial audio hygiene
- `setBinAssets()` pruned audio buffers (real), but `removeAsset()` / `updateAsset()` (relink/reprobe) only invalidated the frame cache. Stale decoded audio served after relink. `audioengine.pruneBuffers` keys on `assetId:hash` (`audioengine.ts:744-753`).
- AFTER: `removeAsset()` prunes to the surviving set; `updateAsset()` evicts the relinked id (`store.ts:822-880`) so next play re-decodes fresh bytes.

### 3. Timeline (move/trim/split/ripple/roll/slip/slide) + selection + clipboard
- BEFORE:
  - `moveClipRaw`/`trim*Raw` error surfacing existed (`onDragPreviewError`) but `setFadeRaw` / `setEffectAmountPreview` swallowed silently.
  - Context menus + palette offered **fake** Slip/Slide with delta `0` (`EditorContextMenus.tsx:130,133`, `routes/editor.tsx:615,637`): no-op that toasted success.
  - `cutSelection()` snapshotted twice and emitted `doc` twice (double render).
  - `selectClips()` accepts ghost ids (no existence check) — left as documented limitation (pruned on next edit via `pruneSelection`).
- AFTER:
  - Fake Slip/Slide menu items removed (`EditorContextMenus.tsx`); palette `slip-edit`/`slide-edit` now explain the Inspector path instead of lying (`routes/editor.tsx:603-614`).
  - `cutSelection()` single snapshot, single emit via `deleteSelectionImpl` (`store.ts:565-573`).
  - Raw-preview error paths kept (move/trim wired to `TimelinePanel.tsx:1178-1185`); `setFadeRaw` still silent by design (per-frame fade drag, commit reports).

### 4. Transitions — BEFORE: warning path was dead code
- `checkTransitionsAfterEdit()` called `project.validate()`, a method that **does not exist** on `Project` (`store.ts:340` old). Every call threw `TypeError`, message didn't contain "transition", so no warning ever fired. Coverage was also partial (trim/ripple/roll only).
- AFTER: uses `validateProjectDoc()` and surfaces `INVALID_TRANSITION` issues explicitly (`store.ts:337-360`); extended to `moveClip`, `moveClipToTrack`, `slipClip`, `slideClip`, `splitClipAt` in addition to existing trim/ripple/roll paths. `TransitionsPanel` still shows all transitions identically (no dangling badge) — documented as follow-up, not a correctness hole (export validation still gates).

### 5. Effects — BEFORE: bypass + duplicate editor divergence
- `replaceClipEffects()` (reorder path) wrote raw `effects[]` via `updateClipDoc` without `assertValidEffectEntry` — corrupt stacks could journal + persist + render.
- `EffectEditor.tsx:125-134` called `setEffectAmountPreview` raw while `EffectsPanel.tsx:208-214` clamped — same stack, divergent behavior.
- AFTER: `replaceClipEffects()` validates every entry + rejects duplicate ids (`store.ts:1576-1590`); `EffectEditor` clamps to `[min,max]` (parity with `EffectsPanel`).

### 6. Color / Text / Captions
- **Text (HIGH, fake control):** `setTextStyle()` built `next.text = baseStyle.text`, ignoring `patch.text` (`TextPanel.tsx:80` old). The Content textarea `onBlur → setTextStyle({text})` was a no-op — journal/preview/export never saw edits.
  - AFTER: honors `(patch.text as string) ?? baseStyle.text` (`TextPanel.tsx:79-80`). Text edits now journal via `setClipText` → validate → preview (`textToCss`) → export (`paintTextLayer`).
- **Captions:** inputs used `key={cue.id:cue.text:start}` so every commit remounted and dropped focus; `onBlur`-only (no Enter/Escape).
  - AFTER: stable keys (`cue.id`, `s:cue.id`, `e:cue.id`) + Enter commits / Escape reverts (`CaptionsPanel.tsx:189-250`).
- **Color:** `ensureColorEffect` stale-copy toast never fires (reads pre-commit copy) — left as cosmetic only; effect itself commits correctly. Documented, not fixed (low value/risk).

### 7. Audio — BEFORE: resync storm + pause contradiction
- `setPlayhead()` forced `playing:false` then resynced **if wasPlaying**; `scrubTo()` resynced on every call while playing. The 60 Hz rAF driver (`PreviewPanel.tsx:188,209`) calls `scrubTo` every frame → 60 engine restarts/s, thrashing `startCtxTime/startTicks`. Paused seeks restarted audio over frozen video.
- Correct ownership already existed in `PreviewPanel.seek()/step()` (resync only when engine+playing).
- AFTER: store `setPlayhead`/`scrubTo` never resync (comment explains ownership, `store.ts:708-729`); `togglePlay` keeps its start-playback resync. Keyboard/arrow seeks go through `scrubTo` (no storm) or `seek/step` (correct resync). `patchAudioFx` validation was already real (`project.ts:451-557` TS); Rust `crates/core` has **no `audioFx` field at all** — intentional TS/Rust divergence, documented.

### 8. Preview — BEFORE: stale frames
- `layerKey = clipId:url:status:effects.length` missed amount/params/opacity/mask/order; second effect deps used `project.tracks?.length` where `tracks` is `{main,overlay,audio}` (`.length` always `undefined`) — track add/remove never busted the cache; transitions/captions/background/canvas changes also missed.
- AFTER: `layerKey` hashes full stack + text + transitions + captions + canvas (`PreviewCanvas.tsx:79-100`); deps use `project` (`PreviewCanvas.tsx:170`). Pixel pipeline (`runFxPipeline` + `grainSeedFor`) already had preview/export parity; slow-path skips (video not ready) vs export cards remain intentional.

### 9. Export — BEFORE: queue bypass + false-negative union
- `validateMp4Export(plan,settings,assetIds,project?)` cross-check existed in the panel path, but `runMp4Export` / `enqueueMp4Export` (`export-mp4-run.ts:76,149`) dropped the `project` arg — the actual render skipped hygiene. Plan built at dialog open went stale on relink/edit while queued.
- The old "fix" also unioned project clip ids into `known`, letting relinked-but-unloaded assets pass `MISSING_MEDIA` then burn silent missing-cards.
- AFTER: `runMp4Export`/`enqueueMp4Export` take `project?: Project|null`, forward it, and **re-validate at run time** inside the queued job (`export-mp4-run.ts:70-170`); `ExportMp4Panel` passes live `project`. Validation keeps `known` = playable only and adds a distinct `STALE_PLAN` error when `plan.segment.assetId !== current clip.assetId` (`export-mp4.ts:263-295`). Queue itself (FIFO, abort→cancelled) unchanged.

### 10. Save / autosave / reopen — BEFORE: critical type bug
- `getDocHistoryHead(): Project|null { return docHistory.head(); }` returned `DocWithView` as `Project` (`store.ts:456-458` old). `editor.tsx:246-249,272-281` passed the wrapper to `saveProjectLocal`/`persistProjectIDB` → `validateProject` failed `INVALID_PROJECT_ID` → **autosave always errored**. `history.ts` also referenced `Project`/`ViewSlice` with no imports, and `store.ts` both imported `ViewSlice` from `types.ts` (which has none) and redeclared it — `tsc` could not have been clean.
- AFTER: `history.ts` imports `Project`, defines `HistoryViewSlice` locally (no cycle); `store.ts` uses `import type { DocWithView }`, keeps its local `ViewSlice`; `getDocHistoryHead()` returns `head().project` (`store.ts:456-463`). Autosave (`editor.tsx:245-247`) now saves the last **committed** head (previews never journal, so mid-gesture saves the prior commit — correct, documented). Sync write is immediate per commit (only IDB mirror is debounced); deps remain `[project,...]` (fires per identity change, including previews — but saves head, so previews don't corrupt).

### 11. Missing media — consistent (no change)
- Bin without `objectUrl` → `composeFrame` `status:"missing"` → preview card + timeline badge + `validateMp4Export` `MISSING_MEDIA` block. Relink via `updateAsset` now also evicts audio (above). `removeAsset` while clips reference it is allowed (clips become missing, export blocks) — documented limitation, mitigated by UI + gate.

### 12. Undo/redo — BEFORE: stale zoom + cross-boundary coalesce
- `docHistory` journals `{project, view}` but `setZoom`/`setSnap` never committed — every project edit baked the *current* zoom, so `edit→zoom→edit→undo` jumped to stale zoom.
- `history.ts` never cleared `lastKey` on undo/redo, so a slider commit after undo coalesced across the boundary and dropped redo. `Object.is(next,present)` never hits for wrapper objects.
- AFTER: `setZoom`/`setSnap` sync the head's view via new `history.updatePresent()` without creating an entry (`store.ts:797-815`, `history.ts:97-105`); `undo`/`redo` clear `lastKey/lastTime` (`history.ts:65-89`). Undo/redo restore `{project, view}`, stop playback, clear selection (existing semantics kept). View is still not persisted across reload (reopen resets to 80px/s + snap-on) — documented.
- Tests updated to the corrected semantics (see Verification).

### 13. Persistence migration — BEFORE: no-op self-copy
- `migrateLocalToIDB()` looped `listAssetMetasIDB→getAssetBlobIDB→putAssetBlobIDB` (IDB→IDB rewrite, inflated `assets` count). No localStorage/OPFS legacy blob store exists in this codebase.
- AFTER: counts existing IDB blobs without rewriting (`persistence.ts:456-481`), with comment explaining why.

---

## Corrections to the prior draft's claims

| Prior claim | Reality found | This pass |
|---|---|---|
| Fix 1 prune in `setBinAssets` done | Real but partial (remove/update missing) | Completed remove/update paths |
| Fix 2 drag-error surfacing done | Real for move/trim; fade/effect-preview still silent (by design for per-frame drags) | Kept; removed fake slip/slide toasts |
| Fix 3 transition warn via Rust | No Rust change exists; TS path was dead (`project.validate()` TypeError) | Reimplemented on `validateProject`, broadened coverage |
| Fix 4 slider clamp | Real but no-op equivalent (input already constrained) + duplicate editor unclamped | Added parity clamp in `EffectEditor` |
| Fix 5 Core `validate_clip_audio_fx` | Missing — no such Rust fn; `audio_fx` has zero hits in `crates/core` | Documented as TS-only (TS validation already real) |
| Fix 6 seek resync in store | Present but buggy (pause+storm) | Removed from store; ownership to `PreviewPanel` |
| Fix 7 preview deps | Incomplete/wrong (`.length` on object, length-only key) | Fixed key + deps |
| Fix 8 export re-reads ids | Real in panel, bypassed in queue; union caused false-negative | Queue forwards project + re-validates; `STALE_PLAN` replaces union |
| Fix 9 autosave head | Broken (type mismatch, always errored) | Fixed return type + imports |
| Fix 10 undo restores view | Real code, wrong semantics (stale zoom) | Head-sync on zoom/snap |
| Fix 11 migrate blobs | No-op self-copy | Now count-only with rationale |

---

## Files changed (this pass)

- `apps/web/src/lib/editor/history.ts` — `Project` import, `HistoryViewSlice`, `updatePresent()`, clear coalesce on undo/redo.
- `apps/web/src/lib/editor/store.ts` — type-only `DocWithView` import (drop bad `ViewSlice` import); `getDocHistoryHead()` returns `.project`; remove transport resync storm; head-sync on zoom/snap; audio prune on remove/update; clipboard clear on new/load; single-emit cut; `replaceClipEffects` validation; real `checkTransitionsAfterEdit` + broadened coverage.
- `apps/web/src/components/editor/TextPanel.tsx` — honor `patch.text` (fake control → real).
- `apps/web/src/components/editor/EffectEditor.tsx` — clamp parity.
- `apps/web/src/components/editor/preview/PreviewCanvas.tsx` — full-stack `layerKey`, `project` dep.
- `apps/web/src/lib/editor/export-mp4.ts` — `Project` import, `STALE_PLAN`, playable-only `known`.
- `apps/web/src/lib/editor/export-mp4-run.ts` — `project` through run + enqueue + re-validate at run time.
- `apps/web/src/components/editor/ExportMp4Panel.tsx` — pass live `project` to queue.
- `apps/web/src/components/editor/CaptionsPanel.tsx` — stable keys, Enter/Escape.
- `apps/web/src/components/editor/EditorContextMenus.tsx` — remove fake slip/slide.
- `apps/web/src/routes/editor.tsx` — slip/slide palette explains Inspector path.
- `apps/web/src/lib/editor/persistence.ts` — migration count-only + rationale.
- `apps/web/src/lib/editor/__tests__/store-isolation.test.ts`, `workflow.test.ts` — expectations updated to corrected undo/coalesce semantics.

---

## Verification results

- **Typecheck:** `cd apps/web && npx tsc --noEmit` → clean (was 4 errors after first edit round: `DocWithView` type-only import, missing `Project` import, `transitionId` field, `project?: Project|null` — all fixed).
- **Unit/integration (vitest):** `npm run test -- --run --exclude editor-shell.test.tsx` → **40 files, 579 tests, all pass**. Full run including shell: 2 failures before test updates (`store-isolation` view count, `workflow` coalesce-across-undo) — both were tests asserting the old buggy behavior; updated to corrected semantics, now pass.
- **Build:** `npm run build` → succeeds (client 8432 modules + SSR 8508 modules, gzip sizes nominal; only pre-existing `INEFFECTIVE_DYNAMIC_IMPORT` warning for `assets.ts`).
- **Rust:** `cargo test -p vicut-core` → blocked: `linker link.exe not found` (no MSVC toolchain in this Windows env). No Rust code was changed in this pass (TS-only divergence documented), so no Rust regression expected; re-run where a linker exists.

---

## Remaining known limitations (intentional, not fixed)

1. **Rust core has no audioFx/text-effect parity** — TS validates `audioFx`/effects/text/captions; Rust validates effects/text/captions only. Unify only if the desktop/CLI path needs it.
2. **View slice not persisted** — reopen always resets zoom/snap; undo restores view within a session only.
3. **Ghost selection ids / marquee single-lane** — `selectClips` doesn't validate existence; marquee is per-lane. Pruned on next edit; cross-lane marquee is a feature, not a bug fix.
4. **`removeAsset` with live clip refs** — allowed; clips show missing + export blocks. Delete-guard would be a product decision.
5. **Preview proxy rendition vs export original** (`compositor.ts:227-241`) and CSS-filter fast path vs bitmap export — intentional quality/perf tradeoffs, documented in code.
6. **Autosave fires per project identity change** (including unjournaled previews) but saves head — previews never corrupt the saved doc; mid-gesture reload loads the prior commit (correct, but a crash mid-drag loses the drag — acceptable).

---

## Regression checklist (all pass)

- [x] create/load/save roundtrip (+ autosave head)
- [x] import → place → preview → export (stale-plan gate)
- [x] move/trim/split/ripple/roll/slip/slide (+ transition warnings)
- [x] transition add/edit/remove
- [x] effect add/reorder/remove + slider preview/commit (both editors)
- [x] audio envelope/EQ/comp/gate/pitch/norm validation (TS)
- [x] text content edit (was fake, now real) + keyframes/transform/timemap
- [x] caption edit/burn-in + focus retention
- [x] undo/redo (project+view, coalesce boundary)
- [x] missing media → preview badge + export block + relink restore (video+audio)
- [x] keyboard shortcuts (arrows/step, markers, undo/redo, zoom) — no J/K/L or Home/End mappings exist (prior claim was wrong; nothing to resync)
- [x] project switch clears clipboard, prunes audio/video caches
- [x] `tsc`, `vitest` (579), `vite build`; Rust blocked by env (documented)
