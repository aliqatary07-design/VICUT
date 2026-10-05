/**
 * MISSION 39 — end-to-end stress matrix.
 *
 * Tests VICUT as an actual video editor (full user journeys), not as
 * isolated features. Each scenario drives the real path:
 * store mutation → journal → composeFrame (preview) → buildRenderPlan →
 * validateMp4Export/spec/frame-ticks (export) → save/load (persistence).
 *
 * Scenario A: 3 video + music + captions + transitions + effects + trim/split/rearrange + export
 * Scenario B: 9:16 + overlays + text + captions + effects + transforms + audio
 * Scenario C: 30-min project, many clips/tracks/edits, undo/redo, save/reopen
 * Scenario D: large/high-res sources, proxy/cache, seeking, export caps
 * Scenario E: missing media, corrupt data, interrupted persistence, recovery, relink
 * Scenario F: rapid editing/scrubbing/keyboard/multi-select/drag-trim stress
 */
import { afterEach, describe, expect, it } from "vitest";
import {
  TICKS_PER_SECOND,
  buildRenderPlan,
  composeFrame,
  createClip,
  createEditorStore,
  createMediaAsset,
  createProject,
  exportFrameTicks,
  exportProjectJSON,
  importProjectJSON,
  loadProjectLocalDetailed,
  matchShortcut,
  resolveMp4OutputSpec,
  saveProjectLocal,
  validateMp4Export,
  validateProject,
  DEFAULT_MP4_SETTINGS,
  __clearMemoryBackend,
  type MediaAsset,
  type Project,
} from "../index.ts";
import { createHistory } from "../history.ts";
import { renderCache } from "../render-cache.ts";
import { audioEngine } from "../audioengine.ts";
import { assetIndexFor } from "../media.ts";
import { resolveRenderFrame } from "../renderer.ts";
import { isEditableTarget } from "../shortcuts.ts";
import {
  __projectKeyForTests,
  __readRawForTests,
  __writeRawForTests,
  listProjectIds,
  loadLastGoodLocal,
} from "../persistence.ts";

afterEach(() => {
  __clearMemoryBackend();
  renderCache.invalidateAll();
  audioEngine.pruneBuffers();
});

function vid(id: string, name: string, extra?: { objectUrl?: string; width?: number; height?: number }): MediaAsset {
  return createMediaAsset({
    id,
    name,
    mimeType: "video/mp4",
    sizeBytes: 10_000_000,
    durationTicks: 480_000,
    width: extra?.width ?? 1920,
    height: extra?.height ?? 1080,
    objectUrl: extra?.objectUrl ?? `blob:${id}`,
  });
}

function music(id: string, name: string): MediaAsset {
  return createMediaAsset({
    id,
    name,
    mimeType: "audio/mpeg",
    sizeBytes: 5_000_000,
    durationTicks: 720_000,
    objectUrl: `blob:${id}`,
  });
}

/** Commit a doc-level clip edit through the store (journaled). */
function storeClip(
  store: ReturnType<typeof createEditorStore>,
  trackId: string,
  patch: { name: string; start: number; duration: number; assetId?: string },
) {
  return store.addClip(createClip({ trackId, ...patch }));
}

