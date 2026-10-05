/**
 * Phase 3 — scripting tab runner. Pure + zero-dep (runs in Node AND browsers).
 *
 * User code runs as a function body with a single `api` parameter and a
 * captured `log`. Mutations go through the store, so everything is journaled
 * and undoable. Infinite-loop protection is best-effort static screening —
 * the panel warns to keep scripts short (worker-hardening is future roadmap work).
 */
import { createTextClip } from "./project.ts";
import { getAllTracks } from "./project.ts";
import { DEFAULT_TEXT_STYLE } from "./text.ts";
import { secondsToTicks } from "./time.ts";
import type { EditorStore } from "./store.ts";
import { TICKS_PER_SECOND, type Clip } from "./types.ts";

export interface ScriptClipInfo {
  id: string;
  trackId: string;
  name: string;
  startSec: number;
  durSec: number;
}

export interface ScriptApi {
  log: (...args: unknown[]) => void;
  projectName: () => string;
  clipCount: () => number;
  listClips: () => ScriptClipInfo[];
  /** Add a clip on the main track; returns its id. */
  addTextClip: (name: string, startSec: number, durSec?: number) => string;
  setClipVolume: (clipId: string, volume: number) => void;
  moveClip: (clipId: string, startSec: number) => void;
  seek: (sec: number) => void;
  addCaption: (text: string, startSec: number, endSec: number) => string;
}

export interface ScriptResult {
  logs: string[];
  returnValue: unknown;
  error?: string;
}

const MAX_CODE_LENGTH = 20_000;

const BANNED_PATTERNS: RegExp[] = [
  /\bwhile\s*\(\s*true\s*\)/,
  /\bfor\s*\(\s*;\s*;\s*\)/,
  /\bFunction\s*\(/,
  /\beval\s*\(/,
  /\bimport\s*\(/,
];

export function screenScript(code: string): void {
  if (code.length > MAX_CODE_LENGTH) {
    throw new Error(`script too long (${code.length} > ${MAX_CODE_LENGTH} chars)`);
  }
  for (const pattern of BANNED_PATTERNS) {
    if (pattern.test(code)) throw new Error("script uses a blocked pattern");
  }
}

function findClip(store: EditorStore, clipId: string): { trackId: string; clip: Clip } {
  const project = store.getState().project;
  if (!project) throw new Error("no project loaded");
  for (const track of getAllTracks(project.tracks)) {
    const clip = track.clips.find((c) => c.id === clipId);
    if (clip) return { trackId: track.id, clip };
  }
  throw new Error(`clip not found: ${clipId}`);
}

export function createScriptApi(store: EditorStore, onLog: (line: string) => void): ScriptApi {
  return {
    log: (...args: unknown[]) => onLog(args.map((a) => String(a)).join(" ")),
    projectName: () => store.getState().project?.name ?? "(none)",
    clipCount: () => {
      const project = store.getState().project;
      if (!project) return 0;
      return getAllTracks(project.tracks).reduce((n, t) => n + t.clips.length, 0);
    },
    listClips: () => {
      const project = store.getState().project;
      if (!project) return [];
      return getAllTracks(project.tracks).flatMap((t) =>
        t.clips.map((c) => ({
          id: c.id,
          trackId: t.id,
          name: c.name,
          startSec: c.start / TICKS_PER_SECOND,
          durSec: c.duration / TICKS_PER_SECOND,
        })),
      );
    },
    addTextClip: (name: string, startSec: number, durSec = 2) => {
      // Mission 21 — first-class text layers: scripts now create styled
      // text clips (default style, text = name) instead of bare cards.
      const project = store.getState().project;
      if (!project) throw new Error("no project loaded");
      const clip = createTextClip({
        trackId: project.tracks.main.id,
        name: String(name),
        start: secondsToTicks(startSec),
        duration: secondsToTicks(durSec),
        text: { ...DEFAULT_TEXT_STYLE, text: String(name) },
      });
      store.addClip(clip as never);
      return clip.id;
    },
    setClipVolume: (clipId: string, volume: number) => {
      const { trackId } = findClip(store, clipId);
      store.updateClipPatch(trackId, clipId, { volume });
    },
    moveClip: (clipId: string, startSec: number) => {
      const { trackId } = findClip(store, clipId);
      store.moveClip(trackId, clipId, secondsToTicks(startSec));
    },
    seek: (sec: number) => {
      store.setPlayhead(secondsToTicks(sec));
    },
    addCaption: (text: string, startSec: number, endSec: number) => {
      // Implemented via the store action to stay journaled.
      return store.addCaption(text, secondsToTicks(startSec), secondsToTicks(endSec));
    },
  };
}

export function runUserScript(code: string, api: ScriptApi): ScriptResult {
  const logs: string[] = [];
  const loggedApi: ScriptApi = { ...api, log: (...args: unknown[]) => {
    logs.push(args.map((a) => String(a)).join(" "));
    api.log(...args);
  } };
  try {
    screenScript(code);
    // eslint-disable-next-line @typescript-eslint/no-implied-eval
    const fn = new Function("api", `"use strict";\n${code}`) as (api: ScriptApi) => unknown;
    const returnValue = fn(loggedApi);
    return { logs, returnValue };
  } catch (error) {
    return { logs, returnValue: undefined, error: error instanceof Error ? error.message : String(error) };
  }
}

export const SCRIPT_EXAMPLES: { name: string; code: string }[] = [
  {
    name: "List clips",
    code: `api.log("project:", api.projectName());\nfor (const c of api.listClips()) {\n  api.log("-", c.name, "@" + c.startSec.toFixed(2) + "s");\n}`,
  },
  {
    name: "Lower all volumes",
    code: `for (const c of api.listClips()) {\n  api.setClipVolume(c.id, 0.5);\n}\napi.log("done");`,
  },
  {
    name: "Storyboard markers",
    code: `for (let i = 0; i < 3; i++) {\n  api.addTextClip("Scene " + (i + 1), i * 5, 4);\n}\napi.seek(0);`,
  },
];
