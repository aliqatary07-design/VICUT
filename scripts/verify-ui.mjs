#!/usr/bin/env node
/**
 * Mission 33 — editor shell invariants (zero-dependency).
 *
 * These are the rules the shell must never break, checked in plain Node so CI
 * can run them before `npm install` (same contract as verify-phase0..3).
 *
 * Run: node scripts/verify-ui.mjs
 */
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const root = process.cwd();
const failures = [];
let checks = 0;

function check(label, fn) {
  checks += 1;
  try {
    fn();
    console.log(`ok - ${label}`);
  } catch (error) {
    failures.push({ label, error });
    console.log(`FAIL - ${label}`);
  }
}

function read(rel) {
  return readFileSync(join(root, rel), "utf8");
}

function walk(dir, out = []) {
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) walk(full, out);
    else out.push(full);
  }
  return out;
}

const editorDir = join(root, "apps/web/src/components/editor");
const editorFiles = walk(editorDir).filter((f) => f.endsWith(".tsx"));
const relOf = (f) => relative(root, f).replace(/\\/g, "/");

/* ------------------------------------------------------------------ */
/* 1. The app shell owns the viewport (no page scroll, no centred page) */
/* ------------------------------------------------------------------ */
check("app shell owns the viewport (100dvh + hidden overflow)", () => {
  const css = read("apps/web/src/styles.css");
  assert.match(css, /\.vicut-app\s*\{[^}]*height:\s*100dvh/);
  assert.match(css, /\.vicut-app\s*\{[^}]*overflow:\s*hidden/);
  // html/body must not scroll: the editor is an application, not a document.
  assert.doesNotMatch(read("apps/web/src/routes/editor.tsx"), /maxWidth:\s*1280/);
});