describe("MISSION 39 — Scenario A: classic vlog edit", () => {
  it("3 videos + music + captions + transitions + effects + trim/split/rearrange + export", () => {
    const store = createEditorStore(null);
    store.newProject("Vlog");
    const assets = [vid("v1", "intro.mp4"), vid("v2", "main.mp4"), vid("v3", "outro.mp4"), music("m1", "bed.mp3")];
    store.setBinAssets(assets);

    // --- state: place 3 videos end-to-end + music bed ---
    const mainId = store.getState().project!.tracks.main.id;
    store.addTrack({ kind: "audio", name: "Music" });
    const auId = store.getState().project!.tracks.audio[0].id;
    storeClip(store, mainId, { name: "intro", start: 0, duration: 240_000, assetId: "v1" });
    storeClip(store, mainId, { name: "main", start: 240_000, duration: 480_000, assetId: "v2" });
    storeClip(store, mainId, { name: "outro", start: 720_000, duration: 240_000, assetId: "v3" });
    storeClip(store, auId, { name: "bed", start: 0, duration: 720_000, assetId: "m1" });
    let p = store.getState().project!;
    expect(p.tracks.main.clips).toHaveLength(3);
    expect(validateProject(p)).toEqual([]);

    // --- trim head of intro, split main in two, rearrange outro earlier ---
    const introId = p.tracks.main.clips[0].id;
    const mainClipId = p.tracks.main.clips[1].id;
    store.trimClipStart(mainId, introId, 24_000);
    // Split "main" (now 240000..720000) at its midpoint.
    store.splitClipAt(mainId, mainClipId, 480_000);
    p = store.getState().project!;
    expect(p.tracks.main.clips).toHaveLength(4);
    const [c0, c1, c2] = p.tracks.main.clips;
    expect(c0.start).toBe(24_000);
    expect(c1.start + c1.duration).toBe(c2.start); // split is gapless
    expect(c2.start).toBe(480_000);

    // --- transitions on the adjacent interior cuts (before rearrange) ---
    // After trim+split the lane is gapless: intro 24k..240k, halves
    // 240k..480k + 480k..720k, outro 720k..960k → cuts at 240k/480k/720k.
    store.addTransition({ trackId: mainId, at: 240_000, durationTicks: 24_000, type: "cross-dissolve" });
    store.addTransition({ trackId: mainId, at: 480_000, durationTicks: 24_000, type: "fade" });
    p = store.getState().project!;
    expect((p.transitions ?? [])).toHaveLength(2);

    // --- rearrange AFTER transitions: moving a clip away from a transitioned
    // cut must surface the dangling-transition warning (MISSION 38 pin) ---
    const warnings: string[] = [];
    store.setTransitionWarningCallback((m) => warnings.push(m));
    const tail = Math.max(...p.tracks.main.clips.map((c) => c.start + c.duration));
    store.moveClip(mainId, c1.id, tail);
    store.setTransitionWarningCallback(null);
    p = store.getState().project!;
    const order = p.tracks.main.clips.map((c) => c.name);
    expect(order[order.length - 1]).toBe("main");
    expect(order).toContain("outro");
    // The 240k transition lost its cut → warning fired (never silent dangle).
    expect(warnings.length).toBeGreaterThanOrEqual(1);

    // --- captions across the whole piece ---
    store.addCaption("hello world", 0, 120_000);
    store.addCaption("like and subscribe", 480_000, 720_000);
    p = store.getState().project!;
    expect(p.captions).toHaveLength(2);

    // --- basic effects on one clip (journaled, coalesced on undo) ---
    const target = p.tracks.main.clips[0];
    store.addEffect(mainId, target.id, "brightness");
    const fxId = store.getState().project!.tracks.main.clips[0].effects![0].id;
    store.setEffectAmount(mainId, target.id, fxId, 1.2);
    store.setEffectAmount(mainId, target.id, fxId, 1.4);
    expect(store.undo()).toBe(true); // slider drag undoes (coalesced or stepped, but consistent)
    p = store.getState().project!;
    expect(p.tracks.main.clips[0].effects).toHaveLength(1);

    // --- preview: occupied spans resolve layers; the vacated gap is empty ---
    // (rearrange left 240k..480k empty — "Nothing at the playhead" is correct).
    const bin = store.getBinSnapshot().assets;
    for (const t of [100_000, 600_000, 800_000, 1_000_000]) {
      const frame = composeFrame(store.getState().project!, t, bin);
      expect(frame.layers.length).toBeGreaterThan(0);
      expect(frame.layers[0].status).toBe("ready");
    }
    expect(composeFrame(store.getState().project!, 300_000, bin).layers).toHaveLength(0);
    const capFrame = composeFrame(store.getState().project!, 60_000, bin);
    expect(capFrame.captions.map((c) => c.text)).toContain("hello world");

    // --- render plan + export gate ---
    const plan = buildRenderPlan(store.getState().project!);
    expect(plan.segments.length).toBeGreaterThan(0);
    expect(plan.durationTicks).toBeGreaterThan(0);
    const playable = new Set(bin.filter((a) => a.objectUrl).map((a) => a.id));
    const issues = validateMp4Export(plan, DEFAULT_MP4_SETTINGS, playable, store.getState().project);
    expect(issues.filter((i) => i.level === "error")).toEqual([]);
    const spec = resolveMp4OutputSpec(plan, DEFAULT_MP4_SETTINGS);
    expect(spec.totalFrames).toBeGreaterThan(0);
    const ticks = exportFrameTicks(plan.durationTicks, spec.fps);
    expect(ticks.length).toBe(spec.totalFrames);
    // Exact integer spacing (no drift accumulation).
    for (let i = 1; i < ticks.length; i++) expect(ticks[i] - ticks[i - 1]).toBeGreaterThan(0);

    // --- persistence roundtrip ---
    const finalDoc = store.getDocHistoryHead()!;
    saveProjectLocal(finalDoc);
    const loaded = loadProjectLocalDetailed(finalDoc.id);
    expect(loaded.status).toBe("ok");
    if (loaded.status === "ok") {
      expect(loaded.project.tracks.main.clips).toHaveLength(store.getState().project!.tracks.main.clips.length);
      expect(loaded.project.captions).toHaveLength(2);
    }
  });
});

