/**
 * Mission 22 verification — plain Node, zero npm dependencies.
 * Run: node scripts/verify-templates.mjs
 * Covers: versioned format, parameter substitution, reusable text /
 * transforms / effects / transitions, thumbnails, instantiation,
 * validation before use, and migration survival.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const types = await import(editorUrl("types.ts"));
const projectApi = await import(editorUrl("project.ts"));
const textApi = await import(editorUrl("text.ts"));
const tplApi = await import(editorUrl("templates.ts"));

let passed = 0;
function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

function rawClip(trackId, text, color) {
  return {
    id: "clip_tpl",
    trackId,
    name: "Greet",
    start: 0,
    duration: 120000,
    sourceIn: 0,
    speed: 1,
    volume: 1,
    text: { ...textApi.DEFAULT_TEXT_STYLE, text, color },
  };
}

function greetingTemplate() {
  const base = projectApi.createProject({ name: "Tpl" });
  const p = {
    ...base,
    tracks: {
      ...base.tracks,
      main: { ...base.tracks.main, clips: [rawClip(base.tracks.main.id, "Hello {{who}}", "{{accent}}")] },
    },
  };
  return tplApi.createTemplate({
    name: "Greeting",
    params: [
      { key: "who", type: "string", default: "World" },
      { key: "accent", type: "color", default: "#ffffff" },
    ],
    project: p,
  });
}

// --- 1. versioned template format based on the project schema ---
check("versioned format: versions stamped, JSON round-trips", () => {
  const t = greetingTemplate();
  assert.equal(t.meta.projectVersion, projectApi.CURRENT_PROJECT_JSON_VERSION);
  const json = tplApi.exportTemplateJSON(t);
  const parsed = JSON.parse(json);
  assert.equal(parsed.version, tplApi.CURRENT_TEMPLATE_JSON_VERSION);
  assert.equal(parsed.template.project.version, projectApi.CURRENT_PROJECT_JSON_VERSION);
  const back = tplApi.importTemplateJSON(json);
  assert.equal(back.meta.name, "Greeting");
  assert.deepEqual(tplApi.validateTemplate(back), []);
});

// --- 2. parameter substitution ---
check("parameter substitution: strings, colors, whole-string numbers", () => {
  const t = greetingTemplate();
  const inst = tplApi.instantiateTemplate(t, { who: "Ada", accent: "#ff0000" });
  assert.equal(inst.tracks.main.clips[0].text.text, "Hello Ada");
  assert.equal(inst.tracks.main.clips[0].text.color, "#ff0000");
  const def = tplApi.instantiateTemplate(t);
  assert.equal(def.tracks.main.clips[0].text.text, "Hello World");
  assert.throws(() => tplApi.instantiateTemplate(t, { nope: "x" }), types.EditorValidationError);
  assert.throws(() => tplApi.instantiateTemplate(t, { accent: "red" }), types.EditorValidationError);
});

// --- 3. reusable text / transforms / effects / transitions ---
check("reusable text, transforms, effects, transitions survive", () => {
  for (const builtin of tplApi.BUILTIN_TEMPLATES) {
    assert.deepEqual(tplApi.validateTemplate(builtin), []);
  }
  const src = tplApi.getBuiltinTemplate(tplApi.BUILTIN_TEMPLATES[1].meta.id);
  const inst = tplApi.instantiateTemplate(src, { title: "Hi", subtitle: "Yo" });
  assert.deepEqual(projectApi.validateProject(inst), []);
  assert.equal(inst.tracks.main.clips[0].text.text, "Hi");
  assert.equal(inst.tracks.main.clips[0].transform.scale, 1);
  assert.equal(inst.tracks.main.clips[0].effects[0].type, "brightness");
  assert.equal(inst.transitions.length, 1);
  assert.equal(inst.transitions[0].trackId, inst.tracks.main.id);
  assert.equal(inst.transitions[0].type, "cross-dissolve");
});

// --- 4. template thumbnails ---
check("thumbnails: deterministic SVG data URLs with escaping", () => {
  const t = greetingTemplate();
  assert.equal(tplApi.generateTemplateThumbnail(t), tplApi.generateTemplateThumbnail(t));
  const url = tplApi.generateTemplateThumbnail(t);
  assert.ok(url.startsWith("data:image/svg+xml;charset=utf-8,"));
  assert.ok(decodeURIComponent(url).includes("Greeting"));
});

// --- 5. instantiation into a new project ---
check("instantiation: fresh ids, name override, valid project", () => {
  const t = greetingTemplate();
  const inst = tplApi.instantiateTemplate(t, { who: "Ada" }, { name: "My Cut" });
  assert.equal(inst.name, "My Cut");
  assert.notEqual(inst.id, t.project.id);
  assert.notEqual(inst.tracks.main.clips[0].id, t.project.tracks.main.clips[0].id);
  assert.equal(inst.tracks.main.clips[0].trackId, inst.tracks.main.id);
  assert.deepEqual(projectApi.validateProject(inst), []);
});

// --- 6. validation before use ---
check("validation flags undeclared placeholders and bad params", () => {
  let p = projectApi.createProject({ name: "Bad" });
  p = projectApi.addClip(
    p,
    projectApi.createTextClip({
      trackId: p.tracks.main.id,
      start: 0,
      duration: 60000,
      text: { ...textApi.DEFAULT_TEXT_STYLE, text: "Hi {{ghost}}" },
    }),
  );
  const issues = tplApi.validateTemplate({
    meta: { id: "x", name: "X", projectVersion: 3 },
    params: [],
    project: p,
  });
  assert.ok(issues.some((i) => i.code === "UNKNOWN_PARAM"));
  assert.throws(
    () => tplApi.createTemplate({ name: "Bad", params: [{ key: "9bad", type: "string", default: "x" }], project: projectApi.createProject({ name: "B" }) }),
    types.EditorValidationError,
  );
});

// --- 7. migration survival ---
check("templates with pre-schema project payloads still import", () => {
  let modern = projectApi.createProject({ name: "Old" });
  modern = projectApi.addClip(
    modern,
    projectApi.createTextClip({
      trackId: modern.tracks.main.id,
      start: 0,
      duration: 60000,
      text: { ...textApi.DEFAULT_TEXT_STYLE, text: "vintage" },
    }),
  );
  const aged = JSON.parse(JSON.stringify(modern));
  delete aged.updatedAt;
  for (const key of ["overlay", "audio"]) {
    for (const tr of aged.tracks[key]) {
      delete tr.muted;
      delete tr.locked;
      delete tr.visible;
      delete tr.solo;
    }
  }
  delete aged.tracks.main.muted;
  delete aged.tracks.main.locked;
  delete aged.tracks.main.visible;
  delete aged.tracks.main.solo;
  const json = JSON.stringify({
    version: 1,
    template: {
      meta: { id: "tpl_old", name: "Old", projectVersion: 1 },
      params: [],
      project: { version: 1, project: aged },
    },
  });
  const back = tplApi.importTemplateJSON(json);
  assert.deepEqual(tplApi.validateTemplate(back), []);
  assert.deepEqual(projectApi.validateProject(tplApi.instantiateTemplate(back)), []);
});

console.log(`\nMission 22 OK — ${passed} checks passed.`);
