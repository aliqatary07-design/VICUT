import { readFileSync, writeFileSync } from "node:fs";

/**
 * One-shot codemod: replace the shared hardcoded light-surface styles in the
 * editor panels with the Mission 33 design tokens. Run once; kept in the repo so
 * the change is auditable and reviewable rather than a pile of manual edits.
 */

const files = [
  "apps/web/src/components/editor/EffectEditor.tsx",
  "apps/web/src/components/editor/KeyframeEditor.tsx",
  "apps/web/src/components/editor/CaptionsPanel.tsx",
  "apps/web/src/components/editor/BrowserPanel.tsx",
  "apps/web/src/components/editor/ScriptPanel.tsx",
  "apps/web/src/components/editor/ScopesPanel.tsx",
  "apps/web/src/components/editor/InspectorPanel.tsx",
  "apps/web/src/components/editor/ExportMp4Panel.tsx",
];

const replacements = [
  // Section dividers inside panels
  [
    'style={{ borderTop: "1px solid #eee", paddingTop: 8, display: "grid", gap: 8 }}',
    'className="grid gap-2 border-t border-[var(--vicut-chrome-line)] pt-2"',
  ],
  [
    'style={{ borderTop: "1px solid #eee", paddingTop: 8 }}',
    'className="border-t border-[var(--vicut-chrome-line)] pt-2"',
  ],
  [
    'style={{ marginTop: 8, borderTop: "1px solid #eee", paddingTop: 8 }}',
    'className="mt-2 border-t border-[var(--vicut-chrome-line)] pt-2"',
  ],
  // Panel shells
  [
    'style={{ border: "1px solid #ddd", padding: 12 }}',
    'className="rounded-md border border-[var(--vicut-chrome-line)] p-2"',
  ],
  [
    'style={{ border: "1px solid #ddd", padding: 12, marginTop: 12 }}',
    'className="mt-2 rounded-md border border-[var(--vicut-chrome-line)] p-2"',
  ],
  // File-picker labels
  [
    'style={{ border: "1px solid #ccc", padding: "4px 8px", cursor: "pointer" }}',
    'className="cursor-pointer rounded border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel-raised)] px-2 py-1 text-[11px]"',
  ],
  [
    'style={{ border: "1px solid #ccc", padding: "6px 10px", cursor: "pointer" }}',
    'className="cursor-pointer rounded border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel-raised)] px-2.5 py-1.5 text-[11px]"',
  ],
  // Fieldsets
  [
    'style={{ border: "1px solid #eee", borderRadius: 8, padding: 12, marginTop: 12 }}',
    'className="mt-3 rounded-md border border-[var(--vicut-chrome-line)] p-3"',
  ],
];

const colorMap = [
  ['"#b91c1c"', '"var(--destructive)"'],
  ['"#ef4444"', '"var(--destructive)"'],
  ['"rgba(37, 99, 235, 0.2)"', '"color-mix(in oklch, var(--vicut-selection) 26%, transparent)"'],
  ['"#2563eb"', '"var(--vicut-selection)"'],
  ['"#eee"', '"var(--vicut-chrome-line)"'],
];

let changed = 0;
for (const file of files) {
  const before = readFileSync(file, "utf8");
  let after = before;
  for (const [from, to] of [...replacements, ...colorMap]) {
    after = after.split(from).join(to);
  }
  if (after !== before) {
    writeFileSync(file, after);
    changed += 1;
    console.log(`updated ${file}`);
  }
}
console.log(`${changed} file(s) updated`);