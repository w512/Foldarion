//! Whole-app tests: the real window content on a simulated platform, driven by
//! mouse and keyboard events.

use super::*;
use crate::model::Tree;
use crate::scan::ScanHandle;
use crate::state::Scanning;
use crate::ui::category::Category;
use gpui_kit::test::{TestQueryExt, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, App, Bounds, Entity, ExternalPaths, FileDropEvent, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext, WindowOptions, point, px,
    size,
};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

type Opened = Rc<RefCell<Option<(AnyWindowHandle, Entity<FoldarionApp>)>>>;

/// Opens the window the way `main` does. The result is there once the
/// executor has run.
fn open_window(settings: Settings, cx: &mut App) -> Opened {
    gpui_kit::init(cx);
    let opened = Opened::default();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Default::default(),
            size: size(px(1000.0), px(700.0)),
        })),
        ..Default::default()
    };
    let window = gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| FoldarionApp::new(settings, None, window, cx))
    });
    let result = opened.clone();
    cx.spawn(async move |_| *result.borrow_mut() = Some(window.await.unwrap()))
        .detach();
    opened
}

/// The scan runs on a real thread, so wait in real time.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "{what} did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Harness {
    app: Entity<FoldarionApp>,
    cx: &'static mut VisualTestContext,
}

impl Harness {
    fn idle(cx: &mut TestAppContext) -> Self {
        let opened = cx.update(|cx| open_window(Settings::default(), cx));
        cx.run_until_parked();
        let (window, app) = opened.borrow_mut().take().unwrap();
        let cx = VisualTestContext::from_window(window, cx).into_mut();
        Self { app, cx }
    }

    /// An app that has scanned `root`.
    fn loaded(root: &Path, cx: &mut TestAppContext) -> Self {
        let mut h = Self::idle(cx);
        h.scan(root);
        h
    }

    fn update<R>(
        &mut self,
        f: impl FnOnce(&mut FoldarionApp, &mut Window, &mut Context<FoldarionApp>) -> R,
    ) -> R {
        let app = self.app.clone();
        let result = self
            .cx
            .update(|window, cx| app.update(cx, |app, cx| f(app, window, cx)));
        self.cx.run_until_parked();
        result
    }

    fn start_scan(&mut self, root: &Path) {
        let root = root.to_path_buf();
        self.update(|app, window, cx| app.start_scan(root, window, cx));
    }

    fn scan(&mut self, root: &Path) {
        self.start_scan(root);
        self.finish_scan();
        self.update(|app, _, _| assert_eq!(app.session.last_error, None));
    }

    fn finish_scan(&mut self) {
        wait_until("the scan", || {
            self.update(|app, _, cx| {
                app.session.poll();
                cx.notify();
                !matches!(app.session.state, AppState::Scanning(_))
            })
        });
    }

    /// Asks for a rescan of `id` and waits until it is in place.
    fn rescan(&mut self, id: NodeId) {
        self.update(|app, _, cx| app.rescan(id, cx));
        wait_until("the rescan", || {
            self.update(|app, _, cx| {
                app.session.poll();
                cx.notify();
                app.session.loaded().unwrap().rescans.is_empty()
            })
        });
    }

    fn with<R>(&mut self, f: impl FnOnce(&mut Loaded) -> R) -> R {
        self.update(|app, _, cx| {
            cx.notify();
            f(app.session.loaded_mut().expect("no tree loaded"))
        })
    }

    /// Open folder and selection.
    fn at(&mut self) -> (NodeId, Option<NodeId>) {
        self.with(|loaded| (loaded.current, loaded.selected))
    }

    fn find(&mut self, name: &str) -> NodeId {
        self.with(|loaded| find(&loaded.tree, name))
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
    }

    fn click_with(&mut self, at: Point<Pixels>, modifiers: Modifiers, click_count: usize) {
        self.cx.simulate_mouse_move(at, None, modifiers);
        self.press(at, MouseButton::Left, modifiers, click_count);
    }

    fn press(
        &mut self,
        position: Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
        click_count: usize,
    ) {
        self.cx.simulate_event(MouseDownEvent {
            position,
            modifiers,
            button,
            click_count,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            position,
            modifiers,
            button,
            click_count,
        });
    }

    fn click(&mut self, at: Point<Pixels>) {
        self.click_with(at, Modifiers::default(), 1);
    }

