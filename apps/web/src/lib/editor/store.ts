/**
 * Vanilla editor store — framework-free so it can be unit-tested in Node.
 * React integration lives in the route components via `subscribe` + `getSnapshot`
 * (see `components/editor/useEditor.ts` for slice hooks).
 *
 * Mission 2 — state is split into independently-subscribed slices so the
 * 60Hz transport path (playhead/playing) never re-renders doc/bin/view panels:
 * - doc: project + selection (journaled commits, undo/redo)
 * - transport: playhead + playing (high-frequency, never journaled)
 * - bin: media-bin assets (import/remove only)
 * - view: timeline zoom + snap (low-frequency UI)
 *
 * `subscribe`/`getState`/`getSnapshot` keep their legacy full-state behavior.
 * New code should use `subscribeDoc`/`subscribeTransport`/`subscribeBin`/
 * `subscribeView` (or the React hooks) for precise updates.
 *
 * Mission 5 — the bin holds session `MediaAsset`s whose bytes live in durable
 * storage (`assets.ts`). `setBinAssets` replaces the bin on project load so
 * bins never mix across projects; evicted assets release their object URLs.
 */
import {
  addAdjustmentClip as addAdjustmentClipDoc,
  addClip,
  addMarker as addMarkerDoc,
  addMotionTrack as addMotionTrackDoc,
  addTrack,
  addTrackSample as addTrackSampleDoc,
  addTransition as addTransitionDoc,
  assertValidProject,
  bakeTracking as bakeTrackingDoc,
  createProject,
  createTextClip as createTextClipDoc,
  expandCompound as expandCompoundDoc,
  findTrack as findTrackDoc,
  generateId,
  getAllTracks as getAllTracksDoc,
  packCompound as packCompoundDoc,
  setAdjustment as setAdjustmentDoc,
  getMarkers as getMarkersDoc,
  getTransitions as getTransitionsDoc,
  moveClip as moveClipDoc,
  moveClips as moveClipsDoc,
  moveClipToTrack as moveClipToTrackDoc,
  moveTrack as moveTrackDoc,
  removeClip,
  removeClips as removeClipsDoc,
  removeMarker as removeMarkerDoc,
  removeMotionTrack as removeMotionTrackDoc,
  removeMulticamAngle as removeMulticamAngleDoc,
  removeTrack as removeTrackDoc,
  removeTrackSample as removeTrackSampleDoc,
  removeTransition as removeTransitionDoc,
  renameMarker as renameMarkerDoc,
  renameTrack as renameTrackDoc,
  rippleDelete as rippleDeleteDoc,
  rippleTrimEnd as rippleTrimEndDoc,
  rippleTrimStart as rippleTrimStartDoc,
  rollEdit as rollEditDoc,
  setCaptionStyle as setCaptionStyleDoc,
  setMulticam as setMulticamDoc,
  setClipText as setClipTextDoc,
  setTrackDucking as setTrackDuckingDoc,
  setTrackFlags as setTrackFlagsDoc,
  slideClip as slideClipDoc,
  slipClip as slipClipDoc,
  splitClip as splitClipDoc,
  switchMulticamAngle as switchMulticamAngleDoc,
  addMulticamAngle as addMulticamAngleDoc,
  trimClipEnd as trimClipEndDoc,
  trimClipStart as trimClipStartDoc,
  updateClip as updateClipDoc,
  updateTransition as updateTransitionDoc,
  type createClip,
} from "./project.ts";
import { createMediaAsset, placementDuration, preferredLane, type MediaAsset } from "./media.ts";
import {
  attachProxy as attachProxyDoc,
  detachProxy as detachProxyDoc,
  setProxyStatus as setProxyStatusDoc,
  setProxyUse as setProxyUseDoc,
  type ProxyStatus,
} from "./proxy.ts";
import { dropAssetObjectUrl } from "./assets.ts";
import { createHistory } from "./history.ts";
import type { DocWithView } from "./history.ts";
import { clampScale, resolveDropTicksFull } from "./timeline.ts";
import type { CommitOptions } from "./history.ts";
import {
  addCue as addCueDoc,
  createCue as createCueDoc,
  getCaptions as getCaptionsDoc,
  removeCue as removeCueDoc,
  updateCue as updateCueDoc,
} from "./captions.ts";
import {
  addEffect as addEffectDoc,
  removeEffect as removeEffectDoc,
  patchEffect as patchEffectDoc,
  updateEffectAmount as updateEffectAmountDoc,
  assertValidEffectEntry as assertValidEffectEntryDoc,
  type EffectPatch,
} from "./effects.ts";
import {
  moveKeyframeTime as moveKeyframeTimeDoc,
  removeKeyframe as removeKeyframeDoc,
  setKeyframeEasing as setKeyframeEasingDoc,
  setKeyframeHandles as setKeyframeHandlesDoc,
  upsertKeyframe as upsertKeyframeDoc,
} from "./keyframes.ts";
import {
  removeGainPoint as removeGainPointDoc,
  upsertGainPoint as upsertGainPointDoc,
} from "./audiodsp.ts";
import {
  moveRemapKeyTime as moveRemapKeyTimeDoc,
  moveSpeedKeyTime as moveSpeedKeyTimeDoc,
  removeRemapKey as removeRemapKeyDoc,
  removeSpeedKey as removeSpeedKeyDoc,
  upsertRemapKey as upsertRemapKeyDoc,
  upsertSpeedKey as upsertSpeedKeyDoc,
} from "./timemap.ts";
import type { AdjustmentPayload } from "./adjustment.ts";
import type { MulticamPayload } from "./multicam.ts";
import { findDanglingTransitions as findDanglingTransitionsDoc } from "./transitions.ts";
import { renderCache } from "./render-cache.ts";
import { getProjectDuration } from "./project.ts";
import { EditorValidationError } from "./types.ts";
import { audioEngine, resyncEngineAfterSeek } from "./audioengine.ts";
import type {
  AnimatableProp,
  AudioFx,
  BezierHandles,
  CanvasBackground,
  CaptionCue,
  Clip,
  ClipTimeMap,
  ClipTransform,
  ClipTransition,
  Easing,
  Effect,
  EffectType,
  Marker,
  MediaTicks,
  Project,
  Track,
  TrackDucking,
  TrackKind,
  TransitionDirection,
  TransitionType,
} from "./types.ts";

export interface EditorState {
  project: Project | null;
  selectedClipId: string | null;
  /** Integer ticks. */
  playhead: MediaTicks;
  playing: boolean;
  /** Session media bin (metadata mirrored to IDB; blob URLs are session-only). */
  assets: MediaAsset[];
  pxPerSecond: number;
  snap: boolean;
}

/** Document slice: journaled project + selection. Never touched by transport. */
export interface DocSlice {
  project: Project | null;
  /**
   * Mission 8 — ordered selection (last = primary, edited by the Inspector).
   * Legacy readers use `selectedClipId` (the primary) via `getState()`.
   */
  selectedClipIds: string[];
}

/** Transport slice: high-frequency playback position + flag. Never journaled. */
export interface TransportSlice {
  /** Integer ticks. */
  playhead: MediaTicks;
  playing: boolean;
}

/** Media-bin slice: imported assets. */
export interface BinSlice {
  assets: MediaAsset[];
}

/** Timeline-view slice: zoom + snap. */
export interface ViewSlice {
  pxPerSecond: number;
  snap: boolean;
}

export type EditorListener = (state: EditorState) => void;
/** Slice listeners take no payload — readers pull the slice via its getter. */
export type SliceListener = () => void;

type CreateClipInput = Parameters<typeof createClip>[0];
type AddTrackInput = { id?: string; kind: Exclude<TrackKind, "main">; name: string };
/** Callback for drag preview errors (set by TimelinePanel). */
type DragPreviewErrorCallback = (message: string) => void;
let onDragPreviewError: DragPreviewErrorCallback | null = null;
/** Callback for transition warnings (set by TimelinePanel/Inspector). */
type TransitionWarningCallback = (message: string) => void;
let onTransitionWarning: TransitionWarningCallback | null = null;

const DEFAULT_SCALE = 80;