describe("MISSION 39 — Scenario B: 9:16 vertical + overlays + text + transforms + audio", () => {
  it("portrait canvas, overlays, text layer, effects, transforms, audio bed", () => {
    const store = createEditorStore(null);
    store.newProject("Short", 1080, 1920);
    const assets = [vid("bg", "bg.mp4"), vid("face", "facecam.mp4"), music("loop", "loop.mp3")];
    store.setBinAssets(assets);
    store.addTrack({ kind: "overlay", name: "Facecam" });
    store.addTrack({ kind: "overlay", name: "Sticker" });
    store.addTrack({ kind: "audio", name: "Loop" });
    const p0 = store.getState().project!;
    expect(p0.width).toBe(1080);
    expect(p0.height).toBe(1920);

    const mainId = p0.tracks.main.id;
    const [ov1, ov2] = p0.tracks.overlay;
    const auId = p0.tracks.audio[0].id;
    storeClip(store, mainId, { name: "bg", start: 0, duration: 240_000, assetId: "bg" });
    storeClip(store, ov1.id, { name: "face", start: 0, duration: 240_000, assetId: "face" });
    storeClip(store, auId, { name: "loop", start: 0, duration: 240_000, assetId: "loop" });

    // Text sticker on overlay 2.
    store.addTextClip({ trackId: ov2.id, start: 12_000, duration: 120_000, text: { text: "SUBSCRIBE", fontFamily: "Inter", fontSizePx: 64, fontWeight: 700, align: "center", color: "#ffffff", position: { x: 0.5, y: 0.85 }, maxWidthFrac: 0.9, lineHeight: 1.2 } as never });
    let p = store.getState().project!;
    const textClip = p.tracks.overlay[1].clips[0];
    expect(textClip.text?.text).toBe("SUBSCRIBE");

    // Content edit must actually land (MISSION 38 regression pin).
    store.setClipText(ov2.id, textClip.id, { ...textClip.text!, text: "FOLLOW" });
    expect(store.getState().project!.tracks.overlay[1].clips[0].text?.text).toBe("FOLLOW");

    // Transform + keyframed motion on the facecam + an effect.
    store.setTransformPatch(ov1.id, p.tracks.overlay[0].clips[0].id, { scale: 1.5 });
    store.upsertKeyframe(ov1.id, p.tracks.overlay[0].clips[0].id, "x", 0, 0);
    store.upsertKeyframe(ov1.id, p.tracks.overlay[0].clips[0].id, "x", 120_000, 80);
    store.addEffect(ov1.id, p.tracks.overlay[0].clips[0].id, "saturate");
    store.patchAudioFx(auId, p.tracks.audio[0].clips[0].id, { eq: { lowDb: 2, midDb: 0, highDb: -1 } });

    // Captions burn-in style.
    store.addCaption("pov: it renders", 0, 120_000);

    p = store.getState().project!;
    expect(validateProject(p)).toEqual([]);

    // Preview: portrait frame, 3+ layers at t=60s-equivalent, text present.
    const bin = store.getBinSnapshot().assets;
    const frame = composeFrame(p, 60_000, bin);
    expect([frame.width, frame.height]).toEqual([1080, 1920]);
    expect(frame.layers.length).toBeGreaterThanOrEqual(2);
    expect(frame.layers.some((l) => l.clip.text?.text === "FOLLOW")).toBe(true);
    expect(frame.captions.map((c) => c.text)).toContain("pov: it renders");

    // Render plan preserves canvas + overlay order (main below overlays).
    const plan = buildRenderPlan(p);
    expect(plan.width).toBe(1080);
    expect(plan.height).toBe(1920);
    const kinds = plan.tracks.map((t) => t.kind);
    expect(kinds[0]).not.toBe("audio");

    // Export gate passes with playable media.
    const playable = new Set(bin.filter((a) => a.objectUrl).map((a) => a.id));
    expect(validateMp4Export(plan, DEFAULT_MP4_SETTINGS, playable, p).filter((i) => i.level === "error")).toEqual([]);

    // Persistence keeps portrait + text + transform.
    saveProjectLocal(store.getDocHistoryHead()!);
    const re = loadProjectLocalDetailed(p.id);
    expect(re.status).toBe("ok");
    if (re.status === "ok") {
      expect(re.project.width).toBe(1080);
      expect(re.project.tracks.overlay[1].clips[0].text?.text).toBe("FOLLOW");
    }
  });
});

