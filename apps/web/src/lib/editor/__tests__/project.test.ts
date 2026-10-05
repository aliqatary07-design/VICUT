import { describe, expect, it } from "vitest";
import {
  addClip,
  createClip,
  createProject,
  exportProjectJSON,
  getProjectDuration,
  importProjectJSON,
  removeClip,
  validateProject,
} from "../project.ts";
import { EditorValidationError } from "../types.ts";

describe("editor/project", () => {
  it("creates a project with a main track", () => {
    const p = createProject({ name: "Demo" });
    expect(p.name).toBe("Demo");
    expect(p.tracks.main.kind).toBe("main");
    expect(getProjectDuration(p)).toBe(0);
  });

  it("rejects empty names and bad canvas", () => {
    expect(() => createProject({ name: "  " })).toThrow(EditorValidationError);
    expect(() => createProject({ name: "ok", width: 0, height: 1080 })).toThrow(
      EditorValidationError,
    );
  });

  it("adds clips sorted and rejects overlaps", () => {
    let p = createProject({ name: "Demo" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "c2", start: 4_000, duration: 4_000 }));
    p = addClip(p, createClip({ trackId: mainId, name: "c1", start: 0, duration: 4_000 }));
    expect(p.tracks.main.clips[0].name).toBe("c1");
    expect(() =>
      addClip(p, createClip({ trackId: mainId, name: "c3", start: 2_000, duration: 4_000 })),
    ).toThrow(EditorValidationError);
  });

  it("round-trips through JSON", () => {
    let p = createProject({ name: "Demo" });
    p = addClip(
      p,
      createClip({ trackId: p.tracks.main.id, name: "a", start: 0, duration: 4_000 }),
    );
    const json = exportProjectJSON(p);
    const back = importProjectJSON(json);
    expect(back.id).toBe(p.id);
    expect(back.tracks.main.clips).toHaveLength(1);
    expect(validateProject(back)).toEqual([]);
  });

  it("removes clips", () => {
    let p = createProject({ name: "Demo" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4_000 }));
    const clipId = p.tracks.main.clips[0].id;
    p = removeClip(p, mainId, clipId);
    expect(p.tracks.main.clips).toHaveLength(0);
  });
});
