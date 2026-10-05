import { useEffect, useMemo, useRef, useState } from "react";
import {
  getCommand,
  PALETTE_COMMANDS,
  searchPalette,
  t,
} from "#/lib/editor/index.ts";

/**
 * Command palette (Ctrl/⌘+K).
 * Accessible dialog: `role=dialog` + `aria-modal`, labelled input, `listbox`
 * options with `aria-activedescendant`, Esc closes, ↑↓ move, Enter runs.
 * Result count announces via a polite live region. No new deps — plain React
 * so SSR/tests never touch cmdk.
 *
 * Mission 33 — surfaces use the editor tokens so the palette follows the theme
 * (it used to be pinned to a white card with a blue highlight).
 */
export function CommandPalette({
  open,
  onOpenChange,
  onRun,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onRun: (id: string) => void;
}) {
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const results = useMemo(() => searchPalette(query, PALETTE_COMMANDS), [query]);

  useEffect(() => {
    if (open) {
      setQuery("");
      setActive(0);
      const timer = window.setTimeout(() => inputRef.current?.focus(), 0);
      return () => window.clearTimeout(timer);
    }
    return undefined;
  }, [open]);

  useEffect(() => {
    setActive(0);
  }, [query]);

  if (!open) return null;

  const activeId = results.length > 0 ? `palette-option-${Math.min(active, results.length - 1)}` : undefined;

  function run(id: string): void {
    onOpenChange(false);
    onRun(id);
  }

  return (
    <div
      role="presentation"
      onClick={() => onOpenChange(false)}
      className="fixed inset-0 z-50 flex justify-center bg-black/70 pt-[12vh] backdrop-blur-[2px]"
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("palette.title")}
        onClick={(event) => event.stopPropagation()}
        className="flex w-[min(560px,calc(100vw-2rem))] max-h-[60vh] flex-col overflow-hidden rounded-lg border border-[var(--vicut-chrome-line-strong)] bg-[var(--vicut-panel)] text-foreground shadow-2xl"
      >
        <input
          ref={inputRef}
          aria-label={t("palette.title")}
          aria-controls="palette-listbox"
          aria-activedescendant={activeId}
          aria-expanded={results.length > 0}
          role="combobox"
          autoComplete="off"
          spellCheck={false}
          placeholder={t("palette.placeholder")}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              onOpenChange(false);
            } else if (event.key === "ArrowDown") {
              event.preventDefault();
              setActive((i) => (results.length === 0 ? 0 : (i + 1) % results.length));
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              setActive((i) => (results.length === 0 ? 0 : (i - 1 + results.length) % results.length));
            } else if (event.key === "Enter") {
              event.preventDefault();
              const picked = results[Math.min(active, results.length - 1)];
              if (picked) run(picked.id);
            }
          }}
          className="border-none border-b border-[var(--vicut-chrome-line)] bg-transparent px-3.5 py-3 text-[13px] text-foreground outline-none placeholder:text-muted-foreground"
        />
        <div id="palette-listbox" role="listbox" aria-label={t("palette.title")} className="overflow-y-auto p-1.5">
          {results.length === 0 ? (
            <p role="status" className="px-3 py-3 text-[12px] text-muted-foreground">
              {t("palette.empty")}
            </p>
          ) : (
            results.slice(0, 30).map((command, index) => {
              const shortcut = command.shortcutId ? getCommand(command.shortcutId as never)?.keys.join(" + ") : undefined;
              const selected = index === Math.min(active, results.length - 1);
              return (
                <div
                  key={command.id}
                  id={`palette-option-${index}`}
                  role="option"
                  aria-selected={selected}
                  onClick={() => run(command.id)}
                  onMouseEnter={() => setActive(index)}
                  className={`flex cursor-pointer items-baseline gap-2 rounded-md px-2.5 py-1.5 text-[12px] ${
                    selected ? "bg-[var(--vicut-panel-raised)]" : ""
                  }`}
                >
                  <span className="flex-1">
                    <strong style={{ fontWeight: selected ? 600 : 400 }}>{command.title}</strong>
                    <span className="text-muted-foreground"> · {command.group}</span>
                    <br />
                    <span className="text-[10px] text-muted-foreground">{command.hint}</span>
                  </span>
                  {shortcut ? (
                    <code className="font-[family-name:var(--vicut-timecode)] text-[10px] text-muted-foreground">
                      {shortcut}
                    </code>
                  ) : null}
                </div>
              );
            })
          )}
        </div>
        <div className="flex gap-2 border-t border-[var(--vicut-chrome-line)] px-3 py-1.5 text-[10px] text-muted-foreground">
          <span role="status" aria-live="polite">
            {results.length} result{results.length === 1 ? "" : "s"}
          </span>
          <span className="flex-1" />
          <span>{t("palette.hint")}</span>
        </div>
      </div>
    </div>
  );
}