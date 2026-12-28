//! The main window: owns the state, reacts to the mouse and the keyboard, and
//! starts what runs in the background. What it looks like is in `panels`.

mod panels;
#[cfg(test)]
mod tests;

use crate::actions;
use crate::model::NodeId;
use crate::settings::{MIN_SIDE_RANGE, Settings, WindowPlace};
use crate::state::{AppState, Loaded, Session};
use crate::ui::icons::IconName;
use crate::ui::outline::ListKey;
use crate::ui::treemap::MapLayout;
use crate::ui::{Arrow, shown_name, style};
use crate::util::{format_bytes, truncate_end};
use gpui_kit::component::Icon;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::{
    AppContext, ClickEvent, ClipboardItem, Context, DismissEvent, Entity, FocusHandle, Focusable,
    KeyDownEvent, Pixels, Point, PromptButton, PromptLevel, Subscription, Task,
    UniformListScrollHandle, Window, WindowBounds,
};
use std::path::PathBuf;
use std::time::Duration;

/// How often background work is asked for news. Progress is only sent every few
/// thousand files, so more would redraw the window for nothing.
const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// How long the pointer rests on a block before the tooltip appears.
const TOOLTIP_DELAY: Duration = Duration::from_millis(350);

pub struct FoldarionApp {
    session: Session,
    settings: Settings,
    /// Where the settings are kept, unless this is a test.
    settings_path: Option<PathBuf>,

    /// Has the keyboard whenever nothing more specific does.
    focus: FocusHandle,
    search: Entity<InputState>,
    min_side: Entity<SliderState>,
    outline_scroll: UniformListScrollHandle,
    side_scroll: UniformListScrollHandle,

    layout: MapLayout,
    pointer: Pointer,
    menu: Option<ItemMenu>,
    /// One of the toolbar menus is open and gets the keys.
    popover_open: bool,
    show_help: bool,

