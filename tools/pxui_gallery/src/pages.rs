// The gallery pages, against the wrapper `pxui`.
use super::inputs;
use pxui::{Dialog, DialogButton, Handle, Image, Menu, MenuItem, Overlay, Pick, TreeNode, Ui};
use pxui::theme::Look;
use pxui::motion::{Glide, rect_travel, staggered_entry_keys};
use pxui_types::{a11y::Role, geom::Edges, layout::{Align, Along, Cell, Grid, Justify, Placement, Side, Track}, Axis, Flags, Node, Size};
use pxui_types::theme::{Curve, Font};
use pxui_types::ui::{Keyframe, Keyframes};
use pxui_types::theme::Part;
use pxui_types::ui::{Key, Presentation, SectionList, SectionPart};
use std::fmt::Write;

/// The page area every page is laid out for (the goldens render it at this size).
pub const PAGE_W: i64 = 640;
pub const PAGE_H: i64 = 464;
/// The window: the menu bar, the chrome (tabs, switches), the page and the readout.
pub const WINDOW_W: i64 = PAGE_W;
pub const CHROME_H: f32 = 48.0;
pub const WINDOW_H: i64 = 24 + CHROME_H as i64 + PAGE_H + 24;
pub const PAGES: [&str; 6] = ["Kit", "Controls", "Collections", "Overlays", "Layout", "Lists"];
pub const MENU_RELOAD: i64 = 1;
pub const MENU_TOAST: i64 = 2;
pub const MENU_OPEN_URL: i64 = 3;
pub const MENU_NOTIFY: i64 = 4;
pub const MENU_QUIT: i64 = 5;
pub const MENU_PAGE_BASE: i64 = 100;

const FILE_ITEMS: [pxui::MenuItem; 5] = [
    pxui::MenuItem::new("Reload theme").shortcut("Cmd+R").id(MENU_RELOAD),
    pxui::MenuItem::new("Toast").id(MENU_TOAST),
    pxui::MenuItem::new("Open URL").id(MENU_OPEN_URL),
    pxui::MenuItem::new("Send Notification").id(MENU_NOTIFY),
    pxui::MenuItem::new("Quit").shortcut("Cmd+Q").id(MENU_QUIT),
];
const PAGE_TABS: [pxui::Segment; 6] = [pxui::Segment::new(PAGES[0]), pxui::Segment::new(PAGES[1]), pxui::Segment::new(PAGES[2]), pxui::Segment::new(PAGES[3]), pxui::Segment::new(PAGES[4]), pxui::Segment::new(PAGES[5])];
const PAGE_ITEMS: [pxui::MenuItem; 6] = [
    pxui::MenuItem::new(PAGES[0]).shortcut("Cmd+1").id(MENU_PAGE_BASE),
    pxui::MenuItem::new(PAGES[1]).shortcut("Cmd+2").id(MENU_PAGE_BASE + 1),
    pxui::MenuItem::new(PAGES[2]).shortcut("Cmd+3").id(MENU_PAGE_BASE + 2),
    pxui::MenuItem::new(PAGES[3]).shortcut("Cmd+4").id(MENU_PAGE_BASE + 3),
    pxui::MenuItem::new(PAGES[4]).shortcut("Cmd+5").id(MENU_PAGE_BASE + 4),
    pxui::MenuItem::new(PAGES[5]).shortcut("Cmd+6").id(MENU_PAGE_BASE + 5),
];
pub const MENUS: [pxui::MenuBarMenu; 2] = [pxui::MenuBarMenu::new("File", &FILE_ITEMS), pxui::MenuBarMenu::new("View", &PAGE_ITEMS)];
const NAMES: [&str; 12] = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa", "lambda", "mu"];
pub const ROWS: usize = 100_000;
/// How long a toast shows.
pub const TOAST_SECONDS: f64 = 3.0;

fn node(ui: &mut Ui, label: &'static str, desc: Node) -> Handle {
    ui.node(Key::Label(label), desc)
}

/// What the gallery holds between frames. `page_rev` and `chrome_rev` are the views' revisions: an
/// app change that input did not cause bumps them.
pub struct Gallery {
    pub page: usize,
    pub dusk: bool,
    pub compact: bool,
    pub rtl: bool,
    pub reduced: bool,
    /// the switches changed what the host applies (theme, direction) since it last looked
    pub host_dirty: bool,
    pub chrome_rev: u64,
    pub page_rev: u64,
    pub quit: bool,
    pub reload: bool,
    pub open_url_request: Option<&'static str>,
    pub notify_request: bool,
    // kit page
    pub animate: bool,
    pub wire: bool,
    pub caption: String,
    pub snap: bool,
    pub scale: String,
    pub notes: String,
    pub hints: &'static [(&'static str, &'static str)],
    // controls page
    pub check: bool,
    pub radio: usize,
    pub slider: f32,
    pub tab: usize,
    pub segment: usize,
    pub choice: usize,
    pub search: String,
    pub adds: u32,
    pub image: Option<Image>,
    // collections page
    pub list: pxui::ListState,
    pub nodes: Vec<TreeNode>,
    /// the outline's open nodes, selection and shown rows; its nodes never change, so one revision keeps its rows
    pub tree: pxui::TreeState,
    pub table: pxui::TableState,
    pub old_table: pxui::TableState,
    /// The old-table's cell text, kept so a frame's rows format into the same storage.
    cell: String,
    pub split: f32,
    // overlays page
    pub dialog: bool,
    pub menu_at: Option<pxui_types::geom::Point>,
    pub picker: bool,
    pub said: &'static str,
    // layout page: target and track of the reversible chip
    slide: Option<(f64, Glide)>,
    slide_right: bool,
    slide_chip: Option<Handle>,
    /// the toasts shown (each goes `TOAST_SECONDS` after it showed, or when clicked), each keyed by its id, and the ids given so far
    pub toasts: Vec<pxui::Toast<'static>>,
    pub toasted: i64,
    /// the busy widgets of the last build of the page (for `busy_step`) and the readout
    pub busy: Vec<Handle>,
    pub readout: Option<Handle>,
    // lists page: the queue's order (indices into the names), the playlists' selection, the top-anchored palette and the drops taken
    pub queue: Vec<usize>,
    pub playlists: pxui::ListState,
    pub palette: bool,
    pub dropped: &'static str,
}