    /// The middle of a block on the map.
    fn block(&mut self, id: NodeId) -> Point<Pixels> {
        self.update(|app, _, _| app.layout.center_of(id))
            .expect("the block is on the map")
    }

    /// The middle of a row in the folder tree.
    fn row(&mut self, id: NodeId) -> Point<Pixels> {
        self.cx
            .update(|window, _| window.find(("row", id as usize)).bounds().center())
    }

    fn shows(&mut self, id: &'static str) -> bool {
        self.cx.update(|window, _| window.try_find(id).is_some())
    }

    fn click_on(&mut self, id: &'static str) {
        let at = self
            .cx
            .update(|window, _| window.find(id).bounds().center());
        self.click(at);
    }

    fn click_item(&mut self, label: &str) {
        let at = self
            .cx
            .update(|window, _| window.find_by_label(label).bounds().center());
        self.click(at);
    }
}

fn find(tree: &Tree, name: &str) -> NodeId {
    tree.nodes.iter().position(|n| &*n.name == name).unwrap() as NodeId
}

/// A folder with a big subfolder and a number of small files.
fn sample_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("sub/x"), vec![0; 90_000]).unwrap();
    for i in 0..20 {
        std::fs::write(dir.path().join(format!("f{i}")), vec![0; 1000]).unwrap();
    }
    dir
}

#[gpui_kit::test]
fn rescan_with_a_smaller_tree_drops_the_old_layout(cx: &mut TestAppContext) {
    let big = sample_dir();
    let mut h = Harness::loaded(big.path(), cx);
    let small = tempfile::tempdir().unwrap();
    std::fs::write(small.path().join("only"), b"abc").unwrap();
    h.cx.simulate_mouse_move(point(px(600.0), px(400.0)), None, Modifiers::default());
    h.scan(small.path());
    assert_eq!(h.with(|loaded| loaded.tree.nodes.len()), 2);
    let only = h.find("only");
    let at = h.block(only);
    h.click(at);
    assert_eq!(h.at(), (0, Some(only)));
}

#[gpui_kit::test]
fn dead_scan_thread_is_reported_instead_of_scanning_forever(cx: &mut TestAppContext) {
    let mut h = Harness::idle(cx);
    let (tx, rx) = crossbeam_channel::unbounded();
    h.update(|app, _, cx| {
        app.session.state = AppState::Scanning(Scanning {
            handle: ScanHandle::from_receiver(rx),
            files: 0,
            current: PathBuf::new(),
            started: Instant::now(),
            previous: None,
        });
        app.keep_polling(cx);
    });
    h.cx.executor().advance_clock(POLL_INTERVAL * 2);
    h.update(|app, _, _| assert!(matches!(app.session.state, AppState::Scanning(_))));

    drop(tx); // what a panicking scan thread does
    h.cx.executor().advance_clock(POLL_INTERVAL * 2);
    h.update(|app, _, _| {
        assert!(matches!(app.session.state, AppState::Idle));
        assert!(app.session.last_error.is_some());
    });
}

#[gpui_kit::test]
fn cancelling_or_failing_a_scan_brings_the_previous_map_back(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    let entries = h.with(|loaded| loaded.entries);
    let sub = h.find("sub");
    h.with(|loaded| loaded.open(sub));

    // Cancelled with Esc, also after one scan replaced another.
    h.start_scan(&dir.path().join("sub"));
    h.start_scan(&dir.path().join("sub"));
    h.keys("escape");
    assert_eq!(h.at(), (sub, None));
    h.update(|app, _, _| assert_eq!(app.settings.last_dir.as_deref(), Some(dir.path())));

    // Failed: the map is back and the error is shown.
    h.start_scan(&dir.path().join("missing"));
    h.finish_scan();
    assert_eq!(h.with(|loaded| loaded.entries), entries);
    assert!(h.shows("error"));
    h.click_on("dismiss");
    assert!(!h.shows("error"));
}

