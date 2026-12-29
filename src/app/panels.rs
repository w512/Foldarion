//! What the window looks like: the bars, panels and screens around the map.

use super::FoldarionApp;
use crate::model::{NodeId, Tree};
use crate::settings::{LEVELS, ThemePref};
use crate::state::{AppState, Loaded, SEARCH_CAP, Scanning};
use crate::ui::category::Category;
use crate::ui::color::{Rgb, heat_color};
use crate::ui::icons::IconName;
use crate::ui::outline::Row;
use crate::ui::style::{ACCENT, DANGER, button, meter, palette, strong, weak};
use crate::ui::treemap::{self, ColorScheme};
use crate::ui::{shown_name, style};
use crate::util::{format_bytes, format_count, truncate_end, truncate_middle};
use crate::volumes;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::popover::{Popover, PopoverState};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::slider::Slider;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, ExternalPaths, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, anchored, canvas, deferred, div,
    point, px, relative, uniform_list,
};
use std::time::Duration;

/// Smallest width of the folder tree.
const MIN_TREE_WIDTH: f32 = 170.0;
const TREE_ROW: f32 = 22.0;
/// Horizontal shift per nesting level of the tree.
const INDENT: f32 = 14.0;
const SIDE_ROW: f32 = 28.0;
/// Refresh interval for the scanned volume's free/used numbers.
const VOLUME_REFRESH: Duration = Duration::from_secs(10);
/// The same while the "Disk…" menu is open.
const VOLUMES_MENU_TTL: Duration = Duration::from_secs(2);
/// Breadcrumbs: the root and the last few folders are always shown…
const HEAD: usize = 1;
const TAIL: usize = 4;
/// …and the ones between them are folded away once there are more than this.
const MAX_CRUMBS: usize = HEAD + TAIL + 1;

impl Render for FoldarionApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        if let AppState::Loaded(loaded) = &mut self.session.state {
            // Other programs write to the disk too.
            self.session.volumes.refresh(VOLUME_REFRESH);
            if self.settings.show_tree {
                let row = loaded
                    .outline
                    .update(&loaded.tree, loaded.current, loaded.selected);
                if let Some(row) = row {
                    self.outline_scroll
                        .scroll_to_item(row, gpui_kit::ScrollStrategy::Nearest);
                }
            }
        }
        self.keep_polling(cx);

        let content = match &self.session.state {
            AppState::Idle => self.welcome(cx),
            AppState::Scanning(scanning) => scanning_screen(scanning, cx),
            AppState::Loaded(loaded) => self.loaded_screen(loaded, window, cx),
        };
        div()
            .id("app")
            .group("app")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(Hsla::from(palette(cx).panel))
            .text_color(Hsla::from(palette(cx).text))
            .text_size(px(13.0))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_pressed))
            .child(self.toolbar(cx))
            .child(content)
            .child(self.status_bar(cx))
            .child(drop_overlay(cx))
            .children(self.map_tooltip(window, cx))
            .children(self.menu.as_ref().map(|menu| {
                deferred(
                    anchored()
                        .position(menu.position)
                        .snap_to_window_with_margin(px(8.0))
                        .child(menu.view.clone()),
                )
                .with_priority(2)
            }))
            .children(self.show_help.then(|| self.help(cx)))
    }
}

/// One of the horizontal bars around the map.
fn bar() -> Div {
    div()
        .flex_none()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1p5()
}

fn icon(name: IconName, color: Rgb) -> Icon {
    Icon::new(name).size_4().text_color(Hsla::from(color))
}

/// Text that gives way when space is short.
fn elastic(text: impl Into<SharedString>) -> Div {
    div().min_w_0().truncate().child(text.into())
}

fn text_tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