impl Gallery {
    /// The collections page's table: sorted by name, its second row selected.
    fn points() -> pxui::TableState {
        let mut table = pxui::TableState::new();
        table.sort = Some((0, pxui::Sort::Ascending));
        table.selection.rows = vec![0; ROWS];
        table.selection.rows[1] = pxui::ListState::SELECTED;
        table
    }

    pub fn new() -> Gallery {
        Gallery {
            page: 0, dusk: false, compact: false, rtl: false, reduced: false, host_dirty: false, chrome_rev: 0, page_rev: 0, quit: false, reload: false, open_url_request: None, notify_request: false,
            animate: true, wire: false, caption: "Functional UI".to_owned(), snap: true, scale: "1.5".to_owned(), notes: "(circle 4)\n(grid 8 8)".to_owned(),
            hints: &[("enter", "apply"), ("esc", "close")],
            check: true, radio: 1, slider: 0.4, tab: 0, segment: 1, choice: 2, search: String::new(), adds: 0, image: None,
            list: pxui::ListState::new(), nodes: (0..ROWS).map(|i| TreeNode { depth: [0, 1, 2, 2, 1, 2][i % 6], children: matches!(i % 6, 0 | 1 | 4) as u8 }).collect(),
            tree: pxui::TreeState { open: (0..ROWS).map(|i| (i < 6) as u8).collect(), selected: Some(2), visible: vec![0; ROWS], revision: Some(0) }, table: Gallery::points(), old_table: pxui::TableState::new(), cell: String::new(), split: 0.34,
            dialog: false, menu_at: None, picker: false, said: "", slide: None, slide_right: false, slide_chip: None, toasts: Vec::with_capacity(8), toasted: 0, busy: Vec::with_capacity(4), readout: None,
            queue: (0..8).collect(), playlists: pxui::ListState::new(), palette: false, dropped: "",
        }
    }

    /// Add a toast (the UI times it out).
    pub fn toast(&mut self, text: &'static str) {
        if self.toasts.len() == self.toasts.capacity() {
            self.toasts.remove(0);
        }
        self.toasted += 1;
        self.toasts.push(pxui::Toast::new(self.toasted, text));
    }

    /// Dispatches a menu-bar action id from either the in-window bar or the native menu bar.
    pub fn handle_menu_action(&mut self, id: i64) {
        match id {
            MENU_RELOAD => self.reload = true,
            MENU_TOAST => self.toast("Hello from the menu"),
            MENU_OPEN_URL => self.open_url_request = Some("https://example.com"),
            MENU_NOTIFY => self.notify_request = true,
            MENU_QUIT => self.quit = true,
            page if (MENU_PAGE_BASE..MENU_PAGE_BASE + PAGES.len() as i64).contains(&page) => {
                let target = (page - MENU_PAGE_BASE) as usize;
                if target != self.page {
                    (self.page, self.page_rev, self.chrome_rev) = (target, self.page_rev + 1, self.chrome_rev + 1);
                }
            }
            _ => {}
        }
    }

    /// Handles a URL-scheme open or notification tap event.
    pub fn handle_open_url(&mut self, url: &str) {
        if let Some(rest) = url.strip_prefix("pxui-gallery://page/")
            && let Ok(page) = rest.parse::<usize>()
        {
            let target = page % PAGES.len();
            if target != self.page {
                (self.page, self.page_rev, self.chrome_rev) = (target, self.page_rev + 1, self.chrome_rev + 1);
            }
            self.toast("Opened URL route");
        } else {
            self.toast("Opened external URL");
        }
    }
}

impl Default for Gallery {
    fn default() -> Gallery {
        Gallery::new()
    }
}

fn names(i: usize, put: &mut dyn FnMut(&str)) {
    put(NAMES[i % NAMES.len()]);
}

fn cells(i: usize, c: usize, put: &mut dyn FnMut(&str)) {
    put(NAMES[(i * 7 + c * 3) % NAMES.len()]);
}

fn text_only(look: &Look) -> Look { Look::NONE.text(look.text).font(look.font) }

/// A column `w` wide at `at` in its parent (a page's free-standing panel spot).
fn column(ui: &mut Ui, label: &'static str, at: (f32, f32), w: f32, h: Size, f: &mut dyn FnMut(&mut Ui)) {
    let n = node(ui, label, Node::DEFAULT.w(Size::Px(w)).h(h).at(at.0, at.1));
    ui.within(&n, f);
}

