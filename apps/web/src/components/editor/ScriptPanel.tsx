import { useState } from "react";
import {
  createScriptApi,
  editorStore,
  runUserScript,
  SCRIPT_EXAMPLES,
} from "#/lib/editor/index.ts";

/** Phase 3 — scripting tab: run sandboxed snippets against the store. */
export function ScriptPanel({ onNotice }: { onNotice: (message: string) => void }) {
  const [code, setCode] = useState(SCRIPT_EXAMPLES[0].code);
  const [output, setOutput] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);

  function run() {
    const lines: string[] = [];
    const api = createScriptApi(editorStore, (line) => lines.push(line));
    const result = runUserScript(code, api);
    setOutput(result.logs);
    setError(result.error ?? null);
    if (result.error) {
      onNotice(`Script error: ${result.error}`);
    } else {
      const returned = result.returnValue === undefined ? "" : ` → ${String(result.returnValue)}`;
      onNotice(`Script ran (${result.logs.length} log lines)${returned}`);
    }
  }

  return (
    <section aria-label="Scripting" className="rounded-md border border-[var(--vicut-chrome-line)] p-2">
      <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
        <h2 style={{ margin: 0 }}>Scripting</h2>
        <span style={{ flex: 1 }} />
        {SCRIPT_EXAMPLES.map((example) => (
          <button key={example.name} type="button" onClick={() => setCode(example.code)}>
            {example.name}
          </button>
        ))}
        <button type="button" onClick={run} style={{ fontWeight: "bold" }}>
          ▶ Run
        </button>
      </div>
      <p style={{ opacity: 0.6, fontSize: 12 }}>
        Scripts run synchronously with an <code>api</code> object
        (log/projectName/listClips/addTextClip/setClipVolume/moveClip/seek/addCaption).
        Every mutation is undoable. Keep them short — no workers yet.
      </p>
      <textarea
        aria-label="Script code"
        value={code}
        rows={8}
        spellCheck={false}
        style={{ width: "100%", fontFamily: "monospace", fontSize: 12 }}
        onChange={(e) => setCode(e.target.value)}
      />
      {error ? (
        <p role="alert" style={{ color: "var(--destructive)" }}>
          Error: {error}
        </p>
      ) : null}
      {output.length > 0 ? (
        <pre className="max-h-40 overflow-y-auto rounded-sm border border-[var(--vicut-chrome-line)] bg-[var(--vicut-sunken)] p-2 font-mono text-[11px] text-[var(--vicut-waveform)]">
          {output.join("\n")}
        </pre>
      ) : null}
    </section>
  );
}
