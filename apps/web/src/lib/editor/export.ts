/**
 * Mission 14 — complete, deterministic render plan.
 *
 * Pure + zero-dep. `buildRenderPlan` snapshots everything a renderer needs
 * into plain JSON-safe data so rendering never touches React, the store, or
 * the DOM:
 *   - canvas (width/height/fps/duration) + background
 *   - per-track state (mute/lock/visibility/solo + deterministic paint order)
 *   - per-clip timing (timeline window), source window, speed, volume, fades
 *   - asset identity (`assetId` — resolution by id only, never by name)
 *   - keyframes (animation input) + effects (filter stack)
 *   - captions (absolute-timeline cues)
 *
 * Determinism: tracks are stored in paint order with an explicit `order`
 * field, segments are sorted by (startTicks, trackOrder, clipId), keyframes
 * are sorted copies, and captions are sorted copies. The same project always
 * yields a byte-identical plan (see `hashRenderPlan`).
 *
 * Preview parity: the plan carries the raw inputs (track flags, keyframes,
 * effects) — not pre-evaluated values — so `renderer.ts` applies the exact
 * same mute/solo/visibility rule (`getActiveClipsOnTracks` semantics) and
 * the exact same keyframe/filter/source-time math as `compositor.ts`.
 * Pre-filtering here would risk a second, drifting interpretation.
 */
import { getAllTracks, getProjectDuration } from "./project.ts";
import { adjustmentEffectiveEffects } from "./adjustment.ts";
import { expandCompoundClip } from "./compound.ts";
import { resolveMulticamSource } from "./multicam.ts";
import { getCaptions } from "./captions.ts";
import type {
  AudioFx,
  CanvasBackground,
  CaptionCue,
  Clip,
  ClipTimeMap,
  ClipTransform,
  ClipTransition,
  Effect,
  Keyframe,
  MediaTicks,
  Project,
  RemapKey,
  SpeedKey,
  TrackDucking,
  TrackKind,
} from "./types.ts";
import { ticksToSeconds } from "./time.ts";

/** Per-lane state snapshot (bottom → top paint order for video lanes). */
export interface RenderTrackState {
  id: string;
  kind: TrackKind;
  name: string;
  /** 0 = bottom (main); overlays follow in array order; audio lanes last. */
  order: number;
  muted: boolean;
  locked: boolean;
  visible: boolean;
  solo: boolean;
  /** Mission 20 — sidechain ducking declared on the lane (absent = none). */
  ducking?: TrackDucking;
}

/** One clip occurrence on the timeline — the unit the renderer schedules. */
export interface RenderSegment {
  clipId: string;
  clipName: string;
  trackId: string;
  trackKind: TrackKind;
  /** Paint order of the host lane (matches `RenderTrackState.order`). */
  trackOrder: number;
  /** Timeline position. */
  startTicks: MediaTicks;
  endTicks: MediaTicks;
  durationTicks: MediaTicks;
  /** Source-media window: in-point plus derived out-point. */
  sourceInTicks: MediaTicks;
  sourceOutTicks: MediaTicks;
  speed: number;
  volume: number;
  fadeInTicks: MediaTicks;
  fadeOutTicks: MediaTicks;
  /** Source asset identity (absent = hand-made clip, rendered as a card). */
  assetId?: string;
  /**
   * Mission 25 — compound provenance (absent = top-level clip). Flattened
   * children render as ordinary segments; the id/name trace the container.
   */
  compoundId?: string;
  compoundName?: string;
  /**
   * Mission 25 — multicam provenance (absent = single source). The segment
   * already resolves to the active angle's media; these fields record which
   * angle was cut and how many the clip holds.
   */
  multicam?: { activeAngleId: string; angleName: string; angleCount: number };
  /**
   * Mission 25 — proxy provenance (absent = no proxy link on the asset).
   * Export ALWAYS decodes `assetId` (full resolution); preview may decode
   * the proxy when `proxyActive`. Carried so hashes/EDL expose the workflow.
   */
  proxyAssetId?: string;
  proxyStatus?: "pending" | "ready" | "failed";
  proxyActive?: boolean;
  /** Animation input, sorted by (time, id); `{}` when the clip has none. */
  keyframes: Partial<Record<string, Keyframe[]>>;
  /** Filter stack in application order (`[]` when none). */
  effects: Effect[];
  /** Mission 16 — static transform base (absent = identity). */
  transform?: ClipTransform;
  /** Mission 16 — time mapping (absent = linear playback at `speed`). */
  timeMap?: ClipTimeMap;
  /** Mission 20 — clip audio processing (absent = dry). */
  audioFx?: AudioFx;
  /**
   * Mission 21 — text layer payload (absent = non-text clip). Carried raw
   * (deep-cloned) so the renderer paints the same style the preview uses.
   */
  text?: import("./text.ts").TextStyle;
}

