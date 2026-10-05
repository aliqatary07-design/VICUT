import { describe, expect, it } from "vitest";
import {
  addAdjustmentClip,
  addClip,
  addTrackSample,
  createClip,
  createMotionTrack,
  createMulticamPayload,
  createProject,
  CURRENT_PROJECT_JSON_VERSION,
  expandCompound,
  exportProjectJSON,
  importProjectJSON,
  migrateProjectDoc,
  packCompound,
  setMulticam,
  validateProject,
  addMotionTrack,
} from "../index.ts";
import { addTrackSample as addSampleDoc } from "../tracking.ts";
import { EditorValidationError } from "../types.ts";

function bareV3Envelope() {
  const p = createProject({ name: "Legacy" });
  const raw = JSON.parse(exportProjectJSON(p)) as { version: number; project: unknown };
  raw.version = 3;
  return JSON.stringify(raw);
}

describe("mission 25 schema migration (v3 → v4)", () => {
  it("loads v3 envelopes unchanged and re-exports as v4", () => {
    const back = importProjectJSON(bareV3Envelope());
    expect(back.tracks.main.clips).toEqual([]);
    expect(validateProject(back)).toEqual([]);
    expect(JSON.parse(exportProjectJSON(back)).version).toBe(CURRENT_PROJECT_JSON_VERSION);
    expect(CURRENT_PROJECT_JSON_VERSION).toBe(4);
  });

  it("migrates v2 envelopes through v4 defaults", () => {
    const raw = JSON.parse(bareV3Envelope()) as { version: number; project: never };
    raw.version = 2;
    const doc = raw.project as unknown as { tracks: { main: Record<string, unknown> } };
    delete doc.tracks.main.visible;
    const back = importProjectJSON(JSON.stringify(raw));
    expect(back.tracks.main.visible).toBe(true);
    expect(validateProject(back)).toEqual([]);
  });

  it("rejects future versions and garbage", () => {
    expect(() => migrateProjectDoc({ version: 999, project: {} })).toThrow(EditorValidationError);
    expect(() => importProjectJSON("{nope")).toThrow(EditorValidationError);
  });

  it("round-trips every advanced clip kind with fields intact", () => {
    let p = createProject({ name: "M25" });
    const mainId = p.tracks.main.id;
    // Compound.
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
    p = addClip(p, createClip({ trackId: mainId, name: "b", start: 4000, duration: 4000 }));
    const ids = p.tracks.main.clips.map((c) => c.id);
    const packed = packCompound(p, mainId, ids, "Nest");
    p = packed.project;
    // Adjustment on its own lane.
    p = addAdjustmentClip(p, mainId, {
      start: 8000,
      duration: 2000,
      effects: [{ id: "e1", type: "blur", amount: 4 }],
    }).project;
    // Multicam.
    p = addClip(p, createClip({ trackId: mainId, name: "mc", start: 10000, duration: 4000 }));
    const mcId = p.tracks.main.clips.find((c) => c.name === "mc")?.id as string;
    p = setMulticam(
      p,
      mainId,
      mcId,
      createMulticamPayload([
        { name: "A", assetId: "a" },
        { name: "B", assetId: "b" },
      ]),
    );
    // Tracking on a leaf.
    p = addClip(p, createClip({ trackId: mainId, name: "trk", start: 14000, duration: 4000 }));
    const trkId = p.tracks.main.clips.find((c) => c.name === "trk")?.id as string;
    const withTrack = addMotionTrack(p, mainId, trkId, "Face");
    p = withTrack.project;
    p = addTrackSample(p, mainId, trkId, 15000, 12, 34);
    expect(validateProject(p)).toEqual([]);

    const back = importProjectJSON(exportProjectJSON(p));
    expect(validateProject(back)).toEqual([]);
    const nest = back.tracks.main.clips.find((c) => c.id === packed.parentId);
    expect(nest?.compound?.clips).toHaveLength(2);
    expect(back.tracks.main.clips.some((c) => c.adjustment?.effects[0]?.type === "blur")).toBe(true);
    expect(back.tracks.main.clips.find((c) => c.id === mcId)?.multicam?.angles).toHaveLength(2);
    expect(back.tracks.main.clips.find((c) => c.id === trkId)?.tracking?.samples).toHaveLength(1);
    // Expand still works after the round-trip.
    expect(expandCompound(back, mainId, packed.parentId).tracks.main.clips.length).toBeGreaterThan(1);
  });

  it("fails corrupt v4 payloads loudly with typed codes", () => {
    let p = createProject({ name: "Bad" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4000, assetId: "x" }));
    const clipId = p.tracks.main.clips[0]?.id as string;
    // Compound parent smuggling an assetId.
    const smuggled = {
      ...p.tracks.main.clips[0],
      compound: { clips: [{ id: "k", name: "k", start: 0, duration: 100, sourceIn: 0, speed: 1, volume: 1 }] },
    };
    const doc = {
      ...p,
      tracks: { ...p.tracks, main: { ...p.tracks.main, clips: [smuggled] } },
    };
    expect(validateProject(doc).some((i) => i.code === "INVALID_COMPOUND")).toBe(true);
    expect(() => importProjectJSON(JSON.stringify({ version: 4, project: doc }))).toThrow(EditorValidationError);
    void clipId;
  });

  it("catches nested id collisions as duplicates", () => {
    let p = createProject({ name: "Dup" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 4000 }));
    p = addClip(p, createClip({ trackId: mainId, name: "b", start: 4000, duration: 4000 }));
    const ids = p.tracks.main.clips.map((c) => c.id);
    const packed = packCompound(p, mainId, ids, "Nest");
    // Hand-craft a collision: top-level clip reuses a nested child id.
    const nestedId = packed.project.tracks.main.clips[0]?.compound?.clips[0]?.id as string;
    const colliding = {
      ...packed.project,
      tracks: {
        ...packed.project.tracks,
        main: {
          ...packed.project.tracks.main,
          clips: [
            ...packed.project.tracks.main.clips,
            {
              id: nestedId,
              trackId: mainId,
              name: "collision",
              start: 16000,
              duration: 1000,
              sourceIn: 0,
              speed: 1,
              volume: 1,
            },
          ],
        },
      },
    };
    expect(validateProject(colliding).some((i) => i.code === "DUPLICATE_ID")).toBe(true);
  });

  it("keeps tracking validation lane-agnostic but exclusive", () => {
    // addTrackSample composes through updateClip validation.
    let p = createProject({ name: "Trk" });
    const mainId = p.tracks.main.id;
    p = addClip(p, createClip({ trackId: mainId, name: "c", start: 0, duration: 4000 }));
    const clipId = p.tracks.main.clips[0]?.id as string;
    const withTrack = addMotionTrack(p, mainId, clipId);
    // Out-of-bounds sample rejected.
    expect(() => addTrackSample(withTrack.project, mainId, clipId, 99999, 0, 0)).toThrow(EditorValidationError);
    // Unordered/duplicate handling is structural (sorted insert, same-tick replace).
    const t = createMotionTrack("t");
    const t2 = addSampleDoc(addSampleDoc(t, 300, 1, 1), 100, 2, 2);
    expect(t2.samples.map((s) => s.time)).toEqual([100, 300]);
    expect(validateProject(withTrack.project)).toEqual([]);
  });
});
