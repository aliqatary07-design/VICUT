/**
 * Mission 22 — project template system. Pure + zero-dep.
 *
 * A template is a versioned JSON document that wraps a reusable project
 * fragment (tracks/clips carrying text, transforms, effects, transitions,
 * plus captions/markers/background) together with declared parameters and
 * metadata:
 *
 *   { version: 1, template: { meta, params, project: { version, project } } }
 *
 * - The embedded project keeps its own `{ version, project }` envelope, so
 *   old templates migrate forward through `migrateProjectDoc` exactly like
 *   old projects do (templates survive schema migrations).
 * - Parameters (`{{key}}` placeholders in any string field) are declared
 *   with types + defaults. Validation substitutes defaults first, then runs
 *   the full project validator — so "validate before use" reuses the exact
 *   same bar as projects, plus placeholder/param cross-checks.
 * - Instantiation substitutes caller values (defaults fill gaps), validates
 *   the result, remaps every id (tracks/clips/keyframes/effects/cues/
 *   markers/transitions + track references) and returns a fresh `Project`
 *   ready for `store.loadProject`. Asset references (`assetId`) are external
 *   links and are intentionally preserved, never remapped.
 * - Thumbnails are deterministic SVG data URLs rendered from the template
 *   content (no canvas/DOM needed, so they work in Node tests, Workers, and
 *   the browser identically).
 *
 * Explicitly out of scope (Mission 22): plugin marketplace, AI templates,
 * network fetching — templates are local data created/imported as JSON.
 */
import {
  CURRENT_PROJECT_JSON_VERSION,
  addClip,
  addTransition,
  createProject,
  createTextClip,
  getAllTracks,
  getProjectDuration,
  migrateProjectDoc,
  validateProject,
  type ProjectValidationIssue,
} from "./project.ts";
import { addEffect } from "./effects.ts";
import { DEFAULT_TEXT_STYLE } from "./text.ts";
import {
  EditorValidationError,
  generateId,
  type Clip,
  type Project,
} from "./types.ts";

// ---------------------------------------------------------------------------
// Versioning
// ---------------------------------------------------------------------------

/** Current on-disk template schema. Bump when the envelope shape changes. */
export const CURRENT_TEMPLATE_JSON_VERSION = 1;
/** Oldest template envelope we can still read. */
export const MIN_SUPPORTED_TEMPLATE_JSON_VERSION = 1;

export type TemplateParamType = "string" | "number" | "color" | "boolean";

export interface TemplateParamDef {
  /** `[A-Za-z_][A-Za-z0-9_]*`, 1..40 chars. Referenced as `{{key}}`. */
  key: string;
  type: TemplateParamType;
  /** Must match `type` (number params also honor `min`/`max`). */
  default: string | number | boolean;
  /** Optional help text, max 200 chars. */
  description?: string;
  /** Number-only inclusive bounds (both required together when present). */
  min?: number;
  max?: number;
}

export interface TemplateMeta {
  /** Non-empty, max 80 chars. */
  id: string;
  /** Non-empty, max 120 chars. */
  name: string;
  /** Max 500 chars. */
  description?: string;
  /** Project schema version the payload was written at (informational). */
  projectVersion: number;
  /** Deterministic SVG data URL (see `generateTemplateThumbnail`). */
  thumbnail?: string;
}

/** In-memory template: project is always current-shape (post-migration). */
export interface ProjectTemplate {
  meta: TemplateMeta;
  params: TemplateParamDef[];
  project: Project;
}

export interface TemplateJsonEnvelope {
  version: number;
  template: {
    meta: unknown;
    params: unknown;
    project: unknown;
  };
}

// ---------------------------------------------------------------------------
// Placeholders
// ---------------------------------------------------------------------------

const PLACEHOLDER = /\{\{\s*([A-Za-z_][A-Za-z0-9_]*)\s*\}\}/g;
const WHOLE_PLACEHOLDER = /^\{\{\s*([A-Za-z_][A-Za-z0-9_]*)\s*\}\}$/;
const PARAM_KEY = /^[A-Za-z_][A-Za-z0-9_]*$/;
const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