impl FoldarionApp {
    /// Folder and disk pickers, rescan and the view options on the left, search
    /// on the right.
    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let loaded = self.session.loaded();
        bar()
            .pt_2()
            .child(
                Button::new("choose")
                    .primary()
                    .small()
                    .icon(Icon::new(IconName::FolderOpen))
                    .label("Choose folder…")
                    .on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx))),
            )
            .child(
                self.popover(
                    "disk",
                    button("disk-button")
                        .small()
                        .icon(Icon::new(IconName::HardDrive))
                        .label("Disk…"),
                    disk_menu,
                    cx,
                ),
            )
            .children(loaded.map(|loaded| {
                let root = loaded.tree.root_path.clone();
                button("rescan")
                    .small()
                    .icon(Icon::new(IconName::RefreshCw))
                    .label("Rescan")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_scan(root.clone(), window, cx);
                    }))
            }))
            .child(
                self.popover(
                    "view",
                    button("view-button")
                        .small()
                        .label("View")
                        .dropdown_caret(true),
                    view_menu,
                    cx,
                ),
            )
            .child(div().flex_1())
            .children(loaded.map(|_| {
                div().w(px(220.0)).min_w(px(90.0)).child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .prefix(icon(IconName::Search, palette(cx).weak)),
                )
            }))
            .child(
                button("help")
                    .small()
                    .label("?")
                    .tooltip("Keyboard and mouse help")
                    .on_click(cx.listener(|this, _, window, cx| this.set_help(true, window, cx))),
            )
    }

    /// A toolbar button with a panel that stays open while it is used.
    fn popover(
        &self,
        id: &'static str,
        trigger: Button,
        content: fn(&Entity<Self>, &Entity<PopoverState>, &mut App) -> AnyElement,
        cx: &mut Context<Self>,
    ) -> Popover {
        let app = cx.entity();
        Popover::new(id)
            .trigger(trigger)
            .on_open_change(cx.listener(|this, open: &bool, _, cx| {
                this.popover_open = *open;
                cx.notify();
            }))
            .content(move |_, _, cx| {
                let popover = cx.entity();
                content(&app, &popover, cx)
            })
    }

    /// Start screen: what to do first, plus the gestures that are otherwise
    /// hard to discover.
    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let again = self.settings.last_dir.clone().map(|dir| {
            let path = dir.display().to_string();
            button("again")
                .icon(Icon::new(IconName::RefreshCw))
                .label(format!("Scan again: {}", truncate_middle(&path, 44)))
                .tooltip(path)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_scan(dir.clone(), window, cx);
                }))
        });
        centered()
            .child(icon(IconName::FolderSearch, ACCENT).size_16())
            .child(strong("See what takes up your disk", cx).text_size(px(24.0)))
            .child(weak(
                "Choose a folder or a disk, or drop a folder into this window.",
                cx,
            ))
            .child(
                div().pt_3().child(
                    Button::new("choose-first")
                        .primary()
                        .icon(Icon::new(IconName::FolderOpen))
                        .label("Choose folder…")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.choose_folder(window, cx)),
                        ),
                ),
            )
            .children(again)
            .child(
                weak(
                    "On the map: double-click opens a folder, Backspace goes back up,",
                    cx,
                )
                .pt_6(),
            )
            .child(weak("right-click shows actions. Press ? for all keys.", cx))
            .into_any_element()
    }

    /// The map with everything around it.
    fn loaded_screen(
        &self,
        loaded: &Loaded,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Leave most of a small window to the map.
        let max_tree = (f32::from(window.viewport_size().width) * 0.4).max(MIN_TREE_WIDTH);
        let side = self.settings.show_top || loaded.search.is_active() || loaded.filter.is_some();
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            // The arrow keys go where the last click was; the tree corrects this
            // for clicks on it.
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.with_loaded(cx, |loaded| loaded.outline.active = false);
            }))
            .child(breadcrumbs(loaded, cx))
            .child(
                div().flex_1().min_h_0().w_full().child(
                    h_resizable("panels")
                        .child(
                            resizable_panel()
                                .visible(self.settings.show_tree)
                                .size(px(270.0))
                                .size_range(px(MIN_TREE_WIDTH)..px(max_tree))
                                .fixed()
                                .child(self.folder_tree(loaded, cx)),
                        )
                        .child(resizable_panel().child(self.map(loaded, cx)))
                        .child(
                            resizable_panel()
                                .visible(side)
                                .size(px(250.0))
                                .size_range(px(160.0)..px(460.0))
                                .fixed()
                                .child(self.side_panel(loaded, cx)),
                        ),
                ),
            )
            .children(self.marks_bar(loaded, cx))
            .child(self.details(loaded, cx))
            .into_any_element()
    }

    /// The treemap below its legend.
    fn map(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let app = cx.entity();
        let painted = app.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .px_2()
            .pb_2()
            .children(
                self.settings
                    .opts
                    .show_legend
                    .then(|| self.legend(loaded, cx)),
            )
            .child(
                div()
                    .id("map")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .on_mouse_move(cx.listener(
                        |this, event: &gpui_kit::MouseMoveEvent, window, cx| {
                            this.map_pointer_moved(event.position, window, cx);
                        },
                    ))
                    .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                        if !inside {
                            this.map_pointer_left(cx);
                        }
                    }))
                    .on_click(cx.listener(|this, event, _, cx| this.map_clicked(event, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.map_right_clicked(event.position, window, cx);
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                app.update(cx, |this, _| {
                                    if let AppState::Loaded(loaded) = &this.session.state {
                                        this.layout.update(loaded, this.settings.opts, bounds);
                                    }
                                });
                            },
                            move |_, (), window, cx| {
                                painted.update(cx, |this, cx| {
                                    if let Some(loaded) = this.session.loaded() {
                                        treemap::paint(
                                            &this.layout,
                                            loaded,
                                            this.settings.opts,
                                            this.hovered(),
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            },
                        )
                        .size_full(),
                    ),
            )
    }

    /// The legend of the active color scheme. For "By file type" it lists the
    /// categories of the whole scan; a click highlights one.
    fn legend(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let opts = self.settings.opts;
        let row = div()
            .flex_none()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_2()
            .pb_1p5()
            .child(weak(opts.scheme.label(), cx))
            .child(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .bg(Hsla::from(palette(cx).line)),
            );
        match opts.scheme {
            ColorScheme::Rank => row.child(weak("each item has its own color, largest first", cx)),
            ColorScheme::Type => {
                let active = loaded.filter.as_ref().map(|f| f.map.category);
                row.children(loaded.categories.iter().map(|&(category, size)| {
                    self.legend_entry(category, size, active == Some(category), cx)
                }))
            }
            ColorScheme::Heat => {
                const STEPS: usize = 28;
                let gradient = div().flex().children((0..STEPS).map(|i| {
                    let color = heat_color(i as f32 / (STEPS - 1) as f32, opts.colorblind);
                    div().w(px(5.0)).h(px(10.0)).bg(Hsla::from(color))
                }));
                row.child(weak("small", cx))
                    .child(gradient)
                    .child(weak("large", cx))
            }
        }
    }

    fn legend_entry(
        &self,
        category: Category,
        size: u64,
        on: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let opts = self.settings.opts;
        let p = palette(cx);
        let hint = if on {
            "click to show everything again"
        } else {
            "click to highlight"
        };
        let tooltip = format!("{} in total, {hint}", format_bytes(size, opts.binary));
        div()
            .id(category.label())
            .flex()
            .items_center()
            .gap_1p5()
            .px_1p5()
            .py_0p5()
            .rounded(px(6.0))
            .cursor_pointer()
            .text_color(Hsla::from(if on { p.strong } else { p.weak }))
            .when(on, |entry| entry.bg(Hsla::from(p.hover)))
            .hover(|entry| entry.bg(Hsla::from(p.hover)))
            .child(
                div()
                    .size(px(10.0))
                    .rounded(px(3.0))
                    .bg(Hsla::from(category.color(opts.colorblind))),
            )
            .child(category.label())
            .tooltip(text_tooltip(tooltip))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.with_loaded(cx, |loaded| loaded.toggle_category(category));
            }))
            .test_support()
    }

    /// Follows the pointer over the map: name, path, size, and shares.
    fn map_tooltip(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.pointer.tooltip {
            return None;
        }
        let id = self.hovered()?;
        let loaded = self.session.loaded()?;
        let tree = &loaded.tree;
        let node = tree.node(id);
        let bytes = |size| format_bytes(size, self.settings.opts.binary);
        let share = |whole: NodeId| {
            let whole = tree.node(whole).size.max(1);
            format!("{:.1}%", node.size as f64 / whole as f64 * 100.0)
        };
        let (length, on_disk) = tree.both_sizes(id);
        let mut rows = vec![
            ("Size".to_owned(), bytes(length)),
            ("On disk".into(), bytes(on_disk)),
        ];
        if !node.is_dir {
            rows.push(("Type".into(), Category::of(node).label().into()));
        }
        rows.push(("Share of parent".into(), share(node.parent)));
        rows.push(("Share of total".into(), share(tree.root())));
        if node.is_dir {
            if let Some(filter) = &loaded.filter {
                let label = format!("{} inside", filter.map.category.label());
                rows.push((label, bytes(filter.map.bytes_in(id))));
            }
            let dirs = tree.children(id).filter(|&c| tree.node(c).is_dir).count();
            let files = tree.children(id).count() - dirs;
            rows.push(("Contains".into(), format!("{files} files, {dirs} folders")));
        }

        let p = palette(cx);
        let card = div()
            .max_w(px(420.0))
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .rounded(px(8.0))
            .border_1()
            .border_color(Hsla::from(p.line))
            .bg(Hsla::from(p.window))
            .shadow_md()
            .text_size(px(12.5))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(Hsla::from(p.strong))
                    .child(shown_name(node)),
            )
            .child(
                div()
                    .pb_1()
                    .text_color(Hsla::from(p.weak))
                    .child(tree.path_of(id).display().to_string()),
            )
            .children(rows.into_iter().map(|(label, value)| {
                div()
                    .flex()
                    .gap_4()
                    .child(weak(label, cx).w(px(110.0)))
                    .child(value)
            }));
        Some(
            deferred(
                anchored()
                    .position(window.mouse_position())
                    .offset(point(px(14.0), px(18.0)))
                    .snap_to_window_with_margin(px(8.0))
                    .child(card),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// The folder tree on the left.
    fn folder_tree(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Stateful<Div> {
        let rows = uniform_list(
            "tree-rows",
            loaded.outline.rows().len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let Some(loaded) = this.session.loaded() else {
                    return Vec::new();
                };
                let rows = loaded.outline.rows();
                range
                    .filter_map(|i| rows.get(i))
                    .map(|row| this.tree_row(loaded, *row, cx))
                    .collect()
            }),
        )
        .track_scroll(&self.outline_scroll)
        .size_full();
        div()
            .id("tree")
            .size_full()
            .flex()
            .flex_col()
            .pl_2()
            .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.with_loaded(cx, |loaded| loaded.outline.active = true);
            }))
            .child(panel_title("Folders", cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(rows)
                    .vertical_scrollbar(&self.outline_scroll),
            )
    }

    fn tree_row(
        &self,
        loaded: &Loaded,
        row: Row,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let Row { id, depth } = row;
        let tree = &loaded.tree;
        let node = tree.node(id);
        let opts = self.settings.opts;
        let p = palette(cx);
        let selected = loaded.selected.unwrap_or(loaded.current) == id;
        let foldable = node.first_child.is_some();
        let dimmed = loaded
            .filter
            .as_ref()
            .is_some_and(|f| f.map.bytes_in(id) == 0);
        let fade = |color: Rgb| color.alpha(if dimmed { 0.45 } else { 1.0 });

        let (kind, kind_color) = if node.is_dir {
            (IconName::Folder, ACCENT)
        } else if opts.scheme == ColorScheme::Type {
            // The same colors as on the map.
            (IconName::File, Category::of(node).color(opts.colorblind))
        } else {
            (IconName::File, p.weak)
        };
        let arrow = if loaded.outline.is_expanded(id) {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let name_color = if loaded.marks.covers(tree, id) {
            DANGER.into()
        } else {
            fade(p.text)
        };
        let path = tree.path_of(id).display().to_string();

        div()
            // By node, not by position: rows move when a folder is unfolded.
            .id(("row", id as usize))
            .w_full()
            .h(px(TREE_ROW))
            .flex()
            .items_center()
            .gap_1()
            // Deep levels share the last indent, so the name has some room.
            .pl(px((depth as f32 * INDENT).min(110.0)))
            .pr_4()
            .rounded(px(4.0))
            .cursor_pointer()
            .map(|row| {
                if selected {
                    let strength = if loaded.outline.active { 0.5 } else { 0.25 };
                    row.bg(ACCENT.alpha(strength))
                } else {
                    row.hover(|row| row.bg(p.text.alpha(0.09)))
                }
            })
            .child(
                div()
                    .id(("arrow", id as usize))
                    .flex_none()
                    .size(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(foldable, |place| {
                        place
                            .child(Icon::new(arrow).size_3().text_color(fade(p.weak)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_folder(id, cx);
                            }))
                    })
                    .test_support(),
            )
            .child(
                Icon::new(kind)
                    .flex_none()
                    .size(px(14.0))
                    .text_color(fade(kind_color)),
            )
            .child(elastic(shown_name(node)).flex_1().text_color(name_color))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(fade(p.weak))
                    .child(format_bytes(node.size, opts.binary)),
            )
            .tooltip(text_tooltip(path))
            .on_click(cx.listener(move |this, event, _, cx| this.tree_row_clicked(id, event, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_item_menu(id, event.position, window, cx);
                }),
            )
            .test_support()
    }

    /// The items listed on the right: what was found, the largest files of the
    /// highlighted category, or the largest of all.
    fn side_items(loaded: &Loaded) -> &[NodeId] {
        if loaded.search.is_active() {
            &loaded.search.results
        } else if let Some(filter) = &loaded.filter {
            &filter.top
        } else {
            &loaded.top
        }
    }

    fn side_panel(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let items = Self::side_items(loaded);
        let searching = loaded.search.is_active();
        let filter = loaded.filter.as_ref().filter(|_| !searching);
        let title = if searching {
            // The list is capped, so a full one may be missing matches.
            let more = if items.len() >= SEARCH_CAP { "+" } else { "" };
            format!("Found: {}{more}", items.len())
        } else if let Some(filter) = filter {
            let size = filter.map.bytes_in(loaded.tree.root());
            let size = format_bytes(size, self.settings.opts.binary);
            format!("{}: {size}", filter.map.category.label())
        } else {
            "Largest files".to_owned()
        };
        let clear = filter.map(|filter| {
            let category = filter.map.category;
            button("clear-filter")
                .ghost()
                .xsmall()
                .icon(Icon::new(IconName::X))
                .tooltip("Show all file types")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.with_loaded(cx, |loaded| loaded.toggle_category(category));
                }))
        });
        let nothing = items
            .is_empty()
            .then(|| weak(if searching { "No matches" } else { "No files" }, cx));
        let rows = uniform_list(
            "side-rows",
            items.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let Some(loaded) = this.session.loaded() else {
                    return Vec::new();
                };
                let items = Self::side_items(loaded);
                // Bars are relative to the biggest (first) entry.
                let max = items.first().map_or(1, |&id| loaded.tree.node(id).size);
                range
                    .filter_map(|i| items.get(i))
                    .map(|&id| this.side_row(loaded, id, max.max(1), cx))
                    .collect()
            }),
        )
        .track_scroll(&self.side_scroll)
        .size_full();
        div()
            .size_full()
            .flex()
            .flex_col()
            .pl_2()
            .child(panel_title(title, cx).pr_2().children(clear))
            .children(nothing)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(rows)
                    .vertical_scrollbar(&self.side_scroll),
            )
    }

    /// Name on the left, size on the right, over a bar showing the share of the
    /// biggest entry.
    fn side_row(
        &self,
        loaded: &Loaded,
        id: NodeId,
        max: u64,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tree = &loaded.tree;
        let node = tree.node(id);
        let p = palette(cx);
        let outline = if loaded.marks.covers(tree, id) {
            Some(DANGER)
        } else {
            (loaded.selected == Some(id)).then_some(ACCENT)
        };
        let share = (node.size as f32 / max as f32).clamp(0.0, 1.0);
        div()
            .id(("item", id as usize))
            .w_full()
            .h(px(SIDE_ROW))
            .py(px(1.0))
            // Room for the scroll bar.
            .pr_4()
            .cursor_pointer()
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .rounded(px(4.0))
                    .overflow_hidden()
                    .border_1()
                    .border_color(outline.map_or(Hsla::transparent_black(), Hsla::from))
                    .hover(|row| row.bg(p.text.alpha(0.09)))
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .h_full()
                            .w(relative(share))
                            .bg(ACCENT.alpha(0.22)),
                    )
                    .child(elastic(shown_name(node)).flex_1())
                    .child(weak(format_bytes(node.size, self.settings.opts.binary), cx)),
            )
            .tooltip(text_tooltip(tree.path_of(id).display().to_string()))
            .on_click(cx.listener(move |this, event, _, cx| this.side_row_clicked(id, event, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_item_menu(id, event.position, window, cx);
                }),
            )
    }

    /// Bar with the marked items, shown while there are any.
    fn marks_bar(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Option<Div> {
        let (tree, marks) = (&loaded.tree, &loaded.marks);
        if marks.is_empty() {
            return None;
        }
        let binary = self.settings.opts.binary;
        let n = marks.ids().len();
        let total = format_bytes(marks.total_size(tree), binary);
        let mut list: Vec<String> = marks
            .ids()
            .iter()
            .take(15)
            .map(|&id| {
                let path = tree.path_of(id).display().to_string();
                let size = format_bytes(tree.node(id).size, binary);
                format!("{size}  {}", truncate_middle(&path, 70))
            })
            .collect();
        if n > 15 {
            list.push(format!("and {} more", n - 15));
        }
        Some(
            bar()
                .border_t_1()
                .border_color(Hsla::from(palette(cx).line))
                .child(
                    strong(format!("Marked: {n}, {total}"), cx)
                        .id("marked")
                        .tooltip(text_tooltip(list.join("\n"))),
                )
                .child(div().flex_1())
                .child(
                    button("unmark")
                        .small()
                        .label("Unmark all")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.with_loaded(cx, |loaded| loaded.marks.clear());
                        })),
                )
                .child(
                    Button::new("trash-marked")
                        .danger()
                        .small()
                        .icon(Icon::new(IconName::Trash))
                        .label("Move to trash…")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(loaded) = this.session.loaded() {
                                let ids = loaded.marks.ids().to_vec();
                                this.trash(&ids, window, cx);
                            }
                        })),
                ),
        )
    }

    /// Details of the selected item, or of the open folder, so that the map does
    /// not change its size with the selection.
    fn details(&self, loaded: &Loaded, cx: &mut Context<Self>) -> Div {
        let tree = &loaded.tree;
        let id = loaded.selected.unwrap_or(loaded.current);
        let node = tree.node(id);
        let kind = if node.is_dir {
            IconName::Folder
        } else {
            IconName::File
        };
        let count = node.is_dir.then(|| {
            let n = tree.children(id).count() as u64;
            let noun = if n == 1 { "item" } else { "items" };
            weak(format!("{} {noun}", format_count(n)), cx)
        });
        let root = tree.root();
        let mut shares = Vec::new();
        if id != root && node.parent != root {
            shares.push(("of parent", node.parent));
        }
        if id != root {
            shares.push(("of total", root));
        }
        let path = tree.path_of(id).display().to_string();
        let row = || div().w_full().h(px(20.0)).flex().items_center().gap_2();
        bar()
            .flex_col()
            .gap_0p5()
            .border_t_1()
            .border_color(Hsla::from(palette(cx).line))
            .child(
                row()
                    .text_size(px(14.5))
                    .child(icon(kind, palette(cx).text).flex_none())
                    .child(
                        elastic(shown_name(node))
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .children(count.map(|count| count.text_size(px(13.0))))
                    .child(strong(
                        format_bytes(node.size, self.settings.opts.binary),
                        cx,
                    )),
            )
            .child(
                row()
                    .child(
                        elastic(path.replace(char::is_control, "␤"))
                            .id("path")
                            .flex_1()
                            .text_color(Hsla::from(palette(cx).weak))
                            .tooltip(text_tooltip(path)),
                    )
                    .children(
                        loaded
                            .selected
                            .is_none()
                            .then(|| weak("Click a block for details", cx)),
                    )
                    .children(shares.into_iter().map(|(label, whole)| {
                        let share = node.size as f64 / tree.node(whole).size.max(1) as f64;
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(meter(share as f32, 48.0, cx))
                            .child(format!("{:.1}%", share * 100.0))
                            .child(weak(label, cx))
                    })),
            )
    }

    /// The totals or the last error on the left, disk usage on the right.
    fn status_bar(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let error = self.session.last_error.clone().map(|error| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    button("dismiss")
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(IconName::X))
                        .tooltip("Dismiss this error")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.session.last_error = None;
                            cx.notify();
                        })),
                )
                .child(
                    elastic(error.clone())
                        .id("error")
                        .text_color(Hsla::from(p.error))
                        .tooltip(text_tooltip(error))
                        .test_support(),
                )
        });
        // An error needs the room more than the disk usage does.
        let volume = self
            .session
            .loaded()
            .filter(|_| error.is_none())
            .and_then(|loaded| self.volume_usage(loaded, cx));
        bar()
            .min_h(px(32.0))
            .border_t_1()
            .border_color(Hsla::from(p.line))
            .children(self.status(cx))
            .children(error)
            .child(div().flex_1())
            .children(volume)
    }

    fn volume_usage(&self, loaded: &Loaded, cx: &App) -> Option<impl IntoElement + use<>> {
        let volumes = self.session.volumes.volumes()?;
        let v = volumes::containing(volumes, &loaded.tree.root_path)?;
        let bytes = |size| format_bytes(size, self.settings.opts.binary);
        let details = format!(
            "Volume {}: {} used of {}",
            v.mount_point.display(),
            bytes(v.used()),
            bytes(v.total),
        );
        Some(
            div()
                .id("volume")
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .child(icon(IconName::Database, palette(cx).weak))
                .child(meter(v.used() as f32 / v.total.max(1) as f32, 72.0, cx))
                .child(weak(
                    format!("{} free of {}", bytes(v.available), bytes(v.total)),
                    cx,
                ))
                .tooltip(text_tooltip(details)),
        )
    }

    fn status(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let loaded = match &self.session.state {
            AppState::Idle if self.session.last_error.is_none() => {
                return vec![weak("Ready", cx).into_any_element()];
            }
            AppState::Idle => return Vec::new(),
            AppState::Scanning(_) => {
                return vec![weak("Scanning — press Esc to cancel", cx).into_any_element()];
            }
            AppState::Loaded(loaded) => loaded,
        };
        // Instead of the totals: they are about to change, and a small window
        // has no room for both.
        if !loaded.rescans.is_empty() {
            let files: u64 = loaded.rescans.iter().map(|r| r.files).sum();
            let what = match loaded.rescans.as_slice() {
                [one] => {
                    let name = shown_name(loaded.tree.node(one.id));
                    format!("\"{}\"", truncate_middle(&name, 24))
                }
                many => format!("{} folders", many.len()),
            };
            let text = format!("Rescanning {what}: {} files", format_count(files));
            return vec![
                icon(IconName::RefreshCw, ACCENT).into_any_element(),
                div().flex_none().child(text).into_any_element(),
                button("stop-rescan")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::X))
                    .tooltip("Stop and keep the old numbers")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.with_loaded(cx, |loaded| loaded.rescans.clear());
                    }))
                    .into_any_element(),
            ];
        }

        // The whole scan; the open folder is in the details.
        let size = loaded.tree.node(loaded.tree.root()).size;
        let total = format!(
            "Total: {}{} in {} entries",
            format_bytes(size, self.settings.opts.binary),
            if loaded.tree.on_disk { " on disk" } else { "" },
            format_count(loaded.entries)
        );
        let mut parts = vec![div().flex_none().child(total).into_any_element()];
        if !loaded.excluded.is_empty() {
            let n = loaded.excluded.len();
            let plural = if n == 1 { "" } else { "s" };
            let mut lines: Vec<String> = loaded
                .excluded
                .iter()
                .take(12)
                .map(|path| truncate_middle(&path.display().to_string(), 70))
                .collect();
            if n > 12 {
                lines.push(format!("and {} more", n - 12));
            }
            lines.push("Change this in the Disk… menu.".into());
            parts.push(
                weak(format!("{n} other volume{plural} not counted"), cx)
                    .id("excluded")
                    .tooltip(text_tooltip(lines.join("\n")))
                    .into_any_element(),
            );
        }
        if !loaded.cloud.is_empty() {
            let n = loaded.cloud.len();
            let plural = if n == 1 { "" } else { "s" };
            parts.push(
                weak(format!("{n} folder{plural} only in the cloud"), cx)
                    .id("cloud")
                    .tooltip(text_tooltip(
                        "Their content is not on this disk, so its size is not known.\n\
                         Rescanning such a folder downloads it.",
                    ))
                    .into_any_element(),
            );
        }
        if !loaded.skipped.is_empty() {
            let warning = palette(cx).warning;
            let n = format_count(loaded.skipped.len() as u64);
            parts.push(
                div()
                    .id("skipped")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_color(Hsla::from(warning))
                    .child(icon(IconName::TriangleAlert, warning))
                    .child(format!("{n} skipped"))
                    .tooltip(text_tooltip(
                        "Some entries could not be read (no access); their sizes\n\
                         are missing, so totals may be under-counted.",
                    ))
                    .into_any_element(),
            );
        }
        parts
    }

    /// The keyboard and mouse help, on top of everything.
    fn help(&self, cx: &mut Context<Self>) -> AnyElement {
        let command = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        let rows = [
            ("Click".to_owned(), "Select a block"),
            ("Double-click, Enter".into(), "Open a folder"),
            ("Backspace".into(), "Go up one level"),
            ("Arrow keys".into(), "Move the selection"),
            (
                "T".into(),
                "Use the arrow keys in the folder tree or on the map",
            ),
            (
                "Right-click".into(),
                "Reveal, copy path, rescan, move to trash",
            ),
            (format!("{command}+click, Space"), "Mark for deletion"),
            ("Click in the legend".into(), "Highlight a file type"),
            (format!("{command}+F"), "Search by name"),
            ("Esc".into(), "Cancel the scan, clear the selection"),
            ("?, F1".into(), "Show or hide this help"),
        ];
        let p = palette(cx);
        let card = div()
            .id("help-card")
            .occlude()
            .flex()
            .flex_col()
            .gap_2()
            .p_5()
            .rounded(px(10.0))
            .border_1()
            .border_color(Hsla::from(p.line))
            .bg(Hsla::from(p.window))
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.set_help(false, window, cx)))
            .child(strong("Keyboard and mouse", cx).text_size(px(18.0)).pb_1())
            .children(rows.map(|(keys, action)| {
                div()
                    .flex()
                    .gap_6()
                    .child(strong(keys, cx).w(px(150.0)))
                    .child(action)
            }))
            .child(
                div()
                    .pt_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_color(Hsla::from(p.weak))
                            .child(concat!("Foldarion ", env!("CARGO_PKG_VERSION"))),
                    )
                    .child(
                        button("releases")
                            .small()
                            .label("All versions")
                            .on_click(|_, _, cx| cx.open_url(crate::update::RELEASES)),
                    )
                    .child(button("close-help").small().label("Close").on_click(
                        cx.listener(|this, _, window, cx| this.set_help(false, window, cx)),
                    )),
            )
            .test_support();
        deferred(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(Rgb::BLACK.alpha(0.45))
                .child(card),
        )
        .with_priority(3)
        .into_any_element()
    }
}