/// The kit page: the original kit panel (exactly the `kit_panel` golden's) and, to its right, the
/// rest of the old kit: inspector section, rows and button, a value field, a text area, a footer
/// and the read-only table.
pub fn kit_page(ui: &mut Ui, s: &mut Gallery) {
    ui.panel("panel", &Overlay::DEFAULT, &mut |ui: &mut Ui| {
        ui.label("PXUI", pxui::Label::DEFAULT);
        s.animate = ui.toggle("animate", "Animate", s.animate, &pxui::Toggle::DEFAULT).changed != s.animate;
        s.wire = ui.toggle("wire", "Wire", s.wire, &pxui::Toggle::DEFAULT).changed != s.wire;
        inputs::caption(ui, &mut s.caption);
        if ui.button("button", "Quit", &pxui::Button::DEFAULT).clicked {
            s.quit = true;
        }
    });
    ui.panel("inspector", &Overlay::DEFAULT.at(pxui_types::geom::Point::new(332.0, 12.0)).w_px(296.0).window(), &mut |ui: &mut Ui| {
        let _ = pxui::ext::inspector_section(ui, "section", true, None, "Inspector", &mut |ui: &mut Ui| {
            s.snap = pxui::ext::inspector_toggle(ui, "snap", "Snap", s.snap);
            let _ = pxui::ext::inspector_readout(ui, None, "count", "Points", "1,024");
            let (row, cx, cy, cw) = pxui::ext::inspector_row(ui, None, None, "scale", "Scale");
            ui.within(&row, &mut |ui: &mut Ui| {
                inputs::scale(ui, (cx, cy, cw), &mut s.scale);
            });
            if pxui::ext::inspector_button(ui, "reset", "Reset") {
                s.scale = "1.5".to_owned();
            }
        });
        let notes = node(ui, "notes", Node::DEFAULT.h(Size::Px(64.0)));
        ui.within(&notes, &mut |ui: &mut Ui| {
            // None: unchanged. Some: the new text, borrowed until the next call on `ui`.
            inputs::notes(ui, &mut s.notes);
        });
        pxui::ext::footer(ui, Some("2 keys"), s.hints);
    });
    column(ui, "old-table", (332.0, 250.0), 296.0, Size::Px(200.0), &mut |ui: &mut Ui| {
        // the read-only text table of 1.x is gone (D28): the same 1,000 rows of text through `table`
        const OLD_COLUMNS: [pxui::Column; 3] = [pxui::Column::new("row").w_px(64.0), pxui::Column::new("name").share(1.0), pxui::Column::new("x").w_px(80.0)];
        let (cell, table) = (&mut s.cell, &mut s.old_table);
        let _ = ui.table("old-table", &OLD_COLUMNS, 1000, &|i| i as i64, table, &pxui::Table::DEFAULT, &mut |ui: &mut Ui, r: usize, c: usize, _| {
            cell.clear();
            let _ = if c == 0 { write!(cell, "{r}") } else if c == 1 { cell.write_str(NAMES[r % NAMES.len()]) } else { write!(cell, "{:.2}", r as f64 * 0.25) };
            ui.item_text(cell);
        });
    });
}

/// The controls page: every value widget, two columns.
pub fn controls_page(ui: &mut Ui, s: &mut Gallery) {
    s.busy.clear();
    ui.panel("values", &Overlay::DEFAULT.w_px(296.0), &mut |ui: &mut Ui| {
        ui.label("Values", pxui::Label::DEFAULT);
        s.check = s.check != ui.checkbox("snap-to-grid", "Snap to grid", s.check, &pxui::Checkbox::DEFAULT).clicked;
        s.radio = ui.radio("quality", &[pxui::Segment::new("Draft"), pxui::Segment::new("Normal"), pxui::Segment::new("Final")], Some(s.radio), &pxui::Radio::DEFAULT.name("Quality")).chosen.unwrap_or(s.radio);
        s.slider = ui.slider("opacity", "Opacity", s.slider, 0.0..=1.0, &pxui::Slider::DEFAULT).value;
        let _ = ui.progress("export", "Export", Some(s.slider), &pxui::Progress::DEFAULT);
        let p = ui.progress("indexing", "Indexing", None, &pxui::Progress::DEFAULT);
        s.busy.push(p);
        let row = node(ui, "spin-row", Node::DEFAULT.h(Size::Px(24.0)).axis(Axis::Row).align(Align::Center).padding(Edges::ZERO.l(12.0)).gap(8.0));
        ui.within(&row, &mut |ui: &mut Ui| {
            let sp = ui.spinner("loading", "Loading", &pxui::Spinner::DEFAULT);
            s.busy.push(sp);
            let b = ui.badge("count", "Count", "NEW", &pxui::Badge::DEFAULT);
            ui.tooltip(&b, "A badge: a small label in the accent");
        });
        s.segment = ui.segmented("align", &[pxui::Segment::new("Left"), pxui::Segment::new("Centre"), pxui::Segment::new("Right")], Some(s.segment), &pxui::Segmented::DEFAULT.name("Align")).chosen.unwrap_or(s.segment);
        const BLENDS: [pxui::Segment; 5] = [pxui::Segment::new("Normal"), pxui::Segment::new("Multiply"), pxui::Segment::new("Screen"), pxui::Segment::new("Overlay"), pxui::Segment::new("Add")];
        s.choice = ui.dropdown("blend", "Blend", &BLENDS, Some(s.choice), &pxui::Dropdown::DEFAULT).chosen.unwrap_or(s.choice);
    });
    ui.panel("more", &Overlay::DEFAULT.at(pxui_types::geom::Point::new(332.0, 12.0)).w_px(296.0), &mut |ui: &mut Ui| {
        s.tab = ui.tabs("sections", &[pxui::Segment::new("Layer"), pxui::Segment::new("Mask"), pxui::Segment::new("Effects")], Some(s.tab), &pxui::Tabs::DEFAULT.name("Sections")).chosen.unwrap_or(s.tab);
        inputs::layer_search(ui, &mut s.search);
        let row = node(ui, "icons", Node::DEFAULT.h(Size::Px(28.0)).axis(Axis::Row).align(Align::Center).padding(Edges::ZERO.l(12.0)).gap(4.0));
        ui.within(&row, &mut |ui: &mut Ui| {
            for (key, name, glyph) in [("add", "Add", '+'), ("remove", "Remove", '-'), ("close", "Close", '\u{d7}')] {
                if ui.icon_button(key, pxui::Icon::Glyph(glyph), name, &pxui::IconButton::DEFAULT).clicked {
                    s.adds += 1;
                }
            }
        });
        let _ = ui.scroll_view("scroll-both", Node::DEFAULT.h_px(96.0), &mut |ui: &mut Ui| {
            const ROW: Node = Node::DEFAULT.w(Size::Px(420.0)).h(Size::Px(22.0));
            let row = ROW.look(Look::NONE.text(ui.theme().value.idle.text));
            for (i, name) in NAMES.iter().enumerate() {
                let n = node(ui, name, row.inset(Edges::ZERO.l(8.0 + 8.0 * i as f32)));
                let _ = ui.text(&n, name);
            }
        });
        if let Some(image) = s.image.clone() {
            let row = node(ui, "images", Node::DEFAULT.h(Size::Px(56.0)).axis(Axis::Row).align(Align::Center).padding(Edges::ZERO.l(12.0)).gap(8.0));
            ui.within(&row, &mut |ui: &mut Ui| {
                inputs::images(ui, &image);
            });
        }
    });
}

