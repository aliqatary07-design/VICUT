/**
 * Mission 21 — project-level captions. Pure + zero-dep.
 * Cues live on the absolute timeline (ticks). Overlaps are allowed
 * (karaoke/duets) — only start<end and non-empty text are enforced.
 *
 * Robust SRT/VTT: BOM/CRLF tolerant, NOTE/STYLE/REGION skipped, cue
 * identifiers + cue settings tolerated, `<...>` styling tags stripped to
 * plain text (the internal model is unstyled; burn-in styling comes from
 * `project.captionStyle`). Both formats round-trip through the plain-text
 * subset: `parse(serialize(cues))` preserves start/end/text exactly.
 */
import { generateId } from "./project.ts";
import {
  EditorValidationError,
  TICKS_PER_SECOND,
  type CaptionCue,
  type MediaTicks,
  type Project,
} from "./types.ts";

export function getCaptions(project: Project): CaptionCue[] {
  return [...(project.captions ?? [])].sort((a, b) => a.start - b.start);
}

export function validateCueText(text: string): string {
  const clean = text.replace(/\r/g, "").trim();
  if (!clean) throw new EditorValidationError("INVALID_CAPTION", "caption text must not be empty");
  if (clean.length > 500) throw new EditorValidationError("INVALID_CAPTION", "caption too long (500 max)");
  return clean;
}

export function createCue(input: {
  id?: string;
  start: MediaTicks;
  end: MediaTicks;
  text: string;
}): CaptionCue {
  if (!Number.isInteger(input.start) || input.start < 0) {
    throw new EditorValidationError("INVALID_CAPTION", "cue start must be >= 0");
  }
  if (!Number.isInteger(input.end) || input.end <= input.start) {
    throw new EditorValidationError("INVALID_CAPTION", "cue end must be after start");
  }
  return {
    id: input.id ?? generateId("cue"),
    start: input.start,
    end: input.end,
    text: validateCueText(input.text),
  };
}

export function addCue(project: Project, cue: CaptionCue): Project {
  const clean: CaptionCue = {
    ...cue,
    text: validateCueText(cue.text),
  };
  if (!Number.isInteger(clean.start) || clean.start < 0 || !Number.isInteger(clean.end) || clean.end <= clean.start) {
    throw new EditorValidationError("INVALID_CAPTION", "invalid cue range");
  }
  if (getCaptions(project).some((c) => c.id === clean.id)) {
    throw new EditorValidationError("INVALID_CAPTION", `cue id already exists: ${clean.id}`);
  }
  return { ...project, captions: [...getCaptions(project), clean] };
}

export function updateCue(
  project: Project,
  cueId: string,
  patch: Partial<Pick<CaptionCue, "start" | "end" | "text">>,
): Project {
  const cues = getCaptions(project);
  const cue = cues.find((c) => c.id === cueId);
  if (!cue) throw new EditorValidationError("INVALID_CAPTION", `cue not found: ${cueId}`);
  const next: CaptionCue = { ...cue, ...patch, id: cue.id };
  if (patch.text !== undefined) next.text = validateCueText(patch.text);
  if (!Number.isInteger(next.start) || next.start < 0 || !Number.isInteger(next.end) || next.end <= next.start) {
    throw new EditorValidationError("INVALID_CAPTION", "invalid cue range");
  }
  return { ...project, captions: cues.map((c) => (c.id === cueId ? next : c)) };
}

export function removeCue(project: Project, cueId: string): Project {
  const cues = getCaptions(project);
  if (!cues.some((c) => c.id === cueId)) {
    throw new EditorValidationError("INVALID_CAPTION", `cue not found: ${cueId}`);
  }
  return { ...project, captions: cues.filter((c) => c.id !== cueId) };
}

/** Cues visible at absolute `at` ticks. */
export function cuesAt(captions: CaptionCue[], at: MediaTicks): CaptionCue[] {
  return captions.filter((c) => at >= c.start && at < c.end);
}

// ---- SRT / VTT ---------------------------------------------------------------