#[gpui_kit::test]
fn clicks_select_open_and_mark(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    let (sub, x, f0) = (h.find("sub"), h.find("x"), h.find("f0"));
    let on_x = h.block(x);
    h.click(on_x);
    assert_eq!(h.at(), (0, Some(x)));

    let on_f0 = h.block(f0);
    h.click_with(on_f0, Modifiers::secondary_key_for_tests(), 1);
    assert_eq!(h.at(), (0, Some(x)), "marking does not select");
    assert_eq!(h.with(|loaded| loaded.marks.ids().to_vec()), [f0]);
    assert!(h.shows("trash-marked"));

    // The strip with the name of the folder, above its file.
    let header = h.update(|app, _, _| {
        let map = app.layout.center_of(sub).unwrap();
        point(map.x, map.y)
    });
    let top = (0..700)
        .map(|y| point(header.x, px(y as f32)))
        .find(|&p| {
            h.update(|app, _, _| app.layout.hit(app.session.loaded().unwrap(), p) == Some(sub))
        })
        .expect("the folder has a header")
        + point(px(0.0), px(6.0));
    h.click(top);
    h.click_with(top, Modifiers::default(), 2);
    assert_eq!(h.at(), (sub, None));
    h.keys("backspace");
    assert_eq!(h.at(), (0, None));
}

/// Cmd on macOS, Ctrl elsewhere.
trait SecondaryKey {
    fn secondary_key_for_tests() -> Self;
}

impl SecondaryKey for Modifiers {
    fn secondary_key_for_tests() -> Self {
        if cfg!(target_os = "macos") {
            Modifiers::command()
        } else {
            Modifiers::control()
        }
    }
}

#[gpui_kit::test]
fn arrow_at_the_edge_keeps_the_selection(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("big"), vec![0; 3000]).unwrap();
    std::fs::write(dir.path().join("small"), vec![0; 1000]).unwrap();
    let mut h = Harness::loaded(dir.path(), cx);
    // The map is wider than tall, so "big" is on the left.
    for (key, expected) in [
        ("right", "big"), // nothing selected yet: start at the biggest
        ("right", "small"),
        ("right", "small"),
        ("left", "big"),
        ("left", "big"),
    ] {
        h.keys(key);
        let expected = h.find(expected);
        assert_eq!(h.at(), (0, Some(expected)));
    }
}

#[gpui_kit::test]
fn context_menu_acts_on_the_clicked_block(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    let f0 = h.find("f0");
    let at = h.block(f0);
    h.press(at, MouseButton::Right, Modifiers::default(), 1);
    assert_eq!(h.at(), (0, Some(f0)));
    // Keys belong to the menu while it is open.
    h.keys("t");
    assert!(!h.with(|loaded| loaded.outline.active));
    h.click_item("Mark for deletion");
    assert_eq!(h.with(|loaded| loaded.marks.ids().to_vec()), [f0]);
    h.update(|app, _, _| assert!(app.menu.is_none()));

    // The window has the keyboard back.
    h.press(at, MouseButton::Right, Modifiers::default(), 1);
    h.keys("escape");
    h.update(|app, _, _| assert!(app.menu.is_none()));
    h.keys("escape");
    assert_eq!(h.at(), (0, None));
}

#[gpui_kit::test]
fn nothing_is_deleted_without_confirmation(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    let f0 = h.find("f0");
    h.with(|loaded| loaded.toggle_mark(f0).unwrap());
    h.click_on("trash-marked");
    assert!(h.cx.has_pending_prompt());
    h.cx.simulate_prompt_answer("Cancel");
    h.cx.run_until_parked();
    assert!(dir.path().join("f0").exists());
    assert_eq!(h.with(|loaded| loaded.marks.ids().to_vec()), [f0]);
}

#[gpui_kit::test]
fn trashed_items_leave_the_tree_together(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    let (sub, f0) = (h.find("sub"), h.find("f0"));
    // Space marks the selected block.
    h.with(|loaded| loaded.selected = Some(f0));
    h.keys("space");
    let request = h.with(|loaded| {
        loaded.toggle_mark(sub).unwrap();
        // Look into the marked folder.
        loaded.open(sub);
        assert_eq!(loaded.marks.ids(), [f0, sub]);
        loaded.trash_request(&[f0, sub])
    });
    assert_eq!(request.size, 91_000);
    // Another scan started while the files were being moved, and is cancelled.
    h.start_scan(dir.path());
    h.update(|app, _, cx| {
        let outcome = actions::TrashOutcome {
            removed: vec![0, 1],
            error: Some("just a test".into()),
        };
        app.session.finish_trash(&request, outcome);
        app.cancel_scan(cx);
        assert_eq!(app.session.last_error.as_deref(), Some("just a test"));
    });
    h.with(|loaded| {
        assert_eq!(loaded.current, 0, "the open folder is gone");
        assert_eq!(loaded.tree.node(0).size, 19 * 1000);
        assert!(loaded.marks.is_empty());
        assert_eq!(loaded.top.len(), 19);
    });
}

