import { useCallback, useEffect, useRef, useSyncExternalStore } from "react";
import {
  advancePlayhead,
  audioEngine,
  editorStore,
  getProjectDuration,
  registerTransportActions,
  resyncEngineAfterSeek,
  resolveMix,
  selectClockSource,
  stepFrame,
  uiStore,
} from "#/lib/editor/index.ts";
import { useBinState, useDocState } from "./useEditor.ts";
import { useUiSelector } from "./useUiState.ts";
import { PreviewCanvas } from "./preview/PreviewCanvas.tsx";
import { TransportBar } from "./preview/TransportBar.tsx";

/**
 * Mission 33 — monitor dock content.
 *
 * This component remains the **single owner of playback orchestration**: the rAF
 * clock, the audio-engine start/stop, and the `audioActive` flag that decides
 * which clock drives the playhead. UI-UX-AUDIT §9 flagged that a second
 * transport surface calling `editorStore.setPlaying` directly would silently
 * downgrade playback to the silent math clock, so `TransportBar` receives
 * callbacks instead of touching the store or the engine.
 *
 * Rendering was split out (`preview/PreviewCanvas.tsx` for the stage,
 * `preview/TransportBar.tsx` for the controls). Compositing, effects and audio
 * behaviour are unchanged from the pre-Mission-33 component.
 */