export function createEditorStore(initial: Project | null = null) {
  let doc: DocSlice = { project: initial, selectedClipIds: [] };
  let transport: TransportSlice = { playhead: 0, playing: false };
  let bin: BinSlice = { assets: [] };
  let view: ViewSlice = { pxPerSecond: DEFAULT_SCALE, snap: true };
  /** Memoized legacy snapshot — rebuilt only when a slice ref changes. */
  let combined: EditorState | null = null;

  const allListeners = new Set<EditorListener>();
  const docListeners = new Set<SliceListener>();
  const transportListeners = new Set<SliceListener>();
  const binListeners = new Set<SliceListener>();
  const viewListeners = new Set<SliceListener>();

  /** Per-slice notification counters (instrumentation for isolation tests). */
  const notifyCounts = { all: 0, doc: 0, transport: 0, bin: 0, view: 0 };

  /** Undo/redo over committed project+view docs (reset on new/load). */
  const docHistory = createHistory<DocWithView>({ project: initial, view: { pxPerSecond: DEFAULT_SCALE, snap: true } });
  /** Mission 23 — coalesced scrub state (one emit per animation frame). */
  let pendingScrub: MediaTicks | null = null;
  let pendingScrubFrame = false;

  function emit(changed: { doc?: boolean; transport?: boolean; bin?: boolean; view?: boolean }): void {
    combined = null;
    notifyCounts.all += 1;
    const full = getState();
    for (const l of allListeners) l(full);
    if (changed.doc) {
      notifyCounts.doc += 1;
      for (const l of docListeners) l();
    }
    if (changed.transport) {
      notifyCounts.transport += 1;
      for (const l of transportListeners) l();
    }
    if (changed.bin) {
      notifyCounts.bin += 1;
      for (const l of binListeners) l();
    }
    if (changed.view) {
      notifyCounts.view += 1;
      for (const l of viewListeners) l();
    }
  }

  function subscribeTo(set: Set<SliceListener>): (listener: SliceListener) => () => void {
    return (listener: SliceListener) => {
      set.add(listener);
      return () => {
        set.delete(listener);
      };
    };
  }

  /** Legacy: notified on EVERY slice change. New code prefers slice subscribes. */
  function subscribe(listener: EditorListener): () => void {
    allListeners.add(listener);
    return () => {
      allListeners.delete(listener);
    };
  }

  function getState(): EditorState {
    if (!combined) {
      const ids = doc.selectedClipIds;
      combined = {
        project: doc.project,
        selectedClipId: ids.length > 0 ? ids[ids.length - 1] : null,
        playhead: transport.playhead,
        playing: transport.playing,
        assets: bin.assets,
        pxPerSecond: view.pxPerSecond,
        snap: view.snap,
      };
    }
    return combined;
  }

  function mustProject(): Project {
    if (!doc.project) throw new Error("no project loaded");
    return doc.project;
  }

  function mustClip(trackId: string, clipId: string): Clip {
    const project = mustProject();
    const track = findTrackDoc(project.tracks, trackId);
    const clip = track?.clips.find((c) => c.id === clipId);
    if (!track || !clip) throw new Error(`clip not found: ${clipId}`);
    return clip;
  }

  function primarySelection(): string | null {
    const ids = doc.selectedClipIds;
    return ids.length > 0 ? ids[ids.length - 1] : null;
  }

  function withSelection(
    next: Project,
    selectedClipIds: string[],
    journalOpts?: CommitOptions,
  ): Project {
    docHistory.commit({ project: next, view }, journalOpts);
    return applyProject(next, selectedClipIds);
  }

  function commitProject(
    next: Project,
    selectedClipId: string | null = primarySelection(),
    journalOpts?: CommitOptions,
  ): Project {
    // Playhead stays free (editors seek beyond content); only selection updates.
    // Every commit is journaled for undo/redo. Transport slice untouched.
    return withSelection(next, selectedClipId === null ? [] : [selectedClipId], journalOpts);
  }

  /** Doc update WITHOUT journaling (mid-gesture drags). Transport untouched. */
  function applyProject(next: Project, selectedClipIds: string[] = doc.selectedClipIds): Project {
    doc = { project: next, selectedClipIds };
    emit({ doc: true });
    return next;
  }

/** Keep only ids that still exist (drop dangling selection after edits). */
   function pruneSelection(project: Project, ids: string[]): string[] {
     const live = new Set<string>();
     for (const track of getAllTracksDoc(project.tracks)) {
       for (const clip of track.clips) live.add(clip.id);
     }
     return ids.filter((id) => live.has(id));
   }

    /** Check for dangling transitions after edits and warn via callback. */
    function checkTransitionsAfterEdit(project: Project): void {
      // MISSION 39 — validateProject is deliberately lenient about alignment
      // (dangling entries are preserved as hard cuts), so it can never detect
      // this. Use the strict placement check instead: a transition whose `at`
      // no longer resolves to a live cross/fade on its lane is dangling.
      try {
        const dangling = findDanglingTransitionsDoc(project);
        if (dangling.length > 0) {
          onTransitionWarning?.(
            `transition${dangling.length === 1 ? "" : "s"} at ${dangling.map((t) => `${Math.round(t.at / 1000)}ms`).join(", ")} no longer ${dangling.length === 1 ? "has" : "have"} a matching cut — renders as a hard cut`,
          );
        }
      } catch (error) {
        const msg = error instanceof Error ? error.message : "Transition validation failed";
        onTransitionWarning?.(msg);
      }
    }

  /** Selected clips resolved to their lanes (selection order preserved). */
  function selectedClips(p: Project): Array<{ trackId: string; clip: Clip }> {
    const wanted = new Set(doc.selectedClipIds);
    const out: Array<{ trackId: string; clip: Clip }> = [];
    for (const track of getAllTracksDoc(p.tracks)) {
      for (const clip of track.clips) {
        if (wanted.has(clip.id)) out.push({ trackId: track.id, clip });
      }
    }
    return out;
  }

  /**
   * Mission 9 — internal clipboard: full clip copies plus their lane kinds
   * and offsets from the earliest start, so paste preserves the formation.
   * Session-only (never persisted, never journaled).
   */
  type ClipboardEntry = {
    clip: Clip;
    trackKind: TrackKind;
    sourceTrackId: string;
    offsetTicks: number;
  };
  let clipboard: ClipboardEntry[] = [];

  function snapshotSelection(): ClipboardEntry[] {
    const p = mustProject();
    const picked = selectedClips(p);
    if (picked.length === 0) return [];
    const minStart = Math.min(...picked.map((s) => s.clip.start));
    return picked.map((s) => {
      const track = findTrackDoc(p.tracks, s.trackId);
      return {
        clip: { ...s.clip },
        trackKind: track?.kind ?? "main",
        sourceTrackId: s.trackId,
        offsetTicks: s.clip.start - minStart,
      };
    });
  }

  /** Resolve a paste lane: original lane when alive, else the canonical lane. */
  function resolvePasteLane(p: Project, entry: ClipboardEntry): { project: Project; trackId: string } {
    const original = findTrackDoc(p.tracks, entry.sourceTrackId);
    if (original) return { project: p, trackId: original.id };
    if (entry.trackKind === "audio") {
      const existing = p.tracks.audio[0];
      if (existing) return { project: p, trackId: existing.id };
      const grown = addTrack(p, { kind: "audio", name: "Audio" });
      return { project: grown, trackId: grown.tracks.audio[0].id };
    }
    return { project: p, trackId: p.tracks.main.id };
  }

  /** Shared delete-selection core (single journal entry; clears selection). */
  function deleteSelectionImpl(): Project {
    const p = mustProject();
    const targets: Array<{ trackId: string; clipId: string }> = [];
    for (const { trackId, clip } of selectedClips(p)) {
      targets.push({ trackId, clipId: clip.id });
    }
    if (targets.length === 0) return p;
    return withSelection(removeClipsDoc(p, targets), []);
  }

  /**
   * Mission 8 — formation move: the grabbed clip snaps (edges/playhead/frame)
   * and every other selected clip follows by the same delta. Locked lanes and
   * overlaps reject the whole batch. `journal` selects commit vs raw preview.
   */
  function moveSelectionImpl(
    trackId: string,
    clipId: string,
    newStart: MediaTicks,
    journal: boolean,
  ): Project {
    const p = mustProject();
    const primary = mustClip(trackId, clipId);
    const snapped = resolveDropTicksFull(Math.round(newStart), p.fps, view.snap, p, {
      pxPerSecond: view.pxPerSecond,
      playhead: Math.round(transport.playhead),
      excludeClipIds: doc.selectedClipIds,
    });
    const delta = snapped - primary.start;
    const moves = selectedClips(p).map((s) => ({
      trackId: s.trackId,
      clipId: s.clip.id,
      newStart: s.clip.start + delta,
    }));
    const next = moveClipsDoc(p, moves);
    const kept = pruneSelection(next, doc.selectedClipIds);
    return journal ? withSelection(next, kept) : applyProject(next, kept);
  }

  return {
    subscribe,
    subscribeDoc: subscribeTo(docListeners),
    subscribeTransport: subscribeTo(transportListeners),
    subscribeBin: subscribeTo(binListeners),
    subscribeView: subscribeTo(viewListeners),
    getState,
    getSnapshot: getState,
    getDocSnapshot: (): DocSlice => doc,
    getTransportSnapshot: (): TransportSlice => transport,
    getBinSnapshot: (): BinSlice => bin,
    getViewSnapshot: (): ViewSlice => view,
    /**
     * MISSION 38 — get last committed project (for autosave).
     * Returns the journal head's project, NOT the in-progress working copy
     * (mid-gesture applyProject previews are never journaled).
     */
    getDocHistoryHead(): Project | null {
      const head = docHistory.head();
      return head ? head.project : null;
    },
    /** Instrumentation: per-slice notification counts since creation/reset. */
    __getNotifyCounts: (): { all: number; doc: number; transport: number; bin: number; view: number } => ({
      ...notifyCounts,
    }),
    __resetNotifyCounts: (): void => {
      notifyCounts.all = 0;
      notifyCounts.doc = 0;
      notifyCounts.transport = 0;
      notifyCounts.bin = 0;
      notifyCounts.view = 0;
    },
    /** Set callback for drag preview errors (called by TimelinePanel). */
    setDragPreviewErrorCallback(cb: DragPreviewErrorCallback | null): void {
      onDragPreviewError = cb;
    },
    /** Set callback for transition warnings (called by TimelinePanel/Inspector). */
    setTransitionWarningCallback(cb: TransitionWarningCallback | null): void {
      onTransitionWarning = cb;
    },

    // ---- Phase 0 (preserved) ----
    newProject(name: string, width = 1920, height = 1080): Project {
      const project = createProject({ name, width, height });
      docHistory.reset({ project, view: { pxPerSecond: DEFAULT_SCALE, snap: true } });
      // Fresh doc + transport + view; bin (assets) is global and preserved.
      // MISSION 38 — clipboard is session-only and holds foreign clip copies
      // (with assetIds); clear it so paste can't inject them into the new doc.
      clipboard = [];
      doc = { project, selectedClipIds: [] };
      transport = { playhead: 0, playing: false };
      view = { pxPerSecond: DEFAULT_SCALE, snap: true };
      emit({ doc: true, transport: true, view: true });
      return project;
    },
    loadProject(project: Project): void {
      // Imported docs must be valid before they enter the store.
      assertValidProject(project);
      docHistory.reset({ project, view: { pxPerSecond: DEFAULT_SCALE, snap: true } });
      // MISSION 38 — same foreign-paste hygiene as newProject.
      clipboard = [];
      doc = { project, selectedClipIds: [] };
      transport = { playhead: 0, playing: false };
      view = { pxPerSecond: DEFAULT_SCALE, snap: true };
      emit({ doc: true, transport: true, view: true });
    },
    addTrack(input: AddTrackInput): Project {
      const next = addTrack(mustProject(), input);
      return commitProject(next);
    },
    /** Mission 8 — remove a lane (main is structural; locked lanes refuse). */
    removeTrack(trackId: string): Project {
      const p = mustProject();
      const doomed = findTrackDoc(p.tracks, trackId);
      const next = removeTrackDoc(p, trackId);
      const doomedIds = new Set(doomed?.clips.map((c) => c.id) ?? []);
      return withSelection(
        next,
        pruneSelection(next, doc.selectedClipIds.filter((id) => !doomedIds.has(id))),
      );
    },
    renameTrack(trackId: string, name: string): Project {
      return commitProject(renameTrackDoc(mustProject(), trackId, name));
    },
    /** Mission 8 — reorder a lane within its kind-group (overlay/audio). */
    moveTrack(trackId: string, direction: -1 | 1): Project {
      return commitProject(moveTrackDoc(mustProject(), trackId, direction));
    },
    setTrackFlags(
      trackId: string,
      patch: Partial<Pick<Track, "muted" | "locked" | "visible" | "solo">>,
    ): Project {
      return commitProject(setTrackFlagsDoc(mustProject(), trackId, patch));
    },
    /** Mission 20 — set/clear sidechain ducking on a lane (journaled). */
    setTrackDucking(trackId: string, ducking: TrackDucking | undefined): Project {
      return commitProject(setTrackDuckingDoc(mustProject(), trackId, ducking));
    },
    addClip(input: CreateClipInput): Project {
      // `createClip` helper is re-exported for callers; here we accept a full Clip.
      const clip = input as unknown as Clip;
      const next = addClip(mustProject(), clip);
      return commitProject(next, clip.id);
    },
    removeClip(trackId: string, clipId: string): Project {
      const next = removeClip(mustProject(), trackId, clipId);
      return withSelection(
        next,
        pruneSelection(next, doc.selectedClipIds.filter((id) => id !== clipId)),
      );
    },
    /** Mission 8 — delete every selected clip as one journal entry. */
    deleteSelection(): Project {
      return deleteSelectionImpl();
    },
    // ---- Mission 9: clipboard (session-only, never journaled itself) ----
    /** Copy the selection (lanes + relative offsets). Emits for paste UI. */
    copySelection(): number {
      clipboard = snapshotSelection();
      emit({ doc: true });
      return clipboard.length;
    },
    /** Cut = copy + single-entry delete. */
    cutSelection(): number {
      const snapshot = snapshotSelection();
      clipboard = snapshot;
      if (snapshot.length === 0) return 0;
      // deleteSelectionImpl already commits + emits once; no second emit
      // (MISSION 38 — the old double-emit re-rendered doc subscribers twice).
      deleteSelectionImpl();
      return snapshot.length;
    },
    canPaste(): boolean {
      return clipboard.length > 0;
    },
    clipboardCount(): number {
      return clipboard.length;
    },
    /**
     * Paste at the playhead (or `at`), preserving relative offsets and
     * lanes. All-or-nothing: blocked lanes reject the whole paste, and a
     * single journal entry covers every placed clip.
     */
    pasteClipboard(at?: MediaTicks): Project {
      if (clipboard.length === 0) throw new Error("clipboard is empty");
      let p = mustProject();
      const base = at === undefined ? Math.round(transport.playhead) : Math.round(at);
      const fresh: Clip[] = [];
      for (const entry of clipboard) {
        const resolved = resolvePasteLane(p, entry);
        p = resolved.project;
        const placed: Clip = {
          ...entry.clip,
          id: generateId("clip"),
          trackId: resolved.trackId,
          start: base + entry.offsetTicks,
        };
        p = addClip(p, placed);
        fresh.push(placed);
      }
      return withSelection(p, fresh.map((c) => c.id));
    },
    /**
     * Duplicate the selection right after its end, preserving offsets and
     * lanes. Single journal entry; the clones become the new selection.
     */
    duplicateSelection(): Project {
      const p = mustProject();
      const picked = selectedClips(p);
      if (picked.length === 0) throw new Error("nothing selected to duplicate");
      const end = Math.max(...picked.map((s) => s.clip.start + s.clip.duration));
      const start = Math.min(...picked.map((s) => s.clip.start));
      let next = p;
      const fresh: Clip[] = [];
      for (const s of picked) {
        const placed: Clip = {
          ...s.clip,
          id: generateId("clip"),
          trackId: s.trackId,
          start: end + (s.clip.start - start),
        };
        next = addClip(next, placed);
        fresh.push(placed);
      }
      return withSelection(next, fresh.map((c) => c.id));
    },
    // ---- Mission 9: markers (journaled project data) ----
    listMarkers(): Marker[] {
      return getMarkersDoc(mustProject());
    },
    addMarker(name?: string, at?: MediaTicks): string {
      const time = at === undefined ? Math.round(transport.playhead) : Math.round(at);
      const { project: next, id } = addMarkerDoc(mustProject(), { time, name });
      commitProject(next);
      return id;
    },
    removeMarker(markerId: string): Project {
      return commitProject(removeMarkerDoc(mustProject(), markerId));
    },
    renameMarker(markerId: string, name: string): Project {
      return commitProject(renameMarkerDoc(mustProject(), markerId, name));
    },
    // ---- Mission 18: transitions (journaled; undo/redo via doc history) ----
    listTransitions(): ClipTransition[] {
      return getTransitionsDoc(mustProject());
    },
    listTrackTransitions(trackId: string): ClipTransition[] {
      return getTransitionsDoc(mustProject()).filter((t) => t.trackId === trackId);
    },
    addTransition(input: {
      trackId: string;
      at: MediaTicks;
      durationTicks: MediaTicks;
      type: TransitionType;
      direction?: TransitionDirection;
    }): Project {
      return commitProject(addTransitionDoc(mustProject(), input));
    },
    removeTransition(transitionId: string): Project {
      return commitProject(removeTransitionDoc(mustProject(), transitionId));
    },
    updateTransition(
      transitionId: string,
      patch: { durationTicks?: number; type?: TransitionType; direction?: TransitionDirection | null; at?: number },
    ): Project {
      return commitProject(updateTransitionDoc(mustProject(), transitionId, patch));
    },
    /**
     * Single selection (legacy behavior preserved: replaces the selection,
     * null clears it). New code prefers selectClips/toggle for multi-select.
     */
    selectClip(clipId: string | null): void {
      const next = clipId === null ? [] : [clipId];
      if (doc.selectedClipIds.length === next.length && doc.selectedClipIds[0] === clipId) return;
      doc = { project: doc.project, selectedClipIds: next };
      emit({ doc: true });
    },
    /** Replace the whole selection (marquee/box, programmatic). */
    selectClips(clipIds: string[]): void {
      const seen = new Set<string>();
      const next = clipIds.filter((id) => {
        if (seen.has(id)) return false;
        seen.add(id);
        return true;
      });
      const same =
        next.length === doc.selectedClipIds.length &&
        next.every((id, i) => id === doc.selectedClipIds[i]);
      if (same) return;
      doc = { project: doc.project, selectedClipIds: next };
      emit({ doc: true });
    },
    /** Shift-click semantics: add to the selection, or remove if present. */
    toggleClipSelection(clipId: string): void {
      const has = doc.selectedClipIds.includes(clipId);
      doc = {
        project: doc.project,
        selectedClipIds: has
          ? doc.selectedClipIds.filter((id) => id !== clipId)
          : [...doc.selectedClipIds, clipId],
      };
      emit({ doc: true });
    },
    clearSelection(): void {
      if (doc.selectedClipIds.length === 0) return;
      doc = { project: doc.project, selectedClipIds: [] };
      emit({ doc: true });
    },
    renameProject(name: string): Project {
      const p = mustProject();
      if (!name.trim()) {
        throw new EditorValidationError("EMPTY_NAME", "project name must not be empty");
      }
      return commitProject({ ...p, name });
    },

    // ---- Phase 1: transport (isolated slice — never journals, never touches doc) ----
    // Playhead is free (seek anywhere, even past content) — only floored at 0.
    // MISSION 38 — no audio-engine resync here. The engine is owned by
    // PreviewPanel: explicit seeks go through its seek()/step() helpers
    // (which resync only when engine+playing), and the 60Hz rAF driver calls
    // scrubTo() every frame — a resync per frame would restart the graph 60×/s
    // and thrash startCtxTime/startTicks. Pause tears the engine down via the
    // playing=false effect; starting playback resyncs via togglePlay/setPlaying.
    setPlayhead(ticks: MediaTicks): void {
      transport = { playhead: Math.max(0, Math.round(ticks)), playing: false };
      emit({ transport: true });
    },
    /** Seek without pausing (used by the rAF driver). Never resyncs (see above). */
    scrubTo(ticks: MediaTicks): void {
      const next = Math.max(0, Math.round(ticks));
      if (transport.playhead === next) return;
      transport = { ...transport, playhead: next };
      emit({ transport: true });
    },
    /**
     * Mission 23 — rAF-coalesced scrub for input floods (seek slider drags,
     * marquee-adjacent pointer moves). Synchronous `scrubTo` emits per call,
     * so 120 input events re-render transport subscribers 120 times; this
     * collapses all calls within a frame into ONE emit at the latest
     * position. Falls back to `scrubTo` outside browsers (tests/SSR).
     * Returns true when the scrub was deferred (false = applied inline).
     */
    requestScrub(ticks: MediaTicks): boolean {
      const next = Math.max(0, Math.round(ticks));
      try {
        const raf = (globalThis as unknown as { requestAnimationFrame?: unknown }).requestAnimationFrame;
        if (typeof raf !== "function") {
          if (transport.playhead === next) return false;
          transport = { ...transport, playhead: next };
          emit({ transport: true });
          return false;
        }
        pendingScrub = next;
        if (!pendingScrubFrame) {
          pendingScrubFrame = true;
          (raf as (cb: () => void) => void)(() => {
            pendingScrubFrame = false;
            const target = pendingScrub;
            pendingScrub = null;
            if (target === null) return;
            if (transport.playhead === target) return;
            transport = { ...transport, playhead: target };
            emit({ transport: true });
          });
        }
        return true;
      } catch {
        if (transport.playhead === next) return false;
        transport = { ...transport, playhead: next };
        emit({ transport: true });
        return false;
      }
    },
    /** Test hook: how many transport emits a scrub flood costs (coalescing check). */
    __scrubEmitCountForTests(): number {
      return notifyCounts.transport;
    },
    setPlaying(playing: boolean): void {
      if (transport.playing === playing) return;
      transport = { ...transport, playing };
      emit({ transport: true });
    },
    togglePlay(): void {
      if (!doc.project) return;
      const duration = getProjectDuration(doc.project);
      // Restart from 0 when pressing play at the very end.
      const playhead = transport.playing
        ? transport.playhead
        : transport.playhead >= duration && duration > 0
          ? 0
          : transport.playhead;
      const wasPlaying = transport.playing;
      transport = { playing: !transport.playing, playhead };
      emit({ transport: true });
      // Mission 38 — resync audio engine when starting playback
      if (!wasPlaying && transport.playing && doc.project) {
        void resyncEngineAfterSeek(audioEngine, doc.project, playhead);
      }
    },

    // ---- Phase 1: zoom / snap (isolated view slice) ----
    // MISSION 38 — view is journaled alongside project (undo restores zoom).
    // To avoid "undo jumps to stale zoom", keep the journal head's view in
    // sync here without creating a new entry (updatePresent, no redo clear).
    setZoom(pxPerSecond: number): void {
      const next = clampScale(pxPerSecond);
      if (view.pxPerSecond === next) return;
      view = { ...view, pxPerSecond: next };
      docHistory.updatePresent((current) => ({ ...current, view }));
      emit({ view: true });
    },
    setSnap(snap: boolean): void {
      if (view.snap === snap) return;
      view = { ...view, snap };
      docHistory.updatePresent((current) => ({ ...current, view }));
      emit({ view: true });
    },

    // ---- Phase 1: assets (isolated bin slice) ----
    addAsset(input: Parameters<typeof createMediaAsset>[0]): MediaAsset {
      const asset = createMediaAsset(input);
      bin = { assets: [...bin.assets, asset] };
      emit({ bin: true });
      return asset;
    },
    removeAsset(id: string): void {
      for (const a of bin.assets) {
        if (a.objectUrl && a.id === id) {
          try {
            URL.revokeObjectURL(a.objectUrl);
          } catch {
            // Node / already revoked — ignore.
          }
        }
      }
      dropAssetObjectUrl(id);
      bin = { assets: bin.assets.filter((a) => a.id !== id) };
      // Mission 25 — removed bytes must never serve from the frame cache.
      renderCache.invalidateAsset(id);
      // MISSION 38 — drop decoded audio buffers too (relink hygiene parity
      // with setBinAssets); otherwise stale audio serves after removal.
      audioEngine.pruneBuffers(new Set(bin.assets.map((a) => a.id)));
      emit({ bin: true });
    },
    /**
     * Mission 5 — replace the whole bin (project load/switch). Evicted assets
     * release their cached object URLs; incoming assets keep theirs.
     */
    setBinAssets(assets: MediaAsset[]): void {
      const incoming = new Set(assets.map((a) => a.id));
      for (const a of bin.assets) {
        if (!incoming.has(a.id)) dropAssetObjectUrl(a.id);
      }
      bin = { assets: [...assets] };
      // Mission 25 — bins never mix across projects; neither do frames.
      renderCache.invalidateAll();
      // Mission 38 — prune audio engine buffers for assets no longer in bin.
      audioEngine.pruneBuffers(incoming);
      emit({ bin: true });
    },
    /**
     * Mission 6 — merge fresh fields into one bin entry (relink/reprobe).
     * The id is stable and cannot be patched.
     */
    updateAsset(id: string, patch: Partial<MediaAsset>): MediaAsset {
      const current = bin.assets.find((a) => a.id === id);
      if (!current) throw new Error(`asset not found: ${id}`);
      if (patch.id !== undefined && patch.id !== id) {
        throw new Error("asset id is immutable");
      }
      const next: MediaAsset = { ...current, ...patch, id };
      bin = { assets: bin.assets.map((a) => (a.id === id ? next : a)) };
      // Mission 25 — metadata swaps (relink/reprobe/proxy) retire frames
      // decoded from the old bytes; the plan hash may not have changed.
      renderCache.invalidateAsset(id);
      // MISSION 38 — bytes changed under a stable id: evict the decoded
      // audio buffer so the next play decodes fresh bytes (prune keeps only
      // ids in the set, so omit `id` to drop it).
      const keep = new Set(bin.assets.map((a) => a.id));
      keep.delete(id);
      audioEngine.pruneBuffers(keep);
      emit({ bin: true });
      return next;
    },
    // ---- Mission 25: proxy workflow (bin slice — metadata only, never journaled) ----
    /**
     * Link an existing bin asset as the proxy rendition of another.
     * Marks the proxy with `proxyFor` and attaches the link on the original.
     */
    linkProxy(
      originalId: string,
      proxyId: string,
      opts?: { useProxy?: boolean; status?: ProxyStatus },
    ): MediaAsset {
      const original = bin.assets.find((a) => a.id === originalId);
      if (!original) throw new Error(`asset not found: ${originalId}`);
      const proxyAsset = bin.assets.find((a) => a.id === proxyId);
      if (!proxyAsset) throw new Error(`asset not found: ${proxyId}`);
      const linked = attachProxyDoc(original, proxyAsset, opts);
      bin = {
        assets: bin.assets.map((a) => {
          if (a.id === originalId) return linked;
          if (a.id === proxyId) return { ...a, proxyFor: originalId };
          return a;
        }),
      };
      // Mission 25 — resolution flipped: retire frames from both byte sets.
      renderCache.invalidateAsset(originalId);
      renderCache.invalidateAsset(proxyId);
      emit({ bin: true });
      return linked;
    },
    /**
     * Import a new bin asset and link it as the proxy of another in one step.
     * The rendition is tagged `proxyFor` so chains are rejected structurally.
     */
    importProxyAsset(
      originalId: string,
      input: Parameters<typeof createMediaAsset>[0],
      opts?: { useProxy?: boolean; status?: ProxyStatus },
    ): MediaAsset {
      const original = bin.assets.find((a) => a.id === originalId);
      if (!original) throw new Error(`asset not found: ${originalId}`);
      const proxyAsset: MediaAsset = { ...createMediaAsset(input), proxyFor: originalId };
      const linked = attachProxyDoc(original, proxyAsset, opts);
      bin = {
        assets: [
          ...bin.assets.map((a) => (a.id === originalId ? linked : a)),
          proxyAsset,
        ],
      };
      emit({ bin: true });
      return linked;
    },
    /** Remove the proxy link (both sides); the rendition asset itself stays. */
    unlinkProxy(originalId: string): MediaAsset {
      const original = bin.assets.find((a) => a.id === originalId);
      if (!original) throw new Error(`asset not found: ${originalId}`);
      const proxyId = original.proxy?.proxyAssetId;
      const linked = detachProxyDoc(original);
      bin = {
        assets: bin.assets.map((a) => {
          if (a.id === originalId) return linked;
          if (proxyId !== undefined && a.id === proxyId && a.proxyFor === originalId) {
            const next = { ...a };
            delete next.proxyFor;
            return next;
          }
          return a;
        }),
      };
      renderCache.invalidateAsset(originalId);
      if (proxyId !== undefined) renderCache.invalidateAsset(proxyId);
      emit({ bin: true });
      return linked;
    },
    setProxyUse(originalId: string, useProxy: boolean): MediaAsset {
      const original = bin.assets.find((a) => a.id === originalId);
      if (!original) throw new Error(`asset not found: ${originalId}`);
      const next = setProxyUseDoc(original, useProxy);
      bin = { assets: bin.assets.map((a) => (a.id === originalId ? next : a)) };
      renderCache.invalidateAsset(originalId);
      if (original.proxy) renderCache.invalidateAsset(original.proxy.proxyAssetId);
      emit({ bin: true });
      return next;
    },
    setProxyStatus(originalId: string, status: ProxyStatus): MediaAsset {
      const original = bin.assets.find((a) => a.id === originalId);
      if (!original) throw new Error(`asset not found: ${originalId}`);
      const next = setProxyStatusDoc(original, status);
      bin = { assets: bin.assets.map((a) => (a.id === originalId ? next : a)) };
      renderCache.invalidateAsset(originalId);
      if (original.proxy) renderCache.invalidateAsset(original.proxy.proxyAssetId);
      emit({ bin: true });
      return next;
    },

    /** Place an asset as a clip at the playhead (with snap). Creates an audio lane on demand. */
    placeAssetAtPlayhead(assetId: string): Project {
      let project = mustProject();
      const asset = bin.assets.find((a) => a.id === assetId);
      if (!asset) throw new Error(`asset not found: ${assetId}`);
      const lane = preferredLane(asset);
      let trackId: string;
      if (lane === "audio") {
        const existing = project.tracks.audio[0];
        if (existing) {
          trackId = existing.id;
        } else {
          project = addTrack(project, { kind: "audio", name: "Audio" });
          trackId = project.tracks.audio[0].id;
        }
      } else {
        trackId = project.tracks.main.id;
      }
      const rawStart = Math.round(transport.playhead);
      const start = resolveDropTicksFull(rawStart, project.fps, view.snap, project, {
        pxPerSecond: view.pxPerSecond,
        playhead: rawStart,
      });
      const clip: Clip = {
        id: generateId("clip"),
        trackId,
        name: asset.name,
        start,
        duration: placementDuration(asset),
        sourceIn: 0,
        speed: 1,
        volume: 1,
        assetId: asset.id,
      };
      // Nudge forward past overlaps instead of failing (bin → timeline UX).
      let attempt = clip;
      for (let i = 0; i < 50; i++) {
        try {
          const next = addClip(project, attempt);
          return commitProject(next, attempt.id);
        } catch {
          attempt = { ...attempt, start: attempt.start + attempt.duration };
        }
      }
      const next = addClip(project, attempt);
      return commitProject(next, attempt.id);
    },

    // ---- Phase 1: clip editing ----
    updateClipPatch(
      trackId: string,
      clipId: string,
      patch: Partial<Omit<Clip, "id" | "trackId">>,
    ): Project {
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, patch));
    },
    moveClip(trackId: string, clipId: string, newStart: MediaTicks): Project {
      const p = mustProject();
      // Mission 8 — when the grabbed clip is multi-selected, the whole
      // formation follows (single journal entry); otherwise a plain move.
      if (doc.selectedClipIds.length > 1 && doc.selectedClipIds.includes(clipId)) {
        const moved = moveSelectionImpl(trackId, clipId, newStart, true);
        checkTransitionsAfterEdit(moved);
        return moved;
      }
      const start = resolveDropTicksFull(Math.round(newStart), p.fps, view.snap, p, {
        pxPerSecond: view.pxPerSecond,
        playhead: Math.round(transport.playhead),
        excludeClipIds: [clipId],
      });
      const next = commitProject(moveClipDoc(p, trackId, clipId, start));
      checkTransitionsAfterEdit(next);
      return next;
    },
    /** Phase 2 — cross-track move (snap applies to the start). */
    moveClipToTrack(
      fromTrackId: string,
      clipId: string,
      toTrackId: string,
      newStart?: MediaTicks,
    ): Project {
      const p = mustProject();
      const start =
        newStart === undefined
          ? undefined
          : resolveDropTicksFull(Math.round(newStart), p.fps, view.snap, p, {
              pxPerSecond: view.pxPerSecond,
              playhead: Math.round(transport.playhead),
              excludeClipIds: [clipId],
            });
      const next = commitProject(moveClipToTrackDoc(p, fromTrackId, clipId, toTrackId, start));
      checkTransitionsAfterEdit(next);
      return next;
    },
    /** Drag WITHOUT journaling (mid-gesture); the release commits via moveClip. */
    moveClipRaw(trackId: string, clipId: string, newStart: MediaTicks): Project {
      try {
        if (doc.selectedClipIds.length > 1 && doc.selectedClipIds.includes(clipId)) {
          return moveSelectionImpl(trackId, clipId, newStart, false);
        }
        return applyProject(moveClipDoc(mustProject(), trackId, clipId, Math.round(newStart)));
      } catch (error) {
        onDragPreviewError?.(error instanceof Error ? error.message : "Edit rejected");
        return mustProject();
      }
    },
    /**
     * Mission 8 — formation move entry points (used by moveClip for
     * multi-selections and directly by tests). Raw variant previews
     * mid-gesture without journaling.
     */
    moveSelection(trackId: string, clipId: string, newStart: MediaTicks): Project {
      return moveSelectionImpl(trackId, clipId, newStart, true);
    },
    moveSelectionRaw(trackId: string, clipId: string, newStart: MediaTicks): Project {
      try {
        return moveSelectionImpl(trackId, clipId, newStart, false);
      } catch (error) {
        onDragPreviewError?.(error instanceof Error ? error.message : "Edit rejected");
        return mustProject();
      }
    },
    trimClipStart(trackId: string, clipId: string, newStart: MediaTicks): Project {
      const p = mustProject();
      const next = commitProject(
        trimClipStartDoc(
          p,
          trackId,
          clipId,
          resolveDropTicksFull(Math.round(newStart), p.fps, view.snap, p, {
            pxPerSecond: view.pxPerSecond,
            playhead: Math.round(transport.playhead),
            excludeClipIds: [clipId],
          }),
        ),
      );
      checkTransitionsAfterEdit(next);
      return next;
    },
    /** Mid-gesture trim preview: applies without journaling (release commits). */
    trimClipStartRaw(trackId: string, clipId: string, newStart: MediaTicks): Project {
      try {
        return applyProject(trimClipStartDoc(mustProject(), trackId, clipId, Math.round(newStart)));
      } catch (error) {
        onDragPreviewError?.(error instanceof Error ? error.message : "Edit rejected");
        return mustProject();
      }
    },
    trimClipEnd(trackId: string, clipId: string, newEnd: MediaTicks): Project {
      const p = mustProject();
      const next = commitProject(
        trimClipEndDoc(
          p,
          trackId,
          clipId,
          resolveDropTicksFull(Math.round(newEnd), p.fps, view.snap, p, {
            pxPerSecond: view.pxPerSecond,
            playhead: Math.round(transport.playhead),
            excludeClipIds: [clipId],
          }),
        ),
      );
      checkTransitionsAfterEdit(next);
      return next;
    },    /** Mid-gesture trim preview: applies without journaling (release commits). */
    trimClipEndRaw(trackId: string, clipId: string, newEnd: MediaTicks): Project {
      try {
        return applyProject(trimClipEndDoc(mustProject(), trackId, clipId, Math.round(newEnd)));
      } catch (error) {
        onDragPreviewError?.(error instanceof Error ? error.message : "Edit rejected");
        return mustProject();
      }
    },
    /** Mission 20 — mid-gesture fade preview (release commits via updateClipPatch). */
    setFadeRaw(trackId: string, clipId: string, patch: { fadeInTicks?: number; fadeOutTicks?: number }): Project {
      try {
        const clip = mustClip(trackId, clipId);
        const fadeInTicks = patch.fadeInTicks === undefined
          ? clip.fadeInTicks
          : Math.min(Math.max(0, Math.round(patch.fadeInTicks)), Math.max(0, clip.duration));
        const fadeOutTicks = patch.fadeOutTicks === undefined
          ? clip.fadeOutTicks
          : Math.min(Math.max(0, Math.round(patch.fadeOutTicks)), Math.max(0, clip.duration));
        return applyProject(updateClipDoc(mustProject(), trackId, clipId, { fadeInTicks, fadeOutTicks }));
      } catch {
        return mustProject();
      }
    },
    splitClipAt(trackId: string, clipId: string, at?: MediaTicks): Project {
      const p = mustProject();
      const point = at ?? Math.round(transport.playhead);
      const { project: next, secondId } = splitClipDoc(p, trackId, clipId, point);
      const committed = commitProject(next, secondId);
      checkTransitionsAfterEdit(committed);
      return committed;
    },
    // ---- Mission 25: compound clips (each a single journal entry) ----
    /**
     * Pack same-track clips into one compound container. The parent becomes
     * the selection; one undo restores the packed clips exactly.
     */
    packCompound(trackId: string, clipIds: string[], name: string): Project {
      const { project: next, parentId } = packCompoundDoc(mustProject(), trackId, clipIds, name);
      return commitProject(next, parentId);
    },
    /**
     * Expand a compound back into top-level clips (ids restored).
     * Blocked lanes reject the whole op; one undo re-packs.
     */
    expandCompound(trackId: string, clipId: string): Project {
      const parent = mustClip(trackId, clipId);
      const childIds = parent.compound?.clips.map((c) => c.id) ?? [];
      const next = expandCompoundDoc(mustProject(), trackId, clipId);
      return withSelection(next, pruneSelection(next, childIds));
    },
    // ---- Mission 25: adjustment layers (each a single journal entry) ----
    /** Add an adjustment layer to a video lane (selected on creation). */
    addAdjustmentClip(
      trackId: string,
      input: { start: MediaTicks; duration: MediaTicks; effects: Effect[]; strength?: number; name?: string },
    ): Project {
      const { project: next, clipId } = addAdjustmentClipDoc(mustProject(), trackId, input);
      return commitProject(next, clipId);
    },
    /** Replace (or clear with `undefined`) an adjustment stack. */
    setAdjustment(
      trackId: string,
      clipId: string,
      payload: AdjustmentPayload | undefined,
    ): Project {
      return commitProject(setAdjustmentDoc(mustProject(), trackId, clipId, payload));
    },
    // ---- Mission 25: motion tracking (each a single journal entry) ----
    /** Attach an empty motion track to a leaf clip. */
    addMotionTrack(trackId: string, clipId: string, name?: string): Project {
      const { project: next } = addMotionTrackDoc(mustProject(), trackId, clipId, name);
      return commitProject(next);
    },
    /** Record one sample at an absolute timeline tick (stored clip-relative). */
    addTrackSample(trackId: string, clipId: string, at: MediaTicks, x: number, y: number): Project {
      return commitProject(addTrackSampleDoc(mustProject(), trackId, clipId, at, x, y));
    },
    /** Delete one sample (no-op when absent). */
    removeTrackSample(trackId: string, clipId: string, at: MediaTicks): Project {
      return commitProject(removeTrackSampleDoc(mustProject(), trackId, clipId, at));
    },
    /** Detach the motion track (baked keyframes survive). */
    removeMotionTrack(trackId: string, clipId: string): Project {
      return commitProject(removeMotionTrackDoc(mustProject(), trackId, clipId));
    },
    /**
     * Bake the track into x/y keyframes (replacing x/y, keeping other
     * props). One journal entry — one undo removes the whole bake.
     */
    bakeTracking(trackId: string, clipId: string): Project {
      return commitProject(bakeTrackingDoc(mustProject(), trackId, clipId));
    },
    // ---- Mission 25: multicam-lite (each a single journal entry) ----
    /** Attach (or with `undefined`, detach) a multicam angle set. */
    setMulticam(
      trackId: string,
      clipId: string,
      payload: MulticamPayload | undefined,
    ): Project {
      return commitProject(setMulticamDoc(mustProject(), trackId, clipId, payload));
    },
    /** Cut to another angle (timing/effects/keys untouched). */
    switchMulticamAngle(trackId: string, clipId: string, angleId: string): Project {
      return commitProject(switchMulticamAngleDoc(mustProject(), trackId, clipId, angleId));
    },
    /** Append an angle (returns the new angle id via the doc). */
    addMulticamAngle(
      trackId: string,
      clipId: string,
      angle: { id?: string; name: string; assetId?: string; sourceIn?: number },
    ): Project {
      const { project: next } = addMulticamAngleDoc(mustProject(), trackId, clipId, angle);
      return commitProject(next);
    },
    /** Remove an angle (keeps ≥2 angles). */
    removeMulticamAngle(trackId: string, clipId: string, angleId: string): Project {
      return commitProject(removeMulticamAngleDoc(mustProject(), trackId, clipId, angleId));
    },

    // ---- Mission 10: advanced timeline ops (each a single journal entry) ----
    /** Ripple delete one clip (gap closes). Selection pruned to survivors. */
    rippleDelete(trackId: string, clipId: string): Project {
      const next = rippleDeleteDoc(mustProject(), trackId, clipId);
      const result = withSelection(next, pruneSelection(next, doc.selectedClipIds.filter((id) => id !== clipId)));
      checkTransitionsAfterEdit(result);
      return result;
    },
    /**
     * Ripple-delete every selected clip, lane by lane (rightmost first so
     * shifts cascade correctly). Locks pre-checked: all-or-nothing.
     */
    rippleDeleteSelection(): Project {
      const p = mustProject();
      const byLane = new Map<string, Array<{ trackId: string; clipId: string; start: number }>>();
      for (const { trackId, clip } of selectedClips(p)) {
        const list = byLane.get(trackId) ?? [];
        list.push({ trackId, clipId: clip.id, start: clip.start });
        byLane.set(trackId, list);
      }
      if (byLane.size === 0) return p;
      // Fail fast on locked lanes before mutating anything.
      for (const trackId of byLane.keys()) {
        const track = findTrackDoc(p.tracks, trackId);
        if (track?.locked) {
          throw new EditorValidationError("TRACK_LOCKED", `track is locked: ${track.name}`, {
            trackId,
          });
        }
      }
      let next = p;
      for (const list of byLane.values()) {
        const ordered = [...list].sort((a, b) => b.start - a.start);
        for (const target of ordered) {
          next = rippleDeleteDoc(next, target.trackId, target.clipId);
        }
      }
      const result = withSelection(next, []);
      checkTransitionsAfterEdit(result);
      return result;
    },
    rippleTrimStart(trackId: string, clipId: string, newStart: MediaTicks): Project {
      const p = mustProject();
      const next = commitProject(
        rippleTrimStartDoc(p, trackId, clipId, resolveDropTicksFull(Math.round(newStart), p.fps, view.snap, p, {
          pxPerSecond: view.pxPerSecond,
          playhead: Math.round(transport.playhead),
          excludeClipIds: [clipId],
        })),
      );
      checkTransitionsAfterEdit(next);
      return next;
    },
    rippleTrimEnd(trackId: string, clipId: string, newEnd: MediaTicks): Project {
      const p = mustProject();
      const next = commitProject(
        rippleTrimEndDoc(p, trackId, clipId, resolveDropTicksFull(Math.round(newEnd), p.fps, view.snap, p, {
          pxPerSecond: view.pxPerSecond,
          playhead: Math.round(transport.playhead),
          excludeClipIds: [clipId],
        })),
      );
      checkTransitionsAfterEdit(next);
      return next;
    },
    rollEdit(trackId: string, leftClipId: string, newBoundary: MediaTicks): Project {
      const p = mustProject();
      const next = commitProject(
        rollEditDoc(p, trackId, leftClipId, resolveDropTicksFull(Math.round(newBoundary), p.fps, view.snap, p, {
          pxPerSecond: view.pxPerSecond,
          playhead: Math.round(transport.playhead),
          excludeClipIds: [leftClipId],
        })),
      );
      checkTransitionsAfterEdit(next);
      return next;
    },
    /** Slip the source window (no snapping: the delta is source-relative). */
    slipClip(trackId: string, clipId: string, deltaTicks: MediaTicks): Project {
      const next = commitProject(slipClipDoc(mustProject(), trackId, clipId, Math.round(deltaTicks)));
      checkTransitionsAfterEdit(next);
      return next;
    },
    slideClip(trackId: string, clipId: string, deltaTicks: MediaTicks): Project {
      const p = mustProject();
      const clip = mustClip(trackId, clipId);
      const snapped = resolveDropTicksFull(
        Math.round(clip.start + deltaTicks),
        p.fps,
        view.snap,
        p,
        {
          pxPerSecond: view.pxPerSecond,
          playhead: Math.round(transport.playhead),
          excludeClipIds: [clipId],
        },
      );
      const next = commitProject(slideClipDoc(p, trackId, clipId, snapped - clip.start));
      checkTransitionsAfterEdit(next);
      return next;
    },

    // ---- Phase 2: undo/redo (restores doc + view; stops playback; journal untouched by transport) ----
    undo(): boolean {
      if (!docHistory.canUndo()) return false;
      const restored = docHistory.undo();
      doc = { project: restored.project, selectedClipIds: [] };
      view = restored.view;
      transport = { ...transport, playing: false };
      emit({ doc: true, transport: true, view: true });
      return true;
    },
    redo(): boolean {
      if (!docHistory.canRedo()) return false;
      const restored = docHistory.redo();
      doc = { project: restored.project, selectedClipIds: [] };
      view = restored.view;
      transport = { ...transport, playing: false };
      emit({ doc: true, transport: true, view: true });
      return true;
    },
    canUndo(): boolean {
      return docHistory.canUndo();
    },
    canRedo(): boolean {
      return docHistory.canRedo();
    },

    // ---- Phase 3: keyframes ----
    upsertKeyframe(
      trackId: string,
      clipId: string,
      prop: AnimatableProp,
      time: MediaTicks,
      value: number,
      easing?: Easing,
      handles?: BezierHandles,
    ): Project {
      const clip = mustClip(trackId, clipId);
      const rel = Math.min(Math.max(0, Math.round(time - clip.start)), Math.max(0, clip.duration));
      const updated = upsertKeyframeDoc(clip, prop, rel, value, easing, undefined, handles);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { keyframes: updated.keyframes }));
    },
    removeKeyframe(trackId: string, clipId: string, prop: AnimatableProp, keyId: string): Project {
      const clip = mustClip(trackId, clipId);
      const updated = removeKeyframeDoc(clip, prop, keyId);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { keyframes: updated.keyframes }));
    },
    moveKeyframe(
      trackId: string,
      clipId: string,
      prop: AnimatableProp,
      keyId: string,
      newTime: MediaTicks,
    ): Project {
      const clip = mustClip(trackId, clipId);
      const rel = Math.min(Math.max(0, Math.round(newTime - clip.start)), Math.max(0, clip.duration));
      const updated = moveKeyframeTimeDoc(clip, prop, keyId, rel);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { keyframes: updated.keyframes }));
    },
    setKeyframeEasing(
      trackId: string,
      clipId: string,
      prop: AnimatableProp,
      keyId: string,
      easing: Easing,
      handles?: BezierHandles,
    ): Project {
      const clip = mustClip(trackId, clipId);
      const updated = setKeyframeEasingDoc(clip, prop, keyId, easing, handles);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { keyframes: updated.keyframes }));
    },
    setKeyframeHandles(
      trackId: string,
      clipId: string,
      prop: AnimatableProp,
      keyId: string,
      handles: BezierHandles,
    ): Project {
      const clip = mustClip(trackId, clipId);
      const updated = setKeyframeHandlesDoc(clip, prop, keyId, handles);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { keyframes: updated.keyframes }));
    },

    // ---- Mission 16: static transform (journaled, keyframe-free) ----
    setTransformPatch(
      trackId: string,
      clipId: string,
      patch: Partial<ClipTransform>,
    ): Project {
      const clip = mustClip(trackId, clipId);
      return commitProject(
        updateClipDoc(mustProject(), trackId, clipId, {
          transform: { ...(clip.transform ?? {}), ...patch },
        }),
      );
    },
    resetTransform(trackId: string, clipId: string): Project {
      const clip = mustClip(trackId, clipId);
      if (!clip.transform) return mustProject();
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, {
        transform: undefined as unknown as ClipTransform,
      }));
    },

    // ---- Mission 16: time mapping (freeze/reverse/ramps/remap) ----
    setTimeMapPatch(
      trackId: string,
      clipId: string,
      patch: Partial<ClipTimeMap>,
    ): Project {
      const clip = mustClip(trackId, clipId);
      return commitProject(
        updateClipDoc(mustProject(), trackId, clipId, {
          timeMap: { ...(clip.timeMap ?? {}), ...patch },
        }),
      );
    },
    clearTimeMap(trackId: string, clipId: string): Project {
      const clip = mustClip(trackId, clipId);
      if (!clip.timeMap) return mustProject();
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, {
        timeMap: undefined as unknown as ClipTimeMap,
      }));
    },
    upsertSpeedKey(
      trackId: string,
      clipId: string,
      time: MediaTicks,
      speed: number,
    ): Project {
      const clip = mustClip(trackId, clipId);
      const rel = Math.min(Math.max(0, Math.round(time - clip.start)), Math.max(0, clip.duration));
      const updated = upsertSpeedKeyDoc(clip, rel, speed);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { timeMap: updated.timeMap }));
    },
    removeSpeedKey(trackId: string, clipId: string, keyId: string): Project {
      const clip = mustClip(trackId, clipId);
      const updated = removeSpeedKeyDoc(clip, keyId);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { timeMap: updated.timeMap }));
    },
    moveSpeedKey(
      trackId: string,
      clipId: string,
      keyId: string,
      newTime: MediaTicks,
    ): Project {
      const clip = mustClip(trackId, clipId);
      const rel = Math.min(Math.max(0, Math.round(newTime - clip.start)), Math.max(0, clip.duration));
      const updated = moveSpeedKeyTimeDoc(clip, keyId, rel);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { timeMap: updated.timeMap }));
    },
    upsertRemapKey(
      trackId: string,
      clipId: string,
      time: MediaTicks,
      source: MediaTicks,
    ): Project {
      const clip = mustClip(trackId, clipId);
      const rel = Math.min(Math.max(0, Math.round(time - clip.start)), Math.max(0, clip.duration));
      const updated = upsertRemapKeyDoc(clip, rel, Math.round(source));
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { timeMap: updated.timeMap }));
    },
    removeRemapKey(trackId: string, clipId: string, keyId: string): Project {
      const clip = mustClip(trackId, clipId);
      const updated = removeRemapKeyDoc(clip, keyId);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { timeMap: updated.timeMap }));
    },
    moveRemapKey(
      trackId: string,
      clipId: string,
      keyId: string,
      newTime: MediaTicks,
    ): Project {
      const clip = mustClip(trackId, clipId);
      const rel = Math.min(Math.max(0, Math.round(newTime - clip.start)), Math.max(0, clip.duration));
      const updated = moveRemapKeyTimeDoc(clip, keyId, rel);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { timeMap: updated.timeMap }));
    },

    // ---- Phase 3: effects ----
    addEffect(trackId: string, clipId: string, type: EffectType): Project {
      const clip = mustClip(trackId, clipId);
      const updated = addEffectDoc(clip, type);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { effects: updated.effects }));
    },
    setEffectAmount(trackId: string, clipId: string, effectId: string, amount: number): Project {
      const clip = mustClip(trackId, clipId);
      const updated = updateEffectAmountDoc(clip, effectId, amount);
      // Coalesced: a slider drag undoes in one step (Mission 9 grouping).
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { effects: updated.effects }), undefined, {
        coalesceKey: `fx:${trackId}:${clipId}:${effectId}`,
      });
    },
    /** Slider preview: applies without journaling (release commits). */
    setEffectAmountPreview(
      trackId: string,
      clipId: string,
      effectId: string,
      amount: number,
    ): Project {
      try {
        const clip = mustClip(trackId, clipId);
        const updated = updateEffectAmountDoc(clip, effectId, amount);
        return applyProject(updateClipDoc(mustProject(), trackId, clipId, { effects: updated.effects }));
      } catch {
        return mustProject();
      }
    },
    removeEffect(trackId: string, clipId: string, effectId: string): Project {
      const clip = mustClip(trackId, clipId);
      const updated = removeEffectDoc(clip, effectId);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { effects: updated.effects }));
    },
    /** Mission 17 — patch effect opacity/mask/params (journaled as one edit). */
    patchEffect(
      trackId: string,
      clipId: string,
      effectId: string,
      patch: EffectPatch,
    ): Project {
      const clip = mustClip(trackId, clipId);
      const updated = patchEffectDoc(clip, effectId, patch);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { effects: updated.effects }));
    },
    /** Mission 17 — replace the entire effect stack for a clip (journaled as one edit). */
    replaceClipEffects(trackId: string, clipId: string, effects: Effect[]): Project {
      mustClip(trackId, clipId);
      // MISSION 38 — the reorder path previously wrote raw effects[] without
      // validation (corrupt stacks journaled + persisted + rendered). Validate
      // every entry + duplicate ids up front so the op rejects loudly.
      const seen = new Set<string>();
      for (const effect of effects) {
        assertValidEffectEntryDoc(effect);
        if (seen.has(effect.id)) throw new Error(`duplicate effect id: ${effect.id}`);
        seen.add(effect.id);
      }
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, { effects }));
    },

    // ---- Mission 20: clip audio processing (each a single journal entry) ----
    /**
     * Merge a partial AudioFx chain over the clip's chain (nested objects
     * like eq/comp/gate replace wholesale; `undefined` values clear).
     * Validation runs through the clip path, so bad ranges reject loudly.
     */
    patchAudioFx(trackId: string, clipId: string, patch: Partial<AudioFx>): Project {
      const clip = mustClip(trackId, clipId);
      const current = clip.audioFx ?? {};
      const next: AudioFx = { ...current, ...patch };
      for (const key of ["envelope", "eq", "comp", "pitchSt", "gate", "normGainDb"] as const) {
        if (next[key] === undefined) delete next[key];
      }
      return commitProject(
        updateClipDoc(
          mustProject(),
          trackId,
          clipId,
          Object.keys(next).length > 0
            ? { audioFx: next }
            : { audioFx: undefined as unknown as AudioFx },
        ),
      );
    },
    /** Drop the whole audio chain (back to volume × fades). */
    clearAudioFx(trackId: string, clipId: string): Project {
      mustClip(trackId, clipId);
      return commitProject(
        updateClipDoc(mustProject(), trackId, clipId, { audioFx: undefined as unknown as AudioFx }),
      );
    },
    /** Add/replace a gain-envelope point (time may be absolute or relative). */
    upsertGainPoint(trackId: string, clipId: string, time: MediaTicks, gain: number): Project {
      const clip = mustClip(trackId, clipId);
      const rel = Math.min(Math.max(0, Math.round(time - clip.start)), Math.max(0, clip.duration));
      const envelope = upsertGainPointDoc(clip.audioFx?.envelope, rel, gain, clip.duration);
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, {
        audioFx: { ...(clip.audioFx ?? {}), envelope },
      }));
    },
    removeGainPoint(trackId: string, clipId: string, time: MediaTicks): Project {
      const clip = mustClip(trackId, clipId);
      const rel = Math.min(Math.max(0, Math.round(time - clip.start)), Math.max(0, clip.duration));
      const envelope = removeGainPointDoc(clip.audioFx?.envelope, rel);
      const next: AudioFx = { ...(clip.audioFx ?? {}), envelope };
      if (next.envelope?.length === 0) delete next.envelope;
      return commitProject(updateClipDoc(mustProject(), trackId, clipId, {
        audioFx: Object.keys(next).length > 0 ? next : (undefined as unknown as AudioFx),
      }));
    },

    // ---- Phase 3: captions ----
    listCaptions(): CaptionCue[] {
      return getCaptionsDoc(mustProject());
    },
    addCaption(text: string, start: MediaTicks, end: MediaTicks): string {
      const cue = createCueDoc({ start: Math.round(start), end: Math.round(end), text });
      commitProject(addCueDoc(mustProject(), cue));
      return cue.id;
    },
    updateCaption(cueId: string, patch: Partial<Pick<CaptionCue, "start" | "end" | "text">>): Project {
      return commitProject(updateCueDoc(mustProject(), cueId, patch));
    },
    removeCaption(cueId: string): Project {
      return commitProject(removeCueDoc(mustProject(), cueId));
    },
    importCaptions(cues: CaptionCue[]): Project {
      let next = mustProject();
      for (const cue of cues) {
        next = addCueDoc(next, { ...cue });
      }
      return commitProject(next);
    },
    /** Mission 21 — caption burn-in style (journaled; undefined clears). */
    setCaptionStyle(style: import("./text.ts").CaptionStyle | undefined): Project {
      return commitProject(setCaptionStyleDoc(mustProject(), style));
    },
    /** Mission 21 — add a text layer on a video lane (journaled). */
    addTextClip(input: {
      trackId?: string;
      name?: string;
      start?: MediaTicks;
      duration?: MediaTicks;
      text: import("./text.ts").TextStyle;
    }): Project {
      const p = mustProject();
      const trackId = input.trackId ?? p.tracks.main.id;
      const clip = createTextClipDoc({
        trackId,
        name: input.name,
        start: Math.round(input.start ?? Math.round(transport.playhead)),
        duration: Math.round(input.duration ?? 48000),
        text: input.text,
      });
      return commitProject(addClip(mustProject(), clip), clip.id);
    },
    /** Mission 21 — replace/clear a clip's text payload (journaled). */
    setClipText(
      trackId: string,
      clipId: string,
      text: import("./text.ts").TextStyle | undefined,
    ): Project {
      return commitProject(setClipTextDoc(mustProject(), trackId, clipId, text));
    },

    // ---- Phase 3: canvas background ----
    setBackground(background: CanvasBackground): Project {
      const hex = /^#[0-9a-fA-F]{6}$/;
      const colors = background.kind === "color" ? [background.color] : [background.from, background.to];
      if (!colors.every((c) => hex.test(c))) {
        throw new EditorValidationError("INVALID_BACKGROUND", "background colors must be #rrggbb");
      }
      if (background.kind === "gradient" && !Number.isFinite(background.angle)) {
        throw new EditorValidationError("INVALID_BACKGROUND", "gradient angle must be finite");
      }
      return commitProject({ ...mustProject(), background });
    },
    clearBackground(): Project {
      const p = mustProject();
      const next = { ...p };
      delete next.background;
      return commitProject(next);
    },
    /** Mission 35 — change project canvas dimensions (journaled). */
    setProjectDimensions(width: number, height: number): Project {
      if (!Number.isInteger(width) || width < 1 || width > 8192) {
        throw new EditorValidationError("INVALID_DIMENSIONS", "width must be an integer between 1 and 8192");
      }
      if (!Number.isInteger(height) || height < 1 || height > 8192) {
        throw new EditorValidationError("INVALID_DIMENSIONS", "height must be an integer between 1 and 8192");
      }
      const p = mustProject();
      if (p.width === width && p.height === height) return p;
      const next = { ...p, width, height };
      return commitProject(next);
    },
  };
}

export type EditorStore = ReturnType<typeof createEditorStore>;

/** App-wide singleton for Phase 0 (per-tab). */
export const editorStore = createEditorStore(null);
