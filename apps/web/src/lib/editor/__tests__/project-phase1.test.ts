import { describe, expect, it } from "vitest";
import { COMMON_RATES } from "../types.ts";
import {
  addClip,
  createClip,
  createProject,
  moveClip,
  splitClip,
  trimClipEnd,
  trimClipStart,
  updateClip,
} from "../project.ts";
import { EditorValidationError } from "../types.ts";

function twoClipProject() {
  let p = createProject({ name: "Phase1" });
  const mainId = p.tracks.main.id;
  p = addClip(p, createClip({ trackId: mainId, name: "a", start: 0, duration: 8_000 }));
  p = addClip(p, createClip({ trackId: mainId, name: "b", start: 12_000, duration: 8_000 }));
  return { project: p, mainId };
}

describe("editor/project phase 1", () => {
  it("moves clips and rejects overlaps", () => {
    const { project, mainId } = twoClipProject();
    const moved = moveClip(project, mainId, project.tracks.main.clips[1].id, 8_000);
    expect(moved.tracks.main.clips[1].start).toBe(8_000);
    expect(() =>
      moveClip(project, mainId, project.tracks.main.clips[0].id, 10_000),
    ).toThrow(EditorValidationError);
  });

  it("trims edges and shifts sourceIn on trim-start", () => {
    const { project, mainId } = twoClipProject();
    const id = project.tracks.main.clips[0].id;
    const trimmed = trimClipStart(project, mainId, id, 2_000);
    const clip = trimmed.tracks.main.clips.find((c) => c.id === id);
    expect(clip?.start).toBe(2_000);
    expect(clip?.duration).toBe(6_000);
    expect(clip?.sourceIn).toBe(2_000);

    const trimmedEnd = trimClipEnd(trimmed, mainId, id, 6_000);
    expect(trimmedEnd.tracks.main.clips.find((c) => c.id === id)?.duration).toBe(4_000);
  });

  it("splits a clip into two halves", () => {
    const { project, mainId } = twoClipProject();
    const id = project.tracks.main.clips[0].id;
    const { project: next, secondId } = splitClip(project, mainId, id, 3_000);
    expect(next.tracks.main.clips).toHaveLength(3);
    const second = next.tracks.main.clips.find((c) => c.id === secondId);
    expect(second?.start).toBe(3_000);
    expect(second?.duration).toBe(5_000);
    expect(second?.sourceIn).toBe(3_000);
    expect(() => splitClip(project, mainId, id, 0)).toThrow(EditorValidationError);
  });

  it("patches clip properties with validation", () => {
    const { project, mainId } = twoClipProject();
    const id = project.tracks.main.clips[0].id;
    const next = updateClip(project, mainId, id, { volume: 0.5, speed: 2 });
    const clip = next.tracks.main.clips.find((c) => c.id === id);
    expect(clip?.volume).toBe(0.5);
    expect(clip?.speed).toBe(2);
    expect(() => updateClip(project, mainId, id, { volume: 5 })).toThrow(EditorValidationError);
    expect(() => updateClip(project, mainId, id, { duration: 0 })).toThrow(EditorValidationError);
  });

  it("silences unused import warning for rates", () => {
    expect(COMMON_RATES.fps30.numerator).toBe(30);
  });
});