export function PreviewPanel({ onNotice }: { onNotice: (message: string) => void }) {
  // Preview genuinely needs doc + transport + bin.
  const doc = useDocState();
  const assets = useBinState().assets;
  const guides = useUiSelector(
    (s) => s.guides,
    (a, b) => a.safeArea === b.safeArea && a.thirds === b.thirds,
  );
  const project = doc.project;
  const playhead = useTransportPlayhead();
  const playing = useTransportPlaying();
  // Mission 33 — loop lives in the UI store so the toolbar toggle and the
  // transport bar read/write exactly one flag.
  const looping = useUiSelector((s) => s.looping);

  const rafRef = useRef(0);
  const lastRef = useRef(0);
  const videoRefs = useRef(new Map<string, HTMLVideoElement>());
  const imgRefs = useRef(new Map<string, HTMLImageElement>());
  const canvasRefs = useRef(new Map<string, HTMLCanvasElement>());
  /**
   * True while playback runs through the audio engine (false = math fallback:
   * silent, unsupported, or no audible clips). A ref, not state, so 60 Hz ticks
   * add no render churn of their own.
   */
  const audioActiveRef = useRef(false);

  const notice = useCallback((message: string) => onNotice(message), [onNotice]);

  /** Start audible playback at a playhead, or report why math takes over. */
  const startAudioEngine = useCallback(
    async (fromTicks: number): Promise<boolean> => {
      const proj = editorStore.getState().project;
      if (!proj) return false;
      const mix = resolveMix(proj, Math.round(fromTicks));
      if (!mix.clips.some((c) => c.assetId)) return false;
      try {
        const report = await audioEngine.play(mix);
        if (report.scheduled === 0) {
          audioEngine.stop();
          return false;
        }
        if (report.skipped.length > 0) {
          notice(
            `Audio: ${report.scheduled} clip(s) playing, ${report.skipped.length} skipped (${report.skipped[0].reason})`,
          );
        }
        return true;
      } catch (error) {
        notice(
          `Audio preview unavailable: ${error instanceof Error ? error.message : String(error)} — playing silently`,
        );
        try {
          audioEngine.stop();
        } catch {
          // Ignore teardown failures; math fallback continues.
        }
        return false;
      }
    },
    [notice],
  );

  const handlePlayPause = useCallback((): void => {
    const st = editorStore.getState();
    if (st.playing) {
      // Pause freezes both clocks; the engine graph is torn down and rebuilt on
      // the next play (predictable beats suspend/resume edge cases).
      audioActiveRef.current = false;
      try {
        audioEngine.stop();
      } catch {
        // Ignore.
      }
      editorStore.setPlaying(false);
      return;
    }
    void (async () => {
      audioActiveRef.current = await startAudioEngine(Math.round(st.playhead));
      editorStore.setPlaying(true);
    })();
  }, [startAudioEngine]);

  const stop = useCallback((): void => {
    audioActiveRef.current = false;
    try {
      audioEngine.stop();
    } catch {
      // Ignore.
    }
    editorStore.setPlaying(false);
    editorStore.scrubTo(0);
  }, []);

  /** Seek that keeps an active engine glued (restart) or stays on math. */
  const seek = useCallback((ticks: number): void => {
    const wasEngine = audioActiveRef.current;
    const wasPlaying = editorStore.getState().playing;
    const clamped = Math.max(0, Math.round(ticks));
    editorStore.scrubTo(clamped);
    if (wasPlaying && wasEngine) {
      const proj = editorStore.getState().project;
      if (proj) void resyncEngineAfterSeek(audioEngine, proj, clamped);
    }
  }, []);

  const step = useCallback((frames: -1 | 1): void => {
    const st = editorStore.getState();
    if (!st.project) return;
    const next = stepFrame(st.playhead, st.project.fps, frames);
    editorStore.scrubTo(next);
    if (st.playing && audioActiveRef.current) {
      void resyncEngineAfterSeek(audioEngine, st.project, next);
    }
  }, []);

  const seekStart = useCallback((): void => {
    seek(0);
  }, [seek]);

  const seekEnd = useCallback((): void => {
    const st = editorStore.getState();
    if (!st.project) return;
    seek(getProjectDuration(st.project));
  }, [seek]);

  // rAF driver with a deterministic clock strategy (previewClock):
  // audio engine audible + playing → audio clock; otherwise math clock.
  useEffect(() => {
    if (!playing) return;
    lastRef.current = performance.now();
    const loop = (now: number) => {
      const dt = (now - lastRef.current) / 1000;
      lastRef.current = now;
      const current = editorStore.getState();
      if (!current.project || !current.playing) return;
      const duration = getProjectDuration(current.project);
      let next: number;
      if (selectClockSource(audioActiveRef.current) === "audio") {
        const engineTicks = audioEngine.getPlayheadTicks();
        if (engineTicks === null) {
          audioActiveRef.current = false;
        } else {
          next = Math.min(engineTicks, duration);
          if (next >= duration) {
            audioActiveRef.current = false;
            try {
              audioEngine.stop();
            } catch {
              // Ignore.
            }
            editorStore.scrubTo(duration);
            editorStore.setPlaying(false);
            return;
          }
          editorStore.scrubTo(next);
          rafRef.current = requestAnimationFrame(loop);
          return;
        }
      }
      next = advancePlayhead(current.playhead, Math.min(dt, 0.1));
      if (next >= duration) {
        // Loop rewinds and keeps the transport running.
        if (looping && duration > 0) {
          editorStore.scrubTo(0);
          if (audioActiveRef.current) {
            void resyncEngineAfterSeek(audioEngine, current.project, 0);
          }
          lastRef.current = now;
          rafRef.current = requestAnimationFrame(loop);
          return;
        }
        editorStore.scrubTo(duration);
        editorStore.setPlaying(false);
        return;
      }
      editorStore.scrubTo(next);
      rafRef.current = requestAnimationFrame(loop);
    };
    rafRef.current = requestAnimationFrame(loop);
    return () => cancelAnimationFrame(rafRef.current);
  }, [playing, looping]);

  // Any pause (ruler click, keyboard, marker jump) tears the engine down; the
  // next play rebuilds it. Structural doc edits also refresh live gains.
  useEffect(() => {
    if (!playing) {
      audioActiveRef.current = false;
      try {
        audioEngine.stop();
      } catch {
        // Ignore.
      }
    }
  }, [playing]);

  useEffect(() => {
    if (audioActiveRef.current && playing && project) {
      audioEngine.applyMix(resolveMix(project, Math.round(playhead)));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [project, playing]);

  // New/loaded project or unmount: never leak a running graph.
  useEffect(() => {
    return () => {
      audioActiveRef.current = false;
      try {
        audioEngine.stop();
      } catch {
        // Ignore.
      }
    };
  }, [project?.id]);

  /*
   * Mission 33 — publish the transport actions so the toolbar, menus, palette and
   * keyboard can drive playback through the monitor (the single owner of the
   * audio engine) instead of poking the store and silently losing audio.
   */
  useEffect(() => {
    registerTransportActions({
      togglePlay: handlePlayPause,
      stop,
      step,
      seekTo: seek,
      seekToStart: seekStart,
      seekToEnd: seekEnd,
    });
    return () => registerTransportActions(null);
  }, [handlePlayPause, stop, step, seek, seekStart, seekEnd]);

  if (!project) return null;

  const masterLevel = playing && audioActiveRef.current ? audioEngine.getMasterLevel() : 0;
  const loudness = playing && audioActiveRef.current ? audioEngine.getLoudness() : null;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <PreviewCanvas
        project={project}
        playhead={playhead}
        playing={playing}
        assets={assets}
        guides={guides}
        videoRefs={videoRefs}
        imgRefs={imgRefs}
        canvasRefs={canvasRefs}
      />
      <TransportBar
        project={project}
        playhead={playhead}
        playing={playing}
        masterLevel={masterLevel}
        loudness={loudness}
        audioActive={audioActiveRef.current}
        looping={looping}
        onTogglePlay={handlePlayPause}
        onStop={stop}
        onStep={step}
        onSeek={seek}
        onSeekStart={seekStart}
        onSeekEnd={seekEnd}
        onToggleLoop={() => uiStore.toggleLooping()}
      />
    </div>
  );
}

/* ---------------------------------------------------------------------------
 * Transport subscriptions.
 *
 * The monitor is the one surface that legitimately re-renders at 60 Hz (it
 * paints the frame). These local hooks keep that subscription isolated to the
 * monitor instead of the whole shell.
 * --------------------------------------------------------------------------- */

function useTransportSlice(): { playhead: number; playing: boolean } {
  return useSyncExternalStore(
    editorStore.subscribeTransport,
    editorStore.getTransportSnapshot,
    editorStore.getTransportSnapshot,
  );
}

function useTransportPlayhead(): number {
  return useTransportSlice().playhead;
}

function useTransportPlaying(): boolean {
  return useTransportSlice().playing;
}