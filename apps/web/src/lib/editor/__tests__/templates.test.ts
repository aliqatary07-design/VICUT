import { describe, expect, it } from "vitest";
import {
  BUILTIN_TEMPLATES,
  CURRENT_PROJECT_JSON_VERSION,
  CURRENT_TEMPLATE_JSON_VERSION,
  addClip,
  assertValidTemplate,
  collectTemplatePlaceholders,
  createProject,
  createTemplate,
  createTextClip,
  exportTemplateJSON,
  generateTemplateThumbnail,
  getBuiltinTemplate,
  getTemplateJsonVersion,
  importTemplateJSON,
  instantiateTemplate,
  migrateTemplateDoc,
  resolveTemplateParams,
  validateProject,
  validateTemplate,
  DEFAULT_TEXT_STYLE,
} from "../index.ts";
import { EditorValidationError, type Project } from "../types.ts";

function simpleTemplate() {
  const base = createProject({ name: "Tpl" });
  // Raw assembly: "{{accent}}" is not #rrggbb until defaults substitute.
  const p = {
    ...base,
    tracks: {
      ...base.tracks,
      main: {
        ...base.tracks.main,
        clips: [
          {
            id: "clip_tpl",
            trackId: base.tracks.main.id,
            name: "Greet",
            start: 0,
            duration: 120000,
            sourceIn: 0,
            speed: 1,
            volume: 1,
            text: { ...DEFAULT_TEXT_STYLE, text: "Hello {{who}}", color: "{{accent}}" },
          },
        ],
      },
    },
  };
  return createTemplate({
    name: "Greeting",
    params: [
      { key: "who", type: "string", default: "World" },
      { key: "accent", type: "color", default: "#ffffff" },
    ],
    project: p,
  });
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

describe("templates/format", () => {
  it("stamps versions and round-trips through JSON", () => {
    const t = simpleTemplate();
    expect(t.meta.projectVersion).toBe(CURRENT_PROJECT_JSON_VERSION);
    const json = exportTemplateJSON(t);
    const parsed = JSON.parse(json) as { version: number; template: { project: { version: number } } };
    expect(parsed.version).toBe(CURRENT_TEMPLATE_JSON_VERSION);
    expect(parsed.template.project.version).toBe(CURRENT_PROJECT_JSON_VERSION);
    expect(getTemplateJsonVersion(parsed)).toBe(CURRENT_TEMPLATE_JSON_VERSION);
    const back = importTemplateJSON(json);
    expect(back.meta.name).toBe("Greeting");
    expect(validateTemplate(back)).toEqual([]);
  });

  it("rejects future versions and garbage", () => {
    const t = simpleTemplate();
    const future = JSON.stringify({ version: 9999, template: { meta: t.meta, params: [], project: t.project } });
    expect(codeOf(() => importTemplateJSON(future))).toBe("UNSUPPORTED_VERSION");
    expect(codeOf(() => importTemplateJSON("{nope"))).toBe("INVALID_JSON");
    expect(codeOf(() => importTemplateJSON(JSON.stringify({ hello: 1 })))).toBe("INVALID_JSON");
  });
});

describe("templates/params", () => {
  it("substitutes strings, colors, and whole-string numbers", () => {
    const base = createProject({ name: "Nums" });
    // Raw assembly: "{{size}}" is not a valid fontSizePx until defaults
    // are substituted — createTemplate validates the substituted project.
    const rawClip = {
      id: "clip_nums",
      trackId: base.tracks.main.id,
      name: "Nums",
      start: 0,
      duration: 120000,
      sourceIn: 0,
      speed: 1,
      volume: 1,
      text: { ...DEFAULT_TEXT_STYLE, text: "Ep {{n}}", fontSizePx: "{{size}}" },
    };
    // Pre-substitution payload: placeholders are not valid field values yet.
    const p = {
      ...base,
      tracks: { ...base.tracks, main: { ...base.tracks.main, clips: [rawClip] } },
    } as unknown as Project;
    const t = createTemplate({
      name: "Nums",
      params: [
        { key: "n", type: "number", default: 3, min: 1, max: 99 },
        { key: "size", type: "number", default: 64, min: 8, max: 500 },
      ],
      project: p,
    });
    const inst = instantiateTemplate(t, { n: 7, size: 96 });
    const clip = inst.tracks.main.clips[0];
    expect(clip.text?.text).toBe("Ep 7");
    expect(clip.text?.fontSizePx).toBe(96);
  });

  it("falls back to defaults and rejects unknown keys / bad types", () => {
    const t = simpleTemplate();
    const inst = instantiateTemplate(t);
    expect(inst.tracks.main.clips[0].text?.text).toBe("Hello World");
    expect(codeOf(() => instantiateTemplate(t, { nope: "x" }))).toBe("UNKNOWN_PARAM");
    expect(codeOf(() => instantiateTemplate(t, { accent: "red" }))).toBe("INVALID_PARAM");
    expect(codeOf(() => instantiateTemplate(t, { who: 42 as unknown as string }))).toBe("INVALID_PARAM");
  });

  it("collects placeholders deterministically", () => {
    expect(collectTemplatePlaceholders({ a: "{{b}} {{a}}", c: ["{{b}}"] })).toEqual(["a", "b"]);
    expect(collectTemplatePlaceholders({ a: "{{oops-{{x}}}}" })).toEqual(["x"]);
  });
});

describe("templates/reuse", () => {
  it("builtins preserve text, transforms, effects, and transitions", () => {
    expect(BUILTIN_TEMPLATES.length).toBeGreaterThanOrEqual(2);
    for (const builtin of BUILTIN_TEMPLATES) {
      expect(validateTemplate(builtin)).toEqual([]);
    }
    const src = getBuiltinTemplate(BUILTIN_TEMPLATES[1].meta.id);
    expect(src).toBeDefined();
    const inst = instantiateTemplate(src as never, { title: "Hi", subtitle: "Yo" });
    expect(validateProject(inst)).toEqual([]);
    // Text substituted on both beats.
    expect(inst.tracks.main.clips[0].text?.text).toBe("Hi");
    expect(inst.tracks.main.clips[1].text?.text).toBe("Yo");
    // Transform + effect ride along.
    expect(inst.tracks.main.clips[0].transform?.scale).toBe(1);
    expect(inst.tracks.main.clips[0].effects?.[0].type).toBe("brightness");
    // Transition rewired to the new track id, same cut.
    expect(inst.transitions).toHaveLength(1);
    expect(inst.transitions?.[0].trackId).toBe(inst.tracks.main.id);
    expect(inst.transitions?.[0].at).toBe(120000);
    expect(inst.transitions?.[0].type).toBe("cross-dissolve");
  });
});

describe("templates/thumbnails", () => {
  it("generates deterministic SVG data URLs with escaping", () => {
    const t = simpleTemplate();
    const a = generateTemplateThumbnail(t);
    const b = generateTemplateThumbnail(t);
    expect(a).toBe(b);
    expect(a.startsWith("data:image/svg+xml;charset=utf-8,")).toBe(true);
    expect(decodeURIComponent(a)).toContain("Greeting");
    const evil = createTemplate({
      name: "Evil",
      project: (() => {
        let p = createProject({ name: "Evil" });
        p = addClip(
          p,
          createTextClip({
            trackId: p.tracks.main.id,
            start: 0,
            duration: 60000,
            text: { ...DEFAULT_TEXT_STYLE, text: "<b>&\"quoted\"" },
          }),
        );
        return p;
      })(),
    });
    const svg = decodeURIComponent(generateTemplateThumbnail(evil, { width: 160, height: 90 }));
    expect(svg).toContain("&lt;b&gt;");
    expect(svg).not.toContain("<b>&");
    expect(svg).toContain('width="160"');
  });
});

describe("templates/instantiate", () => {
  it("produces a fresh project: new ids, name override, asset links kept", () => {
    const t = simpleTemplate();
    const before = t.project.tracks.main.clips[0].id;
    const inst = instantiateTemplate(t, { who: "Ada" }, { name: "My Cut" });
    expect(inst.name).toBe("My Cut");
    expect(inst.id).not.toBe(t.project.id);
    expect(inst.tracks.main.id).not.toBe(t.project.tracks.main.id);
    expect(inst.tracks.main.clips[0].id).not.toBe(before);
    expect(inst.tracks.main.clips[0].trackId).toBe(inst.tracks.main.id);
    expect(inst.tracks.main.clips[0].text?.text).toBe("Hello Ada");
    expect(validateProject(inst)).toEqual([]);
    // Instantiating twice never collides.
    const again = instantiateTemplate(t, { who: "Ada" });
    expect(again.id).not.toBe(inst.id);
    expect(again.tracks.main.clips[0].id).not.toBe(inst.tracks.main.clips[0].id);
  });
});

describe("templates/validate", () => {
  it("flags undeclared placeholders and bad param defs", () => {
    let p = createProject({ name: "Bad" });
    p = addClip(
      p,
      createTextClip({
        trackId: p.tracks.main.id,
        start: 0,
        duration: 60000,
        text: { ...DEFAULT_TEXT_STYLE, text: "Hi {{ghost}}" },
      }),
    );
    const issues = validateTemplate({ meta: { id: "x", name: "X", projectVersion: 3 }, params: [], project: p });
    expect(issues.some((i) => i.code === "UNKNOWN_PARAM")).toBe(true);
    expect(codeOf(() => assertValidTemplate({ meta: { id: "x", name: "X", projectVersion: 3 }, params: [], project: p }))).toBe(
      "UNKNOWN_PARAM",
    );
    expect(
      codeOf(() =>
        createTemplate({
          name: "Bad",
          params: [{ key: "9bad", type: "string", default: "x" }],
          project: createProject({ name: "B" }),
        }),
      ),
    ).toBe("INVALID_PARAM");
    expect(
      codeOf(() =>
        createTemplate({
          name: "Bad",
          params: [{ key: "c", type: "color", default: "red" }],
          project: createProject({ name: "B" }),
        }),
      ),
    ).toBe("INVALID_PARAM");
  });
});

describe("templates/migration", () => {
  it("imports templates whose project payload predates the schema", () => {
    let modern = createProject({ name: "Old" });
    modern = addClip(
      modern,
      createTextClip({
        trackId: modern.tracks.main.id,
        start: 0,
        duration: 60000,
        text: { ...DEFAULT_TEXT_STYLE, text: "vintage" },
      }),
    );
    // Simulate a v1-era payload: no updatedAt, no track flags.
    const aged = JSON.parse(JSON.stringify(modern)) as Record<string, unknown>;
    delete aged.updatedAt;
    const tracks = aged.tracks as Record<string, unknown>;
    for (const key of ["overlay", "audio"] as const) {
      for (const tr of (tracks[key] as Record<string, unknown>[])) {
        delete tr.muted;
        delete tr.locked;
        delete tr.visible;
        delete tr.solo;
      }
    }
    const main = tracks.main as Record<string, unknown>;
    delete main.muted;
    delete main.locked;
    delete main.visible;
    delete main.solo;
    const json = JSON.stringify({
      version: 1,
      template: {
        meta: { id: "tpl_old", name: "Old", projectVersion: 1 },
        params: [],
        project: { version: 1, project: aged },
      },
    });
    const back = importTemplateJSON(json);
    expect(validateTemplate(back)).toEqual([]);
    expect(back.project.tracks.main.clips[0].text?.text).toBe("vintage");
    const inst = instantiateTemplate(back);
    expect(validateProject(inst)).toEqual([]);
  });

  it("migrates bare (envelope-less) template docs", () => {
    const t = simpleTemplate();
    const bare = { meta: t.meta, params: t.params, project: { version: 3, project: t.project } };
    expect(getTemplateJsonVersion(bare)).toBe(0);
    const back = migrateTemplateDoc(bare);
    expect(validateTemplate(back)).toEqual([]);
  });

  it("resolveTemplateParams honors min/max and defaults", () => {
    const defs = [{ key: "n", type: "number", default: 5, min: 1, max: 10 } as const];
    expect(resolveTemplateParams([...defs])).toEqual({ n: 5 });
    expect(resolveTemplateParams([...defs], { n: 9 })).toEqual({ n: 9 });
    expect(codeOf(() => resolveTemplateParams([...defs], { n: 99 }))).toBe("INVALID_PARAM");
  });
});
