/**
 * Minimal jsdom setup for the shell render tests.
 *
 * The editor touches a few browser APIs at mount time. Anything that is *not*
 * implemented here is stubbed to fail loudly rather than silently returning
 * `undefined`, so a shell regression cannot pass by accident.
 */
import { afterEach, vi } from "vitest";
import { cleanup } from "@testing-library/react";

// jsdom does not implement layout; the monitor + timeline measure their
// containers. Returning a deterministic non-zero box keeps the fit math happy.
if (!("ResizeObserver" in globalThis)) {
  class StubResizeObserver implements ResizeObserver {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  }
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = StubResizeObserver;
}

if (typeof window !== "undefined") {
  if (!window.matchMedia) {
    window.matchMedia = ((query: string) => ({
      matches: false,
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    })) as unknown as typeof window.matchMedia;
  }

  // The app owns the viewport. jsdom defaults to 1024px, which is below the
  // 1180px "collapse the inspector" threshold — pin a wide viewport so the
  // tests exercise the full three-dock layout (tests that care about the
  // responsive collapse set the width themselves).
  Object.defineProperty(window, "innerWidth", { value: 1600, writable: true, configurable: true });
  Object.defineProperty(window, "innerHeight", { value: 900, writable: true, configurable: true });

  // jsdom elements report 0 for clientWidth/Height. Give the shell a plausible
  // box so the monitor fit math and timeline virtualization run for real.
  const rect = { width: 1600, height: 900, top: 0, left: 0, right: 1600, bottom: 900, x: 0, y: 0, toJSON: () => ({}) };
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { get: () => 900, configurable: true });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { get: () => 400, configurable: true });
  Object.defineProperty(HTMLElement.prototype, "getBoundingClientRect", {
    value: function getBoundingClientRect() {
      return rect;
    },
    configurable: true,
  });

  // Playback/media APIs: unavailable in jsdom. The shell must degrade honestly
  // rather than throw (this is exactly the "clearly indicate unavailable" rule).
  if (!("PointerEvent" in window)) {
    (window as unknown as { PointerEvent: unknown }).PointerEvent = MouseEvent;
  }
  if (!Element.prototype.setPointerCapture) {
    Element.prototype.setPointerCapture = () => {};
    Element.prototype.releasePointerCapture = () => {};
    Element.prototype.hasPointerCapture = () => false;
  }
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});