/** Mission 25 — one adjustment layer occurrence (grade, not picture). */
export interface RenderAdjustment {
  clipId: string;
  trackId: string;
  trackOrder: number;
  startTicks: MediaTicks;
  endTicks: MediaTicks;
  /** Effective stack (payload strength already applied), in order. */
  effects: Effect[];
  strength: number;
}

export interface RenderPlan {
  version: 4;
  projectId: string;
  projectName: string;
  width: number;
  height: number;
  fps: { numerator: number; denominator: number };
  durationTicks: MediaTicks;
  /** Canvas backdrop (`null` = dark default, same as preview). */
  background: CanvasBackground | null;
  /** Lane snapshots in paint order (video bottom → top, then audio). */
  tracks: RenderTrackState[];
  /** Clip occurrences, sorted by (startTicks, trackOrder, clipId). */
  segments: RenderSegment[];
  /** Subtitles on the absolute timeline, sorted by (start, end, id). */
  captions: CaptionCue[];
  /**
   * Mission 21 — caption burn-in style (`null` = default style, same as
   * preview). Absent in v3 plans from older writers reads as default.
   */
  captionStyle?: import("./text.ts").CaptionStyle | null;
  /**
   * Mission 18 — track-local transitions, sorted by (trackId, at, id).
   * Empty/absent = hard cuts. The renderer applies the exact same window +
   * mix math as the compositor (`transitions.ts`), so preview and export
   * agree frame-for-frame.
   */
  transitions: ClipTransition[];
  /**
   * Mission 25 — adjustment layers, sorted by (trackOrder, clipId). Grades,
   * not picture: the renderer/compositor apply them to every video layer
   * strictly below. Empty = no grades.
   */
  adjustments: RenderAdjustment[];
}