#[gpui_kit::test]
fn rescanning_a_folder_keeps_the_view(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let sub_path = dir.path().join("sub");
    std::fs::create_dir(sub_path.join("deep")).unwrap();
    std::fs::write(sub_path.join("deep/y"), vec![0; 500]).unwrap();
    std::fs::write(sub_path.join("gone"), vec![0; 500]).unwrap();
    let mut h = Harness::loaded(dir.path(), cx);
    let [sub, deep, y, gone, f0] = ["sub", "deep", "y", "gone", "f0"].map(|n| h.find(n));
    h.with(|loaded| {
        for mark in [gone, y, f0] {
            loaded.toggle_mark(mark).unwrap();
        }
        loaded.open(deep);
        loaded.selected = Some(y);
    });

    std::fs::remove_file(sub_path.join("gone")).unwrap();
    std::fs::write(sub_path.join("new"), vec![0; 7000]).unwrap();
    h.rescan(sub);

    let [deep, y] = ["deep", "y"].map(|n| h.find(n));
    assert_eq!(h.at(), (deep, Some(y)));
    h.with(|loaded| {
        let tree = &loaded.tree;
        assert_eq!(tree.node(sub).size, 90_000 + 500 + 7000);
        assert_eq!(tree.node(0).size, 90_000 + 500 + 7000 + 20 * 1000);
        let mut marked = loaded.marks.ids().to_vec();
        marked.sort_unstable();
        assert_eq!(marked, [f0, y], "the vanished file is no longer marked");
        // The root, 20 files, "sub", its two files, and "deep" with "y".
        assert_eq!(loaded.entries, 26);
        assert!(loaded.outline.expanded().any(|id| id == deep));
        assert!(loaded.outline.expanded().all(|id| tree.path_is_exact(id)));
    });

    // The open folder disappears: its parent is shown.
    std::fs::remove_dir_all(sub_path.join("deep")).unwrap();
    h.rescan(sub);
    assert_eq!(h.at().0, sub);
    // The rescanned folder itself disappears.
    std::fs::remove_dir_all(&sub_path).unwrap();
    h.rescan(sub);
    assert_eq!(h.at().0, 0);
    assert_eq!(h.with(|loaded| loaded.tree.node(0).size), 20 * 1000);
}

#[gpui_kit::test]
fn deleting_during_a_rescan_does_not_bring_the_file_back(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    let (sub, x) = (h.find("sub"), h.find("x"));
    // This scan has seen "x" already.
    h.with(|loaded| loaded.rescan(sub));
    std::thread::sleep(Duration::from_millis(200));
    std::fs::remove_file(dir.path().join("sub/x")).unwrap();
    h.with(|loaded| loaded.remove_nodes(&[x]));
    h.rescan(sub);
    assert_eq!(h.with(|loaded| loaded.tree.node(sub).size), 0);
}

#[gpui_kit::test]
fn arrow_keys_work_in_the_folder_tree(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    let (sub, x) = (h.find("sub"), h.find("x"));
    h.keys("t");
    // Down to "sub", unfold it, step in, back out, fold it, up to the root.
    h.keys("down");
    assert_eq!(h.at(), (sub, None));
    h.keys("right");
    assert_eq!(h.at(), (sub, None));
    h.keys("right");
    assert_eq!(h.at(), (sub, Some(x)));
    h.keys("left");
    assert_eq!(h.at(), (sub, None));
    h.keys("left down");
    let next = h.at();
    assert!(next.0 == 0 && next.1 != Some(x), "\"sub\" is folded");
    h.keys("up up up");
    assert_eq!(h.at(), (0, None));

    // A click on the map takes the keys back.
    let at = h.block(x);
    h.click(at);
    assert!(!h.with(|loaded| loaded.outline.active));
    h.keys("right");
    assert_ne!(h.at().1, Some(x));
}

