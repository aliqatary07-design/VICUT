//! Desktop actions — every menu item and shortcut dispatches one of these.
//!
//! Handled centrally in [`crate::shell::Shell`] via `window.on_action`, so
//! buttons, menus, and keys share one code path per command (same rule as
//! the web `runPaletteAction` dispatcher).

use gpui::actions;

actions!(
    vicut,
    [
        OpenProject,
        SaveProject,
        SaveProjectAs,
        ImportMedia,
        ExportEdl,
        ExportPlanJson,
        ExportMp4,
        CancelExport,
        PlayPause,
        PlayOnly,
        PausePlayback,
        Stop,
        SplitAtPlayhead,
        DeleteSelected,
        RippleDelete,
        DuplicateClip,
        Undo,
        Redo,
        SeekStart,
        SeekEnd,
        StepBack,
        StepForward,
        SeekBackSecond,
        SeekForwardSecond,
        PrevEdit,
        NextEdit,
        AddMarker,
        ToggleSnap,
        ZoomIn,
        ZoomOut,
        // Phase 3 direct manipulation / palette / tools
        ToggleCommandPalette,
        NextMarker,
        PrevMarker,
        ToolSelect,
        ToolRazor,
        ToolRipple,
        ToolRoll,
        ToolSlip,
        ToolSlide,
        LinkSelected,
        UnlinkSelected,
        // TextInput editing (bound in the "TextInput" key context only)
        TextBackspace,
        TextDelete,
        TextLeft,
        TextRight,
        TextSelectLeft,
        TextSelectRight,
        TextSelectAll,
        TextHome,
        TextEnd,
        TextPaste,
        TextCut,
        TextCopy,
        TextCommit,
        TextCancel,
    ]
);