/* ------------------------------------------------------------------ */
/* 2. Dark theme is reachable (the Mission 24 dead-control bug)       */
/* ------------------------------------------------------------------ */
check("dark theme is actually applied from the preference", () => {
  const prefs = read("apps/web/src/components/editor/usePreferences.ts");
  assert.match(prefs, /applyDocumentTheme\(/);
  const theme = read("apps/web/src/lib/editor/theme.ts");
  assert.match(theme, /classList\.toggle\("dark"/);
  // The stylesheet must have a dark block that is active WITHOUT the class too,
  // so the first paint is dark before hydration.
  const css = read("apps/web/src/styles.css");
  assert.match(css, /:root:not\(\[data-theme='light'\]\)/);
  // And a light opt-out must exist, so the preference is not a one-way door.
  assert.match(css, /\[data-theme='light'\]/);
});

/* ------------------------------------------------------------------ */
/* 3. No emoji / decorative glyphs in chrome icons (Mission 33 F7 fix)  */
/* ------------------------------------------------------------------ */
const GLYPH_RE = /[\u{1F300}-\u{1FAFF}\u{2600}-\u{27BF}\u{FE0F}]/u;

check("chrome components use lucide icons, not emoji glyphs", () => {
  // The chrome files must not contain pictographic emoji. A few semantic glyphs
  // remain in long-lived editing surfaces (timeline markers/diamonds) because
  // they are data marks, not chrome icons.
  // Test the normalized relative path, not the raw OS path: on Windows the
  // raw path uses backslashes, so /\/shell\// would never match (Linux CI bug).
  const chrome = editorFiles.filter((f) =>
    /\/shell\/|\/preview\/|\/design\/|PreviewPanel\.tsx$|InspectorDock\.tsx$|RailPanel\.tsx$/.test(relOf(f)),
  );
  assert.ok(chrome.length > 0, "expected chrome components");
  const offenders = [];
  for (const file of chrome) {
    const src = readFileSync(file, "utf8");
    if (GLYPH_RE.test(src)) offenders.push(relOf(file));
  }
  assert.deepEqual(offenders, [], `emoji found in: ${offenders.join(", ")}`);
});

/* ------------------------------------------------------------------ */
/* 4. No hardcoded light surfaces left in the dock panels              */
/* ------------------------------------------------------------------ */
check("dock panels use tokens instead of pinned light surfaces", () => {
  const offenders = [];
  for (const file of editorFiles) {
    const rel = relOf(file);
    // Scopes paint onto a black canvas by design; skip those literals.
    const src = readFileSync(file, "utf8");
    const suspicious = src.match(/background:\s*"#(fff|ffffff|fafafa|f3f4f6|eef2ff|fffbeb|f5f5f5|f0f0f0)"/gi);
    if (suspicious && !rel.includes("ScopesPanel")) offenders.push(`${rel}: ${suspicious[0]}`);
  }
  assert.deepEqual(offenders, [], `pinned light surfaces: ${offenders.join(" | ")}`);
});

/* ------------------------------------------------------------------ */
/* 5. The timeline hot path keeps its transport isolation              */
/* ------------------------------------------------------------------ */
check("timeline keeps exactly one 60 Hz subscriber per lane", () => {
  const timeline = read("apps/web/src/components/editor/TimelinePanel.tsx");
  assert.match(timeline, /function LanePlayhead\(\)/);
  // The invariant: only <LanePlayhead/> may read the 60 Hz transport slice
  // inside the timeline. The panel header also reads it (for the timecode
  // readout), which is one cheap non-lane subscriber; every lane, clip card,
  // header and marker/caption lane must stay off it.
  const lanePlayhead = timeline.slice(
    timeline.indexOf("function LanePlayhead("),
    timeline.indexOf("/**", timeline.indexOf("function LanePlayhead(")),
  );
  assert.match(lanePlayhead, /useTransportState\(\)/, "LanePlayhead must read the transport slice");
  // Everything from the clip-card definition onwards is the hot path.
  const hotPath = timeline.slice(timeline.indexOf("const ClipCard = memo("));
  const perLaneReads = (hotPath.match(/useTransportState\(\)/g) ?? []).length;
  // Only the TimelinePanel header readout is allowed below ClipCard, and it is
  // the panel's own header (not a lane). Exactly one.
  assert.ok(
    perLaneReads <= 1,
    `lanes/clips must not subscribe to the 60 Hz transport slice (saw ${perLaneReads})`,
  );
  // Explicitly assert the lane body is clean.
  const lane = timeline.slice(timeline.indexOf("function TrackLane("), timeline.indexOf("function MarkerLane("));
  assert.doesNotMatch(lane, /useTransportState\(\)/, "TrackLane must not read the transport slice");
  const clipCard = timeline.slice(
    timeline.indexOf("const ClipCard = memo("),
    timeline.indexOf("function TrackLane("),
  );
  assert.doesNotMatch(clipCard, /useTransportState\(\)/, "ClipCard must not read the transport slice");
});

check("clip card virtualization + memoization are preserved", () => {
  const timeline = read("apps/web/src/components/editor/TimelinePanel.tsx");
  assert.match(timeline, /const ClipCard = memo\(/);
  assert.match(timeline, /visibleLayoutRange/);
  assert.match(timeline, /const MAX_DIAMONDS = 96/);
  assert.match(timeline, /waveformBarCount\(widthPx\)/);
});

check("ruler shows frame-accurate timecode, not bare seconds", () => {
  const timeline = read("apps/web/src/components/editor/TimelinePanel.tsx");
  // Audit: the ruler printed `Ns` while `formatTimecode` existed.
  assert.match(timeline, /formatTimecode\(t, project\.fps\)/);
});

/* ------------------------------------------------------------------ */
/* 6. Transport has a single owner (no silent-math-clock downgrade)     */
/* ------------------------------------------------------------------ */
check("play/pause is dispatched through the monitor, not the store", () => {
  const shell = read("apps/web/src/components/editor/shell/EditorShell.tsx");
  // The shell must not set the playing flag directly (that would bypass audio).
  assert.doesNotMatch(shell, /editorStore\.setPlaying\(/);
  assert.match(shell, /dispatchTransport\(|onTogglePlay/);
  const preview = read("apps/web/src/components/editor/PreviewPanel.tsx");
  assert.match(preview, /registerTransportActions\(/);
  assert.match(read("apps/web/src/lib/editor/transport-controller.ts"), /export function dispatchTransport/);
});

/* ------------------------------------------------------------------ */
/* 7. Dead controls from the audit are now wired                       */
/* ------------------------------------------------------------------ */
check("LaneContextMenu is mounted (audit F2)", () => {
  const timeline = read("apps/web/src/components/editor/TimelinePanel.tsx");
  assert.match(timeline, /<LaneContextMenu>/);
});

check("timeline height is applied (audit F4)", () => {
  const shell = read("apps/web/src/components/editor/shell/EditorShell.tsx");
  assert.match(shell, /style=\{\{ height: ui\.sizes\.timelinePx \}\}/);
  assert.match(shell, /label="Resize timeline panel"/);
});

check("inspector tabs are real surfaces, not placeholders", () => {
  const dock = read("apps/web/src/components/editor/shell/InspectorDock.tsx");
  assert.match(dock, /section="canvas"/);
  assert.match(dock, /section="transitions"/);
  const inspector = read("apps/web/src/components/editor/InspectorPanel.tsx");
  assert.match(inspector, /section = "all"/);
  assert.match(inspector, /InspectorSection/);
});

/* ------------------------------------------------------------------ */
/* 8. Design system adoption                                          */
/* ------------------------------------------------------------------ */
check("shell chrome imports the shared design components", () => {
  for (const file of ["shell/EditorShell.tsx", "shell/Toolbar.tsx", "shell/MenuBar.tsx"]) {
    const src = read(`apps/web/src/components/editor/${file}`);
    assert.match(src, /components\/design\//, `${file} must use the design layer`);
  }
});

check("editor design tokens exist and are used", () => {
  const css = read("apps/web/src/styles.css");
  for (const token of [
    "--vicut-app",
    "--vicut-panel",
    "--vicut-timeline-header",
    "--vicut-playhead",
    "--vicut-selection",
    "--vicut-monitor-letterbox",
    "--vicut-timecode",
  ]) {
    assert.ok(css.includes(`${token}:`), `missing token ${token}`);
  }
  const shell = read("apps/web/src/components/editor/shell/EditorShell.tsx");
  assert.match(shell, /var\(--vicut-/);
});

check("no Playfair display font remains (audit F10)", () => {
  const css = read("apps/web/src/styles.css");
  assert.doesNotMatch(css, /Playfair/);
  const root = read("apps/web/src/routes/__root.tsx");
  assert.doesNotMatch(root, /Playfair/);
});

/* ------------------------------------------------------------------ */
/* 9. Focus management + a11y affordances                             */
/* ------------------------------------------------------------------ */
check("splitters are keyboard operable and announce their value", () => {
  const splitter = read("apps/web/src/components/design/Splitter.tsx");
  assert.match(splitter, /role="separator"/);
  assert.match(splitter, /aria-valuenow=/);
  assert.match(splitter, /aria-valuemin=/);
  assert.match(splitter, /aria-valuemax=/);
  assert.match(splitter, /onKeyDown/);
  assert.match(splitter, /Home/);
  assert.match(splitter, /End/);
});

check("dialogs manage focus and expose modal semantics", () => {
  const frame = read("apps/web/src/components/editor/shell/ModalFrame.tsx");
  assert.match(frame, /role="dialog"/);
  assert.match(frame, /aria-modal="true"/);
  assert.match(frame, /panelRef\.current\?\.focus\(\)/);
  assert.match(frame, /restore\.focus\(\)/);
});

check("collapsed docks keep an expand control reachable", () => {
  for (const file of ["RailCollapsed.tsx", "InspectorCollapsed.tsx"]) {
    const src = read(`apps/web/src/components/editor/shell/${file}`);
    assert.match(src, /onExpand/, `${file} must expose an expand control`);
  }
});

check("skip link target exists in the timeline dock", () => {
  const dock = read("apps/web/src/components/editor/shell/TimelineDock.tsx");
  assert.match(dock, /id="timeline-heading"/);
  assert.match(dock, /SkipLink/);
});

/* ------------------------------------------------------------------ */
console.log("");
if (failures.length > 0) {
  for (const { label, error } of failures) {
    console.error(`--- ${label}`);
    console.error(error instanceof Error ? error.message : String(error));
  }
  console.error(`verify-ui: ${failures.length} of ${checks} checks FAILED`);
  process.exit(1);
}
console.log(`verify-ui: ${checks}/${checks} checks passed`);