#[gpui_kit::test]
fn folder_tree_opens_folders_and_follows_the_map(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    let (sub, x) = (h.find("sub"), h.find("x"));
    let row = h.row(sub);
    h.click(row);
    assert_eq!(h.at(), (sub, None));
    assert!(h.with(|loaded| loaded.outline.active));

    // Selecting inside the folder unfolds it.
    h.with(|loaded| loaded.selected = Some(x));
    h.with(|loaded| loaded.selected = None);
    let row_x = h.row(x);
    h.click(row_x);
    assert_eq!(h.at(), (sub, Some(x)));

    // The arrow folds it without opening anything.
    let unfolded = |h: &mut Harness| h.with(|loaded| loaded.outline.is_expanded(sub));
    let arrow =
        h.cx.update(|window, _| window.find(("arrow", sub as usize)).bounds().center());
    h.click(arrow);
    assert!(!unfolded(&mut h));
    assert_eq!(h.at(), (sub, Some(x)));
    // So does a double click.
    h.click_with(row, Modifiers::default(), 2);
    assert!(unfolded(&mut h));

    // Removing the folder removes its rows.
    h.with(|loaded| loaded.remove_nodes(&[sub]));
    let rows = h.with(|loaded| loaded.outline.rows().len());
    assert_eq!(rows, 21);
}

#[gpui_kit::test]
fn category_filter_toggles_and_follows_removals(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    for (name, size) in [("a.mp4", 500), ("b.mkv", 300), ("c.zip", 900)] {
        std::fs::write(dir.path().join(name), vec![0; size]).unwrap();
    }
    let mut h = Harness::loaded(dir.path(), cx);
    h.update(|app, _, cx| {
        app.change_settings(cx, |s| {
            s.opts.scheme = crate::ui::treemap::ColorScheme::Type;
        });
    });
    let state = |h: &mut Harness| {
        h.with(|loaded| {
            let filter = loaded.filter.as_ref();
            filter.map(|f| (f.map.bytes_in(0), f.top.len()))
        })
    };
    h.click_on(Category::Video.label());
    assert_eq!(state(&mut h), Some((800, 2)));

    let a = h.find("a.mp4");
    h.with(|loaded| loaded.remove_nodes(&[a]));
    assert_eq!(state(&mut h), Some((300, 1)));

    h.click_on("clear-filter");
    assert_eq!(state(&mut h), None);
    h.click_on(Category::Video.label());
    h.keys("escape");
    assert_eq!(state(&mut h), None);
}

#[gpui_kit::test]
fn help_opens_with_question_mark_and_blocks_map_keys(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    h.cx.simulate_input("?");
    assert!(h.shows("help-card"));
    h.keys("right");
    assert_eq!(h.at().1, None, "the map is behind the help");
    h.keys("escape");
    assert!(!h.shows("help-card"));
    h.keys("right");
    assert!(h.at().1.is_some());

    h.click_on("help");
    assert!(h.shows("help-card"));
    h.click(point(px(5.0), px(300.0)));
    assert!(!h.shows("help-card"), "a click outside closes it");
}

#[gpui_kit::test]
fn search_takes_the_keyboard_and_gives_it_back(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    let sub = h.find("sub");
    h.with(|loaded| loaded.selected = Some(sub));
    let find = if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    };
    h.keys(find);
    // While typing, "?" and "t" are text.
    h.cx.simulate_input("t?");
    assert!(!h.shows("help-card"));
    assert!(!h.with(|loaded| loaded.outline.active));
    h.keys("backspace backspace");
    h.cx.simulate_input("F1");
    // "f1" and "f10" to "f19", whatever the case.
    assert_eq!(h.with(|loaded| loaded.search.results.len()), 11);

    // Enter only ends typing; the next one opens the selection.
    h.keys("enter");
    assert_eq!(h.at(), (0, Some(sub)));
    h.keys("enter");
    assert_eq!(h.at(), (sub, None));

    // Esc leaves the field too, and keeps what was found.
    h.keys(find);
    h.keys("escape right");
    assert!(h.at().1.is_some());
    assert_eq!(h.with(|loaded| loaded.search.results.len()), 11);

    // A new scan clears the search.
    h.scan(dir.path());
    assert!(!h.with(|loaded| loaded.search.is_active()));
    h.update(|app, _, cx| assert_eq!(app.search.read(cx).value(), ""));
}

#[gpui_kit::test]
fn blocks_below_the_draw_threshold_are_not_clickable(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("big"), vec![0; 1_000_000]).unwrap();
    std::fs::write(dir.path().join("tiny"), vec![0; 5_000]).unwrap();
    let mut h = Harness::loaded(dir.path(), cx);
    let tiny = h.find("tiny");
    let mut drawn = |min_side: f32| {
        h.update(|app, _, cx| app.change_settings(cx, |s| s.opts.min_side = min_side));
        h.update(|app, _, _| app.layout.center_of(tiny).is_some())
    };
    assert!(drawn(2.0), "the block should be visible");
    assert!(!drawn(24.0), "the block should be hidden");
}

