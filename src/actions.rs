//! OS-level side effects triggered from the UI: reveal a path in the platform
//! file manager and move a path to the trash. Kept out of the render code so the
//! treemap stays a pure view.

use crate::util::truncate_middle;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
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

/// How many items the confirmation dialog lists by name.
const LISTED_ITEMS: usize = 10;

/// Outcome of [`confirm_and_trash`].
pub enum TrashOutcome {
    /// The user dismissed the confirmation dialog; nothing was done.
    Cancelled,
    Done {
        /// Indices of the items that are gone from their place.
        removed: Vec<usize>,
        /// User-facing message if some items are still there — the caller must
        /// surface it, never swallow it.
        error: Option<String>,
    },
}

/// Asks for confirmation (native dialog) and, if granted, moves `paths` to the
/// trash. `total` is their formatted size. The dialog belongs to `window`, or it
/// could open on another monitor. Never uses `fs::remove`:
/// user-facing deletes go to the trash.
pub fn confirm_and_trash(paths: &[PathBuf], total: &str, window: &eframe::Frame) -> TrashOutcome {
    let confirmed = rfd::MessageDialog::new()
        .set_parent(window)
        .set_level(rfd::MessageLevel::Warning)
        .set_title("Move to trash")
        .set_description(confirmation_text(paths, total))
        .set_buttons(rfd::MessageButtons::OkCancel)
        .show();

    if confirmed != rfd::MessageDialogResult::Ok {
        return TrashOutcome::Cancelled;
    }
    trash_with(paths, |paths| {
        trash::delete_all(paths).map_err(|e| e.to_string())
    })
}

fn confirmation_text(paths: &[PathBuf], total: &str) -> String {
    if let [path] = paths {
        return format!(
            "Move this item ({total}) to the trash?\n\n{}",
            path.display()
        );
    }
    let mut text = format!("Move {} items ({total}) to the trash?\n", paths.len());
    for path in paths.iter().take(LISTED_ITEMS) {
        text.push('\n');
        text.push_str(&truncate_middle(&path.display().to_string(), 70));
    }
    if paths.len() > LISTED_ITEMS {
        text.push_str(&format!("\n…and {} more", paths.len() - LISTED_ITEMS));
    }
    text
}

/// Runs `delete` on the paths that exist and reports what is really gone. A
/// batch may fail halfway without telling which items were already moved, so
/// the file system is asked instead of trusting the result alone.
fn trash_with(
    paths: &[PathBuf],
    delete: impl FnOnce(&[&PathBuf]) -> Result<(), String>,
) -> TrashOutcome {
    let is_gone = |path: &Path| {
        // Not `exists()`: that follows symlinks and hides access errors.
        path.symlink_metadata()
            .is_err_and(|e| e.kind() == ErrorKind::NotFound)
    };
    let present: Vec<&PathBuf> = paths.iter().filter(|p| !is_gone(p)).collect();
    let result = if present.is_empty() {
        Ok(())
    } else {
        delete(&present)
    };

    let (removed, left): (Vec<usize>, Vec<usize>) =
        (0..paths.len()).partition(|&i| is_gone(&paths[i]));
    let error = left.first().map(|&first| {
        let reason = result
            .err()
            .unwrap_or_else(|| "the system did not move it".into());
        let what = if paths.len() == 1 {
            format!("\"{}\"", paths[first].display())
        } else {
            format!("{} of {} items", left.len(), paths.len())
        };
        format!("Could not move {what} to the trash: {reason}")
    });
    TrashOutcome::Done { removed, error }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_batch_that_fails_halfway_reports_what_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = ["a", "already-gone", "b", "c"]
            .iter()
            .map(|name| dir.path().join(name))
            .collect();
        for i in [0, 2, 3] {
            fs::write(&paths[i], "x").unwrap();
        }

        let outcome = trash_with(&paths, |present| {
            assert_eq!(present.len(), 3, "missing files must not be passed on");
            fs::remove_file(present[0]).unwrap();
            Err("no permission".into())
        });
        let TrashOutcome::Done { removed, error } = outcome else {
            panic!("not cancelled");
        };
        assert_eq!(removed, [0, 1]);
        let error = error.unwrap();
        assert!(error.contains("2 of 4") && error.contains("no permission"));
    }

    #[test]
    fn confirmation_lists_a_limited_number_of_items() {
        let paths: Vec<PathBuf> = (0..13).map(|i| format!("/dir/{i}").into()).collect();
        let text = confirmation_text(&paths, "5 GiB");
        assert!(text.contains("13 items (5 GiB)"));
        assert!(text.contains("/dir/9") && !text.contains("/dir/10"));
        assert!(text.ends_with("…and 3 more"));
        assert!(confirmation_text(&paths[..1], "1 GiB").contains("this item (1 GiB)"));
    }
}