fn panel_title(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .pb_1()
        .child(strong(text, cx).text_size(px(15.0)))
}

fn centered() -> Div {
    div()
        .flex_1()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .pb_12()
}

fn scanning_screen(scanning: &Scanning, cx: &mut Context<FoldarionApp>) -> AnyElement {
    let elapsed = scanning.started.elapsed().as_secs_f64();
    let rate = scanning.files as f64 / elapsed.max(0.001);
    centered()
        .child(Spinner::new().color(ACCENT.into()).with_size(px(36.0)))
        .child(
            strong(format!("{} files", format_count(scanning.files)), cx)
                .pt_2()
                .text_size(px(26.0)),
        )
        .child(format!(
            "{} files/s · {elapsed:.0} s",
            format_count(rate as u64)
        ))
        .child(weak(
            truncate_middle(
                &scanning
                    .current
                    .display()
                    .to_string()
                    .replace(char::is_control, "␤"),
                70,
            ),
            cx,
        ))
        .child(
            div().pt_3().child(
                button("cancel")
                    .icon(Icon::new(IconName::CircleX))
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_scan(cx))),
            ),
        )
        .into_any_element()
}

/// The path from the scanned folder to the open one. The middle of a deep path
/// is folded into a "…" menu, so the bar never overflows.
fn breadcrumbs(loaded: &Loaded, cx: &mut Context<FoldarionApp>) -> Div {
    let tree = &loaded.tree;
    let label = |tree: &Tree, id: NodeId| truncate_end(&shown_name(tree.node(id)), 40);
    let mut chain = vec![loaded.current];
    while let Some(&id) = chain.last()
        && id != tree.root()
    {
        chain.push(tree.node(id).parent);
    }
    chain.reverse();
    let n = chain.len();
    let hidden = if n > MAX_CRUMBS { HEAD..n - TAIL } else { 0..0 };

    let mut path = bar().gap_1p5().overflow_hidden().child(
        button("up")
            .small()
            // Disabled rather than hidden at the root, so the path stays put.
            .disabled(loaded.current == tree.root())
            .icon(Icon::new(IconName::ArrowUp))
            .tooltip("Up one level (Backspace)")
            .on_click(cx.listener(|this, _, _, cx| this.with_loaded(cx, Loaded::go_up))),
    );
    for (i, &id) in chain.iter().enumerate() {
        if hidden.contains(&i) && i != hidden.start {
            continue;
        }
        if i > 0 {
            path = path.child(weak("/", cx));
        }
        if i == hidden.start && !hidden.is_empty() {
            let folded: Vec<(NodeId, String)> = chain[hidden.clone()]
                .iter()
                .map(|&id| (id, label(tree, id)))
                .collect();
            let app = cx.weak_entity();
            path = path.child(
                button("folded")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::Ellipsis))
                    .dropdown_menu(move |mut menu, _, _| {
                        for (id, label) in folded.clone() {
                            let app = app.clone();
                            menu =
                                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                    let _ = app.update(cx, |app, cx| {
                                        app.with_loaded(cx, |loaded| loaded.open(id));
                                    });
                                }));
                        }
                        menu
                    }),
            );
        } else if i == n - 1 {
            path = path.child(strong(label(tree, id), cx));
        } else {
            path = path.child(
                div()
                    .id(("crumb", i))
                    .flex_none()
                    .cursor_pointer()
                    .text_color(Hsla::from(palette(cx).link))
                    .hover(|link| link.underline())
                    .child(label(tree, id))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.with_loaded(cx, |loaded| loaded.open(id));
                    })),
            );
        }
    }
    path
}