    /// Polls the session while it is busy.
    polling: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// The mouse pointer over the map.
#[derive(Default)]
struct Pointer {
    /// `None` when it is elsewhere.
    position: Option<Point<Pixels>>,
    /// It has rested long enough to show the tooltip.
    tooltip: bool,
    timer: Option<Task<()>>,
}

/// The open context menu of a file or folder.
struct ItemMenu {
    view: Entity<PopupMenu>,
    position: Point<Pixels>,
    _dismissed: Subscription,
}

impl FoldarionApp {
    pub fn new(
        settings: Settings,
        settings_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        style::apply_theme(settings.theme, window, cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search by name"));
        let min_side = cx.new(|_| {
            SliderState::new()
                .min(*MIN_SIDE_RANGE.start())
                .max(*MIN_SIDE_RANGE.end())
                .step(0.5)
                .default_value(settings.opts.min_side)
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        let subscriptions = vec![
            cx.subscribe_in(&search, window, |this, search, event, window, cx| {
                match event {
                    InputEvent::Change => {
                        let query = search.read(cx).value();
                        if let Some(loaded) = this.session.loaded_mut() {
                            loaded.set_search(&query);
                        }
                    }
                    InputEvent::PressEnter { .. } => window.focus(&this.focus, cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                }
                cx.notify();
            }),
            cx.subscribe(&min_side, |this, _, event, cx| match event {
                SliderEvent::Change(value) => {
                    this.settings.opts.min_side = value.start();
                    cx.notify();
                }
                SliderEvent::Release(_) => this.save_settings(),
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                style::apply_theme(this.settings.theme, window, cx);
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                this.settings.window = window_place(window, cx);
            }),
            cx.on_app_quit(|this, _| {
                this.save_settings();
                async {}
            }),
        ];
        // Closing the window drops this view before the app quits.
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = this.update(cx, |this, _| this.save_settings());
            true
        });

        let session = Session {
            on_disk: settings.on_disk,
            ..Default::default()
        };
        Self {
            session,
            settings,
            settings_path,
            focus,
            search,
            min_side,
            outline_scroll: UniformListScrollHandle::new(),
            side_scroll: UniformListScrollHandle::new(),
            layout: MapLayout::default(),
            pointer: Pointer::default(),
            menu: None,
            popover_open: false,
            show_help: false,
            polling: None,
            _subscriptions: subscriptions,
        }
    }

    fn save_settings(&mut self) {
        if let Some(path) = &self.settings_path
            && let Err(e) = self.settings.save(path)
        {
            self.session.last_error = Some(format!("Could not save the settings: {e}"));
        }
    }

    /// Changes a preference and keeps it.
    fn change_settings(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        self.save_settings();
        cx.notify();
    }

    /// Chooses between the length of the files and their space on the disk.
    fn measure(&mut self, on_disk: bool, cx: &mut Context<Self>) {
        self.session.measure(on_disk);
        self.change_settings(cx, |s| s.on_disk = on_disk);
    }

    /// Runs `change` on the loaded tree, if there is one, and redraws.
    fn with_loaded(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Loaded)) {
        if let Some(loaded) = self.session.loaded_mut() {
            change(loaded);
            cx.notify();
        }
    }

    /// Polls the session until nothing runs in the background any more.
    fn keep_polling(&mut self, cx: &mut Context<Self>) {
        if self.polling.is_some() || !self.session.is_busy() {
            return;
        }
        self.polling = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                let busy = this.update(cx, |this, cx| {
                    if this.session.poll() {
                        cx.notify();
                    }
                    let busy = this.session.is_busy();
                    if !busy {
                        this.polling = None;
                    }
                    busy
                });
                if !busy.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    fn start_scan(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // A new scan ends any search over the old tree.
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        if let Some(loaded) = self.session.loaded_mut() {
            loaded.set_search("");
        }
        self.menu = None;
        self.pointer = Pointer::default();
        window.focus(&self.focus, cx);
        self.session
            .start_scan(root.clone(), self.settings.one_volume);
        self.change_settings(cx, |s| s.last_dir = Some(root));
        self.keep_polling(cx);
    }

    fn cancel_scan(&mut self, cx: &mut Context<Self>) {
        self.session.abandon_scan();
        if let Some(loaded) = self.session.loaded() {
            let root = loaded.tree.root_path.clone();
            self.change_settings(cx, |s| s.last_dir = Some(root));
        }
        cx.notify();
    }

    /// Opens the native folder dialog, starting at the last scanned folder, and
    /// scans what is picked.
    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // With a parent it opens on the monitor the window is on.
        let mut dialog = rfd::AsyncFileDialog::new().set_parent(window);
        if let Some(dir) = &self.settings.last_dir {
            dialog = dialog.set_directory(dir);
        }
        let picked = dialog.pick_folder();
        cx.spawn_in(window, async move |this, cx| {
            if let Some(folder) = picked.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.start_scan(folder.path().to_owned(), window, cx);
                });
            }
        })
        .detach();
    }

    fn toggle_mark(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if let Some(loaded) = self.session.loaded_mut()
            && let Err(e) = loaded.toggle_mark(id)
        {
            self.session.last_error = Some(e);
        }
        cx.notify();
    }

    fn rescan(&mut self, id: NodeId, cx: &mut Context<Self>) {
        self.with_loaded(cx, |loaded| loaded.rescan(id));
        self.keep_polling(cx);
    }

    /// Asks to confirm, in a dialog that belongs to the window, and moves the
    /// items to the trash in the background.
    fn trash(&mut self, ids: &[NodeId], window: &mut Window, cx: &mut Context<Self>) {
        let Some(loaded) = self.session.loaded() else {
            return;
        };
        let request = loaded.trash_request(ids);
        let total = format_bytes(request.size, self.settings.opts.binary);
        let (title, details) = actions::confirmation_text(&request.paths, &total);
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&details),
            &[
                PromptButton::Ok("Move to Trash".into()),
                PromptButton::Cancel("Cancel".into()),
            ],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let (request, outcome) = cx
                .background_spawn(async move {
                    let outcome = actions::trash(&request.paths);
                    (request, outcome)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.session.finish_trash(&request, outcome);
                this.keep_polling(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // --- The map ---

    /// The block under the pointer.
    fn hovered(&self) -> Option<NodeId> {
        let loaded = self.session.loaded()?;
        self.layout.hit(loaded, self.pointer.position?)
    }

    fn map_pointer_moved(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.hovered();
        self.pointer.position = Some(position);
        let hovered = self.hovered();
        self.pointer.tooltip &= hovered.is_some();
        if hovered != before || self.pointer.tooltip {
            cx.notify();
        }
        if !self.pointer.tooltip {
            self.pointer.timer = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(TOOLTIP_DELAY).await;
                let _ = this.update(cx, |this, cx| {
                    this.pointer.tooltip = this.hovered().is_some();
                    cx.notify();
                });
            }));
        }
    }

    fn map_pointer_left(&mut self, cx: &mut Context<Self>) {
        self.pointer = Pointer::default();
        cx.notify();
    }

    /// A click selects, Cmd/Ctrl+click marks, a double click opens a folder.
    fn map_clicked(&mut self, event: &ClickEvent, cx: &mut Context<Self>) {
        let Some(loaded) = self.session.loaded_mut() else {
            return;
        };
        let hit = self.layout.hit(loaded, event.position());
        if event.modifiers().secondary(cx) {
            if let Some(id) = hit {
                self.toggle_mark(id, cx);
            }
            return;
        }
        match hit {
            Some(id) if event.click_count() >= 2 && loaded.tree.node(id).is_dir => loaded.open(id),
            // Clicking empty space clears the selection.
            hit => loaded.selected = hit,
        }
        cx.notify();
    }

    fn map_right_clicked(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(loaded) = self.session.loaded_mut()
            && let Some(id) = self.layout.hit(loaded, position)
        {
            loaded.selected = Some(id);
            self.open_item_menu(id, position, window, cx);
        }
    }

    // --- The lists ---

    /// Opens a folder or shows a file on the map, from the folder tree.
    fn open_from_tree(&mut self, id: NodeId, cx: &mut Context<Self>) {
        self.with_loaded(cx, |loaded| {
            if loaded.tree.node(id).is_dir {
                loaded.open(id);
            } else {
                loaded.reveal(id);
            }
            // The row is in view already: do not scroll it away from under the
            // pointer.
            loaded.outline.synchronized(loaded.current, loaded.selected);
        });
    }

    fn tree_row_clicked(&mut self, id: NodeId, event: &ClickEvent, cx: &mut Context<Self>) {
        if event.modifiers().secondary(cx) {
            self.toggle_mark(id, cx);
        } else if event.click_count() >= 2 {
            self.toggle_folder(id, cx);
        } else {
            self.open_from_tree(id, cx);
        }
    }

    /// Folds or unfolds a folder in the tree.
    fn toggle_folder(&mut self, id: NodeId, cx: &mut Context<Self>) {
        self.with_loaded(cx, |loaded| {
            if loaded.tree.node(id).first_child.is_some() {
                loaded.outline.toggle(id);
            }
        });
    }

    fn side_row_clicked(&mut self, id: NodeId, event: &ClickEvent, cx: &mut Context<Self>) {
        if event.modifiers().secondary(cx) {
            self.toggle_mark(id, cx);
        } else {
            self.with_loaded(cx, |loaded| loaded.reveal(id));
        }
    }

    /// Opens the context menu of a file or folder.
    fn open_item_menu(
        &mut self,
        id: NodeId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(loaded) = self.session.loaded() else {
            return;
        };
        let tree = &loaded.tree;
        let node = tree.node(id);
        let path = tree.path_of(id);
        // A lossily decoded name means that `path` does not name the real file.
        // Acting on it would hit the wrong target.
        let exact = tree.path_is_exact(id);
        let is_root = id == tree.root();
        let is_dir = node.is_dir;
        let marked = loaded.marks.covers(tree, id);
        let title = format!(
            "{} — {}",
            truncate_end(&shown_name(node), 48),
            format_bytes(node.size, self.settings.opts.binary)
        );

        let app = cx.weak_entity();
        // An item that does something with the app, if it still exists.
        let item =
            move |label: &'static str,
                  icon: IconName,
                  run: fn(&mut Self, NodeId, &mut Window, &mut Context<Self>)| {
                let app = app.clone();
                PopupMenuItem::new(label)
                    .icon(Icon::new(icon))
                    .disabled(!exact)
                    .on_click(move |_, window, cx| {
                        let _ = app.update(cx, |app, cx| run(app, id, window, cx));
                    })
            };
        let focus = self.focus.clone();
        let view = PopupMenu::build(window, cx, move |menu, _, _| {
            let reveal = path.clone();
            let mut menu = menu.action_context(focus).label(title);
            if !exact {
                menu = menu.label("The real name cannot be decoded, so there is no path to use.");
            }
            menu = menu
                .separator()
                .item(
                    PopupMenuItem::new("Reveal in file manager")
                        .icon(Icon::new(IconName::ExternalLink))
                        .disabled(!exact)
                        .on_click(move |_, _, _| actions::reveal_in_file_manager(&reveal)),
                )
                .item(
                    PopupMenuItem::new("Copy path")
                        .icon(Icon::new(IconName::Copy))
                        .disabled(!exact)
                        .on_click(move |_, _, cx| {
                            let text = path.display().to_string();
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }),
                );
            // The scanned folder itself is not up for deletion, and the toolbar
            // has a button to scan it again.
            if is_root {
                return menu;
            }
            if is_dir {
                menu = menu.item(item(
                    "Rescan this folder",
                    IconName::RefreshCw,
                    |app, id, _, cx| app.rescan(id, cx),
                ));
            }
            let (mark, icon) = if marked {
                ("Unmark", IconName::X)
            } else {
                ("Mark for deletion", IconName::CircleX)
            };
            menu.separator()
                .item(item(mark, icon, |app, id, _, cx| app.toggle_mark(id, cx)))
                .item(
                    item(
                        "Move to trash…",
                        IconName::Trash,
                        |app, id, window, cx| app.trash(&[id], window, cx),
                    )
                    .danger(),
                )
        });
        window.focus(&view.focus_handle(cx), cx);
        // Or the press that opens the menu would give the focus to the window.
        window.prevent_default();
        let dismissed = cx.subscribe(&view, |this, _, _: &DismissEvent, cx| {
            this.menu = None;
            cx.notify();
        });
        self.pointer = Pointer::default();
        self.menu = Some(ItemMenu {
            view,
            position,
            _dismissed: dismissed,
        });
        cx.notify();
    }

    // --- The keyboard ---

    fn set_help(&mut self, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show_help = show;
        self.pointer = Pointer::default();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn key_pressed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let key = stroke.key.as_str();
        let typing = self.search.focus_handle(cx).is_focused(window);
        let search_key = key == "f" && stroke.modifiers.secondary(cx);
        // By character, so it works wherever "?" is on the keyboard layout.
        let question = stroke.key_char.as_deref() == Some("?") && !typing;

        if key == "f1" || question {
            self.set_help(!self.show_help, window, cx);
        } else if self.show_help {
            if key == "escape" {
                self.set_help(false, window, cx);
            }
        } else if search_key {
            if self.session.loaded().is_some() {
                self.search
                    .update(cx, |search, cx| search.focus(window, cx));
            }
        } else if typing {
            if key != "escape" {
                return;
            }
            window.focus(&self.focus, cx);
        } else if self.popover_open
            || self.menu.is_some()
            || stroke.modifiers.modified()
            || !self.shortcut(key, window, cx)
        {
            return;
        }
        cx.stop_propagation();
    }

    /// Runs what a plain key stands for. Returns whether it is one of ours.
    fn shortcut(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // On a focused button these two press it.
        if matches!(key, "enter" | "space") && !self.focus.is_focused(window) {
            return false;
        }
        let loaded = match &mut self.session.state {
            AppState::Idle => return false,
            AppState::Scanning(_) => {
                if key == "escape" {
                    self.cancel_scan(cx);
                }
                return key == "escape";
            }
            AppState::Loaded(loaded) => loaded,
        };
        let in_tree = loaded.outline.active && self.settings.show_tree;
        let arrow = match key {
            "up" => Some(Arrow::Up),
            "down" => Some(Arrow::Down),
            "left" => Some(Arrow::Left),
            "right" => Some(Arrow::Right),
            _ => None,
        };
        match key {
            "backspace" => loaded.go_up(),
            "escape" => loaded.clear_highlight(),
            "t" => {
                // Going to the tree also brings it up.
                loaded.outline.active = !in_tree;
                if !in_tree && !self.settings.show_tree {
                    self.change_settings(cx, |s| s.show_tree = true);
                }
            }
            "space" => {
                let mut target = loaded.selected;
                if in_tree {
                    let at = target.unwrap_or(loaded.current);
                    target = loaded.outline.visible(&loaded.tree, at).map(|(_, id)| id);
                }
                if let Some(id) = target {
                    self.toggle_mark(id, cx);
                }
            }
            _ if in_tree => {
                let key = match (arrow, key) {
                    (Some(arrow), _) => ListKey::Arrow(arrow),
                    (None, "enter") => ListKey::Enter,
                    _ => return false,
                };
                let at = loaded.selected.unwrap_or(loaded.current);
                if let Some(id) = loaded.outline.handle_key(&loaded.tree, at, key) {
                    let row = loaded.outline.visible(&loaded.tree, id);
                    if let Some((row, _)) = row {
                        self.outline_scroll
                            .scroll_to_item(row, gpui_kit::ScrollStrategy::Nearest);
                    }
                    self.open_from_tree(id, cx);
                }
            }
            "enter" => {
                if let Some(id) = loaded.selected
                    && loaded.tree.node(id).is_dir
                {
                    loaded.open(id);
                }
            }
            _ => match arrow {
                Some(arrow) => {
                    if let Some(id) = self.layout.neighbor(loaded, arrow) {
                        loaded.selected = Some(id);
                    }
                }
                None => return false,
            },
        }
        cx.notify();
        true
    }
}

/// Where the window is, to open it there next time.
fn window_place(window: &Window, cx: &mut Context<FoldarionApp>) -> Option<WindowPlace> {
    let (mut bounds, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(bounds) => (bounds, false),
        WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds) => (bounds, true),
    };
    if cfg!(target_os = "macos") && !maximized {
        // The title bar is part of these bounds, but not of those a window is
        // opened with: it would grow with every start.
        bounds.size = window.viewport_size();
    }
    let display = window.display(cx).and_then(|d| d.uuid().ok());
    Some(WindowPlace {
        bounds: [
            bounds.origin.x.into(),
            bounds.origin.y.into(),
            bounds.size.width.into(),
            bounds.size.height.into(),
        ],
        maximized,
        display: display.map(|id| id.to_string()),
    })
}

impl Focusable for FoldarionApp {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}