function isRecord(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

/** Every `{{key}}` referenced by string fields in a (possibly raw) doc. */
export function collectTemplatePlaceholders(doc: unknown): string[] {
  const found = new Set<string>();
  const walk = (value: unknown): void => {
    if (typeof value === "string") {
      PLACEHOLDER.lastIndex = 0;
      let m: RegExpExecArray | null;
      while ((m = PLACEHOLDER.exec(value)) !== null) found.add(m[1]);
    } else if (Array.isArray(value)) {
      for (const v of value) walk(v);
    } else if (isRecord(value)) {
      for (const v of Object.values(value)) walk(v);
    }
  };
  walk(doc);
  return [...found].sort();
}

function paramValueToString(value: string | number | boolean): string {
  return typeof value === "string" ? value : String(value);
}

// ---------------------------------------------------------------------------
// Param definitions + values
// ---------------------------------------------------------------------------

function assertValidParamDef(def: TemplateParamDef): void {
  if (!isRecord(def as unknown)) {
    throw new EditorValidationError("INVALID_PARAM", "template param must be an object");
  }
  if (typeof def.key !== "string" || !PARAM_KEY.test(def.key) || def.key.length > 40) {
    throw new EditorValidationError("INVALID_PARAM", `param key must match [A-Za-z_][A-Za-z0-9_]* (1..40 chars), got ${String(def.key)}`);
  }
  if (def.type !== "string" && def.type !== "number" && def.type !== "color" && def.type !== "boolean") {
    throw new EditorValidationError("INVALID_PARAM", `param ${def.key} has unknown type ${String(def.type)}`, { param: def.key });
  }
  if (def.description !== undefined && (typeof def.description !== "string" || def.description.length > 200)) {
    throw new EditorValidationError("INVALID_PARAM", `param ${def.key} description must be ≤ 200 chars`, { param: def.key });
  }
  const hasMin = def.min !== undefined;
  const hasMax = def.max !== undefined;
  if (hasMin !== hasMax) {
    throw new EditorValidationError("INVALID_PARAM", `param ${def.key} needs both min and max (or neither)`, { param: def.key });
  }
  if (hasMin && hasMax) {
    if (def.type !== "number") {
      throw new EditorValidationError("INVALID_PARAM", `param ${def.key} min/max are number-only`, { param: def.key });
    }
    if (!Number.isFinite(def.min) || !Number.isFinite(def.max) || (def.min as number) > (def.max as number)) {
      throw new EditorValidationError("INVALID_PARAM", `param ${def.key} needs finite min ≤ max`, { param: def.key });
    }
  }
  assertValidParamValue(def, def.default, "default");
}

function assertValidParamValue(
  def: TemplateParamDef,
  value: unknown,
  what: string,
): asserts value is string | number | boolean {
  const label = `${what} for param ${def.key}`;
  switch (def.type) {
    case "string":
      if (typeof value !== "string" || value.length > 1000) {
        throw new EditorValidationError("INVALID_PARAM", `${label} must be a string ≤ 1000 chars`, { param: def.key });
      }
      return;
    case "color":
      if (typeof value !== "string" || !HEX_COLOR.test(value)) {
        throw new EditorValidationError("INVALID_PARAM", `${label} must be #rrggbb`, { param: def.key });
      }
      return;
    case "number":
      if (typeof value !== "number" || !Number.isFinite(value)) {
        throw new EditorValidationError("INVALID_PARAM", `${label} must be a finite number`, { param: def.key });
      }
      if (def.min !== undefined && def.max !== undefined && (value < def.min || value > def.max)) {
        throw new EditorValidationError("INVALID_PARAM", `${label} must be ${def.min}..${def.max}`, { param: def.key });
      }
      return;
    case "boolean":
      if (typeof value !== "boolean") {
        throw new EditorValidationError("INVALID_PARAM", `${label} must be a boolean`, { param: def.key });
      }
      return;
  }
}

/** Resolve caller values over defaults (unknown keys and type errors throw). */
export function resolveTemplateParams(
  defs: TemplateParamDef[],
  values?: Record<string, string | number | boolean>,
): Record<string, string | number | boolean> {
  const byKey = new Map(defs.map((d) => [d.key, d]));
  if (values !== undefined) {
    if (!isRecord(values as unknown)) {
      throw new EditorValidationError("INVALID_PARAM", "template param values must be an object");
    }
    for (const key of Object.keys(values)) {
      const def = byKey.get(key);
      if (!def) {
        throw new EditorValidationError("UNKNOWN_PARAM", `unknown template param: ${key}`, { param: key });
      }
      assertValidParamValue(def, (values as Record<string, unknown>)[key], "value");
    }
  }
  const out: Record<string, string | number | boolean> = {};
  for (const def of defs) {
    out[def.key] = values !== undefined && values[def.key] !== undefined ? (values as Record<string, string | number | boolean>)[def.key] : def.default;
  }
  return out;
}

/**
 * Substitute `{{key}}` placeholders throughout a deep-cloned doc.
 * A string that IS a single placeholder takes the value's native type
 * (so number params can drive numeric fields); embedded placeholders
 * interpolate as strings.
 */
function substitutePlaceholders<T>(doc: T, values: Record<string, string | number | boolean>): T {
  const walk = (value: unknown): unknown => {
    if (typeof value === "string") {
      const whole = value.match(WHOLE_PLACEHOLDER);
      if (whole) {
        const v = values[whole[1]];
        return v === undefined ? value : v;
      }
      PLACEHOLDER.lastIndex = 0;
      if (!PLACEHOLDER.test(value)) return value;
      return value.replace(PLACEHOLDER, (_m, key: string) => {
        const v = values[key];
        return v === undefined ? _m : paramValueToString(v);
      });
    }
    if (Array.isArray(value)) return value.map(walk);
    if (isRecord(value)) {
      const out: Record<string, unknown> = {};
      for (const [k, v] of Object.entries(value)) out[k] = walk(v);
      return out;
    }
    return value;
  };
  return walk(doc) as T;
}

// ---------------------------------------------------------------------------
// Validation (before use)
// ---------------------------------------------------------------------------

export type TemplateValidationIssue = ProjectValidationIssue;

function assertValidMeta(meta: TemplateMeta): void {
  if (!isRecord(meta as unknown)) {
    throw new EditorValidationError("INVALID_TEMPLATE", "template meta must be an object");
  }
  if (typeof meta.id !== "string" || !meta.id.trim() || meta.id.trim().length > 80) {
    throw new EditorValidationError("INVALID_TEMPLATE", "template meta.id must be 1..80 chars");
  }
  if (typeof meta.name !== "string" || !meta.name.trim() || meta.name.trim().length > 120) {
    throw new EditorValidationError("INVALID_TEMPLATE", "template meta.name must be 1..120 chars");
  }
  if (meta.description !== undefined && (typeof meta.description !== "string" || meta.description.length > 500)) {
    throw new EditorValidationError("INVALID_TEMPLATE", "template meta.description must be ≤ 500 chars");
  }
  if (!Number.isInteger(meta.projectVersion) || meta.projectVersion < 1) {
    throw new EditorValidationError("INVALID_TEMPLATE", "template meta.projectVersion must be a positive integer");
  }
  if (meta.thumbnail !== undefined) {
    if (typeof meta.thumbnail !== "string" || !meta.thumbnail.startsWith("data:image/svg+xml")) {
      throw new EditorValidationError("INVALID_TEMPLATE", "template thumbnail must be an SVG data URL");
    }
    if (meta.thumbnail.length > 200_000) {
      throw new EditorValidationError("INVALID_TEMPLATE", "template thumbnail too large (200k max)");
    }
  }
}

function assertValidParams(params: TemplateParamDef[]): string[] {
  if (!Array.isArray(params)) {
    throw new EditorValidationError("INVALID_TEMPLATE", "template params must be an array");
  }
  if (params.length > 64) {
    throw new EditorValidationError("INVALID_TEMPLATE", "template params need ≤ 64 entries");
  }
  const seen = new Set<string>();
  for (const def of params) {
    assertValidParamDef(def);
    if (seen.has(def.key)) {
      throw new EditorValidationError("INVALID_TEMPLATE", `duplicate template param: ${def.key}`, { param: def.key });
    }
    seen.add(def.key);
  }
  return [...seen];
}

/**
 * Full template check — returns issues instead of throwing.
 * Order is deterministic: envelope → meta → params → placeholders →
 * substituted project (via the project validator, unchanged).
 */
export function validateTemplate(template: unknown): TemplateValidationIssue[] {
  const issues: TemplateValidationIssue[] = [];
  const push = (code: TemplateValidationIssue["code"], message: string, details?: Record<string, string>): void => {
    issues.push(details ? { code, message, details } : { code, message });
  };
  if (!isRecord(template)) {
    push("INVALID_TEMPLATE", "template must be an object");
    return issues;
  }
  const t = template as unknown as Partial<ProjectTemplate>;
  try {
    assertValidMeta(t.meta as TemplateMeta);
  } catch (error) {
    if (error instanceof EditorValidationError) {
      push(error.code, error.message, error.details);
      return issues;
    }
    push("INVALID_TEMPLATE", error instanceof Error ? error.message : "invalid template meta");
    return issues;
  }
  let keys: string[] = [];
  try {
    keys = assertValidParams((t.params ?? []) as TemplateParamDef[]);
  } catch (error) {
    if (error instanceof EditorValidationError) {
      push(error.code, error.message, error.details);
    } else {
      push("INVALID_TEMPLATE", error instanceof Error ? error.message : "invalid template params");
    }
    return issues;
  }
  if (t.project === undefined || t.project === null || typeof t.project !== "object") {
    push("INVALID_TEMPLATE", "template project must be an object");
    return issues;
  }
  // Placeholders must reference declared params (catches typos pre-render).
  const declared = new Set(keys);
  for (const key of collectTemplatePlaceholders(t.project)) {
    if (!declared.has(key)) {
      push("UNKNOWN_PARAM", `template references undeclared param {{${key}}}`, { param: key });
    }
  }
  // The template is valid iff defaults produce a valid project.
  try {
    const defaults = resolveTemplateParams(t.params as TemplateParamDef[]);
    const substituted = substitutePlaceholders(JSON.parse(JSON.stringify(t.project)) as unknown, defaults);
    for (const issue of validateProject(substituted)) {
      push(issue.code, `template project: ${issue.message}`, issue.details);
    }
  } catch (error) {
    if (error instanceof EditorValidationError) {
      push(error.code, error.message, error.details);
    } else {
      push("INVALID_TEMPLATE", error instanceof Error ? error.message : "invalid template project");
    }
  }
  return issues;
}

/** Throw on the first template issue (deterministic). */
export function assertValidTemplate(template: unknown): asserts template is ProjectTemplate {
  const issues = validateTemplate(template);
  if (issues.length > 0) {
    const first = issues[0];
    throw new EditorValidationError(first.code, first.message, first.details);
  }
}

// ---------------------------------------------------------------------------
// Versioned JSON: export / migrate / import
// ---------------------------------------------------------------------------

/** Detect the template envelope version (bare template docs are version 0). */
export function getTemplateJsonVersion(raw: unknown): number | null {
  if (!isRecord(raw)) return null;
  if (!("template" in raw) && "meta" in raw && "project" in raw) return 0;
  if (typeof raw.version !== "number" || !Number.isInteger(raw.version)) return null;
  if (!("template" in raw)) return null;
  return raw.version as number;
}

/**
 * Create a template from a live project. The project is validated as-is
 * (placeholders allowed — defaults must satisfy the project validator),
 * then stamped with the current schema versions.
 */
export function createTemplate(input: {
  id?: string;
  name: string;
  description?: string;
  params?: TemplateParamDef[];
  project: Project;
  thumbnail?: string;
}): ProjectTemplate {
  const params = input.params ?? [];
  assertValidParams(params);
  const meta: TemplateMeta = {
    id: (input.id ?? generateId("tpl")).trim(),
    name: input.name.trim(),
    ...(input.description !== undefined ? { description: input.description } : {}),
    projectVersion: CURRENT_PROJECT_JSON_VERSION,
    ...(input.thumbnail !== undefined ? { thumbnail: input.thumbnail } : {}),
  };
  assertValidMeta(meta);
  const template: ProjectTemplate = {
    meta,
    params: params.map((p) => ({ ...p })),
    project: JSON.parse(JSON.stringify(input.project)) as Project,
  };
  assertValidTemplate(template);
  return template;
}

/** Serialize a template (project keeps its versioned envelope for migration). */
export function exportTemplateJSON(template: ProjectTemplate): string {
  assertValidTemplate(template);
  return JSON.stringify(
    {
      version: CURRENT_TEMPLATE_JSON_VERSION,
      template: {
        meta: template.meta,
        params: template.params,
        project: { version: CURRENT_PROJECT_JSON_VERSION, project: template.project },
      },
    },
    null,
    2,
  );
}

/**
 * Migrate any supported template envelope to the current in-memory shape.
 * The embedded project migrates through `migrateProjectDoc`, so templates
 * written against older project schemas keep loading after migrations.
 * Throws typed EditorValidationError on garbage — never half-migrated.
 */
export function migrateTemplateDoc(envelope: unknown): ProjectTemplate {
  if (!isRecord(envelope)) {
    throw new EditorValidationError("INVALID_JSON", "template JSON must be an object");
  }
  const version = getTemplateJsonVersion(envelope);
  if (version === null) {
    throw new EditorValidationError("INVALID_JSON", "template JSON must be { version, template } or a bare template");
  }
  if (version > CURRENT_TEMPLATE_JSON_VERSION) {
    throw new EditorValidationError(
      "UNSUPPORTED_VERSION",
      `unsupported template version ${version} (newest supported: ${CURRENT_TEMPLATE_JSON_VERSION})`,
      { version: String(version) },
    );
  }
  if (version !== 0 && version < MIN_SUPPORTED_TEMPLATE_JSON_VERSION) {
    throw new EditorValidationError(
      "UNSUPPORTED_VERSION",
      `unsupported template version ${version} (oldest supported: ${MIN_SUPPORTED_TEMPLATE_JSON_VERSION})`,
      { version: String(version) },
    );
  }
  const rawDoc = version === 0 ? envelope : (envelope as unknown as TemplateJsonEnvelope).template;
  if (!isRecord(rawDoc)) {
    throw new EditorValidationError("INVALID_JSON", "template payload must be an object");
  }
  const doc: Record<string, unknown> = JSON.parse(JSON.stringify(rawDoc)) as Record<string, unknown>;
  if (!isRecord(doc.meta) || doc.params === undefined || doc.project === undefined) {
    throw new EditorValidationError("INVALID_JSON", "template payload must be { meta, params, project }");
  }
  // The embedded project may be a versioned envelope, a bare doc (v0-era
  // templates), or already-migrated — `migrateProjectDoc` handles all three.
  const project = migrateProjectDoc(doc.project);
  const params = Array.isArray(doc.params) ? (doc.params as TemplateParamDef[]) : [];
  const meta = doc.meta as unknown as TemplateMeta;
  if (typeof meta.projectVersion !== "number") {
    (meta as unknown as Record<string, unknown>).projectVersion = CURRENT_PROJECT_JSON_VERSION;
  }
  return { meta, params, project };
}

/** Parse + migrate + validate a template JSON document. */
export function importTemplateJSON(json: string): ProjectTemplate {
  let parsed: unknown;
  try {
    parsed = JSON.parse(json);
  } catch {
    throw new EditorValidationError("INVALID_JSON", "invalid template JSON: parse failed");
  }
  const migrated = migrateTemplateDoc(parsed);
  const issues = validateTemplate(migrated);
  if (issues.length > 0) {
    const first = issues[0];
    throw new EditorValidationError(first.code, `invalid template JSON: ${first.message}`, first.details);
  }
  return migrated;
}

// ---------------------------------------------------------------------------
// Instantiation into a new project
// ---------------------------------------------------------------------------

function idPrefix(id: string): string {
  const m = id.match(/^([A-Za-z]+)_/);
  return m ? m[1] : "id";
}

/**
 * Instantiate a template into a brand-new project: substitute param values
 * (defaults fill gaps), validate the result, remap every id + track
 * reference to fresh ids, and stamp a new identity. Asset links are
 * preserved (they point at the caller's media bin, not template content).
 */
export function instantiateTemplate(
  template: ProjectTemplate,
  values?: Record<string, string | number | boolean>,
  opts?: { name?: string; id?: string },
): Project {
  assertValidTemplate(template);
  const resolved = resolveTemplateParams(template.params, values);
  const substituted = substitutePlaceholders(
    JSON.parse(JSON.stringify(template.project)) as Project,
    resolved,
  );
  const issues = validateProject(substituted);
  if (issues.length > 0) {
    const first = issues[0];
    throw new EditorValidationError(first.code, `template params produce an invalid project: ${first.message}`, first.details);
  }
  // Remap tracks first so clip/transition/ducking references stay glued.
  const trackMap = new Map<string, string>();
  for (const track of getAllTracks(substituted.tracks)) {
    trackMap.set(track.id, generateId("track"));
  }
  const remapIds = (value: unknown): unknown => {
    if (Array.isArray(value)) return value.map(remapIds);
    if (isRecord(value)) {
      const out: Record<string, unknown> = {};
      for (const [k, v] of Object.entries(value)) {
        if (k === "id" && typeof v === "string" && v.trim()) {
          // Track lanes reuse the prebuilt map so clip/transition/ducking
          // references stay glued; every other id is freshly minted.
          out[k] = trackMap.get(v) ?? generateId(idPrefix(v));
        } else if ((k === "trackId" || k === "sourceTrackId") && typeof v === "string") {
          out[k] = trackMap.get(v) ?? v;
        } else {
          out[k] = remapIds(v);
        }
      }
      return out;
    }
    return value;
  };
  const project = remapIds(substituted) as Project;
  project.id = opts?.id ?? generateId("proj");
  project.name = (opts?.name ?? template.meta.name).trim() || template.meta.name;
  project.updatedAt = new Date().toISOString();
  const final = validateProject(project);
  if (final.length > 0) {
    const first = final[0];
    throw new EditorValidationError(first.code, `template instantiation failed: ${first.message}`, first.details);
  }
  return project;
}

// ---------------------------------------------------------------------------
// Thumbnails (deterministic SVG data URLs, DOM-free)
// ---------------------------------------------------------------------------

function escapeXml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&apos;");
}

