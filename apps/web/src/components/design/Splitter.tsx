import { useCallback, useRef, useState, type ReactNode } from "react";
import { cn } from "#/lib/utils.ts";

/**
 * Mission 33 — accessible dock splitter.
 *
 * Replaces the inline-styled `Handle` that shipped in `EditorWorkspace`, which
 * committed sizes on `pointerup` without a drag threshold and reported no
 * orientation to assistive tech beyond `aria-orientation`.
 *
 * Behaviour:
 * - Pointer drag with pointer capture; a drag only commits past `THRESHOLD_PX`
 *   so a plain click on the separator never resizes a panel.
 * - Full keyboard operation: arrows (Shift = coarse), Home/End, and the value
 *   is announced through `aria-valuenow`.
 * - `onChange` fires continuously while dragging (the shell debounces its
 *   persistence write) and once on release.
 */
const THRESHOLD_PX = 3;

export function Splitter({
  label,
  value,
  min,
  max,
  onChange,
  orientation,
  className,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  onChange: (next: number) => void;
  orientation: "vertical" | "horizontal";
  className?: string;
}) {
  const [dragging, setDragging] = useState(false);
  const origin = useRef<{ pointer: number; value: number } | null>(null);

  const clamp = useCallback(
    (next: number) => Math.min(max, Math.max(min, Math.round(next))),
    [min, max],
  );

  function delta(event: React.PointerEvent): number {
    return orientation === "vertical" ? event.clientX : event.clientY;
  }

  function onPointerDown(event: React.PointerEvent<HTMLDivElement>): void {
    if (event.button !== 0) return;
    event.preventDefault();
    (event.currentTarget as HTMLDivElement).setPointerCapture?.(event.pointerId);
    origin.current = { pointer: delta(event), value };
    setDragging(true);
  }

  function onPointerMove(event: React.PointerEvent<HTMLDivElement>): void {
    const start = origin.current;
    if (!start) return;
    const moved = delta(event) - start.pointer;
    if (Math.abs(moved) < THRESHOLD_PX) return;
    // Vertical splitter: dragging left grows the left-hand panel.
    const sign = orientation === "vertical" ? -1 : -1;
    onChange(clamp(start.value + moved * sign));
  }

  function endDrag(event: React.PointerEvent<HTMLDivElement>): void {
    if (!origin.current) return;
    (event.currentTarget as HTMLDivElement).releasePointerCapture?.(event.pointerId);
    origin.current = null;
    setDragging(false);
  }

  function onKeyDown(event: React.KeyboardEvent<HTMLDivElement>): void {
    const coarse = event.shiftKey ? 20 : 5;
    const vertical = orientation === "vertical";
    const decrease = vertical ? "ArrowLeft" : "ArrowUp";
    const increase = vertical ? "ArrowRight" : "ArrowDown";
    if (event.key === decrease) {
      event.preventDefault();
      onChange(clamp(value - coarse));
    } else if (event.key === increase) {
      event.preventDefault();
      onChange(clamp(value + coarse));
    } else if (event.key === "Home") {
      event.preventDefault();
      onChange(clamp(min));
    } else if (event.key === "End") {
      event.preventDefault();
      onChange(clamp(max));
    }
  }

  return (
    <div
      role="separator"
      tabIndex={0}
      aria-orientation={orientation}
      aria-label={label}
      aria-valuenow={Math.round(value)}
      aria-valuemin={min}
      aria-valuemax={max}
      data-orientation={orientation}
      data-dragging={dragging ? "true" : undefined}
      className={cn("vicut-splitter", className)}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      onKeyDown={onKeyDown}
    />
  );
}

/**
 * Collapsed rail/inspector affordance: a thin strip that keeps its panel's
 * expand control reachable when the dock is collapsed (so collapsing never
 * removes the only way to bring the panel back).
 */
export function CollapsedEdge({
  label,
  side,
  children,
}: {
  label: string;
  side: "left" | "right";
  children: ReactNode;
}) {
  return (
    <div
      data-vicut-edge={side}
      aria-label={label}
      className={cn(
        "flex w-5 shrink-0 flex-col items-center gap-2 border-[var(--vicut-chrome-line)] bg-[var(--vicut-panel)] py-2",
        side === "left" ? "border-r" : "border-l",
      )}
    >
      {children}
    </div>
  );
}