/// The collections page's table columns: a sortable, resizable name and two fixed columns.
const POINTS: [pxui::Column; 3] = [pxui::Column::new("Name").sortable(true).w_px(96.0), pxui::Column::new("Group").sortable(true).w_px(72.0), pxui::Column::new("Tag").w_px(72.0)];

/// The collections page: a list beside a split of a tree over a table, all virtual over 100,000.
pub fn collections_page(ui: &mut Ui, s: &mut Gallery) {
    let pad = node(ui, "collections", Node::DEFAULT.w(Size::Grow).h(Size::Grow).padding(Edges::all(12.0)));
    ui.within(&pad, &mut |ui: &mut Ui| {
        let ratio = s.split;
        if let Some(r) = ui.split("split", ratio, &pxui::Split::DEFAULT.min_a(120.0).min_b(200.0), &mut |ui: &mut Ui| {
            let _ = ui.selection_list("files", ROWS, &|i| i as i64, &mut s.list, &pxui::SelectionList::DEFAULT.mode(pxui::SelectMode::Multi), &mut |ui: &mut Ui, part, _| if let pxui_types::ui::SectionPart::Row(i) = part { names(i, &mut |t| ui.item_text(t)) });
        }, &mut |ui: &mut Ui| {
            let half = node(ui, "right", Node::DEFAULT.w(Size::Grow).h(Size::Grow).padding(Edges::ZERO.l(8.0)).gap(8.0));
            ui.within(&half, &mut |ui: &mut Ui| {
                let top = node(ui, "tree-box", Node::DEFAULT.h(Size::Grow));
                ui.within(&top, &mut |ui: &mut Ui| {
                    // the outline's nodes never change and only the tree expands them: one revision keeps its rows
                    let _ = ui.tree("outline", &s.nodes, &mut s.tree, &mut |ui: &mut Ui, i: usize| names(i, &mut |t| ui.item_text(t)));
                });
                let bottom = node(ui, "table-box", Node::DEFAULT.h(Size::Grow));
                ui.within(&bottom, &mut |ui: &mut Ui| {
                    let _ = ui.table("points", &POINTS, ROWS, &|i| i as i64, &mut s.table, &pxui::Table::DEFAULT, &mut |ui: &mut Ui, r: usize, c: usize, _| cells(r, c, &mut |t| ui.item_text(t)));
                });
            });
        }).ratio {
            s.split = r;
        }
    });
}

/// The overlays page: buttons that open the dialog, a context menu, the picker in a modal and a
/// toast; a tooltip on a resting pointer.
pub fn overlays_page(ui: &mut Ui, s: &mut Gallery) {
    ui.panel("overlays", &Overlay::DEFAULT.w_px(296.0), &mut |ui: &mut Ui| {
        ui.label("Overlays", pxui::Label::DEFAULT);
        // One call site for the four buttons: the page's code no longer depends on how many `button::<&str>` calls the inliner takes
        // (a sixth swung abi_bench's static Overlays by about 180 instructions); the same four buttons, keys and actions.
        for (i, text) in ["Open dialog", "Context menu", "Pick a preset", "Show a toast"].into_iter().enumerate() {
            if ui.button("button", text, &pxui::Button::DEFAULT).clicked {
                match i {
                    0 => s.dialog = true,
                    1 => s.menu_at = Some(pxui_types::geom::Point::new(140.0, 120.0)),
                    2 => s.picker = true,
                    _ => s.toast("Saved to disk"),
                }
            }
        }
        let row = node(ui, "tip-row", Node::DEFAULT.h(Size::Px(28.0)).axis(Axis::Row).align(Align::Center).padding(Edges::ZERO.l(12.0)));
        ui.within(&row, &mut |ui: &mut Ui| {
            let help = ui.icon_button("Help", pxui::Icon::Glyph('?'), "Help", &pxui::IconButton::DEFAULT).handle;
            ui.tooltip(&help, "Rest the pointer on a control to see its tip");
        });
        if !s.said.is_empty() {
            let _ = pxui::ext::inspector_message(ui, "said", s.said);
        }
    });
    if s.dialog {
        const BUTTONS: [DialogButton; 2] = [DialogButton::new("Cancel").cancel(), DialogButton::new("Delete").primary()];
        let answer = ui.dialog("delete-layer", "Delete layer", &BUTTONS, &Dialog::DEFAULT, &mut |ui: &mut Ui| { let _ = pxui::ext::inspector_message(ui, "body", "This cannot be undone."); });
        if answer.chosen.is_some() || answer.dismissed {
            (s.dialog, s.said) = (false, if answer.chosen == Some(1) { "Deleted the layer" } else { "Kept the layer" });
        }
    }
    if let Some(at) = s.menu_at {
        const ITEMS: [MenuItem; 4] = [MenuItem::new("Cut"), MenuItem::new("Copy"), MenuItem::new(""), MenuItem::new("Delete")];
        let menu = ui.menu(Key::from("context"), at, &ITEMS, &Menu::DEFAULT);
        if menu.chosen.is_some() {
            (s.menu_at, s.said) = (None, "Picked from the menu");
        } else if menu.dismissed {
            s.menu_at = None;
        }
    }
    if s.picker {
        let mut close = false;
        let _ = ui.modal("presets", &Overlay::DEFAULT.w_px(240.0).name("Presets"), &mut |ui: &mut Ui| {
            ui.label("Presets", pxui::Label::DEFAULT);
            let mut rows = |_: &str, rows: &mut pxui::PickRows| for n in &NAMES[..5] { rows.push(pxui::PickRow::new(n).detail("09-24")); };
            let pick = inputs::presets(ui, &mut rows);
            close = !matches!(pick, Pick::None);
        });
        if close {
            s.picker = false;
        }
    }
}