#[gpui_kit::test]
fn tooltip_waits_for_the_pointer_to_rest(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::loaded(dir.path(), cx);
    let x = h.find("x");
    let at = h.block(x);
    let shown = |h: &mut Harness| h.update(|app, _, _| app.pointer.tooltip);
    h.cx.simulate_mouse_move(at, None, Modifiers::default());
    assert!(!shown(&mut h));
    h.cx.executor().advance_clock(TOOLTIP_DELAY * 2);
    assert!(shown(&mut h));
    // Gone as soon as the pointer leaves the map.
    h.cx.simulate_mouse_move(point(px(5.0), px(5.0)), None, Modifiers::default());
    assert!(!shown(&mut h));
}

#[cfg(unix)]
#[gpui_kit::test]
fn sizes_can_be_the_space_on_the_disk(cx: &mut TestAppContext) {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("sub/full"), vec![1; 200_000]).unwrap();
    // Long, but almost nothing of it is stored.
    let sparse = std::fs::File::create(dir.path().join("sparse")).unwrap();
    sparse.set_len(50_000_000).unwrap();
    let blocks = |name: &str| std::fs::metadata(dir.path().join(name)).unwrap().blocks() * 512;

    let mut h = Harness::loaded(dir.path(), cx);
    let (sub, sparse) = (h.find("sub"), h.find("sparse"));
    let sizes = |h: &mut Harness| h.with(|l| (l.tree.node(0).size, l.tree.node(sub).size));
    assert_eq!(sizes(&mut h), (50_200_000, 200_000));
    assert_eq!(h.with(|loaded| loaded.top[0]), sparse);

    // The choice also holds for a tree that is replaced by a scan just then.
    h.start_scan(&dir.path().join("sub"));
    h.update(|app, _, cx| app.measure(true, cx));
    h.keys("escape");
    let expected = (blocks("sub/full") + blocks("sparse"), blocks("sub/full"));
    assert_eq!(sizes(&mut h), expected);
    assert_ne!(h.with(|loaded| loaded.top[0]), sparse);

    // For a rescanned folder, and for a new scan.
    h.rescan(sub);
    assert_eq!(sizes(&mut h), expected);
    h.scan(dir.path());
    assert_eq!(h.with(|loaded| loaded.tree.node(0).size), expected.0);
    h.update(|app, _, cx| app.measure(false, cx));
    assert_eq!(h.with(|loaded| loaded.tree.node(0).size), 50_200_000);
}

#[gpui_kit::test]
fn dropping_a_folder_scans_it(cx: &mut TestAppContext) {
    let dir = sample_dir();
    let mut h = Harness::idle(cx);
    let position = point(px(500.0), px(350.0));
    let paths = ExternalPaths(vec![dir.path().to_path_buf()].into());
    h.cx.simulate_event(FileDropEvent::Entered { position, paths });
    h.cx.simulate_event(FileDropEvent::Pending { position });
    h.cx.simulate_event(FileDropEvent::Submit { position });
    h.finish_scan();
    assert_eq!(h.with(|loaded| loaded.entries), 23);
}