/** Strip SRT/VTT markup (`<i>`, `<b>`, `<c.color>`, `<v Speaker>`, `&amp;`) to plain text. */
export function stripCaptionTags(raw: string): string {
  return raw
    .replace(/\r/g, "")
    .split("\n")
    .map((line) => {
      let s = line;
      // Voice tags: `<v Speaker>text</v>` → `text`.
      s = s.replace(/<\s*v\b[^>]*>/gi, "").replace(/<\/\s*v\s*>/gi, "");
      // Timestamp tags `<00:00:01.000>` (karaoke) drop out.
      s = s.replace(/<\s*\d{1,2}:\d{2}(?::\d{2})?[.,]\d{1,3}\s*>/g, "");
      // Any remaining `<...>` styling tag drops out (c, i, b, u, font, lang…).
      s = s.replace(/<[^>\n]*>/g, "");
      // Decode the five entities VTT defines; leave the rest verbatim.
      s = s
        .replace(/&amp;/g, "&")
        .replace(/&lt;/g, "<")
        .replace(/&gt;/g, ">")
        .replace(/&quot;/g, '"')
        .replace(/&#39;|&apos;/g, "'");
      return s.trimEnd();
    })
    .join("\n")
    .trim();
}

function stripBom(s: string): string {
  return s.charCodeAt(0) === 0xfeff ? s.slice(1) : s;
}

/**
 * Parse one timestamp. Accepts:
 * - `HH:MM:SS,mmm` / `HH:MM:SS.mmm` (SRT + VTT, hours any width)
 * - `MM:SS,mmm` / `MM:SS.mmm` (VTT short form)
 * Separators `,` and `.` are both accepted on import (export is canonical
 * per format). Surrounding cue settings after the timestamp are NOT part
 * of the argument — callers split those off first.
 */
export function parseTimestamp(raw: string): MediaTicks {
  const t = raw.trim();
  // Long form first (hours present).
  let m = t.match(/^(\d+):([0-5]?\d):([0-5]?\d)[,.](\d{1,3})$/);
  let h = "0";
  let min: string;
  let sec: string;
  let ms: string;
  if (m) {
    [, h, min, sec, ms] = m;
  } else {
    m = t.match(/^([0-5]?\d):([0-5]?\d)[,.](\d{1,3})$/);
    if (!m) throw new EditorValidationError("INVALID_CAPTION", `bad timestamp: ${raw}`);
    [, min, sec, ms] = m;
  }
  const totalMs =
    Number(h) * 3_600_000 + Number(min) * 60_000 + Number(sec) * 1_000 + Number(ms.padEnd(3, "0"));
  if (!Number.isFinite(totalMs) || totalMs < 0) {
    throw new EditorValidationError("INVALID_CAPTION", `bad timestamp: ${raw}`);
  }
  return Math.round((totalMs / 1000) * TICKS_PER_SECOND);
}

export function formatTimestamp(ticks: MediaTicks, sep: "," | "."): string {
  const ms = Math.round((Math.max(0, ticks) / TICKS_PER_SECOND) * 1000);
  const h = Math.floor(ms / 3_600_000);
  const min = Math.floor((ms % 3_600_000) / 60_000);
  const sec = Math.floor((ms % 60_000) / 1000);
  const rest = ms % 1000;
  const pad = (n: number, w = 2) => String(n).padStart(w, "0");
  return `${pad(h)}:${pad(min)}:${pad(sec)}${sep}${pad(rest, 3)}`;
}

/** Split `start --> end settings…` into its two timestamp tokens. */
function splitTimingLine(line: string): { rawStart: string; rawEnd: string } {
  const idx = line.indexOf("-->");
  if (idx === -1) throw new EditorValidationError("INVALID_CAPTION", `bad timing line: ${line}`);
  const rawStart = line.slice(0, idx).trim().split(/\s+/)[0] ?? "";
  const after = line.slice(idx + 3).trim();
  const rawEnd = after.split(/\s+/)[0] ?? "";
  if (!rawStart || !rawEnd) {
    throw new EditorValidationError("INVALID_CAPTION", `bad timing line: ${line}`);
  }
  return { rawStart, rawEnd };
}

function splitBlocks(text: string): string[] {
  return stripBom(text.replace(/\r/g, ""))
    .split(/\n[ \t]*\n/)
    .map((b) => b.replace(/^[ \t\n]+|[ \t\n]+$/g, ""))
    .filter((b) => b.length > 0);
}

/** Parse .srt content into cues (throws INVALID_CAPTION on garbage). */
export function parseSRT(text: string): CaptionCue[] {
  const blocks = splitBlocks(text);
  const cues: CaptionCue[] = [];
  for (const block of blocks) {
    const lines = block.split("\n").map((l) => l.trimEnd());
    const timeIdx = lines.findIndex((l) => l.includes("-->"));
    if (timeIdx === -1) throw new EditorValidationError("INVALID_CAPTION", "SRT block without timing");
    const { rawStart, rawEnd } = splitTimingLine(lines[timeIdx]);
    const payload = stripCaptionTags(lines.slice(timeIdx + 1).join("\n"));
    if (!payload) throw new EditorValidationError("INVALID_CAPTION", "SRT cue without text");
    cues.push(
      createCue({ start: parseTimestamp(rawStart), end: parseTimestamp(rawEnd), text: payload }),
    );
  }
  if (cues.length === 0) throw new EditorValidationError("INVALID_CAPTION", "no cues found");
  return cues.sort((a, b) => a.start - b.start);
}

/** Parse .vtt content (WEBVTT header + cue blocks). */
export function parseVTT(text: string): CaptionCue[] {
  const withoutBom = stripBom(text.replace(/\r/g, ""));
  const trimmed = withoutBom.trimStart();
  if (!trimmed.startsWith("WEBVTT")) throw new EditorValidationError("INVALID_CAPTION", "missing WEBVTT header");
  // Drop the header line (`WEBVTT`, optionally `WEBVTT - title`, plus any
  // header metadata until the first blank line).
  const firstBreak = withoutBom.search(/\n[ \t]*\n/);
  const body = firstBreak === -1 ? "" : withoutBom.slice(firstBreak).trim();
  if (!body) throw new EditorValidationError("INVALID_CAPTION", "no cues found");
  const cues: CaptionCue[] = [];
  for (const block of splitBlocks(body)) {
    const lines = block.split("\n");
    const head = (lines[0] ?? "").trim();
    // Skip metadata blocks: NOTE / STYLE / REGION (with or without content).
    if (/^(NOTE)([\s]|$)/.test(head) || head === "STYLE" || head === "REGION") continue;
    if (head.startsWith("STYLE") || head.startsWith("REGION")) continue;
    const timeIdx = lines.findIndex((l) => l.includes("-->"));
    if (timeIdx === -1) continue; // Unknown block (e.g. stray STYLE) — skip.
    const { rawStart, rawEnd } = splitTimingLine(lines[timeIdx]);
    const payload = stripCaptionTags(lines.slice(timeIdx + 1).join("\n"));
    if (!payload) continue; // Empty cue — skip (VTT tolerates it).
    cues.push(
      createCue({ start: parseTimestamp(rawStart), end: parseTimestamp(rawEnd), text: payload }),
    );
  }
  if (cues.length === 0) throw new EditorValidationError("INVALID_CAPTION", "no cues found");
  return cues.sort((a, b) => a.start - b.start);
}

export function serializeSRT(captions: CaptionCue[]): string {
  return (
    [...captions]
      .sort((a, b) => a.start - b.start)
      .map(
        (c, i) =>
          `${i + 1}\n${formatTimestamp(c.start, ",")} --> ${formatTimestamp(c.end, ",")}\n${c.text}`,
      )
      .join("\n\n") + "\n"
  );
}

/** Serialize to WebVTT (header + `.` millis, cue identifiers omitted). */
export function serializeVTT(captions: CaptionCue[]): string {
  return (
    "WEBVTT\n\n" +
    [...captions]
      .sort((a, b) => a.start - b.start)
      .map(
        (c) =>
          `${formatTimestamp(c.start, ".")} --> ${formatTimestamp(c.end, ".")}\n${c.text}`,
      )
      .join("\n\n") + "\n"
  );
}