/// A captioned demo box of the layout page, `w` x `h` at `at`: its caption, then `f`'s nodes in a
/// box with a hairline (`body` its layout).
fn demo(ui: &mut Ui, title: &'static str, at: (f32, f32), (w, h): (f32, f32), body: Node, f: &mut dyn FnMut(&mut Ui)) {
    let (hint, border) = { let t = ui.theme(); (text_only(&t.hint.idle), t.field.idle.border) };
    let outer = node(ui, title, Node::DEFAULT.w(Size::Px(w)).h(Size::Px(h)).at(at.0, at.1).gap(4.0));
    ui.within(&outer, &mut |ui: &mut Ui| {
        let cap = node(ui, "caption", Node::DEFAULT.w(Size::Grow).h(Size::Px(14.0)).look(hint));
        let _ = ui.text(&cap, title);
        let frame = Look::NONE.border(border, 1.0);
        let b = node(ui, "body", body.w(Size::Grow).h(Size::Grow).look(frame).padding(Edges::all(4.0)));
        ui.within(&b, &mut *f);
    });
}

/// A filled chip: `k` picks the accent, the control or the track colour.
/// A coloured demo box. Repeated chips have no item id: siblings share one label and are identified by position (`#dup`).
fn chip(ui: &mut Ui, key: Key, k: usize, n: Node) -> Handle {
    let t = ui.tokens();
    let fill = [t.accent, t.control, t.track][k % 3];
    let border = if k % 3 == 2 { t.foreground } else { fill };
    ui.node(key, n.look((n.look).fill(fill).border(border, 1.0)))
}

fn px(w: f32, h: f32) -> Node {
    Node::DEFAULT.w(Size::Px(w)).h(Size::Px(h))
}

