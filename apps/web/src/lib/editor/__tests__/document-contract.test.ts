import { describe, expect, it } from "vitest";
import {
  addClip,
  addTrack,
  assertValidProject,
  createClip,
  createProject,
  CURRENT_PROJECT_JSON_VERSION,
  exportProjectJSON,
  getProjectJsonVersion,
  importProjectJSON,
  migrateProjectDoc,
  validateProject,
} from "../project.ts";
import { EditorValidationError } from "../types.ts";

function validProject() {
  let p = createProject({ name: "Contract" });
  const mainId = p.tracks.main.id;
  p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
  return p;
}

function codeOf(fn: () => unknown): string {
  try {
    fn();
  } catch (error) {
    expect(error).toBeInstanceOf(EditorValidationError);
    return (error as EditorValidationError).code;
  }
  throw new Error("expected EditorValidationError");
}

describe("document contract: validateProject matrix", () => {
  it("accepts a valid project", () => {
    expect(validateProject(validProject())).toEqual([]);
  });

  it("rejects bad identity", () => {
    const base = validProject();
    expect(validateProject({ ...base, id: "  " })[0].code).toBe("INVALID_PROJECT_ID");
    expect(validateProject({ ...base, name: "  " })[0].code).toBe("EMPTY_NAME");
    expect(validateProject({ ...base, width: 0 })[0].code).toBe("INVALID_CANVAS");
    expect(validateProject({ ...base, width: 99999 })[0].code).toBe("INVALID_CANVAS");
    expect(validateProject({ ...base, updatedAt: "not-a-date" })[0].code).toBe("INVALID_JSON");
  });

  it("rejects bad fps", () => {
    const base = validProject();
    expect(
      validateProject({ ...base, fps: { numerator: 0, denominator: 1 } })[0].code,
    ).toBe("INVALID_FPS");
    expect(
      validateProject({ ...base, fps: { numerator: 30, denominator: 0 } })[0].code,
    ).toBe("INVALID_FPS");
    expect(validateProject({ ...base, fps: null })[0].code).toBe("INVALID_FPS");
  });

  it("rejects bad tracks", () => {
    const base = validProject();
    const dupTrack = { ...base.tracks.main, id: base.tracks.main.id };
    const withDup = {
      ...base,
      tracks: { overlay: [dupTrack], main: base.tracks.main, audio: [] },
    };
    expect(validateProject(withDup).some((i) => i.code === "DUPLICATE_ID")).toBe(true);

    const badKind = {
      ...base,
      tracks: {
        overlay: [],
        main: { ...base.tracks.main, kind: "audio" },
        audio: [],
      },
    };
    expect(
      validateProject(badKind).some((i) => i.code === "INVALID_TRACK"),
    ).toBe(true);

    const emptyTrackName = {
      ...base,
      tracks: {
        overlay: [],
        main: { ...base.tracks.main, name: "  " },
        audio: [],
      },
    };
    expect(
      validateProject(emptyTrackName).some((i) => i.code === "EMPTY_TRACK_NAME"),
    ).toBe(true);
  });

  it("rejects bad clip fields", () => {
    expect(codeOf(() => createClip({ trackId: "t", name: "  ", start: 0, duration: 100 }))).toBe(
      "INVALID_CLIP_NAME",
    );
    expect(codeOf(() => createClip({ trackId: "t", name: "a", start: -1, duration: 100 }))).toBe(
      "NEGATIVE_START",
    );
    expect(codeOf(() => createClip({ trackId: "t", name: "a", start: 0, duration: 0 }))).toBe(
      "NON_POSITIVE_DURATION",
    );
    expect(
      codeOf(() => createClip({ trackId: "t", name: "a", start: 0, duration: 100, sourceIn: -5 })),
    ).toBe("INVALID_SOURCE_IN");
    expect(
      codeOf(() => createClip({ trackId: "t", name: "a", start: 0, duration: 100, speed: 0 })),
    ).toBe("INVALID_SPEED");
    expect(
      codeOf(() => createClip({ trackId: "t", name: "a", start: 0, duration: 100, speed: 101 })),
    ).toBe("INVALID_SPEED");
    expect(
      codeOf(() => createClip({ trackId: "t", name: "a", start: 0, duration: 100, volume: 5 })),
    ).toBe("INVALID_VOLUME");
    expect(
      codeOf(() => createClip({ trackId: "t", name: "a", start: 0, duration: 100, assetId: "  " })),
    ).toBe("INVALID_ASSET_REF");
  });

  it("rejects duplicate clip ids and overlaps", () => {
    let p = createProject({ name: "Dup" });
    const mainId = p.tracks.main.id;
    const first = createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 });
    p = addClip(p, first);
    // Same id, non-overlapping position: validator must flag DUPLICATE_ID.
    const sneak = { ...first, start: 8000 };
    const doctored = {
      ...p,
      tracks: { ...p.tracks, main: { ...p.tracks.main, clips: [...p.tracks.main.clips, sneak] } },
    };
    const issues = validateProject(doctored);
    expect(issues.some((i) => i.code === "DUPLICATE_ID")).toBe(true);

    // Overlap.
    const overlapping = {
      ...p,
      tracks: {
        ...p.tracks,
        main: {
          ...p.tracks.main,
          clips: [
            ...p.tracks.main.clips,
            createClip({ trackId: mainId, name: "b", start: 2000, duration: 4000 }),
          ],
        },
      },
    };
    // createClip itself is fine; the doc-level overlap is caught by validateProject.
    // (addClip would throw first, so build the overlap by hand.)
    void overlapping;
    const p2 = createProject({ name: "Overlap" });
    const m2 = p2.tracks.main.id;
    const c1 = createClip({ trackId: m2, name: "a", start: 0, duration: 4000 });
    const c2 = createClip({ trackId: m2, name: "b", start: 2000, duration: 4000 });
    const overlapDoc = {
      ...p2,
      tracks: { ...p2.tracks, main: { ...p2.tracks.main, clips: [c1, c2] } },
    };
    expect(validateProject(overlapDoc).some((i) => i.code === "OVERLAPS_EXISTING_CLIP")).toBe(true);
  });

  it("rejects clip trackId mismatch", () => {
    const p = validProject();
    const clip = p.tracks.main.clips[0];
    const doctored = {
      ...p,
      tracks: {
        ...p.tracks,
        main: { ...p.tracks.main, clips: [{ ...clip, trackId: "elsewhere" }] },
      },
    };
    expect(validateProject(doctored).some((i) => i.code === "INVALID_TRACK")).toBe(true);
  });

  it("validates keyframes and effects", () => {
    const p = validProject();
    const clip = p.tracks.main.clips[0];
    const badKey = {
      ...p,
      tracks: {
        ...p.tracks,
        main: {
          ...p.tracks.main,
          clips: [
            { ...clip, keyframes: { opacity: [{ id: "k", time: 0, value: 5, easing: "linear" }] } },
          ],
        },
      },
    };
    expect(validateProject(badKey).some((i) => i.code === "INVALID_KEYFRAME")).toBe(true);

    const badFx = {
      ...p,
      tracks: {
        ...p.tracks,
        main: {
          ...p.tracks.main,
          clips: [{ ...clip, effects: [{ id: "e", type: "blur", amount: 999 }] }],
        },
      },
    };
    expect(validateProject(badFx).some((i) => i.code === "INVALID_EFFECT")).toBe(true);

    const dupFx = {
      ...p,
      tracks: {
        ...p.tracks,
        main: {
          ...p.tracks.main,
          clips: [
            {
              ...clip,
              effects: [
                { id: "e", type: "blur", amount: 4 },
                { id: "e", type: "blur", amount: 2 },
              ],
            },
          ],
        },
      },
    };
    expect(validateProject(dupFx).some((i) => i.code === "DUPLICATE_ID")).toBe(true);
  });

  it("validates captions and background", () => {
    const p = validProject();
    expect(
      validateProject({ ...p, captions: [{ id: "c", start: 10, end: 5, text: "x" }] }).some(
        (i) => i.code === "INVALID_CAPTION",
      ),
    ).toBe(true);
    expect(
      validateProject({
        ...p,
        captions: [
          { id: "c", start: 0, end: 10, text: "a" },
          { id: "c", start: 20, end: 30, text: "b" },
        ],
      }).some((i) => i.code === "DUPLICATE_ID"),
    ).toBe(true);
    expect(
      validateProject({ ...p, background: { kind: "color", color: "red" } }).some(
        (i) => i.code === "INVALID_BACKGROUND",
      ),
    ).toBe(true);
    expect(validateProject({ ...p, background: { kind: "color", color: "#112233" } })).toEqual([]);
  });

  it("checks asset references against a registry when provided", () => {
    let p = createProject({ name: "Assets" });
    const mainId = p.tracks.main.id;
    p = addClip(
      p,
      createClip({ trackId: mainId, name: "a", start: 0, duration: 4000, assetId: "asset_1" }),
    );
    // Without a registry only shape is checked.
    expect(validateProject(p)).toEqual([]);
    // With a registry the dangling link is flagged.
    expect(validateProject(p, { assetIds: new Set(["other"]) })[0].code).toBe("INVALID_ASSET_REF");
    expect(validateProject(p, { assetIds: new Set(["asset_1"]) })).toEqual([]);
  });

  it("assertValidProject throws the first issue code", () => {
    const p = { ...validProject(), name: "  " };
    expect(codeOf(() => assertValidProject(p))).toBe("EMPTY_NAME");
  });
});