function templateBackgroundFill(project: Project): { fill: string; gradient?: { from: string; to: string } } {
  const bg = project.background;
  if (bg?.kind === "color") return { fill: bg.color };
  if (bg?.kind === "gradient") return { fill: bg.from, gradient: { from: bg.from, to: bg.to } };
  return { fill: "#111111" };
}

/**
 * Generate a deterministic thumbnail for a template (or any project):
 * canvas backdrop + up to 3 text-layer lines in their own colors + first
 * caption pill + a mini lane strip of clip bars. Pure SVG, no DOM.
 */
export function generateTemplateThumbnail(
  template: Pick<ProjectTemplate, "meta" | "project">,
  opts?: { width?: number; height?: number },
): string {
  const width = Math.max(64, Math.min(1024, Math.round(opts?.width ?? 320)));
  const height = Math.max(36, Math.min(576, Math.round(opts?.height ?? 180)));
  const project = template.project;
  const { fill, gradient } = templateBackgroundFill(project);
  const textClips: Clip[] = [];
  for (const track of getAllTracks(project.tracks)) {
    for (const clip of track.clips) {
      if (clip.text !== undefined) textClips.push(clip);
      if (textClips.length >= 3) break;
    }
    if (textClips.length >= 3) break;
  }
  const lines = textClips.map((c) => ({
    text: (c.text as { text: string }).text.split("\n")[0].slice(0, 28) || c.name.slice(0, 28),
    color: (c.text as { color?: string }).color ?? "#ffffff",
  }));
  const caption = (project.captions ?? [])[0]?.text.split("\n")[0].slice(0, 32);
  const duration = Math.max(1, getProjectDuration(project));
  const lanes = getAllTracks(project.tracks)
    .filter((t) => t.kind !== "audio")
    .slice(0, 3);
  const laneColors = ["#7c3aed", "#2563eb", "#38bdf8"];
  let svg =
    `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">` +
    (gradient
      ? `<defs><linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${escapeXml(gradient.from)}"/><stop offset="1" stop-color="${escapeXml(gradient.to)}"/></linearGradient></defs><rect width="${width}" height="${height}" fill="url(#bg)"/>`
      : `<rect width="${width}" height="${height}" fill="${escapeXml(fill)}"/>`);
  svg += `<text x="12" y="22" font-family="system-ui,sans-serif" font-size="13" font-weight="700" fill="#ffffff" opacity="0.92">${escapeXml(template.meta.name.slice(0, 40))}</text>`;
  lines.forEach((line, i) => {
    const y = 48 + i * 20;
    svg += `<text x="12" y="${y}" font-family="system-ui,sans-serif" font-size="12" font-weight="600" fill="${escapeXml(line.color)}">${escapeXml(line.text)}</text>`;
  });
  if (caption) {
    svg += `<rect x="12" y="${height - 34}" width="${Math.min(width - 24, caption.length * 7 + 20)}" height="20" rx="4" fill="#000000" opacity="0.75"/>` +
      `<text x="22" y="${height - 20}" font-family="system-ui,sans-serif" font-size="11" fill="#ffffff">${escapeXml(caption)}</text>`;
  }
  lanes.forEach((lane, li) => {
    const y = height - 62 - (lanes.length - 1 - li) * 10;
    for (const clip of lane.clips.slice(0, 8)) {
      const x = 12 + (clip.start / duration) * (width - 24);
      const w = Math.max(3, (clip.duration / duration) * (width - 24));
      svg += `<rect x="${x.toFixed(1)}" y="${y}" width="${w.toFixed(1)}" height="6" rx="2" fill="${laneColors[li % laneColors.length]}" opacity="0.85"/>`;
    }
  });
  svg += `</svg>`;
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

// ---------------------------------------------------------------------------
// Built-in templates (local presets — not a marketplace, no AI)
// ---------------------------------------------------------------------------

function buildLowerThirdTemplate(): ProjectTemplate {
  const p = createProject({ name: "Lower Third", width: 1920, height: 1080 });
  const mainId = p.tracks.main.id;
  // Assembled structurally (not via createTextClip/addClip): the `{{accent}}`
  // color placeholder is intentionally not a valid #rrggbb until defaults
  // are substituted — `createTemplate` validates the substituted project.
  const rawClip: Clip = {
    id: generateId("clip"),
    trackId: mainId,
    name: "{{name}}",
    start: 0,
    duration: 360000,
    sourceIn: 0,
    speed: 1,
    volume: 1,
    text: {
      ...DEFAULT_TEXT_STYLE,
      text: "Jane Doe\n{{role}}",
      fontFamily: "Inter",
      fontSizePx: 56,
      fontWeight: 700,
      align: "left",
      color: "{{accent}}",
      position: { x: 0.08, y: 0.78 },
      anchor: { x: 0, y: 0.5 },
      maxWidthFrac: 0.6,
    },
    transform: { x: 0, y: 0, opacity: 1 },
  };
  const clip = addEffect(rawClip, "blur", 0);
  const withClip: Project = {
    ...p,
    tracks: { ...p.tracks, main: { ...p.tracks.main, clips: [clip] } },
  };
  return createTemplate({
    name: "Lower Third",
    description: "Animated name + role strap with accent color.",
    params: [
      { key: "name", type: "string", default: "Jane Doe", description: "Display name" },
      { key: "role", type: "string", default: "Host", description: "Subtitle line" },
      { key: "accent", type: "color", default: "#ffffff", description: "Text color" },
    ],
    project: withClip,
  });
}

function buildTitleCardTemplate(): ProjectTemplate {
  let p = createProject({ name: "Title Card", width: 1920, height: 1080 });
  p = { ...p, background: { kind: "color", color: "#1a1a2e" } };
  const mainId = p.tracks.main.id;
  const first = createTextClip({
    trackId: mainId,
    name: "Title",
    start: 0,
    duration: 120000,
    text: {
      ...DEFAULT_TEXT_STYLE,
      text: "{{title}}",
      fontSizePx: 120,
      fontWeight: 800,
      align: "center",
      color: "#ffffff",
      position: { x: 0.5, y: 0.44 },
    },
    transform: { scale: 1, opacity: 1 },
  });
  const second = createTextClip({
    trackId: mainId,
    name: "Subtitle",
    start: 120000,
    duration: 120000,
    text: {
      ...DEFAULT_TEXT_STYLE,
      text: "{{subtitle}}",
      fontSizePx: 48,
      fontWeight: 500,
      align: "center",
      color: "#c7d2fe",
      position: { x: 0.5, y: 0.6 },
    },
  });
  const withFx = addEffect(first, "brightness", 1);
  p = addClip(p, withFx);
  p = addClip(p, second);
  p = addTransition(p, {
    trackId: mainId,
    at: 120000,
    durationTicks: 24000,
    type: "cross-dissolve",
  });
  return createTemplate({
    name: "Title Card",
    description: "Two-beat title with a cross-dissolve.",
    params: [
      { key: "title", type: "string", default: "Episode One", description: "Main title" },
      { key: "subtitle", type: "string", default: "A new beginning", description: "Subtitle" },
    ],
    project: p,
  });
}

/** Local presets shipped with the editor (no marketplace, no network). */
export const BUILTIN_TEMPLATES: ProjectTemplate[] = [buildLowerThirdTemplate(), buildTitleCardTemplate()];

export function getBuiltinTemplate(id: string): ProjectTemplate | undefined {
  const found = BUILTIN_TEMPLATES.find((t) => t.meta.id === id);
  if (!found) return undefined;
  return JSON.parse(JSON.stringify(found)) as ProjectTemplate;
}
