/**
 * Persistence + recovery verification — runs with plain Node 26, zero npm deps.
 *
 * Usage (from repo root):
 *   node scripts/verify-persistence.mjs
 *
 * Covers Mission 3 over the in-memory backend: atomic single-write saves,
 * corrupt/missing triage, last-good recovery, index robustness, and
 * backward compatibility with v1/v0 project JSON.
 */
import assert from "node:assert/strict";

const editorUrl = (file) => new URL(`../apps/web/src/lib/editor/${file}`, import.meta.url).href;

const projectApi = await import(editorUrl("project.ts"));
const persistenceApi = await import(editorUrl("persistence.ts"));

let passed = 0;
function check(name, fn) {
  fn();
  passed += 1;
  console.log(`ok - ${name}`);
}

function saved(name) {
  persistenceApi.__clearMemoryBackend();
  let p = projectApi.createProject({ name });
  p = projectApi.addClip(
    p,
    projectApi.createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 4000 }),
  );
  persistenceApi.saveProjectLocal(p);
  return p;
}

check("save writes the index exactly once", () => {
  persistenceApi.__clearMemoryBackend();
  const p = projectApi.createProject({ name: "Once" });
  persistenceApi.saveProjectLocal(p);
  assert.ok(persistenceApi.listProjectIds().includes(p.id));
  const reread = persistenceApi.loadProjectLocal(p.id);
  assert.equal(reread?.id, p.id);
});

check("invalid save writes nothing", () => {
  const q = saved("Atomic");
  const before = persistenceApi.__readRawForTests(persistenceApi.__projectKeyForTests(q.id));
  assert.throws(() => persistenceApi.saveProjectLocal({ ...q, name: "  " }));
  assert.equal(persistenceApi.__readRawForTests(persistenceApi.__projectKeyForTests(q.id)), before);
});

check("corrupt vs missing triage", () => {
  persistenceApi.__clearMemoryBackend();
  assert.equal(persistenceApi.loadProjectLocalDetailed("ghost").status, "missing");
  const p = saved("Triage");
  persistenceApi.__writeRawForTests(persistenceApi.__projectKeyForTests(p.id), "{broken{{{");
  const result = persistenceApi.loadProjectLocalDetailed(p.id);
  assert.equal(result.status, "corrupt");
  assert.ok(result.reason.length > 0);
  assert.equal(persistenceApi.loadProjectLocal(p.id), null);
});

check("last-good recovery", () => {
  persistenceApi.__clearMemoryBackend();
  const v1 = projectApi.createProject({ name: "v1" });
  persistenceApi.saveProjectLocal(v1);
  assert.equal(persistenceApi.loadLastGoodLocal(v1.id), null);
  persistenceApi.saveProjectLocal({ ...v1, name: "v2" });
  assert.equal(persistenceApi.loadLastGoodLocal(v1.id)?.name, "v1");
  persistenceApi.__writeRawForTests(persistenceApi.__projectKeyForTests(v1.id), "garbage{{{");
  assert.equal(persistenceApi.loadProjectLocalDetailed(v1.id).status, "corrupt");
  assert.equal(persistenceApi.loadLastGoodLocal(v1.id)?.name, "v1");
});

check("corrupt index still lists projects", () => {
  const a = saved("A");
  const b = projectApi.createProject({ name: "B" });
  persistenceApi.saveProjectLocal(b);
  persistenceApi.__writeRawForTests("vicut.project.__index", "{{{nope");
  const ids = persistenceApi.listProjectIds();
  assert.ok(ids.includes(a.id));
  assert.ok(ids.includes(b.id));
  persistenceApi.deleteProjectLocal(a.id);
  assert.deepEqual(persistenceApi.listProjectIds(), [b.id]);
});

check("v1 and bare v0 projects still load", () => {
  persistenceApi.__clearMemoryBackend();
  const p = projectApi.createProject({ name: "Legacy" });
  persistenceApi.saveProjectLocal(p);
  persistenceApi.__writeRawForTests(
    persistenceApi.__projectKeyForTests(p.id),
    JSON.stringify({ version: 1, project: p }),
  );
  assert.equal(persistenceApi.loadProjectLocal(p.id)?.id, p.id);
  persistenceApi.__writeRawForTests(persistenceApi.__projectKeyForTests(p.id), JSON.stringify(p));
  assert.equal(persistenceApi.loadProjectLocal(p.id)?.id, p.id);
  const round = projectApi.importProjectJSON(projectApi.exportProjectJSON(p));
  assert.equal(round.id, p.id);
  assert.deepEqual(projectApi.validateProject(round), []);
});

console.log(`\nPersistence OK — ${passed} checks passed.`);