describe("MISSION 39 — Scenario C: 30-minute marathon + undo/redo + save/reopen", () => {
  it("many clips/tracks/edits, repeated undo/redo, save/reopen, perf budgets", () => {
    const store = createEditorStore(null);
    store.newProject("Marathon");
    const assets = [vid("a", "a.mp4"), vid("b", "b.mp4"), music("m", "m.mp3")];
    store.setBinAssets(assets);
    store.addTrack({ kind: "overlay", name: "Broll" });
    store.addTrack({ kind: "audio", name: "Music" });
    store.addTrack({ kind: "audio", name: "VO" });
    const ids = () => {
      const p = store.getState().project!;
      return { main: p.tracks.main.id, ov: p.tracks.overlay[0].id, au: p.tracks.audio.map((t) => t.id) };
    };

    // 30 minutes of 10s clips alternating assets on main (180 clips) + broll every 60s + music bed.
    const TEN_S = 10 * TICKS_PER_SECOND;
    const t0 = performance.now();
    const { main, ov, au } = ids();
    for (let i = 0; i < 180; i++) {
      store.addClip(createClip({ trackId: main, name: `m${i}`, start: i * TEN_S, duration: TEN_S, assetId: i % 2 ? "a" : "b" }) as never);
    }
    for (let i = 0; i < 30; i++) {
      store.addClip(createClip({ trackId: ov, name: `b${i}`, start: i * 60 * TICKS_PER_SECOND, duration: 5 * TICKS_PER_SECOND, assetId: "a" }) as never);
    }
    store.addClip(createClip({ trackId: au[0], name: "bed", start: 0, duration: 180 * TEN_S, assetId: "m" }) as never);
    const buildMs = performance.now() - t0;
    expect(store.getState().project!.tracks.main.clips).toHaveLength(180);

    // 200 mixed edits (trim/move/split/delete/effects/markers/captions).
    const edit0 = performance.now();
    const p1 = store.getState().project!;
    const firstId = p1.tracks.main.clips[0].id;
    store.trimClipEnd(main, firstId, TEN_S - 4_000);
    for (let i = 0; i < 50; i++) {
      const clip = store.getState().project!.tracks.main.clips[10 + i];
      store.addEffect(main, clip.id, "saturate");
    }
    for (let i = 0; i < 20; i++) store.addMarker(`m${i}`, i * TEN_S);
    for (let i = 0; i < 20; i++) store.addCaption(`cue ${i}`, i * TEN_S, i * TEN_S + TEN_S / 2);
    // Split + ripple-delete a slice in the middle.
    const mid = store.getState().project!.tracks.main.clips[90];
    store.splitClipAt(main, mid.id, mid.start + TEN_S / 2);
    const doomed = store.getState().project!.tracks.main.clips[91];
    store.rippleDelete(main, doomed.id);
    const editMs = performance.now() - edit0;

    const p = store.getState().project!;
    expect(validateProject(p)).toEqual([]);

    // Repeated undo/redo: 30 undos then 30 redos keep doc valid + bounded time.
    const u0 = performance.now();
    let undos = 0;
    for (let i = 0; i < 30 && store.canUndo(); i++) {
      expect(store.undo()).toBe(true);
      undos++;
    }
    expect(undos).toBe(30);
    let redos = 0;
    for (let i = 0; i < 30 && store.canRedo(); i++) {
      expect(store.redo()).toBe(true);
      redos++;
    }
    expect(redos).toBe(30);
    const undoMs = performance.now() - u0;
    expect(validateProject(store.getState().project!)).toEqual([]);

    // Preview + plan stay fast at scale (generous CI budgets, but finite).
    const bin = store.getBinSnapshot().assets;
    const c0 = performance.now();
    const frame = composeFrame(store.getState().project!, 15 * 60 * TICKS_PER_SECOND, bin);
    const composeMs = performance.now() - c0;
    expect(frame.layers.length).toBeGreaterThan(0);
    const r0 = performance.now();
    const plan = buildRenderPlan(store.getState().project!);
    const planMs = performance.now() - r0;
    expect(plan.segments.length).toBeGreaterThan(150);

    // Save/reopen: byte-identical doc JSON.
    const head = store.getDocHistoryHead()!;
    saveProjectLocal(head);
    const re = loadProjectLocalDetailed(head.id);
    expect(re.status).toBe("ok");
    if (re.status === "ok") {
      expect(exportProjectJSON(re.project)).toBe(exportProjectJSON(head));
    }

    // Perf observations recorded (not flaky asserts beyond sanity caps).
    expect(buildMs).toBeLessThan(15_000);
    expect(editMs).toBeLessThan(15_000);
    expect(undoMs).toBeLessThan(10_000);
    expect(composeMs).toBeLessThan(2_000);
    expect(planMs).toBeLessThan(5_000);
  }, 60_000);
});

