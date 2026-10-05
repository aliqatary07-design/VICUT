import { useCallback, useEffect, useRef, useState } from "react";
import { Link, createFileRoute, useNavigate } from "@tanstack/react-router";
import { Spinner } from "#/components/ui/spinner.tsx";
import { Button } from "#/components/ui/button.tsx";
import { EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "#/components/ui/empty.tsx";
import { Film, FolderPlus } from "lucide-react";
import { EditorShell } from "#/components/editor/shell/EditorShell.tsx";
import { LiveNotice } from "#/components/editor/LiveRegion.tsx";
import { FriendlyError } from "#/components/editor/FriendlyError.tsx";
import { useDocState } from "#/components/editor/useEditor.ts";
import { usePreferences } from "#/components/editor/usePreferences.ts";
import {
  buildRenderPlan,
  dispatchTransport,
  editorStore,
  exportAnimaticWebM,
  exportProjectJSON,
  importProjectJSON,
  isEditableTarget,
  loadBinForProject,
  loadLastGoodLocal,
  loadProjectIDBDetailed,
  loadProjectLocalDetailed,
  matchShortcut,
  migrateLocalToIDB,
  nextEditPoint,
  nextMarker,
  persistProjectIDB,
  prevEditPoint,
  prevMarker,
  renderPlanToEDL,
  saveProjectLocal,
  secondsToTicks,
  toUserError,
  uiStore,
  type SaveStatus as SaveStatusState,
  getProjectDuration,
  TICKS_PER_SECOND,
  areKindsCompatible,
} from "#/lib/editor/index.ts";

export const Route = createFileRoute("/editor")({
  component: Editor,
  validateSearch: (search: Record<string, unknown>) => ({
    id: typeof search.id === "string" ? search.id : undefined,
  }),
});

/**
 * Mission 33 — editor route.
 *
 * The route is now **orchestration only**: load/recovery/autosave/keymap plus the
 * single command dispatcher. All chrome moved into `components/editor/shell/*`,
 * which is what keeps this file from becoming another monolith (UI-UX-AUDIT §2.1
 * recorded ~700 lines of non-visual logic here).
 *
 * The doc slice is the only subscription: the shell re-renders on document
 * commits (so undo/redo availability updates) but never on 60 Hz ticks.
 */
function Editor() {
  const { id } = Route.useSearch();
  const navigate = useNavigate();
  const { project } = useDocState();
  const { prefs, setPrefs } = usePreferences();

  const [loadState, setLoadState] = useState<'loading' | 'ready' | 'missing' | 'corrupt'>('loading');
  const [corruptReason, setCorruptReason] = useState<string | null>(null);
  const [recoveryAvailable, setRecoveryAvailable] = useState(false);
  const [saveStatus, setSaveStatus] = useState<SaveStatusState>({ kind: "saved" });
  const [exportingWebm, setExportingWebm] = useState(false);
  const idbTimer = useRef<number | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  /** Panel + shell notices → toast stack (replaces the 2.5 s flash blip). */
  const notice = useCallback((message: string) => {
    uiStore.pushToast({ message, tone: "info" });
  }, []);

  /* ------------------------------------------------------------------ */
  /* load / recovery                                                     */
  /* ------------------------------------------------------------------ */
  async function loadBin(projectId: string): Promise<void> {
    let binResult: Awaited<ReturnType<typeof loadBinForProject>>;
    try {
      binResult = await loadBinForProject(projectId);
    } catch (error) {
      uiStore.pushToast({
        message: `Media load failed: ${error instanceof Error ? error.message : "unknown"}`,
        tone: "error",
      });
      return;
    }
    // Unavailable rows (missing/corrupt/legacy) join the bin as relinkable
    // entries — clips keep resolving by stable assetId and the Media panel
    // renders a per-row Relink action.
    editorStore.setBinAssets([...binResult.assets, ...binResult.unavailable]);
    const problems: string[] = [];
    if (binResult.missing.length > 0) {
      problems.push(`${binResult.missing.length} missing: ${binResult.missing.map((m) => m.name).join(", ")}`);
    }
    if (binResult.corrupt.length > 0) {
      problems.push(`${binResult.corrupt.length} corrupt: ${binResult.corrupt.map((m) => m.name).join(", ")}`);
    }
    if (binResult.legacy.length > 0) {
      problems.push(
        `${binResult.legacy.length} need reimport (pre-storage): ${binResult.legacy.map((m) => m.name).join(", ")}`,
      );
    }
    if (problems.length > 0) {
      uiStore.pushToast({ message: `Media issues — ${problems.join(" · ")}`, tone: "warning", ttlMs: 8000 });
    } else if (binResult.assets.length > 0) {
      notice(`Restored ${binResult.assets.length} stored asset(s)`);
    }
  }

  const loadedId = useRef<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void migrateLocalToIDB()
      .then((result) => {
        if (!cancelled && result.corrupt.length > 0) {
          uiStore.pushToast({
            message: `Skipped ${result.corrupt.length} corrupt project(s) during upgrade`,
            tone: "warning",
          });
        }
      })
      .catch((error: unknown) => {
        // No IDB in SSR/private mode — the sync cache keeps working.
        if (!cancelled && error instanceof Error) {
          setSaveStatus({ kind: "error", message: `Durable storage unavailable: ${error.message}` });
        }
      });

    if (!id) {
      // No project requested: start blank (the only silent-fresh case allowed).
      if (!editorStore.getState().project) {
        try {
          const fresh = editorStore.newProject("Untitled project");
          saveProjectLocal(fresh);
          editorStore.setBinAssets([]);
          void persistProjectIDB(fresh).catch((error: unknown) =>
            setSaveStatus({
              kind: "error",
              message: error instanceof Error ? error.message : "Durable save failed",
            }),
          );
        } catch (error) {
          setLoadState("corrupt");
          setCorruptReason(error instanceof Error ? error.message : "Could not create project");
          return;
        }
      }
      setLoadState("ready");
      return () => {
        cancelled = true;
      };
    }

    if (loadedId.current === id) return;
    void (async () => {
      // Prefer the durable mirror; fall back through the sync layers.
      let durable: Awaited<ReturnType<typeof loadProjectIDBDetailed>> | null = null;
      try {
        durable = await loadProjectIDBDetailed(id);
      } catch (error) {
        if (!cancelled) {
          setSaveStatus({
            kind: "error",
            message: error instanceof Error ? error.message : "Durable storage read failed",
          });
        }
      }
      if (cancelled) return;
      if (durable?.status === "ok") {
        editorStore.loadProject(durable.project);
        try {
          saveProjectLocal(durable.project);
        } catch {
          // Sync mirror is best-effort; IDB already holds the doc.
        }
        loadedId.current = id;
        setLoadState("ready");
        await loadBin(id);
        return;
      }
      const local = loadProjectLocalDetailed(id);
      if (local.status === "ok") {
        editorStore.loadProject(local.project);
        loadedId.current = id;
        setLoadState("ready");
        await loadBin(id);
        return;
      }
      const reason =
        durable?.status === "corrupt"
          ? durable.reason
          : local.status === "corrupt"
            ? local.reason
            : "project not found in durable or local storage";
      if (local.status === "missing" && (!durable || durable.status === "missing")) {
        setLoadState("missing");
        return;
      }
      // Corrupt somewhere: offer the last known valid snapshot, never a silent
      // blank project.
      setCorruptReason(reason);
      setRecoveryAvailable(loadLastGoodLocal(id) !== null);
      setLoadState("corrupt");
    })();
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id]);

  /* ------------------------------------------------------------------ */
  /* editing defaults + autosave                                          */
  /* ------------------------------------------------------------------ */
  const appliedPrefsFor = useRef<string | null>(null);
  useEffect(() => {
    if (!project || loadState !== "ready") return;
    if (appliedPrefsFor.current === project.id) return;
    appliedPrefsFor.current = project.id;
    try {
      editorStore.setSnap(prefs.snapDefault);
    } catch {
      // Ignore — the store keeps its current snap.
    }
    try {
      editorStore.setZoom(prefs.zoomDefault);
    } catch {
      // Ignore — the store keeps its current zoom.
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [project?.id, loadState]);

  useEffect(() => {
    if (!project || loadState !== "ready") return;
    if (!prefs.autosave) {
      setSaveStatus({ kind: "disabled" });
      return;
    }
    // Mission 38 — autosave uses last committed (head) not working copy
    const committed = editorStore.getDocHistoryHead();
    const toSave = committed ?? project;
    try {
      saveProjectLocal(toSave);
    } catch (error) {
      const friendly = toUserError(error);
      setSaveStatus({ kind: "error", message: `${friendly.title}: ${friendly.hint}` });
      return;
    }
    setSaveStatus({ kind: "saving" });
    if (idbTimer.current !== null) window.clearTimeout(idbTimer.current);
    idbTimer.current = window.setTimeout(() => {
      void persistProjectIDB(toSave)
        .then(() => setSaveStatus({ kind: "saved", savedAt: Date.now() }))
        .catch((error: unknown) => {
          const message = error instanceof Error ? error.message : "Durable save failed";
          const offline = /offline|network|failed to fetch|load failed/i.test(message);
          setSaveStatus(offline ? { kind: "offline", message } : { kind: "error", message });
        });
    }, prefs.autosaveDelayMs);
    return () => {
      if (idbTimer.current !== null) window.clearTimeout(idbTimer.current);
    };
  }, [project, loadState, prefs.autosave, prefs.autosaveDelayMs]);

  const retrySave = useCallback((): void => {
    const current = editorStore.getDocHistoryHead() ?? editorStore.getState().project;
    if (!current) return;
    setSaveStatus({ kind: "saving" });
    try {
      saveProjectLocal(current);
    } catch (error) {
      setSaveStatus({ kind: "error", message: error instanceof Error ? error.message : "Local save failed" });
      return;
    }
    void persistProjectIDB(current)
      .then(() => setSaveStatus({ kind: "saved", savedAt: Date.now() }))
      .catch((error: unknown) =>
        setSaveStatus({ kind: "error", message: error instanceof Error ? error.message : "Durable save failed" }),
      );
  }, []);

  /* ------------------------------------------------------------------ */
  /* exports                                                             */
  /* ------------------------------------------------------------------ */
  const downloadBlob = useCallback((blob: Blob, filename: string, successMessage: string) => {
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = filename;
    anchor.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 10_000);
    uiStore.pushToast({ message: successMessage, tone: "success" });
  }, []);

  const slug = useCallback(
    (name: string) => name.replace(/\s+/g, "-").toLowerCase(),
    [],
  );

  const exportWebm = useCallback(() => {
    const current = editorStore.getState().project;
    if (!current || exportingWebm) return;
    setExportingWebm(true);
    uiStore.pushToast({ message: "Rendering storyboard… 0%", tone: "info", ttlMs: 0 });
    void exportAnimaticWebM(current, {
      onProgress: (done, total) => {
        uiStore.pushToast({
          message: `Rendering storyboard… ${Math.round((done / Math.max(1, total)) * 100)}%`,
          tone: "info",
          ttlMs: 0,
        });
      },
    })
      .then((blob) => {
        downloadBlob(blob, `${slug(current.name)}.animatic.webm`, `Exported storyboard (${(blob.size / 1024).toFixed(0)} KB)`);
      })
      .catch((error: unknown) =>
        uiStore.pushToast({
          message: error instanceof Error ? error.message : "Storyboard export failed",
          tone: "error",
        }),
      )
      .finally(() => setExportingWebm(false));
  }, [downloadBlob, exportingWebm, slug]);

  /* ------------------------------------------------------------------ */
  /* the single command dispatcher                                       */
  /* ------------------------------------------------------------------ */
  const runCommand = useCallback(
    (actionId: string) => {
      const state = editorStore.getState();
      const docProject = state.project;
      const fail = (label: string, error: unknown) =>
        uiStore.pushToast({
          message: error instanceof Error ? `${label}: ${error.message}` : `${label} failed`,
          tone: "error",
        });
      const ok = (message: string) => uiStore.pushToast({ message, tone: "success", ttlMs: 1800 });

      switch (actionId) {
        /* ---- dialogs ---- */
        case "open-palette":
          uiStore.openDialog("palette");
          return;
        case "open-preferences":
          uiStore.openDialog("preferences");
          return;
        case "toggle-help":
          uiStore.toggleDialog("shortcuts");
          return;
        case "export-mp4":
          uiStore.openDialog("export");
          return;

        /* ---- workspace ---- */
        case "layout-edit":
        case "layout-review":
        case "layout-minimal":
          uiStore.setPreset(actionId.replace("layout-", "") as "edit" | "review" | "minimal");
          return;
        case "toggle-waveforms":
          setPrefs({ showWaveforms: !prefs.showWaveforms });
          return;

        /* ---- document ---- */
        case "new-project": {
          try {
            const fresh = editorStore.newProject(`Untitled ${new Date().toLocaleTimeString()}`);
            saveProjectLocal(fresh);
            editorStore.setBinAssets([]);
            loadedId.current = fresh.id;
            setLoadState("ready");
            ok("Started a new project");
            void navigate({ to: "/editor", search: { id: fresh.id } });
          } catch (error) {
            fail("New project", error);
          }
          return;
        }
        case "import-json":
          fileInputRef.current?.click();
          return;
        case "export-json": {
          if (!docProject) return;
          downloadBlob(
            new Blob([exportProjectJSON(docProject)], { type: "application/json" }),
            `${slug(docProject.name)}.vicut.json`,
            "Exported project JSON",
          );
          return;
        }
        case "export-edl": {
          if (!docProject) return;
          downloadBlob(
            new Blob([renderPlanToEDL(buildRenderPlan(docProject))], { type: "text/plain" }),
            `${slug(docProject.name)}.edl.txt`,
            "Exported edit decision list",
          );
          return;
        }
        case "export-webm":
          exportWebm();
          return;

        /* ---- transport (the monitor owns playback + audio) ---- */
        case "play-pause":
          if (!dispatchTransport("togglePlay")) {
            uiStore.pushToast({
              message: "Playback is unavailable until a project is loaded",
              tone: "warning",
            });
          }
          return;
        case "stop":
          dispatchTransport("stop");
          return;
        case "step-back":
          dispatchTransport("step", -1);
          return;
        case "step-forward":
          dispatchTransport("step", 1);
          return;
        case "seek-start":
          dispatchTransport("seekToStart");
          return;
        case "seek-end":
          dispatchTransport("seekToEnd");
          return;

        /* ---- history ---- */
        case "undo":
          if (!editorStore.undo()) uiStore.pushToast({ message: "Nothing to undo", tone: "info" });
          return;
        case "redo":
          if (!editorStore.redo()) uiStore.pushToast({ message: "Nothing to redo", tone: "info" });
          return;

        /* ---- selection + clipboard ---- */
        case "select-all": {
          if (!docProject) return;
          const ids: string[] = [];
          for (const track of [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio]) {
            for (const clip of track.clips) ids.push(clip.id);
          }
          editorStore.selectClips(ids);
          return;
        }
        case "clear-selection":
          editorStore.clearSelection();
          return;
        case "copy":
          try {
            const n = editorStore.copySelection();
            uiStore.pushToast({ message: n > 0 ? `Copied ${n} clip(s)` : "Nothing selected to copy", tone: "info" });
          } catch (error) {
            fail("Copy", error);
          }
          return;
        case "cut":
          try {
            const n = editorStore.cutSelection();
            uiStore.pushToast({ message: n > 0 ? `Cut ${n} clip(s)` : "Nothing selected to cut", tone: "info" });
          } catch (error) {
            fail("Cut", error);
          }
          return;
        case "paste":
          try {
            editorStore.pasteClipboard();
            ok("Pasted at playhead");
          } catch (error) {
            fail("Paste", error);
          }
          return;
        case "duplicate":
          try {
            editorStore.duplicateSelection();
            ok("Duplicated selection");
          } catch (error) {
            fail("Duplicate", error);
          }
          return;
        case "delete-selection": {
          const ids = editorStore.getDocSnapshot().selectedClipIds;
          if (ids.length === 0) return;
          try {
            editorStore.deleteSelection();
            ok(`Deleted ${ids.length} clip(s)`);
          } catch (error) {
            fail("Delete", error);
          }
          return;
        }

        /* ---- editing ---- */
        case "split-at-playhead": {
          const primary = (() => {
            if (!docProject || !state.selectedClipId) return null;
            for (const track of [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio]) {
              if (track.clips.some((c) => c.id === state.selectedClipId)) {
                return { trackId: track.id, clipId: state.selectedClipId };
              }
            }
            return null;
          })();
          if (!primary) {
            uiStore.pushToast({ message: "Select a clip to split at the playhead", tone: "warning" });
            return;
          }
          try {
            editorStore.splitClipAt(primary.trackId, primary.clipId);
            ok("Split at playhead");
          } catch (error) {
            fail("Split", error);
          }
          return;
        }
        case "add-overlay-track":
          if (!docProject) return;
          try {
            editorStore.addTrack({ kind: "overlay", name: `Overlay ${docProject.tracks.overlay.length + 1}` });
            ok("Overlay lane added");
          } catch (error) {
            fail("Add track", error);
          }
          return;
        case "add-audio-track":
          if (!docProject) return;
          try {
            editorStore.addTrack({ kind: "audio", name: `Audio ${docProject.tracks.audio.length + 1}` });
            ok("Audio lane added");
          } catch (error) {
            fail("Add track", error);
          }
          return;

        /* ---- markers + navigation ---- */
        case "add-marker":
          try {
            editorStore.addMarker();
            ok("Marker added");
          } catch (error) {
            fail("Marker", error);
          }
          return;
        case "prev-marker": {
          if (!docProject) return;
          const prev = prevMarker(docProject, state.playhead);
          if (prev) editorStore.setPlayhead(prev.time);
          else uiStore.pushToast({ message: "No earlier marker", tone: "info" });
          return;
        }
        case "next-marker": {
          if (!docProject) return;
          const next = nextMarker(docProject, state.playhead);
          if (next) editorStore.setPlayhead(next.time);
          else uiStore.pushToast({ message: "No later marker", tone: "info" });
          return;
        }
        case "prev-edit": {
          if (!docProject) return;
          const prev = prevEditPoint(docProject, state.playhead);
          if (prev !== undefined) editorStore.setPlayhead(prev);
          else uiStore.pushToast({ message: "No earlier edit point", tone: "info" });
          return;
        }
        case "next-edit": {
          if (!docProject) return;
          const next = nextEditPoint(docProject, state.playhead);
          if (next !== undefined) editorStore.setPlayhead(next);
          else uiStore.pushToast({ message: "No later edit point", tone: "info" });
          return;
        }

        case "roll-edit": {
          if (!docProject) return;
          const selection = editorStore.getDocSnapshot().selectedClipIds;
          if (selection.length === 0) {
            uiStore.pushToast({ message: "Select a clip to roll edit", tone: "warning" });
            return;
          }
          const clipId = selection[selection.length - 1];
          for (const track of [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio]) {
            const clip = track.clips.find((c) => c.id === clipId);
            if (clip) {
              try {
                editorStore.rollEdit(track.id, clipId, state.playhead);
                uiStore.pushToast({ message: "Roll edit", tone: "success" });
              } catch (error) {
                uiStore.pushToast({ message: error instanceof Error ? error.message : "Roll edit failed", tone: "error" });
              }
              break;
            }
          }
          return;
        }
        case "slip-edit": {
          // MISSION 38 — slip/slide need an explicit delta (Inspector ▸ Clip
          // computes one from its nudge buttons). A 0-delta call is a no-op
          // that previously toasted success while changing nothing.
          uiStore.pushToast({ message: "Slip amount lives in Inspector ▸ Clip (select a clip there)", tone: "info" });
          return;
        }
        case "slide-edit": {
          uiStore.pushToast({ message: "Slide amount lives in Inspector ▸ Clip (select a clip there)", tone: "info" });
          return;
        }
        case "ripple-trim-start": {
          if (!docProject) return;
          const selection = editorStore.getDocSnapshot().selectedClipIds;
          if (selection.length === 0) {
            uiStore.pushToast({ message: "Select a clip to ripple trim", tone: "warning" });
            return;
          }
          const clipId = selection[selection.length - 1];
          for (const track of [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio]) {
            const clip = track.clips.find((c) => c.id === clipId);
            if (clip) {
              try {
                editorStore.rippleTrimStart(track.id, clipId, state.playhead);
                uiStore.pushToast({ message: "Ripple trim start", tone: "success" });
              } catch (error) {
                uiStore.pushToast({ message: error instanceof Error ? error.message : "Ripple trim failed", tone: "error" });
              }
              break;
            }
          }
          return;
        }
        case "ripple-trim-end": {
          if (!docProject) return;
          const selection = editorStore.getDocSnapshot().selectedClipIds;
          if (selection.length === 0) {
            uiStore.pushToast({ message: "Select a clip to ripple trim", tone: "warning" });
            return;
          }
          const clipId = selection[selection.length - 1];
          for (const track of [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio]) {
            const clip = track.clips.find((c) => c.id === clipId);
            if (clip) {
              try {
                editorStore.rippleTrimEnd(track.id, clipId, state.playhead);
                uiStore.pushToast({ message: "Ripple trim end", tone: "success" });
              } catch (error) {
                uiStore.pushToast({ message: error instanceof Error ? error.message : "Ripple trim failed", tone: "error" });
              }
              break;
            }
          }
          return;
        }

        /* ---- inspector navigation ---- */
        case "focus-advanced-edits":
          uiStore.setInspectorTab("clip");
          return;
        case "focus-project-settings":
        case "focus-canvas-background":
          uiStore.setInspectorTab("project");
          return;
        case "focus-transitions":
          uiStore.setInspectorTab("transitions");
          return;

        case "zoom-in":
          editorStore.setZoom(state.pxPerSecond * 1.25);
          return;
        case "zoom-out":
          editorStore.setZoom(state.pxPerSecond / 1.25);
          return;
        case "toggle-snap":
          editorStore.setSnap(!state.snap);
          uiStore.pushToast({ message: state.snap ? "Snapping off" : "Snapping on", tone: "info", ttlMs: 1500 });
          return;
        case "zoom-fit":
          editorStore.setZoom(state.pxPerSecond * 1.25); // temporary - will implement proper fit logic
          return;
        case "fit-timeline":
          if (!docProject) return;
          {
            const duration = getProjectDuration(docProject);
            if (duration > 0) {
              const targetPxPerSec = Math.max(50, Math.min(1000, window.innerWidth / (duration / TICKS_PER_SECOND)));
              editorStore.setZoom(targetPxPerSec);
            }
            ok("Fitted timeline to project");
          }
          return;
        case "fit-preview":
          // The preview panel handles its own fit logic via its internal state
          uiStore.pushToast({ message: "Fit preview not yet implemented", tone: "info" });
          return;
        case "nudge-left": {
          if (!docProject) return;
          const ids = editorStore.getDocSnapshot().selectedClipIds;
          if (ids.length === 0) return;
          try {
            for (const clipId of ids) {
              for (const track of [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio]) {
                const clip = track.clips.find((c) => c.id === clipId);
                if (clip) {
                  editorStore.moveClip(track.id, clipId, clip.start - TICKS_PER_SECOND / 24); // 1 frame at 24fps
                  break;
                }
              }
            }
            ok(`Nudged ${ids.length} clip(s) left`);
          } catch (error) {
            fail("Nudge left", error);
          }
          return;
        }
        case "nudge-right": {
          if (!docProject) return;
          const ids = editorStore.getDocSnapshot().selectedClipIds;
          if (ids.length === 0) return;
          try {
            for (const clipId of ids) {
              for (const track of [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio]) {
                const clip = track.clips.find((c) => c.id === clipId);
                if (clip) {
                  editorStore.moveClip(track.id, clipId, clip.start + TICKS_PER_SECOND / 24);
                  break;
                }
              }
            }
            ok(`Nudged ${ids.length} clip(s) right`);
          } catch (error) {
            fail("Nudge right", error);
          }
          return;
        }
        case "nudge-up": {
          if (!docProject) return;
          const ids = editorStore.getDocSnapshot().selectedClipIds;
          if (ids.length === 0) return;
          try {
            for (const clipId of ids) {
              for (const track of [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio]) {
                const clip = track.clips.find((c) => c.id === clipId);
                if (clip) {
                  const tracks = [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio];
                  const currentIndex = tracks.findIndex((t) => t.id === track.id);
                  if (currentIndex > 0) {
                    const targetTrack = tracks[currentIndex - 1];
                    if (areKindsCompatible(track.kind, targetTrack.kind)) {
                      editorStore.moveClipToTrack(track.id, clipId, targetTrack.id);
                    }
                  }
                  break;
                }
              }
            }
            ok(`Nudged ${ids.length} clip(s) up`);
          } catch (error) {
            fail("Nudge up", error);
          }
          return;
        }
        case "nudge-down": {
          if (!docProject) return;
          const ids = editorStore.getDocSnapshot().selectedClipIds;
          if (ids.length === 0) return;
          try {
            for (const clipId of ids) {
              for (const track of [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio]) {
                const clip = track.clips.find((c) => c.id === clipId);
                if (clip) {
                  const tracks = [docProject.tracks.main, ...docProject.tracks.overlay, ...docProject.tracks.audio];
                  const currentIndex = tracks.findIndex((t) => t.id === track.id);
                  if (currentIndex < tracks.length - 1) {
                    const targetTrack = tracks[currentIndex + 1];
                    if (areKindsCompatible(track.kind, targetTrack.kind)) {
                      editorStore.moveClipToTrack(track.id, clipId, targetTrack.id);
                    }
                  }
                  break;
                }
              }
            }
            ok(`Nudged ${ids.length} clip(s) down`);
          } catch (error) {
            fail("Nudge down", error);
          }
          return;
        }
        default:
          uiStore.pushToast({ message: `Unknown command: ${actionId}`, tone: "warning" });
      }
    },
    [downloadBlob, exportWebm, navigate, prefs.showWaveforms, setPrefs, slug],
  );

  /* ------------------------------------------------------------------ */
  /* keyboard map                                                        */
  /* ------------------------------------------------------------------ */
  useEffect(() => {
    function onKey(event: KeyboardEvent): void {
      const target = event.target as HTMLElement | null;
      const dialogOpen = uiStore.getSnapshot().dialog !== "none";
      // Dialogs own Escape (ShellDialogs) and every other key while open.
      if (dialogOpen) return;
      const matched = matchShortcut({
        key: event.key,
        ctrlKey: event.ctrlKey,
        metaKey: event.metaKey,
        shiftKey: event.shiftKey,
        altKey: event.altKey,
      });
      if (!matched) return;
      const editable = isEditableTarget(target);
      const mod = event.ctrlKey || event.metaKey;
      // Single-key shortcuts stay out of inputs; mod chords still work.
      if (editable && !mod) return;
      // Frame steps need engine glue (playing) + shift-second jumps.
      if (matched === "step-back" || matched === "step-forward") {
        event.preventDefault();
        const state = editorStore.getState();
        const docProject = state.project;
        if (!docProject) return;
        const dir = matched === "step-back" ? -1 : 1;
        if (event.shiftKey) {
          editorStore.setPlayhead(state.playhead + dir * secondsToTicks(1));
        } else {
          // Route through the monitor so an active audio engine stays glued.
          dispatchTransport("step", dir as -1 | 1);
        }
        return;
      }
      // Delete with an empty selection is a no-op (never hijack Backspace nav).
      if (matched === "delete-selection" && editorStore.getDocSnapshot().selectedClipIds.length === 0) {
        return;
      }
      event.preventDefault();
      runCommand(matched);
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [runCommand]);

  /* ------------------------------------------------------------------ */
  /* load-state screens                                                  */
  /* ------------------------------------------------------------------ */
  if (loadState === "missing") {
    return (
      <ProjectScreen title="Project not found">
        <FriendlyError
          error={new Error(
            `No saved project with id ${id ?? "(unknown)"} exists in this browser. Nothing was created or overwritten.`,
          )}
        />
        <div className="mt-3 flex flex-wrap gap-2">
          <Button
            onClick={() => {
              const fresh = editorStore.newProject("Untitled project");
              try {
                saveProjectLocal(fresh);
              } catch (error) {
                uiStore.pushToast({
                  message: error instanceof Error ? error.message : "Save failed",
                  tone: "error",
                });
                return;
              }
              editorStore.setBinAssets([]);
              void navigate({ to: "/editor", search: { id: fresh.id } });
            }}
          >
            Create a new project
          </Button>
          <Button variant="ghost" render={<Link to="/" />}>
            ← Projects
          </Button>
        </div>
      </ProjectScreen>
    );
  }

  if (loadState === "corrupt") {
    return (
      <ProjectScreen title="Saved project is unreadable">
        <FriendlyError
          error={new Error(
            `Project ${id ?? "(unknown)"} failed to load and was left untouched${
              corruptReason ? `: ${corruptReason}` : "."
            } ${recoveryAvailable ? "A last known valid version is available." : "No recoverable version was found."}`,
          )}
        />
        <div className="mt-3 flex flex-wrap gap-2">
          {recoveryAvailable ? (
            <Button
              onClick={() => {
                if (!id) return;
                const recovered = loadLastGoodLocal(id);
                if (!recovered) {
                  uiStore.pushToast({ message: "Recovery snapshot is no longer valid", tone: "warning" });
                  setRecoveryAvailable(false);
                  return;
                }
                try {
                  editorStore.loadProject(recovered);
                  saveProjectLocal(recovered);
                } catch (error) {
                  uiStore.pushToast({
                    message: error instanceof Error ? error.message : "Recovery failed",
                    tone: "error",
                  });
                  return;
                }
                loadedId.current = id;
                setLoadState("ready");
                setRecoveryAvailable(false);
                void loadBin(id);
                uiStore.pushToast({ message: "Restored last good version", tone: "success" });
              }}
            >
              Restore last good version
            </Button>
          ) : null}
          <Button
            variant="secondary"
            onClick={() => {
              const fresh = editorStore.newProject("Untitled project");
              try {
                saveProjectLocal(fresh);
              } catch (error) {
                uiStore.pushToast({
                  message: error instanceof Error ? error.message : "Save failed",
                  tone: "error",
                });
                return;
              }
              editorStore.setBinAssets([]);
              setLoadState("ready");
              uiStore.pushToast({
                message: "Started a fresh project (corrupt data preserved in storage)",
                tone: "info",
              });
            }}
          >
            Discard and start fresh
          </Button>
          <Button variant="ghost" render={<Link to="/" />}>
            ← Projects
          </Button>
        </div>
      </ProjectScreen>
    );
  }

  if (!project) {
    return (
      <ProjectScreen title="VICUT">
        {loadState === "loading" ? (
          <div role="status" aria-live="polite" className="flex items-center gap-2 text-sm text-muted-foreground">
            <Spinner />
            Loading project…
          </div>
        ) : (
          <EmptyStateShell />
        )}
      </ProjectScreen>
    );
  }

  /* ------------------------------------------------------------------ */
  /* the shell                                                           */
  /* ------------------------------------------------------------------ */
  return (
    <>
      <EditorShell
        project={project}
        saveStatus={saveStatus}
        onCommand={runCommand}
        onNotice={notice}
        onTogglePlay={() => {
          if (!dispatchTransport("togglePlay")) {
            uiStore.pushToast({ message: "Playback is unavailable until a project is loaded", tone: "warning" });
          }
        }}
        {...(retrySave ? { onRetrySave: retrySave } : {})}
        onBackup={() => runCommand("export-json")}
        showWaveforms={prefs.showWaveforms}
        prefs={prefs}
        onPatchPrefs={setPrefs}
      />
      {/* Screen-reader channel for panel notices (toasts are visual). */}
      <LiveNotice message={null} />
      <input
        ref={fileInputRef}
        type="file"
        accept="application/json"
        hidden
        aria-hidden="true"
        onChange={async (event) => {
          const file = event.target.files?.[0];
          event.target.value = "";
          if (!file) return;
          try {
            editorStore.loadProject(importProjectJSON(await file.text()));
            uiStore.pushToast({ message: "Imported project", tone: "success" });
          } catch (error) {
            uiStore.pushToast({
              message: error instanceof Error ? error.message : "Invalid project file",
              tone: "error",
            });
          }
        }}
      />
    </>
  );
}

/** Shared chrome for the pre-editor states (loading/missing/corrupt/no project). */
function ProjectScreen({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div className="flex min-h-dvh items-center justify-center bg-[var(--vicut-app)] p-6 text-foreground">
      <div className="w-full max-w-xl rounded-lg border border-[var(--vicut-chrome-line)] bg-[var(--vicut-panel)] p-5">
        <div className="mb-3 flex items-center gap-2">
          <img src="/favicon.svg" alt="" width={22} height={22} />
          <h1 className="m-0 text-[15px] font-semibold tracking-[0.12em]">{title}</h1>
        </div>
        {children}
      </div>
    </div>
  );
}

function EmptyStateShell() {
  return (
    <EmptyHeader>
      <EmptyMedia variant="icon">
        <Film size={16} />
      </EmptyMedia>
      <EmptyTitle>No project loaded</EmptyTitle>
      <EmptyDescription>Create a project to start cutting — nothing was lost.</EmptyDescription>
      <div className="mt-3 flex flex-wrap gap-2">
        <Button
          onClick={() => {
            try {
              const fresh = editorStore.newProject("Untitled project");
              saveProjectLocal(fresh);
              uiStore.pushToast({ message: `Created ${fresh.id.slice(0, 8)}…`, tone: "success" });
            } catch (error) {
              uiStore.pushToast({
                message: error instanceof Error ? error.message : "Save failed",
                tone: "error",
              });
            }
          }}
        >
          <FolderPlus size={13} />
          New project
        </Button>
        <Button variant="ghost" render={<Link to="/" />}>
          All projects
        </Button>
      </div>
    </EmptyHeader>
  );
}