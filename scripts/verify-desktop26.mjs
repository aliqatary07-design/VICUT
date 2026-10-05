/**
 * MISSION 26 — desktop parity verification.
 *
 * Runs with plain Node:
 *   node scripts/verify-desktop26.mjs
 *
 * Checks:
 * 1. Desktop crate metadata no longer says opencut; binary is vicut-desktop.
 * 2. CI checks `cargo check -p vicut-desktop` (not opencut-desktop).
 * 3. The shared TS/Rust project versions match (`CURRENT_PROJECT_JSON_VERSION`).
 * 4. Desktop's JSON envelope shape parses through the web import path,
 *    including sidecar extras (`audioFx`, `ducking`) the Rust core does not
 *    own, so web → desktop → web carries them.
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.dirname(fileURLToPath(import.meta.url)) + "/..";
const editorUrl = (f) => new URL(`../apps/web/src/lib/editor/${f}`, import.meta.url).href;
const { CURRENT_PROJECT_JSON_VERSION: currentProjectJsonVersion } = await import(editorUrl("project.ts"));
const { importProjectJSON } = await import(editorUrl("project.ts"));
const { validateProject } = await import(editorUrl("project.ts"));

let passed = 0;
function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

check("desktop crate renamed", () => {
  const cargo = readFileSync(path.join(root, "apps/desktop/Cargo.toml"), "utf8");
  assert.doesNotMatch(cargo, /opencut-desktop/);
  assert.match(cargo, /name = "vicut-desktop"/);
  assert.match(cargo, /name = "vicut-desktop"/);
});

check("CI checks vicut-desktop", () => {
  const workflow = readFileSync(path.join(root, ".github/workflows/vicut-phase0.yml"), "utf8");
  assert.doesNotMatch(workflow, /opencut-desktop/);
  assert.match(workflow, /cargo check -p vicut-desktop/);
  assert.match(workflow, /cargo test -p vicut-desktop/);
});

check("moon outputs vicut-desktop binary", () => {
  const yml = readFileSync(path.join(root, "apps/desktop/moon.yml"), "utf8");
  assert.doesNotMatch(yml, /opencut-desktop/);
  assert.match(yml, /vicut-desktop/);
});

check("desktop project version matches web schema", () => {
  const src = readFileSync(path.join(root, "apps/desktop/src/project_file.rs"), "utf8");
  assert.match(src, /pub const PROJECT_JSON_VERSION: u32 = 4;/);
  assert.equal(currentProjectJsonVersion, 4);
});

check("web imports desktop file with sidecar payloads", () => {
  const json = JSON.stringify({
    version: 4,
    project: {
      id: "proj_desktop",
      name: "Desktop Cut",
      width: 1920,
      height: 1080,
      fps: { numerator: 30, denominator: 1 },
      updatedAt: "2026-10-04T12:00:00.000Z",
      tracks: {
        overlay: [],
        main: {
          id: "track_main",
          kind: "main",
          name: "Main",
          muted: false,
          locked: false,
          visible: true,
          solo: false,
          ducking: { sourceTrackId: "track_dialog", depthDb: 6, attackTicks: 1200, releaseTicks: 2400 },
          clips: [
            {
              id: "clip_1",
              trackId: "track_main",
              name: "Intro",
              start: 0,
              duration: 120000,
              sourceIn: 0,
              speed: 1,
              volume: 1,
              assetId: "asset_1",
              audioFx: { pitchSt: 2, normGainDb: 1.5 },
            },
          ],
        },
        audio: [],
      },
      captions: [],
      markers: [],
      transitions: [],
    },
  });
  const project = importProjectJSON(json);
  assert.equal(project.name, "Desktop Cut");
  assert.deepEqual(validateProject(project), []);
  assert.equal(project.tracks.main.ducking.depthDb, 6);
  assert.equal(project.tracks.main.clips[0].audioFx.pitchSt, 2);
});

console.log(`verify-desktop26: ${passed}/${passed} checks passed`);