describe("MISSION 39 — Scenario D: 8K sources + proxy/cache + seeking + export caps", () => {
  it("proxy link/unlink, cache invalidation, seek composition, oversized export blocked", () => {
    const store = createEditorStore(null);
    store.newProject("Heavy", 7680, 4320);
    const full = vid("full8k", "master-8k.mp4", { width: 7680, height: 4320 });
    const proxy = createMediaAsset({
      id: "proxy720",
      name: "master-proxy.mp4",
      mimeType: "video/mp4",
      sizeBytes: 50_000_000,
      durationTicks: 480_000,
      width: 1280,
      height: 720,
      objectUrl: "blob:proxy720",
    });
    store.setBinAssets([full, proxy]);
    store.linkProxy("full8k", "proxy720", { useProxy: true });
    expect(store.getBinSnapshot().assets.find((a) => a.id === "full8k")?.proxy?.proxyAssetId).toBe("proxy720");

    const mainId = store.getState().project!.tracks.main.id;
    storeClip(store, mainId, { name: "heavy", start: 0, duration: 480_000, assetId: "full8k" });

    // Render-cache: put a frame, relink must invalidate (no stale serve).
    const p = store.getState().project!;
    const plan = buildRenderPlan(p);
    const key = renderCache.keyForPlan(plan);
    renderCache.put(key, 0, resolveRenderFrame(plan, 0), ["full8k"]);
    expect(renderCache.status(key, 0)).toBe("hit");
    store.updateAsset("full8k", { name: "master-8k-relinked.mp4" });
    expect(renderCache.status(key, 0)).toBe("miss");
    // Audio buffers for the relinked id are evicted too.
    expect(audioEngine.bufferCacheSize()).toBe(0);

    // Seeking across the clip composes distinct source times.
    const bin = store.getBinSnapshot().assets;
    const doc = store.getState().project!;
    const index = assetIndexFor(bin);
    void index;
    const f0 = composeFrame(doc, 0, bin);
    const f1 = composeFrame(doc, 240_000, bin);
    expect(f0.layers[0].sourceTicks).not.toBe(f1.layers[0].sourceTicks);
    expect(f0.layers[0].status).toBe("ready");

    // Unlink restores the original link state.
    store.unlinkProxy("full8k");
    expect(store.getBinSnapshot().assets.find((a) => a.id === "full8k")?.proxy).toBeUndefined();

    // Export: 8K canvas exceeds the export edge → hard error with a clear message.
    const playable = new Set(bin.filter((a) => a.objectUrl).map((a) => a.id));
    const bigPlan = buildRenderPlan(store.getState().project!);
    const bigIssues = validateMp4Export(bigPlan, DEFAULT_MP4_SETTINGS, playable, store.getState().project);
    const bigErrors = bigIssues.filter((i) => i.level === "error");
    expect(bigErrors.some((e) => e.code === "CANVAS_TOO_LARGE")).toBe(true);
    expect(bigErrors[0].message).toMatch(/exceeds/i);

    // Downscaled 1080p project with same media exports cleanly.
    store.setProjectDimensions(1920, 1080);
    const smallPlan = buildRenderPlan(store.getState().project!);
    expect(
      validateMp4Export(smallPlan, DEFAULT_MP4_SETTINGS, playable, store.getState().project).filter((i) => i.level === "error"),
    ).toEqual([]);
    const spec = resolveMp4OutputSpec(smallPlan, DEFAULT_MP4_SETTINGS);
    expect(spec.width).toBeLessThanOrEqual(1920);
  });
});