/// The layout page: flex weights and shrink, min/max/aspect, every justify and align mode with
/// baselines, wrap, a grid with spans, a z-ordered stack, a both-axis scroll box with a sticky header,
/// a virtual grid, an anchored popup and a keyframed chip; right to left with the RTL switch.
pub fn layout_page(ui: &mut Ui, s: &mut Gallery) {
    const COLS: &[Track] = &[Track::Fr(1.0), Track::Fit, Track::Px(24.0)];
    let row = Node::DEFAULT.axis(Axis::Row);
    let ink = text_only(&ui.theme().value.idle);
    let (col_w, gap) = (196.0, 14.0);
    let x = |c: usize| 12.0 + c as f32 * (col_w + gap);
    demo(ui, "Weights and shrink", (x(0), 12.0), (col_w, 104.0), Node::DEFAULT.gap(6.0), &mut |ui: &mut Ui| {
        for weights in [[1.0, 2.0, 3.0], [1.0, 1.0, 1.0]].iter() {
            let line = node(ui, "line", row.w(Size::Grow).h(Size::Px(16.0)).gap(4.0));
            ui.within(&line, &mut |ui: &mut Ui| {
                for (i, g) in weights.iter().enumerate() {
                    chip(ui, "chip".into(), i, Node::DEFAULT.w(Size::Grow).h(Size::Grow).grow(*g));
                }
            });
        }
        // two 100-point chips in 120 points, shrinking 1 : 3
        let line = node(ui, "shrink", row.w(Size::Px(120.0)).h(Size::Px(16.0)));
        ui.within(&line, &mut |ui: &mut Ui| {
            for (i, sh) in [1.0, 3.0].iter().enumerate() {
                chip(ui, "chip".into(), i + 1, px(100.0, 16.0).shrink(*sh));
            }
        });
        let line = node(ui, "minmax", row.w(Size::Grow).h(Size::Px(16.0)).gap(4.0));
        ui.within(&line, &mut |ui: &mut Ui| {
            chip(ui, "max".into(), 0, Node::DEFAULT.w(Size::Grow).h(Size::Grow).max_w(40.0));
            chip(ui, "free".into(), 1, Node::DEFAULT.w(Size::Grow).h(Size::Grow));
            chip(ui, "min".into(), 2, px(10.0, 16.0).min_w(50.0));
            chip(ui, "aspect".into(), 0, Node::DEFAULT.w(Size::Fit).h(Size::Px(16.0)).aspect(2.0));
        });
    });
    const JUSTIFY: [Justify; 6] = [Justify::Start, Justify::Center, Justify::End, Justify::SpaceBetween, Justify::SpaceAround, Justify::SpaceEvenly];
    demo(ui, "Justify, gap 4", (x(1), 12.0), (col_w, 104.0), Node::DEFAULT.gap(4.0), &mut |ui: &mut Ui| {
        for j in JUSTIFY.iter() {
            let line = node(ui, "line", row.w(Size::Grow).h(Size::Px(10.0)).justify(*j).gap(4.0));
            ui.within(&line, &mut |ui: &mut Ui| {
                for i in 0..3 {
                    chip(ui, "chip".into(), i, px(18.0, 10.0));
                }
            });
        }
    });
    const ALIGN: [Align; 5] = [Align::Start, Align::Center, Align::End, Align::Stretch, Align::Baseline];
    demo(ui, "Align, baseline last", (x(2), 12.0), (col_w, 104.0), row.gap(6.0), &mut |ui: &mut Ui| {
        for a in ALIGN.iter() {
            let col = node(ui, "col", row.w(Size::Grow).h(Size::Grow).align(*a).gap(2.0));
            ui.within(&col, &mut |ui: &mut Ui| {
                for size in [9i64, 13, 20].iter() {
                    let h = if *a == Align::Stretch { Size::Fit } else { Size::Px(*size as f32 + 4.0) };
                    let look = ink.font({ let mut record = Font::BODY; record.size = *size; record });
                    let fill = ui.tokens().track;
                    let n = node(ui, "tile", Node::DEFAULT.w(Size::Px(10.0)).h(h).look(look.fill(fill)));
                    let _ = ui.text(&n, "x");
                }
            });
        }
    });
    demo(ui, "Wrap at the given width", (x(0), 128.0), (col_w, 104.0), Node::DEFAULT, &mut |ui: &mut Ui| {
        // a wrapping Fit row whose width the column gives it
        let wrap = node(ui, "wrap", row.w(Size::Grow).h(Size::Fit).wrap().gap(4.0).row_gap(4.0));
        ui.within(&wrap, &mut |ui: &mut Ui| {
            for i in 0..11 {
                chip(ui, "chip".into(), i, px(14.0 + (i % 4) as f32 * 8.0, 14.0));
            }
        });
        chip(ui, "below".into(), 1, Node::DEFAULT.w(Size::Grow).h(Size::Px(8.0)).margin(Edges::ZERO.t(4.0)));
    });
    demo(ui, "Grid: fr, fit, 24; spans", (x(1), 128.0), (col_w, 104.0), Node::DEFAULT.grid(Grid::new(COLS, &[])).gap(4.0).row_gap(4.0), &mut |ui: &mut Ui| {
        chip(ui, "a".into(), 0, Node::DEFAULT.w(Size::Grow).h(Size::Px(14.0)));
        chip(ui, "b".into(), 1, px(30.0, 14.0));
        chip(ui, "c".into(), 2, Node::DEFAULT.w(Size::Grow).h(Size::Px(14.0)));
        // two rows of 14 under a 40-point row span: the content rows grow to hold it
        chip(ui, "row-span".into(), 1, Node::DEFAULT.cell(Cell::at(0, 1).span(1, 2)).w(Size::Grow).h(Size::Px(40.0)));
        // 70 points over the Fit and the 24 columns: the Fit one grows to hold it
        chip(ui, "col-span".into(), 0, px(70.0, 14.0).cell(Cell::at(1, 1).span(2, 1)));
        chip(ui, "d".into(), 2, Node::DEFAULT.cell(Cell::at(1, 2)).w(Size::Grow).h(Size::Px(14.0)));
    });
    demo(ui, "Stack in z order", (x(2), 128.0), (col_w, 104.0), Node::DEFAULT.axis(Axis::Stack).justify(Justify::Center).align(Align::Center), &mut |ui: &mut Ui| {
        for (i, (w, z, l)) in [(120.0, 0i16, 0.0), (70.0, 2, 40.0), (50.0, 1, 110.0)].iter().enumerate() {
            chip(ui, "chip".into(), i, px(*w, *w / 2.0).z(*z).margin(Edges::ZERO.l(*l)));
        }
    });
    demo(ui, "Scroll both ways, sticky", (x(0), 244.0), (col_w, 104.0), Node::DEFAULT.flags(Flags::SCROLL | Flags::SCROLL_X | Flags::CLIP).gap(2.0), &mut |ui: &mut Ui| {
        let input = ui.tokens().input;
        let head = chip(ui, "head".into(), 0, Node::DEFAULT.flags(Flags::STICKY).w(Size::Px(320.0)).h(Size::Px(14.0)).look(Look::NONE.text(input)));
        let _ = ui.text(&head, "sticky header");
        for i in 0..8 {
            chip(ui, "chip".into(), 1 + i % 2, px(320.0 - 20.0 * i as f32, 14.0));
        }
    });
    demo(ui, "grid_list of 100,000", (x(1), 244.0), (col_w, 104.0), Node::DEFAULT, &mut |ui: &mut Ui| {
        let t = ui.tokens();
        let _ = ui.grid_list("cells", 100_000, &pxui::GridList::DEFAULT.w_px(22.0).h_px(14.0), &mut |ui: &mut Ui, i: usize| {
            let look = Look::NONE.fill(if i % 7 == 0 { t.accent } else { t.control }).border(t.panel, 1.0);
            node(ui, "cell", Node::DEFAULT.w(Size::Grow).h(Size::Grow).look(look));
        });
    });
    let mut anchor = None;
    let mut stagger = false;
    demo(ui, "Anchored popup, keyframes", (x(2), 244.0), (col_w, 104.0), Node::DEFAULT.gap(6.0), &mut |ui: &mut Ui| {
        let now = ui.now();
        if ui.button("button", "Bounce", &pxui::Button::DEFAULT).clicked {
            s.slide_right = !s.slide_right;
            stagger = !ui.tokens().reduced_motion;
            let target = if s.slide_right { 1.0 } else { 0.0 };
            let run = s.slide.map_or_else(
                || Glide::new(0.42, 4.0, 0.0, None, target),
                |(start, run)| run.take_over((now - start) as f32, 0.42, target),
            );
            s.slide = Some((now, run));
        }
        let a = chip(ui, "anchor".into(), 2, px(60.0, 16.0));
        anchor = Some(ui.rect(&a));
        if s.slide.is_some() {
            s.slide_chip = Some(ui.view_of("bouncer", &0, &mut |ui: &mut Ui| {
                chip(ui, "ink".into(), 0, px(16.0, 16.0));
            }));
        } else {
            chip(ui, "bouncer".into(), 0, px(16.0, 16.0));
        }
    });
    // the popup sits by the anchor's last laid-out rectangle, outside the page's flow (the first
    // build has none yet: one more frame)
    if anchor.is_some_and(|a| a.w <= 0.0) {
        let _ = ui.request_frame();
    }
    if let Some(a) = anchor.filter(|a| a.w > 0.0) {
        let place = Placement { side: Side::Right, align: Along::Center, gap: 4.0, margin: 4.0, flip: true };
        let (input, border, foreground) = { let t = ui.theme(); (t.tokens.input, t.field.idle.border, t.tokens.foreground) };
        let _ = ui.anchored("popup", a, &Overlay::DEFAULT.place(place), &mut |ui: &mut Ui| {
            let n = node(ui, "popup-body", Node::DEFAULT.w(Size::Px(96.0)).h(Size::Px(24.0)).look(Look::NONE.fill(input).border(border, 1.0).text(foreground)).inset(Edges::ZERO.l(6.0)));
            let _ = ui.text(&n, "anchored, flips");
        });
    }
    demo(ui, "Column of rows, fit height", (x(0), 360.0), (col_w * 3.0 + gap * 2.0, 92.0), Node::DEFAULT.axis(Axis::Row).gap(8.0).align(Align::Start), &mut |ui: &mut Ui| {
        for words in [["one", "two", "three"], ["start", "middle", "end"], ["a", "bb", "ccc"]].iter() {
            let border = ui.theme().field.idle.border;
            let col = node(ui, "col", Node::DEFAULT.w(Size::Grow).h(Size::Fit).gap(2.0).padding(Edges::new(4.0, 2.0, 4.0, 2.0)).look(Look::NONE.border(border, 1.0)));
            ui.within(&col, &mut |ui: &mut Ui| {
                for (i, w) in words.iter().enumerate() {
                    let n = node(ui, w, Node::DEFAULT.w(Size::Grow).h(Size::Px(16.0)).look(ink).inset(Edges::ZERO.l(2.0)));
                    let _ = ui.text(&n, w);
                    if stagger {
                        let curve = Curve::Glide { duration: 0.4, c: 9.0 };
                        let keys = staggered_entry_keys(curve, 0.4, i as f32 * 0.06, (20.0, 0.0), (0.1, 0.9), [0.06, 0.13, 0.25]);
                        ui.animate_keys(&n, &keys, &Keyframes::DEFAULT);
                    }
                }
            });
        }
    });
}

