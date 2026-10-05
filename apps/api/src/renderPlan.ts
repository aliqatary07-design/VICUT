// VICUT API — Render plan generation mirroring vicut-core render_plan.rs

import type {
  Project,
  Clip,
  Track,
  TrackKind,
  FrameRate,
  MediaTime,
  Keyframe,
  Effect,
  CaptionCue,
  Marker,
  ClipTransition,
  Background,
  CaptionStyle,
  ClipTransform,
  ClipTimeMap,
  CompoundContent,
  AdjustmentContent,
  MotionTrack,
  MulticamContent,
  CompoundChild,
} from "./types";
import { TICKS_PER_SECOND, ticksToSeconds } from "./types";

export const RENDER_PLAN_VERSION = 4;

export interface RenderTrackState {
  id: string;
  kind: TrackKind;
  name: string;
  order: number;
  muted: boolean;
  locked: boolean;
  visible: boolean;
  solo: boolean;
}

export interface RenderMulticam {
  activeAngleId: string;
  angleName: string;
  angleCount: number;
}

export interface RenderSegment {
  clipId: string;
  clipName: string;
  trackId: string;
  trackKind: TrackKind;
  trackOrder: number;
  startTicks: MediaTime;
  endTicks: MediaTime;
  durationTicks: MediaTime;
  sourceInTicks: MediaTime;
  sourceOutTicks: MediaTime;
  speed: number;
  volume: number;
  fadeInTicks: MediaTime;
  fadeOutTicks: MediaTime;
  assetId?: string;
  compoundId?: string;
  compoundName?: string;
  multicam?: RenderMulticam;
  keyframes: Record<string, Keyframe[]>;
  effects: Effect[];
  transform?: ClipTransform;
  timeMap?: ClipTimeMap;
  text?: any;
}

export interface RenderAdjustment {
  clipId: string;
  trackId: string;
  trackOrder: number;
  startTicks: MediaTime;
  endTicks: MediaTime;
  effects: Effect[];
  strength: number;
}

export interface RenderPlan {
  version: number;
  projectId: string;
  projectName: string;
  width: number;
  height: number;
  fps: FrameRate;
  durationTicks: MediaTime;
  background?: Background;
  tracks: RenderTrackState[];
  segments: RenderSegment[];
  captions: CaptionCue[];
  captionStyle?: CaptionStyle;
  transitions: ClipTransition[];
  adjustments: RenderAdjustment[];
}

function trackKindToStr(kind: TrackKind): string {
  return kind;
}

function renderTrackOrder(project: Project): Map<string, number> {
  const order = new Map<string, number>();
  order.set(project.tracks.main.id, 0);
  let next = 1;
  for (const track of project.tracks.overlay) {
    if (!order.has(track.id)) {
      order.set(track.id, next++);
    }
  }
  for (const track of project.tracks.audio) {
    if (!order.has(track.id)) {
      order.set(track.id, next++);
    }
  }
  return order;
}

function projectDurationTicks(project: Project): MediaTime {
  let max = trackDuration(project.tracks.main);
  for (const t of project.tracks.overlay) max = Math.max(max, trackDuration(t));
  for (const t of project.tracks.audio) max = Math.max(max, trackDuration(t));
  return max;
}

function trackDuration(track: Track): MediaTime {
  let max = 0;
  for (const c of track.clips) {
    max = Math.max(max, c.start + c.duration);
  }
  return max;
}

function resolveMulticamSource(multicam: MulticamContent): { assetId?: string; sourceIn: MediaTime } | null {
  const angle = multicam.angles.find((a) => a.id === multicam.activeAngleId);
  if (!angle) return null;
  return { assetId: angle.assetId, sourceIn: angle.sourceIn };
}

function expandCompound(start: MediaTime, duration: MediaTime, children: CompoundChild[]): Clip[] {
  // Simplified: just return the children as pseudo-clips
  return children.map((child) => ({
    id: child.id,
    trackId: "", // filled in by caller
    name: child.name,
    start: start + child.start,
    duration: child.duration,
    sourceIn: child.sourceIn,
    speed: child.speed,
    volume: child.volume,
    fadeIn: 0,
    fadeOut: 0,
    assetId: child.assetId,
    keyframes: {},
    effects: [],
    transform: undefined,
    timeMap: undefined,
    text: undefined,
    compound: undefined,
    adjustment: undefined,
    tracking: undefined,
    multicam: undefined,
  }));
}

function adjustmentEffectiveEffects(adjustment: AdjustmentContent): Effect[] {
  return adjustment.effects.map((e) => ({ ...e }));
}