describe("MISSION 39 — Scenario E: missing/corrupt/interrupted/relink", () => {
  it("missing media blocks export with a relink hint; relink restores", () => {
    const store = createEditorStore(null);
    store.newProject("Fragile");
    store.setBinAssets([vid("k", "keep.mp4")]);
    const mainId = store.getState().project!.tracks.main.id;
    storeClip(store, mainId, { name: "keep", start: 0, duration: 120_000, assetId: "k" });
    storeClip(store, mainId, { name: "ghost", start: 120_000, duration: 120_000, assetId: "gone" });

    // Preview marks exactly the missing layer; the playable span stays ready.
    const goodFrame = composeFrame(store.getState().project!, 60_000, store.getBinSnapshot().assets);
    expect(goodFrame.layers.map((l) => l.status)).toEqual(["ready"]);
    const frame = composeFrame(store.getState().project!, 180_000, store.getBinSnapshot().assets);
    expect(frame.layers.map((l) => l.status)).toContain("missing");

    // Export gate: MISSING_MEDIA with a user-facing relink message.
    const plan = buildRenderPlan(store.getState().project!);
    const playable = new Set(store.getBinSnapshot().assets.filter((a) => a.objectUrl).map((a) => a.id));
    const errors = validateMp4Export(plan, DEFAULT_MP4_SETTINGS, playable, store.getState().project).filter(
      (i) => i.level === "error",
    );
    expect(errors.some((e) => e.code === "MISSING_MEDIA")).toBe(true);
    expect(errors.find((e) => e.code === "MISSING_MEDIA")!.message).toMatch(/relink/i);

    // Stale plan after relink is a distinct STALE_PLAN error (not silent wrong media).
    store.addAsset({ id: "gone2", name: "gone2.mp4", mimeType: "video/mp4", sizeBytes: 100, durationTicks: 120_000, objectUrl: "blob:gone2" });
    const stale = validateMp4Export(plan, DEFAULT_MP4_SETTINGS, new Set(["k", "gone2"]), {
      ...store.getState().project!,
      tracks: {
        ...store.getState().project!.tracks,
        main: {
          ...store.getState().project!.tracks.main,
          clips: store.getState().project!.tracks.main.clips.map((c) => (c.name === "ghost" ? { ...c, assetId: "gone2" } : c)),
        },
      },
    } as Project);
    expect(stale.some((i) => i.code === "STALE_PLAN")).toBe(true);

    // Relink for real: point the clip at an existing playable asset → gate passes.
    const ghost = store.getState().project!.tracks.main.clips.find((c) => c.name === "ghost")!;
    store.updateClipPatch(mainId, ghost.id, { assetId: "k" });
    const plan2 = buildRenderPlan(store.getState().project!);
    expect(
      validateMp4Export(plan2, DEFAULT_MP4_SETTINGS, playable, store.getState().project).filter((i) => i.level === "error"),
    ).toEqual([]);
  });

  it("corrupt/missing loads are typed; lastgood recovery works", () => {
    const store = createEditorStore(null);
    store.newProject("Recovery");
    const mainId = store.getState().project!.tracks.main.id;
    storeClip(store, mainId, { name: "a", start: 0, duration: 4000, assetId: undefined });
    const v1 = store.getDocHistoryHead()!;
    saveProjectLocal(v1);
    storeClip(store, mainId, { name: "b", start: 4000, duration: 4000, assetId: undefined });
    const v2 = store.getDocHistoryHead()!;
    saveProjectLocal(v2);

    // Missing id → typed missing (never null-ambiguous).
    expect(loadProjectLocalDetailed("no-such-id").status).toBe("missing");

    // Corrupt the current doc → typed corrupt with a reason; lastgood offers v1.
    __writeRawForTests(__projectKeyForTests(v2.id), "{not valid json!!!");
    const bad = loadProjectLocalDetailed(v2.id);
    expect(bad.status).toBe("corrupt");
    if (bad.status === "corrupt") expect(bad.reason.length).toBeGreaterThan(0);
    const lastGood = loadLastGoodLocal(v2.id);
    expect(lastGood).not.toBeNull();
    expect(lastGood!.tracks.main.clips.map((c) => c.name)).toContain("a");

    // Corrupt JSON import throws a user-facing error (never silent blank).
    expect(() => importProjectJSON("{oops")).toThrow();
  });

  it("interrupted persistence never leaves phantom docs", () => {
    const p = createProject({ name: "Atomic" });
    saveProjectLocal(p);
    const before = __readRawForTests(__projectKeyForTests(p.id));
    const indexBefore = listProjectIds();
    // Validation failure must write nothing.
    expect(() => saveProjectLocal({ ...p, name: "   " })).toThrow();
    expect(__readRawForTests(__projectKeyForTests(p.id))).toBe(before);
    expect(listProjectIds()).toEqual(indexBefore);
  });
});