/// The lists page: a queue whose rows move by their handles (and take a dragged name between rows), a plain node that takes a drop,
/// playlists (virtual over 100,000) that take a drop between rows, and a palette in a top-anchored modal.
pub fn lists_page(ui: &mut Ui, s: &mut Gallery) {
    let pad = node(ui, "lists", Node::DEFAULT.w(Size::Grow).h(Size::Grow).axis(Axis::Row).padding(Edges::all(12.0)).gap(12.0));
    let ink = Look::NONE.text(ui.theme().value.idle.text);
    let grip = Look::NONE.border(ui.theme().field.idle.border, 1.0).radii([2.0; 4]);
    ui.within(&pad, &mut |ui: &mut Ui| {
        let left = node(ui, "queue-box", Node::DEFAULT.w(Size::Px(220.0)).h(Size::Grow));
        ui.within(&left, &mut |ui: &mut Ui| {
            let queue = &s.queue;
            let r = ui.section_list("queue", &SectionList::new(queue.len()).row_h(24.0).reorder(true), &|i| queue[i] as i64, &mut |ui: &mut Ui, part, _| if let SectionPart::Row(i) = part {
                let row = node(ui, "row", Node::DEFAULT.w(Size::Grow).h(Size::Grow).axis(Axis::Row).align(Align::Center));
                ui.within(&row, &mut |ui: &mut Ui| {
                    // the handle: a small ridged box (no text, so a row is three library nodes and one text)
                    ui.part(Part::HANDLE, Node::DEFAULT.w(Size::Px(12.0)).h(Size::Px(12.0)).margin(Edges::ZERO.l(4.0).r(8.0)).look(grip));
                    let name = node(ui, "name", Node::DEFAULT.w(Size::Grow).h(Size::Px(18.0)).look(ink));
                    let _ = ui.text(&name, NAMES[queue[i] % NAMES.len()]);
                });
            });
            if let Some((from, to)) = r.moved {
                let item = s.queue.remove(from);
                s.queue.insert(to, item);
            }
            if let Some(at) = r.drop_at {
                s.queue.insert(at, s.queue.len());
            }
        });
        let right = node(ui, "drops", Node::DEFAULT.w(Size::Grow).h(Size::Grow).gap(8.0));
        ui.within(&right, &mut |ui: &mut Ui| {
            s.palette = ui.toggle("palette", "Palette", s.palette, &pxui::Toggle::DEFAULT).changed != s.palette;
            let field = ui.theme().field.idle;
            let chip = node(ui, "chip", Node::DEFAULT.flags(Flags::CLICKABLE).h(Size::Px(24.0)).look(field).inset(Edges::ZERO.l(8.0)));
            let _ = ui.text(&chip, "Drag me to a list or the bin");
            if ui.signal(&chip).held {
                ui.carry(Some(&chip), "name", "omega");
            }
            let bin = node(ui, "bin", Node::DEFAULT.h(Size::Px(48.0)).look(ink.border(field.border, 1.0)).inset(Edges::ZERO.l(8.0).t(4.0)));
            let _ = ui.text(&bin, if s.dropped.is_empty() { "Bin: any node takes a drop" } else { s.dropped });
            if let Some(pxui::DropRef::Dropped(_)) = ui.drop_target(&bin) {
                s.dropped = "Dropped in the bin";
            }
            let lists = node(ui, "playlists-box", Node::DEFAULT.h(Size::Grow));
            ui.within(&lists, &mut |ui: &mut Ui| {
                if ui.selection_list("playlists", ROWS, &|i| i as i64, &mut s.playlists, &pxui::SelectionList::DEFAULT.reorder(true), &mut |ui: &mut Ui, part, _| if let SectionPart::Row(i) = part {
                    names(i, &mut |t| ui.item_text(t));
                }).drop_at.is_some() {
                    s.dropped = "Added to the playlists";
                }
            });
        });
    });
    if s.palette {
        const PALETTE: Overlay = Overlay::DEFAULT.name("Palette").w_px(280.0).at(pxui_types::geom::Point::new(0.0, 244.0)).max_h_px(160.0).present(Presentation::Top);
        // a press outside closes it
        let open = ui.modal("palette", &PALETTE, &mut |ui: &mut Ui| {
            ui.label("Go to", pxui::Label::DEFAULT);
            for name in &NAMES[..4] {
                let n = node(ui, name, Node::DEFAULT.h(Size::Px(22.0)).look(ink).inset(Edges::ZERO.l(12.0)));
                let _ = ui.text(&n, name);
            }
        }).open;
        s.palette = open;
    }
}