/// Whole-disk picker: the mounted volumes with their free and total space.
fn disk_menu(
    app: &Entity<FoldarionApp>,
    popover: &Entity<PopoverState>,
    cx: &mut App,
) -> AnyElement {
    app.update(cx, |app, cx| {
        app.session.volumes.refresh(VOLUMES_MENU_TTL);
        app.keep_polling(cx);
    });
    let this = app.read(cx);
    let binary = this.settings.opts.binary;
    let one_volume = this.settings.one_volume;
    let hover = palette(cx).hover;
    let mut list = div().flex().flex_col();
    match this.session.volumes.volumes() {
        None => list = list.child(weak("Loading…", cx)),
        Some([]) => list = list.child("No volumes found"),
        Some(volumes) => {
            for (i, v) in volumes.iter().enumerate() {
                let (app, popover) = (app.clone(), popover.clone());
                let mount_point = v.mount_point.clone();
                let label = truncate_middle(&v.mount_point.display().to_string(), 50);
                let space = format!(
                    "{} free / {}",
                    format_bytes(v.available, binary),
                    format_bytes(v.total, binary),
                );
                list = list.child(
                    div()
                        .id(("volume", i))
                        .flex()
                        .justify_between()
                        .gap_6()
                        .px_2()
                        .py_1()
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .hover(|row| row.bg(Hsla::from(hover)))
                        .child(label)
                        .child(weak(space, cx))
                        .on_click(move |_, window, cx| {
                            popover.update(cx, |popover, cx| popover.dismiss(window, cx));
                            app.update(cx, |app, cx| {
                                app.popover_open = false;
                                app.start_scan(mount_point.clone(), window, cx);
                            });
                        }),
                );
            }
        }
    }
    let app = app.clone();
    div()
        .text_size(px(13.0))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            Checkbox::new("one-volume")
                .label("Skip other volumes inside")
                .tooltip(
                    "Do not count external and network drives mounted inside the \
                     scanned folder or disk. Applies to the next scan.",
                )
                .checked(one_volume)
                .on_click(move |&on, _, cx| {
                    app.update(cx, |app, cx| {
                        app.change_settings(cx, |s| s.one_volume = on);
                    });
                }),
        )
        .child(rule(cx))
        .child(list)
        .into_any_element()
}