function sortedKeyframes(clip: Clip): Partial<Record<string, Keyframe[]>> {
  const src = clip.keyframes as unknown as Record<string, Keyframe[]> | undefined;
  if (!src || typeof src !== "object") return {};
  const out: Record<string, Keyframe[]> = {};
  for (const prop of Object.keys(src).sort()) {
    const keys = src[prop];
    if (!Array.isArray(keys)) continue;
    out[prop] = [...keys]
      .map((k) => ({ ...k }))
      .sort((a, b) => a.time - b.time || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  }
  return out;
}

/** Deterministic paint order: main (0), overlays in array order, then audio. */
export function renderTrackOrder(project: Project): Map<string, number> {
  const order = new Map<string, number>();
  let n = 0;
  order.set(project.tracks.main.id, n++);
  for (const track of project.tracks.overlay) {
    if (!order.has(track.id)) order.set(track.id, n++);
  }
  for (const track of project.tracks.audio) {
    if (!order.has(track.id)) order.set(track.id, n++);
  }
  // Any lane `getAllTracks` knows but the groups above missed (defensive:
  // future kinds) appends in encounter order so nothing is ever unordered.
  for (const track of getAllTracks(project.tracks)) {
    if (!order.has(track.id)) order.set(track.id, n++);
  }
  return order;
}

export interface BuildRenderPlanOptions {
  /**
   * Mission 25 — session bin for proxy provenance. When provided, segments
   * whose asset carries a proxy link gain `proxyAssetId`/`proxyStatus`/
   * `proxyActive` (deterministic on these inputs; omitted without a bin so
   * legacy single-arg callers see byte-identical plans to before).
   */
  assets?: Array<Pick<import("./media.ts").MediaAsset, "id" | "proxy">>;
}

export function buildRenderPlan(project: Project, opts?: BuildRenderPlanOptions): RenderPlan {
  const order = renderTrackOrder(project);
  const proxyById =
    opts?.assets !== undefined
      ? new Map(opts.assets.map((a) => [a.id, a] as const))
      : null;
  const tracks: RenderTrackState[] = getAllTracks(project.tracks).map((track) => ({
    id: track.id,
    kind: track.kind,
    name: track.name,
    order: order.get(track.id) ?? 0,
    muted: track.muted === true,
    locked: track.locked === true,
    visible: track.visible !== false,
    solo: track.solo === true,
    ...(track.ducking !== undefined
      ? { ducking: JSON.parse(JSON.stringify(track.ducking)) as TrackDucking }
      : {}),
  }));
  tracks.sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));

  const segments: RenderSegment[] = [];
  const adjustments: RenderAdjustment[] = [];
  for (const track of getAllTracks(project.tracks)) {
    const trackOrder = order.get(track.id) ?? 0;
    // Mission 25 — compound containers expand to absolute pseudo-clips so
    // every downstream consumer (segments, EDL, hash) sees one code path.
    // Adjustment layers are NOT picture: they collect into plan.adjustments.
    const effective: Clip[] = [];
    for (const clip of track.clips) {
      if (clip.adjustment !== undefined) {
        adjustments.push({
          clipId: clip.id,
          trackId: track.id,
          trackOrder,
          startTicks: clip.start,
          endTicks: clip.start + clip.duration,
          effects: adjustmentEffectiveEffects(clip.adjustment).map((e) => ({
            ...e,
            ...(e.params !== undefined ? { params: { ...e.params } } : {}),
            ...(e.mask !== undefined ? { mask: { ...e.mask } } : {}),
          })),
          strength: clip.adjustment.strength ?? 1,
        });
        continue;
      }
      if (clip.compound !== undefined) {
        for (const child of expandCompoundClip(clip, track.id)) effective.push(child);
      } else {
        effective.push(clip);
      }
    }
    for (const clip of effective) {
      const durationTicks = clip.duration;
      // Mission 25 — multicam resolves to the active angle's media here, so
      // segments, hashes, and the EDL all see the cut angle (the parent
      // carries no assetId of its own by validation).
      const mcSource = clip.multicam !== undefined ? resolveMulticamSource(clip) : null;
      const resolvedAssetId = mcSource ? mcSource.assetId : clip.assetId;
      const resolvedSourceIn = mcSource ? mcSource.sourceIn : clip.sourceIn;
      segments.push({
        clipId: clip.id,
        clipName: clip.name,
        trackId: track.id,
        trackKind: track.kind,
        trackOrder,
        startTicks: clip.start,
        endTicks: clip.start + clip.duration,
        durationTicks,
        sourceInTicks: resolvedSourceIn,
        sourceOutTicks: Math.round(resolvedSourceIn + durationTicks * clip.speed),
        speed: clip.speed,
        volume: clip.volume,
        fadeInTicks: clip.fadeInTicks ?? 0,
        fadeOutTicks: clip.fadeOutTicks ?? 0,
        ...(resolvedAssetId !== undefined ? { assetId: resolvedAssetId } : {}),
        ...proxySegmentFields(resolvedAssetId, proxyById),
        ...compoundSegmentFields(clip),
        ...(mcSource
          ? {
              multicam: {
                activeAngleId: mcSource.angleId,
                angleName: mcSource.angleName,
                angleCount: clip.multicam?.angles.length ?? 0,
              },
            }
          : {}),
        keyframes: sortedKeyframes(clip),
        effects: (clip.effects ?? []).map((e) => ({
          ...e,
          ...(e.params !== undefined ? { params: { ...e.params } } : {}),
          ...(e.mask !== undefined ? { mask: { ...e.mask } } : {}),
        })),
        ...(clip.transform !== undefined
          ? { transform: structuredCloneCompat(clip.transform) }
          : {}),
        ...(clip.timeMap !== undefined
          ? { timeMap: sortedTimeMap(clip.timeMap) }
          : {}),
        ...(clip.audioFx !== undefined
          ? { audioFx: JSON.parse(JSON.stringify(clip.audioFx)) as AudioFx }
          : {}),
        // Mission 21 — text payload rides the plan so export burn-in uses
        // the exact style the preview resolves (deep clone for determinism).
        ...(clip.text !== undefined
          ? { text: JSON.parse(JSON.stringify(clip.text)) as RenderSegment["text"] }
          : {}),
      });
    }
  }
  segments.sort(
    (a, b) =>
      a.startTicks - b.startTicks ||
      a.trackOrder - b.trackOrder ||
      (a.clipId < b.clipId ? -1 : a.clipId > b.clipId ? 1 : 0),
  );

  const captions = getCaptions(project).map((c) => ({ ...c }));
  captions.sort((a, b) => a.start - b.start || a.end - b.end || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));

  const transitions: ClipTransition[] = [...(project.transitions ?? [])]
    .map((t) => ({
      ...t,
      ...(t.direction !== undefined ? { direction: t.direction } : {}),
    }))
    .sort((a, b) =>
      a.trackId !== b.trackId
        ? a.trackId < b.trackId
          ? -1
          : 1
        : a.at - b.at || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0),
    );

  adjustments.sort((a, b) => a.trackOrder - b.trackOrder || (a.clipId < b.clipId ? -1 : a.clipId > b.clipId ? 1 : 0));

  return {
    version: 4,
    projectId: project.id,
    projectName: project.name,
    width: project.width,
    height: project.height,
    fps: { numerator: project.fps.numerator, denominator: project.fps.denominator },
    durationTicks: getProjectDuration(project),
    background: project.background ? structuredCloneCompat(project.background) : null,
    tracks,
    segments,
    captions,
    // Mission 21 — null = default style (same as preview); preserved for
    // backward compat with v3 plans that predate caption styling.
    captionStyle: project.captionStyle
      ? (JSON.parse(JSON.stringify(project.captionStyle)) as RenderPlan["captionStyle"])
      : null,
    transitions,
    adjustments,
  };
}