export function buildRenderPlan(project: Project): RenderPlan {
  const order = renderTrackOrder(project);

  // Tracks in paint order
  const tracks: RenderTrackState[] = [];
  const pushTrack = (track: Track) => {
    tracks.push({
      id: track.id,
      kind: track.kind,
      name: track.name,
      order: order.get(track.id) ?? Number.MAX_SAFE_INTEGER,
      muted: track.muted,
      locked: track.locked,
      visible: track.visible,
      solo: track.solo,
    });
  };
  pushTrack(project.tracks.main);
  for (const track of project.tracks.overlay) pushTrack(track);
  for (const track of project.tracks.audio) pushTrack(track);
  tracks.sort((a, b) => a.order - b.order || a.id.localeCompare(b.id));

  const segments: RenderSegment[] = [];
  const adjustments: RenderAdjustment[] = [];

  const allLanes: Track[] = [project.tracks.main, ...project.tracks.overlay, ...project.tracks.audio];

  for (const track of allLanes) {
    const trackOrder = order.get(track.id) ?? Number.MAX_SAFE_INTEGER;
    for (const clip of track.clips) {
      if (clip.adjustment) {
        adjustments.push({
          clipId: clip.id,
          trackId: track.id,
          trackOrder,
          startTicks: clip.start,
          endTicks: clip.start + clip.duration,
          effects: adjustmentEffectiveEffects(clip.adjustment),
          strength: clip.adjustment.strength ?? 1.0,
        });
        continue;
      }
      if (clip.compound) {
        for (const expanded of expandCompound(clip.start, clip.duration, clip.compound.clips)) {
          segments.push(segmentFor(expanded, track.id, track.kind, trackOrder, clip.id, clip.name));
        }
        continue;
      }
      segments.push(segmentFor(clip, track.id, track.kind, trackOrder));
    }
  }

  segments.sort((a, b) => a.startTicks - b.startTicks || a.trackOrder - b.trackOrder || a.clipId.localeCompare(b.clipId));

  const captions = [...project.captions].sort((a, b) =>
    a.start - b.start || a.end - b.end || a.id.localeCompare(b.id)
  );

  const transitions = [...project.transitions].sort((a, b) =>
    a.trackId.localeCompare(b.trackId) || a.at - b.at || a.id.localeCompare(b.id)
  );

  adjustments.sort((a, b) => a.trackOrder - b.trackOrder || a.clipId.localeCompare(b.clipId));

  return {
    version: RENDER_PLAN_VERSION,
    projectId: project.id,
    projectName: project.name,
    width: project.width,
    height: project.height,
    fps: project.fps,
    durationTicks: projectDurationTicks(project),
    background: project.background,
    tracks,
    segments,
    captions,
    captionStyle: project.captionStyle,
    transitions,
    adjustments,
  };
}

function segmentFor(
  clip: Clip,
  trackId: string,
  trackKind: TrackKind,
  trackOrder: number,
  compoundId?: string,
  compoundName?: string
): RenderSegment {
  let assetId = clip.assetId;
  let sourceIn = clip.sourceIn;

  if (clip.multicam) {
    const resolved = resolveMulticamSource(clip.multicam);
    if (resolved) {
      assetId = resolved.assetId;
      sourceIn = resolved.sourceIn;
    }
  }

  const multicam = clip.multicam
    ? (() => {
        const resolved = resolveMulticamSource(clip.multicam!);
        return resolved
          ? {
              activeAngleId: clip.multicam!.activeAngleId,
              angleName: clip.multicam!.angles.find((a) => a.id === clip.multicam!.activeAngleId)?.name ?? "",
              angleCount: clip.multicam!.angles.length,
            }
          : undefined;
      })()
    : undefined;

  const duration = clip.duration;
  return {
    clipId: clip.id,
    clipName: clip.name,
    trackId,
    trackKind,
    trackOrder,
    startTicks: clip.start,
    endTicks: clip.start + duration,
    durationTicks: duration,
    sourceInTicks: sourceIn,
    sourceOutTicks: Math.round(sourceIn + duration * clip.speed),
    speed: clip.speed,
    volume: clip.volume,
    fadeInTicks: clip.fadeIn,
    fadeOutTicks: clip.fadeOut,
    assetId,
    compoundId,
    compoundName,
    multicam,
    keyframes: clip.keyframes,
    effects: clip.effects,
    transform: clip.transform,
    timeMap: clip.timeMap,
    text: clip.text,
  };
}

export function renderPlanToJson(plan: RenderPlan): string {
  return JSON.stringify(renderPlanToValue(plan), null, 2);
}