/// Page `i` (wraps).
pub fn page(ui: &mut Ui, s: &mut Gallery, i: usize) {
    match i % PAGES.len() {
        0 => kit_page(ui, s),
        1 => controls_page(ui, s),
        2 => collections_page(ui, s),
        3 => overlays_page(ui, s),
        4 => layout_page(ui, s),
        _ => lists_page(ui, s),
    }
}

/// The whole window: the menu bar, the chrome (page tabs and the theme, density, direction and
/// motion switches), the page in its view, the readout (patched by the host, never rebuilt) and
/// the toasts.
pub fn app(ui: &mut Ui, s: &mut Gallery) {
    // one Window node holds the menu bar and the page: the screen reader's application -> window
    let (w, h) = inputs::view_size(ui);
    let window = node(ui, "window", Node::DEFAULT.w(Size::Px(w)).h(Size::Px(h)).role(Role::Window));
    ui.a11y_name(&window, "PXUI kit gallery");
    ui.within(&window, &mut |ui: &mut Ui| {
        if let Some(id) = ui.menu_bar("menus", &MENUS, &pxui::MenuBar::DEFAULT).chosen_id {
            s.handle_menu_action(id);
        }
        let body = node(ui, "body", Node::DEFAULT.w(Size::Px(w)).h(Size::Px(h - 24.0)).at(0.0, 24.0));
        ui.within(&body, &mut |ui: &mut Ui| {
            let chrome = node(ui, "chrome", Node::DEFAULT.h(Size::Px(CHROME_H)));
            ui.within(&chrome, &mut |ui: &mut Ui| { ui.view_of("chrome", &s.chrome_rev, &mut |ui: &mut Ui| {
                let page = ui.tabs("pages", &PAGE_TABS, Some(s.page), &pxui::Tabs::DEFAULT.name("Pages")).chosen.unwrap_or(s.page);
                if page != s.page {
                    (s.page, s.page_rev) = (page, s.page_rev + 1); // the tabs show the click in this build
                }
                let row = node(ui, "switches", Node::DEFAULT.h(Size::Px(24.0)).axis(Axis::Row));
                ui.within(&row, &mut |ui: &mut Ui| {
                    let theme = ui.segmented("theme", &[pxui::Segment::new("Rays"), pxui::Segment::new("Dusk")], Some(s.dusk as usize), &pxui::Segmented::DEFAULT.name("Theme")).chosen == Some(1);
                    let compact = s.compact != ui.checkbox("compact", "Compact", s.compact, &pxui::Checkbox::DEFAULT).clicked;
                    let rtl = s.rtl != ui.checkbox("rtl", "RTL", s.rtl, &pxui::Checkbox::DEFAULT).clicked;
                    let reduced = s.reduced != ui.checkbox("still", "Still", s.reduced, &pxui::Checkbox::DEFAULT).clicked;
                    if (theme, compact, rtl, reduced) != (s.dusk, s.compact, s.rtl, s.reduced) {
                        (s.dusk, s.compact, s.rtl, s.reduced, s.host_dirty) = (theme, compact, rtl, reduced, true);
                    }
                });
            }); });
            let rev = s.page_rev;
            let index = s.page;
            ui.view_of("page", &rev, &mut |ui: &mut Ui| page(ui, s, index));
            if index == 4 && let (Some((start, run)), Some(chip)) = (s.slide, s.slide_chip) {
                let elapsed = (ui.now() - start) as f32;
                let reduced = ui.tokens().reduced_motion;
                let p = run.at(if reduced { run.duration() } else { elapsed }).place;
                let from = pxui::Rect::new(0.0, 0.0, 10.0, 10.0);
                let to = pxui::Rect::new(108.0, 0.0, 16.0, 16.0);
                let ((dx, dy), scale) = rect_travel(from, to, (p, p));
                // The copy is sized for the destination and starts at x = 0 in layout.
                ui.animate_keys(&chip, &[
                    Keyframe::offset(0.0, 108.0 + dx, dy),
                    Keyframe::scale(0.0, scale, scale).anchor(0.0, 0.0),
                ], &Keyframes::DEFAULT);
                if !reduced && elapsed < run.duration() {
                    ui.request_frame();
                }
            }
            let readout = node(ui, "readout-bar", Node::DEFAULT.h(Size::Px(24.0)));
            ui.within(&readout, &mut |ui: &mut Ui| { ui.view_of("readout", &0, &mut |ui: &mut Ui| {
                let look = ui.theme().footer.idle;
                let hint = ui.theme().hint.idle;
                let n = node(ui, "readout", Node::DEFAULT.h(Size::Px(24.0)).look(look.text(hint.text).font(hint.font)).inset(Edges::ZERO.l(12.0).t(1.0)).role(Role::StatusBar));
                let _ = ui.text(&n, "-");
                s.readout = Some(n);
            }); });
        });
    });
    if let Some(i) = ui.toasts("toasts", &s.toasts, TOAST_SECONDS).chosen {
        s.toasts.remove(i);
    }
}

/// What one frame cost, for the readout.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cost {
    pub us: f64,
    pub nodes: usize,
    pub views: usize,
    pub laid_out: usize,
    pub allocs: Option<u64>,
    pub frames: u64,
}

/// The readout's text, written into `out` (kept, so a warm frame does not allocate).
pub fn readout(out: &mut String, c: &Cost) {
    out.clear();
    let _ = write!(out, "frame {:.0} us   views built {}   nodes built {}   laid out {}   frames {}", c.us, c.views, c.nodes, c.laid_out, c.frames);
    if let Some(a) = c.allocs {
        let _ = write!(out, "   allocs {a}");
    }
}
