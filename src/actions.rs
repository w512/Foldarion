//! OS-level side effects triggered from the UI: reveal a path in the platform
//! file manager and move a path to the trash. Kept out of the render code so the
//! treemap stays a pure view.

use std::path::Path;
use std::process::Command;

/// Opens the platform file manager with `path` revealed/selected. Best-effort:
/// any failure (no file manager, spawn error) is ignored — this is a convenience
/// action, never critical.
pub fn reveal_in_file_manager(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        launch(Command::new("open").arg("-R").arg(path));
    }
    #[cfg(target_os = "windows")]
    {
        // `explorer /select,<path>` must be a single argument, with the path
        // quoted so a comma inside it is not taken as a separator. `raw_arg`
        // keeps our quotes as-is (plain `arg` would re-escape them); `"`
        // itself cannot occur in Windows file names.
        use std::os::windows::process::CommandExt;
        launch(Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // xdg-open has no "select" concept, so open the containing directory.
        let target = path.parent().unwrap_or(path);
        launch(Command::new("xdg-open").arg(target));
    }
}

/// Starts a helper program without waiting for it here. A background thread
/// collects its exit status; otherwise it would linger as a zombie process on
/// Unix until the app quits.
fn launch(command: &mut Command) {
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// Outcome of [`confirm_and_trash`]. A failure carries a user-facing message —
/// the caller must surface it, never swallow it.
pub enum TrashOutcome {
    /// The user dismissed the confirmation dialog; nothing was done.
    Cancelled,
    /// The item is in the trash.
    Trashed,
    /// The delete failed (permissions, file in use, …).
    Failed(String),
}

/// Asks for confirmation (native dialog) and, if granted, moves `path` to the
/// trash. Never uses `fs::remove`: user-facing deletes go to the trash.
pub fn confirm_and_trash(path: &Path) -> TrashOutcome {
    let confirmed = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title("Move to trash")
        .set_description(format!(
            "Move this item to the trash?\n\n{}",
            path.display()
        ))
        .set_buttons(rfd::MessageButtons::OkCancel)
        .show();

    if confirmed != rfd::MessageDialogResult::Ok {
        return TrashOutcome::Cancelled;
    }
    match trash::delete(path) {
        Ok(()) => TrashOutcome::Trashed,
        Err(e) => TrashOutcome::Failed(format!(
            "Could not move \"{}\" to the trash: {e}",
            path.display()
        )),
    }
}