function renderPlanToValue(plan: RenderPlan): any {
  return {
    version: plan.version,
    projectId: plan.projectId,
    projectName: plan.projectName,
    width: plan.width,
    height: plan.height,
    fps: { numerator: plan.fps.numerator, denominator: plan.fps.denominator },
    durationTicks: plan.durationTicks,
    background: plan.background
      ? plan.background.kind === "color"
        ? { kind: "color", color: plan.background.color }
        : { kind: "gradient", from: plan.background.from, to: plan.background.to, angle: plan.background.angle }
      : undefined,
    tracks: plan.tracks.map((t) => ({
      id: t.id,
      kind: trackKindToStr(t.kind),
      name: t.name,
      order: t.order,
      muted: t.muted,
      locked: t.locked,
      visible: t.visible,
      solo: t.solo,
    })),
    segments: plan.segments.map((s) => ({
      clipId: s.clipId,
      clipName: s.clipName,
      trackId: s.trackId,
      trackKind: trackKindToStr(s.trackKind),
      trackOrder: s.trackOrder,
      startTicks: s.startTicks,
      endTicks: s.endTicks,
      durationTicks: s.durationTicks,
      sourceInTicks: s.sourceInTicks,
      sourceOutTicks: s.sourceOutTicks,
      speed: s.speed,
      volume: s.volume,
      fadeInTicks: s.fadeInTicks,
      fadeOutTicks: s.fadeOutTicks,
      assetId: s.assetId,
      compoundId: s.compoundId,
      compoundName: s.compoundName,
      multicam: s.multicam,
      keyframes: s.keyframes,
      effects: s.effects,
      transform: s.transform,
      timeMap: s.timeMap,
      text: s.text,
    })),
    captions: plan.captions.map((c) => ({
      id: c.id,
      start: c.start,
      end: c.end,
      text: c.text,
    })),
    captionStyle: plan.captionStyle,
    transitions: plan.transitions.map((t) => ({
      id: t.id,
      trackId: t.trackId,
      at: t.at,
      durationTicks: t.duration,
    })),
    adjustments: plan.adjustments.map((a) => ({
      clipId: a.clipId,
      trackId: a.trackId,
      trackOrder: a.trackOrder,
      startTicks: a.startTicks,
      endTicks: a.endTicks,
      effects: a.effects,
      strength: a.strength,
    })),
  };
}

export function hashRenderPlan(plan: RenderPlan): string {
  const canonical = JSON.stringify(renderPlanToValue(plan));
  let hash = 0x811c9dc5;
  for (let i = 0; i < canonical.length; i++) {
    hash ^= canonical.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return `fnv1a_${hash.toString(16).padStart(8, "0")}`;
}

export function renderPlanToEdl(plan: RenderPlan): string {
  const lines: string[] = [
    `# VICUT EDL v${plan.version} — ${plan.projectName} (${plan.projectId})`,
    `# canvas ${plan.width}x${plan.height} @ ${plan.fps.numerator}/${plan.fps.denominator}fps`,
    `# duration ${ticksToSeconds(plan.durationTicks).toFixed(3)}s`,
    plan.background
      ? plan.background.kind === "color"
        ? `# background color ${plan.background.color}`
        : `# background gradient ${plan.background.from}->${plan.background.to} @${plan.background.angle}`
      : "# background default",
    "",
  ];

  for (const track of plan.tracks) {
    const flags = [track.muted ? "muted" : "audible"];
    if (track.kind === "audio") {
      flags.push(track.locked ? "locked" : "unlocked");
    } else {
      flags.push(track.visible ? "visible" : "hidden");
    }
    if (track.solo) flags.push("solo");
    if (track.locked && track.kind !== "audio") flags.push("locked");
    lines.push(`## lane ${track.order} [${trackKindToStr(track.kind)}] ${track.name} (${flags.join(",")})`);
  }
  lines.push("");

  for (let i = 0; i < plan.segments.length; i++) {
    const s = plan.segments[i];
    const keyCount = Object.values(s.keyframes).reduce((sum, arr) => sum + arr.length, 0);
    const parts = [
      `${String(i + 1).padStart(3, "0")} [${trackKindToStr(s.trackKind)}#${s.trackOrder}] ${s.clipName} timeline ${ticksToSeconds(s.startTicks).toFixed(3)}→${ticksToSeconds(s.endTicks).toFixed(3)}s src+${ticksToSeconds(s.sourceInTicks).toFixed(3)}s→+${ticksToSeconds(s.sourceOutTicks).toFixed(3)}s ${s.speed}x vol ${s.volume}`,
    ];
    if (s.fadeInTicks > 0 || s.fadeOutTicks > 0) {
      parts.push(` fades ${s.fadeInTicks}/${s.fadeOutTicks}t`);
    }
    if (s.assetId) parts.push(` asset ${s.assetId}`);
    else parts.push(" (no asset)");
    if (s.compoundId) parts.push(` nest ${s.compoundName ?? s.compoundId}::${s.compoundId}`);
    if (s.multicam) parts.push(` cam ${s.multicam.angleName}[${s.multicam.activeAngleId}] 1/${s.multicam.angleCount}`);
    if (keyCount > 0) parts.push(` ${keyCount} keys`);
    if (s.effects.length > 0) parts.push(` ${s.effects.length} fx`);
    lines.push(parts.join(""));
  }

  if (plan.captions.length > 0) {
    lines.push("");
    lines.push("# captions");
    for (const cue of plan.captions) {
      lines.push(`  ${cue.id} ${ticksToSeconds(cue.start).toFixed(3)}→${ticksToSeconds(cue.end).toFixed(3)}s ${cue.text}`);
    }
  }

  if (plan.adjustments.length > 0) {
    lines.push("");
    lines.push("# adjustments");
    for (const adj of plan.adjustments) {
      lines.push(`  ${adj.clipId} lane ${adj.trackOrder} ${ticksToSeconds(adj.startTicks).toFixed(3)}→${ticksToSeconds(adj.endTicks).toFixed(3)}s ${adj.effects.length} fx strength ${adj.strength}`);
    }
  }

  lines.push("");
  return lines.join("\n");
}