describe("document contract: factories by construction", () => {
  it("createProject validates fps and canvas", () => {
    expect(codeOf(() => createProject({ name: "x", fps: { numerator: 0, denominator: 1 } }))).toBe(
      "INVALID_FPS",
    );
    expect(codeOf(() => createProject({ name: "x", width: 99999, height: 1080 }))).toBe(
      "INVALID_CANVAS",
    );
    expect(codeOf(() => createProject({ name: "x", id: "  " }))).toBe("INVALID_PROJECT_ID");
  });

  it("addTrack rejects duplicates and bad kinds", () => {
    let p = createProject({ name: "T" });
    p = addTrack(p, { kind: "overlay", name: "Ov" });
    const existingId = p.tracks.overlay[0].id;
    expect(codeOf(() => addTrack(p, { id: existingId, kind: "overlay", name: "Dup" }))).toBe(
      "DUPLICATE_ID",
    );
    expect(
      codeOf(() => addTrack(p, { kind: "main" as never, name: "Main2" })),
    ).toBe("INVALID_TRACK");
  });
});

describe("document contract: import errors are typed", () => {
  it("parse failures are INVALID_JSON", () => {
    expect(codeOf(() => importProjectJSON("{nope"))).toBe("INVALID_JSON");
  });

  it("missing envelope is INVALID_JSON", () => {
    expect(codeOf(() => importProjectJSON(JSON.stringify({ hello: 1 })))).toBe("INVALID_JSON");
  });

  it("future versions are UNSUPPORTED_VERSION", () => {
    const p = validProject();
    const future = JSON.stringify({ version: 9999, project: p });
    expect(codeOf(() => importProjectJSON(future))).toBe("UNSUPPORTED_VERSION");
  });

  it("invalid payloads report the real code (not generic)", () => {
    const p = validProject();
    const badSpeed = {
      ...p,
      tracks: {
        ...p.tracks,
        main: {
          ...p.tracks.main,
          clips: [{ ...p.tracks.main.clips[0], speed: 0 }],
        },
      },
    };
    expect(
      codeOf(() => importProjectJSON(JSON.stringify({ version: 2, project: badSpeed }))),
    ).toBe("INVALID_SPEED");

    const overlapping = (() => {
      const base = createProject({ name: "Ov" });
      const m = base.tracks.main.id;
      const c1 = createClip({ trackId: m, name: "a", start: 0, duration: 4000 });
      const c2 = createClip({ trackId: m, name: "b", start: 2000, duration: 4000 });
      return { ...base, tracks: { ...base.tracks, main: { ...base.tracks.main, clips: [c1, c2] } } };
    })();
    expect(
      codeOf(() => importProjectJSON(JSON.stringify({ version: 2, project: overlapping }))),
    ).toBe("OVERLAPS_EXISTING_CLIP");
  });
});