/**
 * Mission 25 — proxy provenance for one segment (absent link/bin = no
 * fields, so legacy plans are byte-identical). Only emitted when the asset
 * carries a proxy link; `proxyActive` mirrors the preview resolution rule
 * (ready + useProxy + proxy present in this bin).
 */
function proxySegmentFields(
  assetId: string | undefined,
  proxyById: Map<string, Pick<import("./media.ts").MediaAsset, "id" | "proxy">> | null,
): Partial<Pick<RenderSegment, "proxyAssetId" | "proxyStatus" | "proxyActive">> {
  if (assetId === undefined || proxyById === null) return {};
  const asset = proxyById.get(assetId);
  const link = asset?.proxy;
  if (!link) return {};
  const present = proxyById.has(link.proxyAssetId);
  return {
    proxyAssetId: link.proxyAssetId,
    proxyStatus: link.status,
    proxyActive: link.useProxy === true && link.status === "ready" && present,
  };
}

/** Mission 25 — compound provenance (top-level clips carry no fields). */
function compoundSegmentFields(clip: Clip): Partial<Pick<RenderSegment, "compoundId" | "compoundName">> {
  const pseudo = clip as Clip & { compoundId?: unknown; compoundName?: unknown };
  if (typeof pseudo.compoundId === "string" && typeof pseudo.compoundName === "string") {
    return { compoundId: pseudo.compoundId, compoundName: pseudo.compoundName };
  }
  return {};
}

function structuredCloneCompat<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