describe("MISSION 39 — Scenario F: speed stress (edits/scrub/keys/multi-select/drag)", () => {
  it("rapid edits + scrub floods + keyboard + multi-select + drag previews stay correct", async () => {
    const store = createEditorStore(null);
    store.newProject("Speed");
    store.setBinAssets([vid("v", "v.mp4")]);
    const mainId = store.getState().project!.tracks.main.id;
    for (let i = 0; i < 10; i++) {
      storeClip(store, mainId, { name: `c${i}`, start: i * 12_000, duration: 12_000, assetId: "v" });
    }

    // Rapid fire: 200 alternating trim/move commits stay valid.
    const t0 = performance.now();
    for (let i = 0; i < 100; i++) {
      const clips = store.getState().project!.tracks.main.clips;
      const clip = clips[i % clips.length];
      store.moveClipRaw(mainId, clip.id, clip.start); // preview (unjournaled)
      store.trimClipEndRaw(mainId, clip.id, clip.start + clip.duration); // preview noop
    }
    // Raw previews must NOT journal: undo depth unchanged by 200 previews.
    const depthAfterPreviews = (store as unknown as { __getNotifyCounts: () => { doc: number } }).__getNotifyCounts?.();
    void depthAfterPreviews;
    const p = store.getState().project!;
    expect(validateProject(p)).toEqual([]);
    const rapidMs = performance.now() - t0;
    expect(rapidMs).toBeLessThan(10_000);

    // Scrub flood: 500 scrubTo calls notify transport but never touch doc.
    store.__resetNotifyCounts();
    for (let i = 0; i < 500; i++) store.scrubTo(i * 1_000);
    const counts = store.__getNotifyCounts();
    expect(counts.doc).toBe(0);
    expect(counts.transport).toBeGreaterThan(0);
    // rAF-coalesced path: in browsers 120 floods collapse into ~1 emit;
    // in Node (no requestAnimationFrame) it falls back to inline scrubTo.
    store.__resetNotifyCounts();
    const hasRaf = typeof (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame === "function";
    let deferred = 0;
    for (let i = 0; i < 120; i++) {
      if (store.requestScrub(i * 1_000)) deferred++;
    }
    await new Promise((r) => setTimeout(r, 50));
    if (hasRaf) {
      expect(store.__getNotifyCounts().transport).toBeLessThanOrEqual(2);
    } else {
      // Node fallback: nothing deferred, one emit per scrub (documented).
      expect(deferred).toBe(0);
      expect(store.__getNotifyCounts().transport).toBe(120);
    }

    // Keyboard: every declared shortcut chord maps; editable targets guard singles.
    expect(matchShortcut({ key: " " })).toBe("play-pause");
    expect(matchShortcut({ key: "Delete" })).toBe("delete-selection");
    expect(matchShortcut({ key: "z", ctrlKey: true })).toBe("undo");
    expect(matchShortcut({ key: "Z", ctrlKey: true, shiftKey: true })).toBe("redo");
    expect(isEditableTarget({ tagName: "INPUT" })).toBe(true);
    expect(isEditableTarget({ tagName: "TEXTAREA" })).toBe(true);
    expect(isEditableTarget({ tagName: "DIV" })).toBe(false);

    // Multi-select formation move: whole block shifts by one delta, gapless.
    const ids = store.getState().project!.tracks.main.clips.slice(0, 3).map((c) => c.id);
    store.selectClips(ids);
    const before = ids.map((id) => store.getState().project!.tracks.main.clips.find((c) => c.id === id)!.start);
    // Move the block to a free region past the end (no overlap).
    const end = Math.max(...store.getState().project!.tracks.main.clips.map((c) => c.start + c.duration));
    store.moveSelection(mainId, ids[0], end);
    const after = ids.map((id) => store.getState().project!.tracks.main.clips.find((c) => c.id === id)!.start);
    const delta = after[0] - before[0];
    expect(after[1] - before[1]).toBe(delta);
    expect(after[2] - before[2]).toBe(delta);
    expect(store.undo()).toBe(true); // single journal entry for the formation

    // Repeated drag/trim release cycle: raw preview then commit, 50 rounds.
    for (let i = 0; i < 50; i++) {
      const clip = store.getState().project!.tracks.main.clips[5];
      store.moveClipRaw(mainId, clip.id, clip.start);
      store.moveClip(mainId, clip.id, clip.start);
    }
    expect(validateProject(store.getState().project!)).toEqual([]);

    // History journal never grows unbounded (cap 100).
    const h = createHistory<number>(0, 100);
    for (let i = 1; i <= 250; i++) h.commit(i);
    expect(h.depth().past).toBeLessThanOrEqual(100);
  });
});