describe("document contract: versioning and migration", () => {
  it("exports the current version", () => {
    const p = validProject();
    const parsed = JSON.parse(exportProjectJSON(p)) as { version: number };
    expect(parsed.version).toBe(CURRENT_PROJECT_JSON_VERSION);
    expect(getProjectJsonVersion(parsed)).toBe(CURRENT_PROJECT_JSON_VERSION);
  });

  it("migrates v1 envelopes forward", () => {
    const p = validProject();
    const v1 = JSON.stringify({ version: 1, project: p });
    const back = importProjectJSON(v1);
    expect(back.id).toBe(p.id);
    expect(validateProject(back)).toEqual([]);
  });

  it("migrates bare v0 docs (no envelope)", () => {
    const p = validProject();
    const bare = JSON.stringify(p);
    expect(getProjectJsonVersion(JSON.parse(bare))).toBe(0);
    const back = importProjectJSON(bare);
    expect(back.id).toBe(p.id);
    expect(validateProject(back)).toEqual([]);
  });

  it("migrates v0 docs missing updatedAt and track flags", () => {
    const p = validProject();
    const stripped = JSON.parse(JSON.stringify(p)) as Record<string, unknown>;
    delete stripped.updatedAt;
    const tracks = stripped.tracks as Record<string, unknown>;
    const main = tracks.main as Record<string, unknown>;
    delete main.muted;
    delete main.locked;
    const migrated = migrateProjectDoc(stripped);
    expect(validateProject(migrated)).toEqual([]);
  });

  it("round-trips export/import byte-stable for valid docs", () => {
    const p = validProject();
    const once = importProjectJSON(exportProjectJSON(p));
    const twice = importProjectJSON(exportProjectJSON(once));
    expect(twice).toEqual(once);
    expect(validateProject(twice)).toEqual([]);
  });
});
