import { useEffect, type ReactNode } from "react";
import {
  uiStore,
  type DialogRoute,
  type Preferences,
} from "#/lib/editor/index.ts";
import { useUiState } from "../useUiState.ts";
import { CommandPalette } from "../CommandPalette.tsx";
import { PreferencesDialog } from "../PreferencesDialog.tsx";
import { ExportMp4Panel } from "../ExportMp4Panel.tsx";
import { ShortcutSheet } from "./ShortcutSheet.tsx";
import { ModalFrame } from "./ModalFrame.tsx";

/**
 * Mission 33 — single dialog mount point.
 *
 * Previously the palette, preferences, keyboard help and the MP4 exporter were
 * scattered: the first three were rendered by the route while the exporter was an
 * inline block that pushed the workspace down. All four now route through the UI
 * store's `dialog` field, so only one overlay can be open at a time and Escape
 * handling lives in one place.
 */
export function ShellDialogs({
  onCommand,
  prefs,
  onPatchPrefs,
  onNotice,
  children,
}: {
  onCommand: (commandId: string) => void;
  prefs: Preferences;
  onPatchPrefs: (patch: Partial<Preferences>) => void;
  onNotice: (message: string) => void;
  /** Extra overlays (tests, future dialogs). */
  children?: ReactNode;
}) {
  const dialog = useUiState().dialog;

  // Escape closes the top-most dialog. Registered here (not per dialog) so the
  // priority order between palette/preferences/help is defined in one place.
  useEffect(() => {
    if (dialog === "none") return;
    const onKey = (event: KeyboardEvent): void => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      uiStore.closeDialog();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dialog]);

  return (
    <>
      <CommandPalette
        open={dialog === "palette"}
        onOpenChange={(open) => (open ? uiStore.openDialog("palette") : uiStore.closeDialog())}
        onRun={onCommand}
      />
      <PreferencesDialog
        open={dialog === "preferences"}
        prefs={prefs}
        onPatch={onPatchPrefs}
        onClose={() => uiStore.closeDialog()}
      />
      {dialog === "shortcuts" ? <ShortcutSheet onClose={() => uiStore.closeDialog()} /> : null}
      {dialog === "export" ? (
        <ModalFrame title="Export MP4" onClose={() => uiStore.closeDialog()} width="max-w-3xl">
          <ExportMp4Panel onNotice={onNotice} />
        </ModalFrame>
      ) : null}
      {children}
    </>
  );
}

export type { DialogRoute };