/** Deterministic copy of a clip time map (key arrays sorted by time, then id). */
function sortedTimeMap(timeMap: ClipTimeMap): ClipTimeMap {
  const out: ClipTimeMap = {};
  if (timeMap.reverse === true) out.reverse = true;
  if (timeMap.freeze === true) out.freeze = true;
  if (timeMap.freezeOffset !== undefined) out.freezeOffset = timeMap.freezeOffset;
  if (timeMap.speedKeys !== undefined) {
    out.speedKeys = [...timeMap.speedKeys]
      .map((k: SpeedKey) => ({ ...k }))
      .sort((a, b) => a.time - b.time || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  }
  if (timeMap.remapKeys !== undefined) {
    out.remapKeys = [...timeMap.remapKeys]
      .map((k: RemapKey) => ({ ...k }))
      .sort((a, b) => a.time - b.time || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  }
  return out;
}

/**
 * Stable, canonical JSON for hashing/comparison. Keys are sorted
 * recursively so serialization order can never drift between runs.
 */
export function canonicalRenderPlanJson(plan: RenderPlan): string {
  return JSON.stringify(canonicalize(plan));
}

function canonicalize(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(canonicalize);
  if (value && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const key of Object.keys(value as Record<string, unknown>).sort()) {
      out[key] = canonicalize((value as Record<string, unknown>)[key]);
    }
    return out;
  }
  return value;
}

/** FNV-1a hash (hex) of the canonical plan JSON — cheap change detection. */
export function hashRenderPlan(plan: RenderPlan): string {
  const json = canonicalRenderPlanJson(plan);
  let hash = 0x811c9dc5;
  for (let i = 0; i < json.length; i++) {
    hash ^= json.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return `fnv1a_${(hash >>> 0).toString(16).padStart(8, "0")}`;
}

/** Human-readable edit decision list, useful for debugging + handoff. */
export function renderPlanToEDL(plan: RenderPlan): string {
  const lines = [
    `# VICUT EDL v${plan.version} — ${plan.projectName} (${plan.projectId})`,
    `# canvas ${plan.width}x${plan.height} @ ${plan.fps.numerator}/${plan.fps.denominator}fps`,
    `# duration ${ticksToSeconds(plan.durationTicks).toFixed(3)}s`,
    plan.background
      ? `# background ${plan.background.kind}`
      : `# background default`,
    "",
  ];
  for (const track of plan.tracks) {
    const flags = [
      track.muted ? "muted" : "audible",
      track.kind === "audio" ? (track.locked ? "locked" : "unlocked") : track.visible ? "visible" : "hidden",
      track.solo ? "solo" : "",
      track.locked && track.kind !== "audio" ? "locked" : "",
    ]
      .filter(Boolean)
      .join(",");
    lines.push(`## lane ${track.order} [${track.kind}] ${track.name} (${flags})`);
    if (track.ducking) {
      lines.push(
        `.. ducks under ${track.ducking.sourceTrackId} −${track.ducking.depthDb}dB ` +
          `atk ${track.ducking.attackTicks}t rel ${track.ducking.releaseTicks}t`,
      );
    }
  }
  lines.push("");
  plan.segments.forEach((s, i) => {
    const keyCount = Object.values(s.keyframes).reduce((n, keys) => n + (keys?.length ?? 0), 0);
    const parts = [
      `${String(i + 1).padStart(3, "0")} [${s.trackKind}#${s.trackOrder}] ${s.clipName} `,
      `timeline ${ticksToSeconds(s.startTicks).toFixed(3)}→${ticksToSeconds(s.endTicks).toFixed(3)}s `,
      `src+${ticksToSeconds(s.sourceInTicks).toFixed(3)}s→+${ticksToSeconds(s.sourceOutTicks).toFixed(3)}s `,
      `${s.speed}x vol ${s.volume}`,
    ];
    if (s.fadeInTicks > 0 || s.fadeOutTicks > 0) {
      parts.push(` fades ${s.fadeInTicks}/${s.fadeOutTicks}t`);
    }
    parts.push(s.assetId ? ` asset ${s.assetId}` : ` (no asset)`);
    if (s.compoundId) {
      parts.push(` nest ${s.compoundName ?? s.compoundId}::${s.compoundId}`);
    }
    if (s.multicam) {
      parts.push(` cam ${s.multicam.angleName}[${s.multicam.activeAngleId}] 1/${s.multicam.angleCount}`);
    }
    if (s.proxyAssetId) {
      parts.push(` proxy ${s.proxyAssetId}(${s.proxyStatus ?? "?"})${s.proxyActive ? "[active]" : "[standby]"}`);
    }
    if (keyCount > 0) parts.push(` keys ${keyCount}`);
    if (s.effects.length > 0) parts.push(` fx ${s.effects.map((e) => e.type).join("+")}`);
    if (s.transform?.blend && s.transform.blend !== "normal") {
      parts.push(` blend ${s.transform.blend}`);
    }
    if (s.transform) {
      const static_ = Object.entries(s.transform)
        .filter(([, v]) => v !== undefined)
        .map(([k, v]) => `${k}=${typeof v === "number" ? Number(v.toFixed(3)) : v}`)
        .join(",");
      if (static_) parts.push(` static ${static_}`);
    }
    if (s.timeMap) {
      const flags = [
        s.timeMap.freeze ? "freeze" : "",
        s.timeMap.reverse ? "reverse" : "",
        s.timeMap.speedKeys?.length ? `ramp${s.timeMap.speedKeys.length}` : "",
        s.timeMap.remapKeys?.length ? `remap${s.timeMap.remapKeys.length}` : "",
      ]
        .filter(Boolean)
        .join("+");
      if (flags) parts.push(` time ${flags}`);
    }
    if (s.audioFx) {
      const bits: string[] = [];
      if (s.audioFx.envelope?.length) bits.push(`env${s.audioFx.envelope.length}`);
      if (s.audioFx.eq && (s.audioFx.eq.lowDb !== 0 || s.audioFx.eq.midDb !== 0 || s.audioFx.eq.highDb !== 0)) {
        bits.push(`eq${s.audioFx.eq.lowDb}/${s.audioFx.eq.midDb}/${s.audioFx.eq.highDb}dB`);
      }
      if (s.audioFx.comp) bits.push("comp");
      if (s.audioFx.pitchSt) bits.push(`pitch${s.audioFx.pitchSt}st`);
      if (s.audioFx.gate) bits.push("gate");
      if (s.audioFx.normGainDb) bits.push(`norm${s.audioFx.normGainDb}dB`);
      if (bits.length > 0) parts.push(` afx ${bits.join("+")}`);
    }
    if (s.text) {
      parts.push(` text "${s.text.text.slice(0, 32).replace(/\n/g, " / ")}" ${s.text.fontFamily} ${s.text.fontSizePx}px ${s.text.fontWeight} ${s.text.align} ${s.text.color}`);
    }
    lines.push(parts.join(""));
  });
  if (plan.segments.length === 0) lines.push("(empty timeline)");
  if ((plan.adjustments ?? []).length > 0) {
    lines.push("", "# adjustments (grade layers below; not picture)");
    for (const a of plan.adjustments) {
      lines.push(
        `ADJ ${a.clipId} lane ${a.trackId}#${a.trackOrder} ${ticksToSeconds(a.startTicks).toFixed(3)}→${ticksToSeconds(a.endTicks).toFixed(3)}s fx ${a.effects.map((e) => e.type).join("+")} str ${a.strength}`,
      );
    }
  }
  if ((plan.transitions ?? []).length > 0) {
    lines.push("", "# transitions");
    for (const t of plan.transitions) {
      const dir = t.direction ? ` ${t.direction}` : "";
      lines.push(
        `TR ${t.type}${dir} @${ticksToSeconds(t.at).toFixed(3)}s dur ${ticksToSeconds(t.durationTicks).toFixed(3)}s lane ${t.trackId}`,
      );
    }
  }
  if (plan.captions.length > 0) {
    const cs = plan.captionStyle as import("./text.ts").CaptionStyle | null | undefined;
    lines.push("", "# captions");
    if (cs) {
      lines.push(`# caption-style ${cs.fontFamily} ${cs.fontSizePx}px ${cs.fontWeight} ${cs.align} ${cs.color} on ${cs.backgroundColor}@${cs.backgroundOpacity} ${cs.placement}`);
    }
    plan.captions.forEach((c, i) => {
      lines.push(
        `CC${String(i + 1).padStart(2, "0")} ${ticksToSeconds(c.start).toFixed(3)}→${ticksToSeconds(c.end).toFixed(3)}s ${c.text.split("\n")[0]}`,
      );
    });
  }
  return `${lines.join("\n")}\n`;
}