/// Draws the app with the real renderer and saves pictures, to look at after
/// changing the UI:
/// `FOLDARION_SHOTS=/tmp/shots cargo test screenshots -- --ignored`
/// `FOLDARION_SHOT_DIR` is the folder to scan (default: this repository's
/// `src`).
#[cfg(target_os = "macos")]
#[test]
#[ignore = "writes pictures; needs FOLDARION_SHOTS"]
fn screenshots() {
    use crate::settings::ThemePref;
    use crate::ui::treemap::{ALL_LEVELS, ColorScheme};
    use gpui_kit::HeadlessAppContext;
    use std::sync::Arc;

    let out = PathBuf::from(std::env::var_os("FOLDARION_SHOTS").expect("where to save"));
    std::fs::create_dir_all(&out).unwrap();
    let scanned = std::env::var_os("FOLDARION_SHOT_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        PathBuf::from,
    );

    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(gpui_platform_apple::AppleTextSystem::new()),
        Arc::new(crate::ui::icons::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    let opened = cx.update(|cx| {
        let settings = Settings {
            theme: ThemePref::Dark,
            last_dir: Some(scanned.clone()),
            ..Default::default()
        };
        open_window(settings, cx)
    });
    cx.run_until_parked();
    let (window, app) = opened.borrow_mut().take().unwrap();
    cx.simulate_window_scale_factor_change(window, 2.0);

    type Step<'a> = &'a dyn Fn(&mut FoldarionApp, &mut Window, &mut Context<FoldarionApp>);
    let mut shot = |name: &str, step: Step| {
        cx.update_window(window, |_, window, cx| {
            app.update(cx, |app, cx| {
                step(app, window, cx);
                cx.notify();
            });
        })
        .unwrap();
        if name != "scanning" {
            wait_until("background work", || {
                cx.update(|cx| {
                    app.update(cx, |app, cx| {
                        app.session.poll();
                        cx.notify();
                        !app.session.is_busy()
                    })
                })
            });
            // Let the zoom animation, which runs in real time, come to an end.
            std::thread::sleep(Duration::from_millis(200));
        }
        cx.run_until_parked();
        cx.advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let image = cx.capture_screenshot(window).unwrap();
        image.save(out.join(format!("{name}.png"))).unwrap();
    };

    shot("welcome", &|_, _, _| {});
    let (_tx, rx) = crossbeam_channel::unbounded();
    shot("scanning", &|app, _, _| {
        app.session.state = AppState::Scanning(Scanning {
            handle: ScanHandle::from_receiver(rx.clone()),
            files: 123_456,
            current: scanned.clone(),
            started: Instant::now() - Duration::from_secs(3),
            previous: None,
        });
    });
    shot("map", &|app, window, cx| {
        app.start_scan(scanned.clone(), window, cx)
    });
    shot("types", &|app, _, _| {
        app.settings.opts.scheme = ColorScheme::Type;
        app.settings.show_top = true;
    });
    shot("filter", &|app, _, _| {
        let loaded = app.session.loaded_mut().unwrap();
        let (category, _) = *loaded.categories.last().unwrap();
        loaded.toggle_category(category);
    });
    shot("marks", &|app, _, _| {
        let loaded = app.session.loaded_mut().unwrap();
        loaded.clear_highlight();
        let ids: Vec<NodeId> = loaded.top[1..3].to_vec();
        for id in ids {
            loaded.toggle_mark(id).unwrap();
        }
        loaded.reveal(loaded.top[0]);
    });
    shot("levels", &|app, _, _| {
        app.settings.opts.levels = ALL_LEVELS;
        app.settings.show_top = false;
        let loaded = app.session.loaded_mut().unwrap();
        loaded.marks.clear();
        loaded.open(0);
    });
    shot("search", &|app, window, cx| {
        app.search
            .update(cx, |search, cx| search.set_value("m", window, cx));
        app.session.loaded_mut().unwrap().set_search("m");
        app.session.last_error = Some("An example of an error message".into());
    });
    shot("menu", &|app, window, cx| {
        let id = app.session.loaded().unwrap().top[0];
        app.open_item_menu(id, point(px(500.0), px(300.0)), window, cx);
    });
    shot("tooltip", &|app, _, _| {
        app.menu = None;
        let loaded = app.session.loaded().unwrap();
        let id = loaded.top.iter().find_map(|&id| app.layout.center_of(id));
        app.pointer.position = id;
        app.pointer.tooltip = true;
    });
    shot("help", &|app, window, cx| app.set_help(true, window, cx));
    shot("light", &|app, window, cx| {
        app.set_help(false, window, cx);
        app.settings.opts.scheme = ColorScheme::Heat;
        style::apply_theme(ThemePref::Light, window, cx);
    });
    for (name, button) in [("view", "view-button"), ("disk", "disk-button")] {
        let click = |cx: &mut HeadlessAppContext| {
            cx.update_window(window, |_, window, cx| window.click(button, cx))
                .unwrap();
            cx.run_until_parked();
            cx.advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        };
        click(&mut cx);
        // The list of the disks comes from another thread.
        std::thread::sleep(Duration::from_millis(300));
        cx.advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let image = cx.capture_screenshot(window).unwrap();
        image.save(out.join(format!("{name}.png"))).unwrap();
        click(&mut cx);
    }
}