fn rule(cx: &App) -> Div {
    div().w_full().h(px(1.0)).bg(Hsla::from(palette(cx).line))
}

/// The view options, in two columns.
fn view_menu(app: &Entity<FoldarionApp>, _: &Entity<PopoverState>, cx: &mut App) -> AnyElement {
    let this = app.read(cx);
    let settings = this.settings.clone();
    let opts = settings.opts;
    let min_side = this.min_side.clone();

    let radio = |id: &'static str, i: usize, label: &'static str, on: bool| {
        Radio::new((id, i)).label(label).checked(on)
    };
    let check = |id: &'static str, label: &'static str, on: bool, set: fn(&mut _, bool)| {
        let app = app.clone();
        Checkbox::new(id)
            .label(label)
            .checked(on)
            .on_click(move |&on, _, cx| {
                app.update(cx, |app, cx| app.change_settings(cx, |s| set(s, on)));
            })
    };
    let change = |set: Box<dyn Fn(&mut crate::settings::Settings)>| {
        let app = app.clone();
        move |_: &bool, _: &mut Window, cx: &mut App| {
            app.update(cx, |app, cx| app.change_settings(cx, |s| set(s)));
        }
    };
    let group =
        |title: &'static str, cx: &App| div().flex().flex_col().gap_1p5().child(weak(title, cx));

    let schemes = ColorScheme::ALL.into_iter().enumerate().map(|(i, scheme)| {
        radio("scheme", i, scheme.label(), opts.scheme == scheme)
            .on_click(change(Box::new(move |s| s.opts.scheme = scheme)))
    });
    let themes = ThemePref::ALL.into_iter().enumerate().map(|(i, theme)| {
        let app = app.clone();
        radio("theme", i, theme.label(), settings.theme == theme).on_click(move |_, window, cx| {
            app.update(cx, |app, cx| app.change_settings(cx, |s| s.theme = theme));
            style::apply_theme(theme, window, cx);
        })
    });
    let units = [("Binary (GiB)", true), ("Decimal (GB)", false)]
        .into_iter()
        .enumerate()
        .map(|(i, (label, binary))| {
            radio("units", i, label, opts.binary == binary)
                .on_click(change(Box::new(move |s| s.opts.binary = binary)))
        });
    let measures = [("File size", false), ("Space on disk", true)]
        .into_iter()
        .enumerate()
        .map(|(i, (label, on_disk))| {
            let app = app.clone();
            radio("measure", i, label, settings.on_disk == on_disk).on_click(move |_, _, cx| {
                app.update(cx, |app, cx| app.measure(on_disk, cx));
            })
        });
    let levels = LEVELS.into_iter().enumerate().map(|(i, (levels, label))| {
        radio("levels", i, label, opts.levels == levels)
            .on_click(change(Box::new(move |s| s.opts.levels = levels)))
    });

    let left = div()
        .flex()
        .flex_col()
        .gap_4()
        .child(group("Color scheme", cx).children(schemes))
        .child(group("Theme", cx).children(themes))
        .child(group("Size", cx).children(measures))
        .child(group("Units", cx).children(units));
    let right = div()
        .flex()
        .flex_col()
        .gap_4()
        .child(group("Levels on the map", cx).children(levels))
        .child(
            group("Show", cx)
                .child(check(
                    "percent",
                    "% in labels",
                    opts.show_percent,
                    |s, on| s.opts.show_percent = on,
                ))
                .child(check(
                    "show-tree",
                    "Folder tree",
                    settings.show_tree,
                    |s, on| s.show_tree = on,
                ))
                .child(check(
                    "show-top",
                    "Largest-files panel",
                    settings.show_top,
                    |s, on| s.show_top = on,
                ))
                .child(check(
                    "legend",
                    "Color legend",
                    opts.show_legend,
                    |s, on| s.opts.show_legend = on,
                )),
        )
        .child(group("Colors", cx).child(check(
            "colorblind",
            "Colorblind-safe palette",
            opts.colorblind,
            |s, on| s.opts.colorblind = on,
        )));
    div()
        .text_size(px(13.0))
        .flex()
        .flex_col()
        .gap_4()
        .child(div().flex().gap_8().child(left).child(right))
        .child(rule(cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(weak("Min block", cx))
                .child(div().flex_1().child(Slider::new(&min_side)))
                .child(div().w(px(44.0)).child(format!("{} px", opts.min_side))),
        )
        .into_any_element()
}

/// Covers the window while something is dragged over it.
fn drop_overlay(cx: &mut Context<FoldarionApp>) -> Div {
    div()
        .invisible()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(Rgb::BLACK.alpha(0.85))
        .border(px(4.0))
        .border_color(Hsla::from(ACCENT))
        .text_size(px(24.0))
        .text_color(Hsla::white())
        .group_drag_over::<ExternalPaths>("app", |overlay| overlay.visible())
        .child("Drop a folder to scan it")
        .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
            if let Some(dir) = paths.paths().iter().find(|path| path.is_dir()) {
                this.start_scan(dir.clone(), window, cx);
            }
        }))
}
