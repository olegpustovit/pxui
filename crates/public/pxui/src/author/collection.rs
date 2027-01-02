//! The collections keyed apart from their text: `ui.section_list` (fixed or measured rows, one call), `ui.grid_list`,
//! `ui.selection_list`, `ui.tree`, `ui.table` and `ui.table_head`. Each reports a small result and is built through its bodies
//! (`selection_list`/`tree`/`table_row` rows and `table_head` headings), so a registered body replaces its structure.
//! Selection, sort and column widths are app-owned state (`ListState`, `TableState`) passed as one `&mut`; selection semantics
//! (click, Command-toggle, Shift-range, double-click activate, keyboard) live in the widget, intents stay with the app.
use super::{Key, Response};
use crate::{collections::TreeNode, Ui};
use crate::Handle;
use pxui_types::ui::{ListResponse, SectionList, SectionPart, SelectMode, SelectionList, TreeResponse};

/// A selectable list's app-owned state (`Ui::selection_list`, and a table's rows through `TableState::selection`): one flag byte a
/// row, the anchor of a Shift-range and the rows' content revision. Keep it beside the data it describes and pass it every frame; the
/// widget sizes `rows` to the row count every frame (truncating when it shrinks, so rows that later return start unflagged; growing
/// adds unflagged rows) and updates it in place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListState {
    /// One flag byte a row, by row index: `ListState::SELECTED` (the widget writes it on clicks, Command, Shift, Space (not on Apple) and
    /// Command-A; the app may write it too, for a selection made elsewhere: a route chosen from a menu, a select-all button, a song
    /// revealed by a search, and the widget honours it next frame), `ListState::DISABLED` (the app writes it: the row takes no
    /// selection, presses or drops and reads as disabled) and `ListState::LIVE` (the app writes it: a kept list rebuilds the row
    /// every frame). Other bits are kept and ignored.
    pub rows: Vec<u8>,
    /// The row a Shift-click or Shift-arrow extends a run from (the last row clicked or moved to without Shift); `None` before any.
    pub anchor: Option<usize>,
    /// The rows' content revision, as a view's (`Ui::view_of`): with `Some`, a row's build (its body, cells and everything they
    /// built) is kept while the revision, the row's key, its selected, disabled and keyboard-focus state and a payload over it are
    /// unchanged, and moves with the rows on scroll; a pointer, key or accessibility action reaching the row, or the pointer entering
    /// or leaving it, rebuilds it, as it does a view. Change it whenever anything the cells read changes (`pxui::hash_of` of those
    /// inputs). A table also rebuilds its rows when a column's width changes. A kept row past the viewport keeps its build until it
    /// scrolls into view. `None` (the default) rebuilds every row in view every frame.
    pub revision: Option<u64>,
}

impl ListState {
    /// The row is selected.
    pub const SELECTED: u8 = 1;
    /// The row is disabled.
    pub const DISABLED: u8 = 2;
    /// The row is rebuilt every frame while the list keeps its rows (`revision`): content that changes on its own, such as an
    /// animation that pauses while its row is out of view.
    pub const LIVE: u8 = 4;
    /// The row takes no carried payload: a list with a drop look (`SelectionList::drop_look`) makes it no drop zone and leaves it in
    /// its own look, so only the rows that take a payload light (a sidebar's playlists among other lists). Written by the app.
    pub const NO_DROP: u8 = 8;

    /// No rows, no anchor, no revision.
    /// Allocates: never (the first frame that sees rows sizes `rows` to them; later frames only when the count grows).
    /// Panics: never.
    ///
    /// ```
    /// let state = pxui::ListState::new();
    /// assert!(state.rows.is_empty() && state.anchor.is_none() && state.revision.is_none());
    /// ```
    pub const fn new() -> ListState { ListState { rows: Vec::new(), anchor: None, revision: None } }
}

/// What a cell callback is told about the row it builds (`Ui::section_list`, `Ui::selection_list`, `Ui::table`), a `Copy` value.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct CellState {
    /// The row is selected (its `ListState::SELECTED` flag).
    pub selected: bool,
    /// The row takes input (its `ListState::DISABLED` flag is clear and the list is not under `Ui::disabled(true, ..)`).
    pub enabled: bool,
    /// The row holds the list's keyboard focus.
    pub focused: bool,
    /// A press is held on the row (a drag may start: the app calls `Ui::carry(Some(&cell.handle), ..)` to carry the row's items).
    pub held: bool,
    /// The pointer is over this enabled selection-list row or one of its children.
    pub hovered: bool,
    /// The row's box (empty for a lead-in or heading): a per-row drop target (`Ui::drop_target(&cell.handle)`) or an anchor.
    pub handle: crate::Handle,
    /// The part's logical content Y (the lead-in 0).
    pub y: f32,
}

impl CellState {
    /// Styles this selection-list row by its current state, overriding the list's row looks.
    /// Use inside the row callback. A stale row or a part without a row is ignored.
    /// Allocates: never on a warm frame.
    /// Panics: if the chosen look contains an invalid value.
    ///
    /// ```
    /// use pxui::{ui::{Look, SectionPart, States}, ListState, SelectionList};
    /// const PLAIN: States = States::of(Look::NONE);
    /// let mut state = ListState::new();
    /// pxui::doc::frames(1, &mut |ui| {
    ///     ui.selection_list("files", 2, &|i| i as i64, &mut state, &SelectionList::DEFAULT,
    ///         &mut |ui, part, cell| {
    ///             if part == SectionPart::Row(0) { cell.look(ui, &PLAIN); }
    ///         });
    /// });
    /// ```
    pub fn look(&self, ui: &mut Ui, states: &pxui_types::theme::States) {
        let state = pxui_types::theme::State::default()
            .hovered(self.hovered)
            .pressed(self.held)
            .checked(self.selected)
            .focused(self.focused)
            .disabled(!self.enabled);
        ui.style(&self.handle, states, state);
    }
}

/// A sorted column's direction; no sort (`None` where a sort is optional) is the rows' original order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// Smallest first (a chevron up).
    Ascending,
    /// Largest first (a chevron down).
    Descending,
}

/// One column of `Ui::table` and `Ui::table_head`: its title, whether a click sorts by it, its width rule and its id, a `Copy`
/// value built with `const fn` builders from `Column::new(title)`.
///
/// A column is either point-wide (`w_px`, the default 100 points) or takes a `share` of the width the point-wide columns leave
/// (weighted like `Node::grow`). A point-wide column has a grip at its trailing edge by default (`grip(true)`: `w_px` is its starting
/// width, then the dragged one); without a grip `w_px` is its width every frame, so an app that computes responsive widths passes
/// them each frame. Keep every column in the slice every frame (its index is the cell callback's column): a column the layout hides
/// is `w_px(0.0)` (no heading, no cells built), never dropped from the slice. `TableState::widths` holds every column's laid-out
/// width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column<'a> {
    pub(crate) title: &'a str,
    pub(crate) sortable: bool,
    pub(crate) share: f32,
    pub(crate) w: f32,
    pub(crate) grip: bool,
    pub(crate) id: Option<i64>,
}

impl<'a> Column<'a> {
    /// A column titled `title` (its heading text and, in "Sort by Title, ascending", its accessible name), 100 points wide with a
    /// grip, not sortable, keyed by its index.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const TITLE: pxui::Column = pxui::Column::new("Title");
    /// ```
    pub const fn new(title: &'a str) -> Column<'a> { Column { title, sortable: false, share: 0.0, w: 100.0, grip: true, id: None } }

    /// Makes a click on the heading sort by this column (`true`): none, then ascending, then descending, then none again.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const TITLE: pxui::Column = pxui::Column::new("Title").sortable(true);
    /// ```
    pub const fn sortable(mut self, sortable: bool) -> Column<'a> { self.sortable = sortable; self }

    /// Makes the column take `share` of the width the point-wide columns leave (weights like `Node::grow`; positive and finite), so
    /// it follows the table's width and has no grip.
    /// Allocates: never.
    /// Panics: never (a share that is not positive and finite is refused by the call).
    ///
    /// ```
    /// const TITLE: pxui::Column = pxui::Column::new("Title").share(2.0);
    /// ```
    pub const fn share(mut self, share: f32) -> Column<'a> { self.share = share; self }

    /// Makes the column `points` wide: with a grip (the default) the starting width, kept until the grip is dragged (the call writes it
    /// into `TableState::widths` the first frame it sees the column's id); without one (`grip(false)`) its width every frame. 0 hides
    /// the column (no heading or cells are built; it keeps its index).
    /// Allocates: never.
    /// Panics: never (a width that is negative or not finite is refused by the call).
    ///
    /// ```
    /// const TIME: pxui::Column = pxui::Column::new("Time").w_px(56.0);
    /// ```
    pub const fn w_px(mut self, points: f32) -> Column<'a> { self.w = points; self.share = 0.0; self }

    /// Gives a point-wide column a grip at its trailing edge that resizes it (`true`, the default) or none (`false`: `w_px` is its
    /// width every frame, for widths the app computes from the table's width). A shared column never has a grip.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const TIME: pxui::Column = pxui::Column::new("Time").w_px(56.0).grip(false);
    /// ```
    pub const fn grip(mut self, grip: bool) -> Column<'a> { self.grip = grip; self }

    /// Keys the column by `id` (an app column id, stable across releases and column changes) instead of its index: its heading and
    /// cells, its dragged width (`TableState::widths`) and the sort (`TableState::sort`) follow the id, so a sort or a dragged width
    /// survives a column added before it. Ids must be unique among the columns; a column without one is keyed by its index.
    /// Allocates: never.
    /// Panics: never (a repeated id is refused by the call).
    ///
    /// ```
    /// const TITLE: pxui::Column = pxui::Column::new("Title").id(1);
    /// ```
    pub const fn id(mut self, id: i64) -> Column<'a> { self.id = Some(id); self }
}

/// A table's app-owned state (`Ui::table`, `Ui::table_head`): the columns' laid-out widths, the sort and the rows' selection, passed
/// as one `&mut` every frame. Widths and sort are keyed by column id (`Column::id`; the index for a column without one).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableState {
    /// Each column's `(id, laid-out width in points)`, in the order of the columns given that frame (entry `i` is `columns[i]`): the
    /// heading rewrites it every frame it is built (a gripped column keeps its dragged width, found by id; a grip-less one takes its
    /// `w_px`; shared columns split the rest), so rows built outside a `Ui::table` (a `Ui::selection_list` under a `Ui::table_head`)
    /// read `widths[i].1`. A column id seen for the first time starts at its `Column::w_px`.
    pub widths: Vec<(i64, f32)>,
    /// The sorted column's id and its direction; `None`: the original order. A heading click cycles a sortable column none,
    /// ascending, descending; the app sorts its rows to match (and may write it, for a sort chosen elsewhere).
    pub sort: Option<(i64, Sort)>,
    /// The rows' selection (`Ui::table`).
    pub selection: ListState,
}

impl TableState {
    /// No widths yet, unsorted, nothing selected.
    /// Allocates: never (the first frame sizes `widths` to the columns).
    /// Panics: never.
    ///
    /// ```
    /// assert!(pxui::TableState::new().sort.is_none());
    /// ```
    pub const fn new() -> TableState { TableState { widths: Vec::new(), sort: None, selection: ListState::new() } }
}

/// A tree's app-owned state (`Ui::tree`), passed as one `&mut` every frame as `ListState` is a list's: which nodes are open, the
/// selected node, the rows the tree shows and the content revision. The tree sizes `open` and `visible` to the nodes every frame
/// (a node past the old count starts closed) and updates them in place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeState {
    /// One flag a node, by node index: not 0 while it is open (the app may write it, as for a node revealed by a search; a
    /// disclosure click or the arrow keys flip it).
    pub open: Vec<u8>,
    /// The selected node; `None` before any.
    pub selected: Option<usize>,
    /// The shown rows' nodes in order, written by the tree: its first `TreeResponse::shown` entries. Keep it as the tree left it (kept
    /// rows that no longer name a node are re-derived, never read past the nodes).
    pub visible: Vec<u32>,
    /// The content revision of the nodes and `open`, as `ListState::revision`: with `Some`, the shown rows stay in `visible` between
    /// frames while it and the tree's own expansions hold, so a frame reads and bounds-checks only the keyboard's row and the rows in
    /// view (a kept row past the nodes re-derives the rows); change it whenever the app
    /// changes the nodes or `open`. With `None` the rows are re-derived every frame, a walk over every node.
    pub revision: Option<u64>,
}

impl TreeState {
    /// Nothing open or selected, no rows yet, no revision.
    /// Allocates: never (the first frame sizes `open` and `visible` to the nodes).
    /// Panics: never.
    ///
    /// ```
    /// assert!(pxui::TreeState::new().selected.is_none());
    /// ```
    pub const fn new() -> TreeState { TreeState { open: Vec::new(), selected: None, visible: Vec::new(), revision: None } }
}

/// How `Ui::table` varies the kit's virtual table, as a `Copy` value built with `const fn` builders from `Table::DEFAULT`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Table {
    pub(crate) mode: SelectMode,
    pub(crate) open_on_click: bool,
    pub(crate) bare: bool,
    pub(crate) row_h: f32,
    pub(crate) head: TableHead,
    pub(crate) variant: u16,
}

impl Table {
    /// One row selected at a time, presses only select, a frame, 24-point rows, the default heading, the theme's row body.
    pub const DEFAULT: Table = Table { mode: SelectMode::Single, open_on_click: false, bare: false, row_h: 24.0, head: TableHead::DEFAULT, variant: 0 };

    /// Sets how presses and keys select rows, as `SelectionList::mode` (U2b.4.37): `Single` (the default), `Multi` (Command toggles,
    /// Shift extends), `Toggle` (a press toggles its row) or `None` (nothing is selected; the arrow keys move the keyboard's row only,
    /// Enter and a double click activate it).
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const FILES: pxui::Table = pxui::Table::DEFAULT.mode(pxui::SelectMode::Multi);
    /// ```
    pub const fn mode(mut self, mode: SelectMode) -> Table { self.mode = mode; self }

    /// Makes a press on a row also report it as `TableResponse::rows.activated` (a folder table that opens on one press), as
    /// `SelectionList::open_on_click`; Enter and a double click always activate, the arrow, Page, Home and End keys never do.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const FOLDERS: pxui::Table = pxui::Table::DEFAULT.mode(pxui::SelectMode::None).open_on_click(true);
    /// ```
    pub const fn open_on_click(mut self, on: bool) -> Table { self.open_on_click = on; self }

    /// Draws the table without its frame: no frame look (the theme's `scroll_view`) and no 1-point inset, as `SelectionList::bare`.
    /// Keyboard focus and scrolling are unchanged.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const FILES: pxui::Table = pxui::Table::DEFAULT.bare();
    /// ```
    pub const fn bare(mut self) -> Table { self.bare = true; self }

    /// Sets each row's height in points (positive and finite).
    /// Allocates: never.
    /// Panics: never (refused by the call otherwise).
    ///
    /// ```
    /// const FILES: pxui::Table = pxui::Table::DEFAULT.row_h(38.0);
    /// ```
    pub const fn row_h(mut self, points: f32) -> Table { self.row_h = points; self }

    /// Builds the table's heading as `head` does.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const FILES: pxui::Table = pxui::Table::DEFAULT.head(pxui::TableHead::DEFAULT.h_px(28.0));
    /// ```
    pub const fn head(mut self, head: TableHead) -> Table { self.head = head; self }

    /// Builds the rows with variant `variant` of the `table_row` body (0: the theme's).
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const FILES: pxui::Table = pxui::Table::DEFAULT.variant(1);
    /// ```
    pub const fn variant(mut self, variant: u16) -> Table { self.variant = variant; self }
}

/// How `Ui::table_head` (and a `Ui::table`'s heading) varies the kit's column heading, as a `Copy` value built with `const fn`
/// builders from `TableHead::DEFAULT`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableHead {
    pub(crate) h: f32,
    pub(crate) variant: u16,
}

impl TableHead {
    /// A 24-point heading, the theme's `table_head` body.
    pub const DEFAULT: TableHead = TableHead { h: 24.0, variant: 0 };

    /// Sets the heading's height in points (positive and finite).
    /// Allocates: never.
    /// Panics: never (refused by the call otherwise).
    ///
    /// ```
    /// const HEAD: pxui::TableHead = pxui::TableHead::DEFAULT.h_px(28.0);
    /// ```
    pub const fn h_px(mut self, points: f32) -> TableHead { self.h = points; self }

    /// Builds the column titles with variant `variant` of the `table_head` body (0: the theme's).
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const HEAD: pxui::TableHead = pxui::TableHead::DEFAULT.variant(1);
    /// ```
    pub const fn variant(mut self, variant: u16) -> TableHead { self.variant = variant; self }
}

/// What `Ui::table_head` reports this frame: a sort change and a width change apart.
#[derive(Clone, Copy, Debug)]
pub struct HeadResponse {
    /// The heading row's response (`changed`: `sorted` or `resized`).
    pub response: Response,
    /// A heading click changed `TableState::sort` this frame (read the new sort there; `None` is a return to the original order).
    pub sorted: bool,
    /// A grip drag changed a width in `TableState::widths` this frame (never set by a grip-less column's new `w_px`).
    pub resized: bool,
}

/// What `Ui::table` reports this frame: its rows' result and its heading's.
#[derive(Clone, Copy, Debug)]
pub struct TableResponse {
    /// The rows: activated, secondary, the row's box and the scroll box.
    pub rows: ListResponse,
    /// The heading: a sort or width change.
    pub head: HeadResponse,
}

/// Fixed logical cell dimensions for [Ui::grid_list].
///
/// The app builds every cell, so the grid has no body and this style has no variant.
#[derive(Clone, Copy, Debug)]
pub struct GridList {
    w: f32,
    h: f32,
}

impl GridList {
    /// Square, 64-point cells.
    pub const DEFAULT: GridList = GridList { w: 64.0, h: 64.0 };

    /// Sets the cell width in logical points.
    ///
    /// Grid construction checks that the dimension is positive and finite.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const GRID: pxui::GridList = pxui::GridList::DEFAULT.w_px(80.0);
    /// ```
    pub const fn w_px(self, points: f32) -> GridList { GridList { w: points, ..self } }

    /// Sets the cell height in logical points.
    ///
    /// Grid construction checks that the dimension is positive and finite.
    /// Allocates: never.
    /// Panics: never.
    ///
    /// ```
    /// const GRID: pxui::GridList = pxui::GridList::DEFAULT.h_px(80.0);
    /// ```
    pub const fn h_px(self, points: f32) -> GridList { GridList { h: points, ..self } }
}

impl Ui {
    /// Declares a scrolling lead-in, a sticky heading and virtual rows in one scroll region filling its parent, and reports the scroll
    /// box (`ListResponse::handle`) and, for a reorderable list (`SectionList::reorder`), a row moved (`moved`) or a carried payload
    /// dropped between rows (`drop_at`); `activated`, `secondary` and `row` stay `None` (the rows are app content and report their own
    /// presses).
    ///
    /// `build(ui, part, cell)` builds the lead-in, the heading and each row in view, told the part's `CellState`: `cell.y` is its logical
    /// content Y and `cell.handle` a row's box (empty for the lead-in, heading and trailer), which the row names for assistive technology
    /// (`Ui::a11y_name(&cell.handle, ..)`, as a `selection_list` row is) or uses as an anchor; a section list's rows are always `enabled`,
    /// never `selected`, `focused` or `held` (the rows are app content). Row `i`'s box is
    /// keyed by the item id `row_key(i)`, so a row's state follows its item when the items reorder (React's row key); ids must be unique
    /// among the rows (a repeated id takes a `#dup` key). With `SectionList::measured` each row takes the height it lays out to (the
    /// row height its estimate until built). `reveal(&returned_box, row)` scrolls a row into view (minimum scroll, heading respected).
    /// `SectionList::content_w_px` sets a finite, nonnegative minimum width shared by all parts. A positive width
    /// enables horizontal scrolling on the same handle. Read it with `Ui::scroll_x`.
    /// Allocates: never on a warm frame (a measured list's height cache grows with the count).
    /// Identity: `key` is unique among its siblings, resolved under the parent's seed (see `Key`); row boxes are `Key::Id(row_key(i))`
    /// under the list's rows.
    /// Panics: when the library refuses the geometry (a nonpositive or nonfinite row height, a negative or nonfinite content width, more than a million rows), or when
    /// `build` or `row_key` panics. A key over 256 bytes panics (a programmer error). Display text past 64 KiB is clipped at a character boundary, never refused.
    ///
    /// ```
    /// use pxui::ui::{SectionList, SectionPart};
    /// let ids = [7i64, 3, 9];
    /// const SONGS: SectionList = SectionList::new(3).row_h(20.0).lead(40.0).overlay_scrollbar();
    /// pxui::doc::frames(2, &mut |ui| {
    ///     ui.section_list("songs", &SONGS, &|i| ids[i], &mut |ui, part, cell| if let SectionPart::Row(i) = part {
    ///         ui.label_fmt(format_args!("{}", ids[i]), pxui::Label::BODY);
    ///         ui.a11y_name(&cell.handle, "song");
    ///     });
    ///     ui.section_list("notes", &SectionList::new(3).measured(), &|i| i as i64, &mut |ui, part, _| if let SectionPart::Row(_) = part { ui.label("note", pxui::Label::BODY.wrap()); });
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn section_list<K: Into<Key>>(&mut self, key: K, section: &SectionList, row_key: &dyn Fn(usize) -> i64, build: &mut dyn FnMut(&mut Ui, SectionPart, CellState)) -> ListResponse {
        self.section_list_key(key.into(), section, row_key, build)
    }

    /// Declares a virtual grid of `count` cells sized by the GridList, filling its parent: as many columns as fit, rows
    /// scrolling; `build(ui, i)` builds cell `i` in view and the scroll box is returned.
    /// Allocates: never on a warm frame.
    /// Identity: `key` is unique among its siblings, resolved under the parent's seed (see `Key`); cells are keyed by index.
    /// Panics: when the library refuses the call (outside a frame, a cell size that is not positive and finite), or when `build` panics. A key over 256 bytes panics (a programmer error). Display text past 64 KiB is clipped at a character boundary, never refused.
    ///
    /// ```
    /// pxui::doc::frames(1, &mut |ui| { ui.grid_list("covers", 100, &pxui::GridList::DEFAULT, &mut |ui, i| { ui.label_fmt(format_args!("{i}"), pxui::Label::BODY); }); });
    /// ```
    #[inline]
    #[track_caller]
    pub fn grid_list<K: Into<Key>>(&mut self, key: K, count: usize, grid: &GridList, build: &mut dyn FnMut(&mut Ui, usize)) -> Handle {
        self.grid_list_key(key.into(), count, grid.w, grid.h, build)
    }

    /// Declares a selectable virtual list of `count` rows filling its parent, with the `SectionList` geometry the `SelectionList` gives
    /// (lead-in, sticky heading, measured rows, trailer): `cell(ui, part, cell)` builds the lead-in, the heading and each row in view
    /// inside the row node the `selection_list` body shapes (`item_text` for the kit's text row; any widgets otherwise), told the row's
    /// `CellState` (selected, enabled, focused, held, hovered, its box, its content Y). `SelectionList::look` sets row looks.
    ///
    /// Selection lives in the widget and the app-owned `state`: a click selects a row alone and sets the anchor; in
    /// `SelectMode::Multi` Command (Ctrl) toggles one and Shift selects the run from the anchor (in `SelectMode::Toggle` a plain click
    /// also toggles; in `SelectMode::None` nothing is selected, see `SelectMode`); arrows, Page keys, Home and End move
    /// the keyboard's row (Shift extending), Space toggles it (not on Apple, where Space stays the app's as in NSTableView), Command-A
    /// selects every enabled row, Escape clears the selection (U2b.4.25); a focused list takes these keys, so `Ui::key_pressed` no
    /// longer reports them (Command chords other than Command-A stay the app's). A selection the app writes brings the keyboard's
    /// row to its anchor (U2b.4.26). A double click, or Enter on a selected keyboard row, reports `activated`, a secondary press (right click, Control-click, long press) `secondary`, both with the row's box in `row`. Rows the
    /// app flags `ListState::DISABLED` take no selection or presses and read as disabled. With `SelectionList::reorder` rows move as
    /// `SectionList::reorder` describes (`moved`, `drop_at`). One Tab stop unless `SelectionList::tab_stop(false)`.
    ///
    /// Row `i`'s box is keyed by the item id `row_key(i)`, so a row's state follows its item when the items reorder; ids must be unique
    /// among the rows (a repeated id takes a `#dup` key). `state` is by row index: when the app reorders its items it reorders `state`
    /// too (a list reorder already has).
    /// Allocates: never on a warm frame (`state.rows` grows when the count does; a measured list's height cache as `SectionList::measured`).
    /// Identity: `key` is unique among its siblings, resolved under the parent's seed (see `Key`); rows are keyed by the item id `row_key(i)` (never the display text).
    /// Panics: when the library refuses the call (outside a frame, a row height that is not positive and finite, more than a million
    /// rows), or when `cell` or `row_key` panics. A key over 256 bytes panics (a programmer error). Display text past 64 KiB is clipped at a character boundary, never refused.
    ///
    /// ```
    /// use pxui::{ListState, SelectMode, SelectionList, ui::SectionPart};
    /// let mut state = ListState::new();
    /// pxui::doc::frames(1, &mut |ui| {
    ///     let r = ui.selection_list("files", 3, &|i| i as i64, &mut state, &SelectionList::DEFAULT.mode(SelectMode::Multi), &mut |ui, part, _cell| {
    ///         if let SectionPart::Row(row) = part { ui.item_text(["a", "b", "c"][row]) }
    ///     });
    ///     assert_eq!(r.activated, None);
    /// });
    /// ```
    #[inline]
    #[track_caller]
    pub fn selection_list<K: Into<Key>>(&mut self, key: K, count: usize, row_key: &dyn Fn(usize) -> i64, state: &mut ListState, list: &SelectionList, cell: &mut dyn FnMut(&mut Ui, SectionPart, CellState)) -> ListResponse {
        self.selection_list_key(key.into(), count, row_key, state, list, cell)
    }

    /// Declares a preorder virtual tree: `cell(ui, node)` builds the row that shows tree node `node`, after the disclosure mark
    /// (`item_text` for the kit's text row, which names the row); reports the node a double click or Enter activated and the rows shown.
    ///
    /// `state` (`TreeState`) holds which nodes are open and the selected node, both updated in place, and the shown rows, which the
    /// library writes into the start of `state.visible`; `open` and `visible` are sized to `nodes` every frame. With
    /// `state.revision` set, a frame walks only the rows in view while the revision holds (see `TreeState::revision`).
    /// Allocates: never on a warm frame (`open` and `visible` grow when the node count does).
    /// Identity: `key` is unique among its siblings, resolved under the parent's seed (see `Key`); rows are keyed by index.
    /// Panics: when the library refuses the call (outside a frame), or when `cell` panics. A key over 256 bytes panics (a programmer error). Display text past 64 KiB is clipped at a character boundary, never refused.
    ///
    /// ```
    /// use pxui::{TreeNode, TreeState};
    /// let nodes = [TreeNode { depth: 0, children: 1 }, TreeNode { depth: 1, children: 0 }];
    /// let mut state = TreeState { open: vec![1, 0], revision: Some(0), ..TreeState::new() };
    /// pxui::doc::frames(1, &mut |ui| { assert_eq!(ui.tree("outline", &nodes, &mut state, &mut |ui, node| ui.item_text(["root", "leaf"][node])).shown, 2); });
    /// assert_eq!(state.visible, [0, 1]);
    /// ```
    #[inline]
    #[track_caller]
    pub fn tree<K: Into<Key>>(&mut self, key: K, nodes: &[TreeNode], state: &mut TreeState, cell: &mut dyn FnMut(&mut Ui, usize)) -> TreeResponse {
        self.tree_key(key.into(), nodes, state, cell)
    }

    /// Declares a virtual table filling its parent: a `Ui::table_head` of `columns` over `rows` rows; `cell(ui, row, column, cell)`
    /// builds one cell (`item_text` for the kit's text cell, which names the cell) `state.widths[column].1` wide, told the row's
    /// `CellState`. Selection, activation, secondary presses and disabled rows behave as `Ui::selection_list` describes, with
    /// `state.selection`; the heading sorts and resizes as `Ui::table_head` describes, with `state`. Reports both results.
    ///
    /// Row `i`'s box is keyed by the item id `row_key(i)` (unique among the rows), so a row's state follows its item when the rows are
    /// sorted; a cell is keyed by its column's `Column::id` (its index without one).
    /// Allocates: never on a warm frame (`state` grows when the row or column count does).
    /// Identity: `key` is unique among its siblings, resolved under the parent's seed (see `Key`); rows are keyed by the item id `row_key(i)` (never the display text).
    /// Panics: when the library refuses the call (outside a frame, a row height that is not positive and finite, a column the heading
    /// refuses), or when `cell` or `row_key` panics. A key over 256 bytes panics (a programmer error). Display text past 64 KiB is clipped at a character boundary, never refused.
    ///
    /// ```
    /// use pxui::{Column, Table, TableState};
    /// const COLUMNS: [Column; 2] = [Column::new("Name").sortable(true).share(1.0), Column::new("Tag").w_px(60.0)];
    /// let mut state = TableState::new();
    /// pxui::doc::frames(1, &mut |ui| {
    ///     ui.table("points", &COLUMNS, 2, &|i| i as i64, &mut state, &Table::DEFAULT, &mut |ui, row, column, _cell| ui.item_text(["a", "b", "c", "d"][row * 2 + column]));
    /// });
    /// ```
    #[allow(clippy::too_many_arguments)]
    #[inline]
    #[track_caller]
    pub fn table<K: Into<Key>>(&mut self, key: K, columns: &[Column<'_>], rows: usize, row_key: &dyn Fn(usize) -> i64, state: &mut TableState, table: &Table, cell: &mut dyn FnMut(&mut Ui, usize, usize, CellState)) -> TableResponse {
        self.table_key(key.into(), columns, rows, row_key, state, table, cell)
    }

    /// Declares a row of column headings `table_head`-body built, one for each of `columns`, laid out to the parent's width: point-wide
    /// columns at their width (a gripped one's dragged width from `state.widths` by id, else its `w_px`; a grip at its trailing edge
    /// resizes it), shared columns splitting the rest by their weights, `w_px(0.0)` columns not built; rewrites `state.widths` with every
    /// column's `(id, laid-out width)` in slice order, so rows built elsewhere (a `Ui::selection_list` with this heading as its
    /// `SectionPart::Header`) share them. A click on a sortable column's heading cycles `state.sort` (by column id): none, ascending,
    /// descending, none (the app sorts its rows); the heading shows the direction and is named "Sort by Title, ascending" (the text
    /// pxui forms, never per frame), role column header with the sort state.
    /// Allocates: never on a warm frame (`state.widths` grows when the column count does).
    /// Identity: `key` is unique among its siblings, resolved under the parent's seed (see `Key`); a heading is keyed by its column's
    /// `Column::id` (its index without one).
    /// Panics: when the library refuses the call (outside a frame, a width that is negative or not finite, a share that is not positive
    /// and finite, a repeated column id; a sort naming no column reads as the original order). A key over 256 bytes panics (a programmer error). Display text past 64 KiB is clipped at a character boundary, never refused.
    ///
    /// ```
    /// use pxui::{Column, Sort, TableHead, TableState};
    /// const COLUMNS: [Column; 2] = [Column::new("Title").sortable(true).share(1.0), Column::new("Time").sortable(true).w_px(56.0)];
    /// let mut state = TableState::new();
    /// pxui::doc::frames(1, &mut |ui| { ui.table_head("songs-head", &COLUMNS, &mut state, &TableHead::DEFAULT); });
    /// assert_eq!(state.widths.len(), 2);
    /// assert!(state.sort.is_none() || matches!(state.sort, Some((_, Sort::Ascending | Sort::Descending))));
    /// ```
    #[inline]
    #[track_caller]
    pub fn table_head<K: Into<Key>>(&mut self, key: K, columns: &[Column<'_>], state: &mut TableState, head: &TableHead) -> HeadResponse {
        self.table_head_key(key.into(), columns, state, head)
    }
}

#[cfg(test)]
mod tests {
    use crate::bodies::{SelectionListConfig, TableHeadConfig, TableRowConfig, TreeConfig};
    use crate::ui::{Node, Role, SectionList, SectionPart, Size};
    use crate::{testing, CellState, Column, Event, FrameIn, KeyCode, ListResponse, ListState, SelectMode, SelectionList, Sort, Table, TableHead, TableState, TreeNode, Ui};
    use std::cell::{Cell, RefCell};
    use crate::bodies::BodyConfig;
    use pxui_types::a11y::state;

    /// The platform's command key, as `UiDesc::DEFAULT` picks the platform.
    const COMMAND: KeyCode = if cfg!(target_vendor = "apple") { KeyCode::Meta } else { KeyCode::Ctrl };
    const COMMAND_MODS: crate::Mods = if cfg!(target_vendor = "apple") { crate::Mods::META } else { crate::Mods::CTRL };

    thread_local! { static SEEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }
    fn seen(what: String) { SEEN.with(|s| s.borrow_mut().push(what)); }
    /// Each registered row body builds one marker node of its own, named by its kind, so the custom structure shows in the tree.
    fn marker(ui: &mut Ui, kind: &'static str) { let n = ui.node(kind, Node::DEFAULT.w(Size::Px(4.0)).h(Size::Px(4.0)).role(Role::Image)); ui.a11y_name(&n, kind); }
    fn list_row(ui: &mut Ui, c: &SelectionListConfig) { seen(format!("list {}", c.index)); marker(ui, "custom list row"); ui.slot(c.content); }
    fn tree_row(ui: &mut Ui, c: &TreeConfig) { seen(format!("tree {}", c.node)); marker(ui, "custom tree row"); ui.slot(c.content); }
    fn table_row(ui: &mut Ui, c: &TableRowConfig) { seen(format!("table row {}", c.index)); marker(ui, "custom table row"); ui.slot(c.content); }
    fn head(ui: &mut Ui, c: &TableHeadConfig) { seen(format!("head {} {}{}", c.text_of(&c.title), c.has_ascending, c.ascending)); marker(ui, "custom head"); }

    /// U4a.6 fix: a selection list row is the list's own row box (no node of its own inside it), so a row costs the list what a section
    /// list's row does; a row body laying out its row afresh (no place of its own) leaves each row where the list places it. Both link
    /// modes.
    #[test]
    fn a_selection_list_row_is_the_lists_row_box() {
        fn fresh(ui: &mut Ui, c: &SelectionListConfig) { ui.set_node_layout(&c.row, &Node::column().w(Size::Grow).h(Size::Fit)); ui.slot(c.content); }
        let state = RefCell::new(ListState::new());
        let tops = RefCell::new(Vec::new());
        let selection = Cell::new(true);
        let mut build = |ui: &mut Ui| {
            let cell = &mut |ui: &mut Ui, part: SectionPart, cell: CellState| if let SectionPart::Row(_) = part {
                ui.node("cell", Node::column().w(Size::Grow).h_px(20.0));
                tops.borrow_mut().push(ui.rect(&cell.handle).y);
            };
            if selection.get() { ui.selection_list("rows", 50, &|i| i as i64, &mut state.borrow_mut(), &SelectionList::DEFAULT.row_h(20.0).measured().bare(), cell); }
            else { ui.section_list("rows", &SectionList::new(50).row_h(20.0).measured(), &|i| i as i64, cell); }
        };
        let mut built = |ui: &mut Ui, select: bool, h: f32| -> usize {
            selection.set(select);
            for _ in 0..3 { tops.borrow_mut().clear(); ui.frame(&FrameIn::new(200.0, h), &mut build).unwrap(); }
            ui.built_nodes()
        };
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).expect("library");
        ui.register_selection_list_body("fresh", fresh).unwrap();
        ui.set_theme(&crate::ThemeHandle::parse("selection_list.body = fresh").unwrap()).unwrap();
        // the same rows twice as tall a window: a selection list builds no more nodes a row than a section list does
        let (small, large) = ((built(&mut ui, true, 200.0), built(&mut ui, false, 200.0)), (built(&mut ui, true, 400.0), built(&mut ui, false, 400.0)));
        assert!(large.1 > small.1, "the taller window builds more rows");
        assert_eq!(large.0 - small.0, large.1 - small.1, "a selection list row costs the nodes a section list row does: {small:?} {large:?}");
        built(&mut ui, true, 200.0);
        let tops = tops.borrow();
        assert!(tops.len() > 2 && tops.windows(2).all(|t| t[1] - t[0] == 20.0), "rows stay where the list places them: {tops:?}");
    }

    /// U2b.4.32 fix: a widget given a variant in a selection list's lead-in (a part: no row body runs around it) leaves the list's
    /// variant to its rows: every row's body still gets it. Both link modes.
    #[test]
    fn a_variant_widget_in_a_lists_lead_in_keeps_the_rows_variant() {
        thread_local! { static VARIANTS: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) }; }
        fn row(ui: &mut Ui, c: &SelectionListConfig) { VARIANTS.with(|v| v.borrow_mut().push(c.variant)); ui.slot(c.content); }
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).expect("library");
        ui.register_selection_list_body("seen", row).unwrap();
        ui.set_theme(&crate::ThemeHandle::parse("selection_list.body = seen").unwrap()).unwrap();
        let mut state = ListState::new();
        ui.frame(&FrameIn::new(200.0, 200.0), &mut |ui| {
            let list = SelectionList::DEFAULT.row_h(20.0).lead(30.0).variant(7);
            ui.selection_list("rows", 2, &|i| i as i64, &mut state, &list, &mut |ui, part, _| if matches!(part, SectionPart::Leading) {
                ui.button("key", "Key", &crate::Button::DEFAULT.variant(9));
            });
        }).unwrap();
        let variants = VARIANTS.with(|v| v.take());
        assert!(!variants.is_empty() && variants.iter().all(|&v| v == 7), "every row's body gets the list's variant: {variants:?}");
    }

    /// U4a.6 fix: a heading without a grip is followed by the 1-point separator as its margin, not a node: the next heading starts a
    /// point after it, and each heading costs one node (with the kit's title). Both link modes.
    #[test]
    fn a_heading_separator_is_a_margin() {
        const COLUMNS: [Column; 3] = [Column::new("A").id(0).w_px(60.0).grip(false), Column::new("B").id(1).w_px(70.0).grip(false), Column::new("C").id(2).w_px(80.0).grip(false)];
        let state = RefCell::new(TableState::new());
        let mut ui = crate::doc::frames(2, &mut |ui| { ui.table_head("head", &COLUMNS, &mut state.borrow_mut(), &TableHead::DEFAULT.h_px(30.0)); });
        let headers: Vec<_> = ui.a11y_nodes().iter().filter(|n| n.is_role(Role::ColumnHeader)).map(|n| (n.rect.x, n.rect.w)).collect();
        assert_eq!(headers, [(0.0, 60.0), (61.0, 70.0), (132.0, 80.0)], "each heading a point after the one before");
        let with = ui.built_nodes();
        ui.frame(&FrameIn::new(320.0, 240.0), &mut |_| {}).unwrap();
        ui.frame(&FrameIn::new(320.0, 240.0), &mut |ui| { ui.table_head("head", &COLUMNS[..1], &mut state.borrow_mut(), &TableHead::DEFAULT.h_px(30.0)); }).unwrap();
        assert_eq!(with - ui.built_nodes(), 4, "two more headings, two nodes each (the heading and its title): no separator nodes");
    }

    /// U2b.4.3: a `bare` selection list draws no frame look and no inset: its rows start at the list's own edges, a framed list's one
    /// point in; the frame's instances are gone; warm frames of a bare list allocate nothing. Both link modes.
    #[test]
    fn a_bare_selection_list_has_no_frame_look_or_inset() {
        let (state, rows, instances) = (RefCell::new(ListState::new()), Cell::new([(0.0f32, 0.0f32, 0.0f32); 2]), Cell::new([0usize; 2]));
        let bare = Cell::new(false);
        let mut build = |ui: &mut Ui| {
            let list = if bare.get() { SelectionList::DEFAULT.row_h(20.0).fit().bare() } else { SelectionList::DEFAULT.row_h(20.0).fit() };
            let r = ui.selection_list("lists", 2, &|i| i as i64, &mut state.borrow_mut(), &list, &mut |ui, part, cell| if let SectionPart::Row(i) = part {
                ui.item_text("row");
                if i == 0 { let at = ui.rect(&cell.handle); let mut v = rows.get(); v[bare.get() as usize] = (at.x, at.y, at.w); rows.set(v); }
            });
            let _ = r;
        };
        let mut ui = crate::doc::frames(1, &mut build);
        // a frame the theme fills red, so the framed list shows it and the bare one must not
        ui.set_theme(&crate::ThemeHandle::parse("scroll_view.fill = #FF0000").unwrap()).unwrap();
        let red = |ui: &Ui| ui.layers().flat_map(|l| l.instances.iter()).filter(|i| i.color == [255, 0, 0, 255]).count();
        for _ in 0..2 { testing::frame(&mut ui, &[], &mut build); }
        let mut n = instances.get(); n[0] = red(&ui); instances.set(n);
        bare.set(true);
        for _ in 0..2 { testing::frame(&mut ui, &[], &mut build); }
        let mut n = instances.get(); n[1] = red(&ui); instances.set(n);
        let [framed, bared] = rows.get();
        assert_eq!((bared.0, bared.1, bared.2), (framed.0 - 1.0, framed.1 - 1.0, framed.2 + 2.0), "a bare list's rows sit at its edges");
        assert_eq!(instances.get(), [1, 0], "the framed list draws the theme's frame, the bare one none");
        mem_sys::set_peer(crate::library_counter);
        let scope = mem_sys::warm_scope();
        for round in 0..3 {
            mem_sys::local_reset();
            testing::frame(&mut ui, &[], &mut build);
            assert_eq!(mem_sys::local_alloc_count(), 0, "a warm bare list frame allocated (round {round})");
        }
        drop(scope);
        assert!(mem_sys::take_reports().is_empty());
    }

    const NAMES: [&str; 10] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"];

    /// GAP U2b.4.13: with `ListState::revision` a selection list keeps its rows. A still frame and a scroll frame build no row in view
    /// that was in view before (a scroll builds the rows it brings in; rows past the viewport, culled, build as a culled view does);
    /// the pointer moving from one row to the next rebuilds those two, a click the row it selects, an arrow key the rows the keyboard
    /// leaves and reaches; a `LIVE` row rebuilds every frame; a new revision rebuilds every row; warm frames allocate nothing. Both
    /// link modes.
    #[test]
    fn a_selection_list_keeps_rows_while_their_inputs_hold() {
        let (state, revision, built, list) = (RefCell::new(ListState::new()), Cell::new(1u64), RefCell::new(Vec::with_capacity(64)), Cell::new(None));
        let mut build = |ui: &mut Ui| {
            let mut s = state.borrow_mut();
            s.revision = Some(revision.get());
            let r = ui.selection_list("rows", 100, &|i| i as i64, &mut s, &SelectionList::DEFAULT.row_h(20.0).mode(SelectMode::Multi), &mut |ui, part, _| if let SectionPart::Row(i) = part {
                built.borrow_mut().push(i);
                ui.item_text(NAMES[i % 10]);
            });
            list.set(Some(r.handle));
        };
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
        // counts builds: a verifying pass rebuilds every kept view
        ui.verify_views(false);
        ui.set_a11y(true);
        let mut t = 0.0;
        // the rows a frame built that show in the 240-point window (the list's 1-point inset, 20-point rows, its scroll)
        let mut step = |ui: &mut Ui, events: &[Event], build: &mut dyn FnMut(&mut Ui)| -> Vec<usize> {
            built.borrow_mut().clear();
            t += 1.0;
            at(ui, t, events, build);
            let offset = ui.scroll(&list.get().unwrap()).painted;
            let mut b: Vec<usize> = built.borrow().iter().copied().filter(|i| { let y = 1.0 + 20.0 * *i as f32 - offset; y + 20.0 > 1.0 && y < 239.0 }).collect();
            b.sort_unstable();
            b.dedup();
            b
        };
        let row = |ui: &Ui, i: usize| { let offset = ui.scroll(&list.get().unwrap()).painted; crate::geom::Rect::new(1.0, 1.0 + 20.0 * i as f32 - offset, 300.0, 20.0) };
        let pointer = |r: crate::geom::Rect| Event::pointer(Event::POINTER_MOVED, 0, (r.x + r.w / 2.0) as f64, (r.y + r.h / 2.0) as f64);
        for _ in 0..3 { step(&mut ui, &[], &mut build); }
        assert_eq!(step(&mut ui, &[], &mut build), [], "a still frame builds no row in view");
        let shown = (0..100).filter(|i| 1.0 + 20.0 * (*i as f32) < 239.0).count();
        let (two, three) = (row(&ui, 2), row(&ui, 3));
        step(&mut ui, &[pointer(two)], &mut build);
        assert_eq!(step(&mut ui, &[pointer(three)], &mut build), [2, 3], "the pointer leaves row 2 for row 3");
        let scrolled = step(&mut ui, &[Event::pointer(Event::SCROLLED, 0, 0.0, -1.0)], &mut build);
        assert!(scrolled.len() <= 4, "a scroll builds the rows it brings in and the rows the pointer leaves and reaches, not the {shown} in view: {scrolled:?}");
        for _ in 0..2 { step(&mut ui, &[], &mut build); }
        let five = row(&ui, 5);
        step(&mut ui, &[pointer(five)], &mut build);
        let (x, y) = ((five.x + five.w / 2.0) as f64, (five.y + five.h / 2.0) as f64);
        let mut clicked = step(&mut ui, &[Event::pointer(Event::POINTER_PRESSED, 0, x, y)], &mut build);
        clicked.extend(step(&mut ui, &[Event::pointer(Event::POINTER_RELEASED, 0, x, y)], &mut build));
        clicked.dedup();
        assert_eq!(on(&state.borrow()), [5], "the click selected row 5");
        assert_eq!(clicked, [5], "a click rebuilds the row it selects");
        let arrowed = step(&mut ui, &[key(Event::KEY_PRESSED, KeyCode::ArrowDown), key(Event::KEY_RELEASED, KeyCode::ArrowDown)], &mut build);
        assert_eq!(arrowed, [5, 6], "an arrow moves the selection and the keyboard's row from one row to the next");
        state.borrow_mut().rows[8] |= ListState::LIVE;
        for _ in 0..2 { assert_eq!(step(&mut ui, &[], &mut build), [8], "a live row rebuilds every frame"); }
        state.borrow_mut().rows[8] &= !ListState::LIVE;
        step(&mut ui, &[], &mut build);
        revision.set(2);
        let rebuilt = step(&mut ui, &[], &mut build);
        assert!(rebuilt.len() >= shown && rebuilt.windows(2).all(|w| w[1] == w[0] + 1), "a new revision rebuilds every row in view: {rebuilt:?}");
        // the scroll's first round frees and takes rows the list never held at once before: warm, its rounds allocate nothing
        let wheel = [[Event::pointer(Event::SCROLLED, 0, 0.0, 1.0)], [Event::pointer(Event::SCROLLED, 0, 0.0, -1.0)]];
        for round in 0..4 { step(&mut ui, &wheel[round % 2], &mut build); }
        mem_sys::set_peer(crate::library_counter);
        let scope = mem_sys::warm_scope();
        for round in 0..6 {
            mem_sys::local_reset();
            t += 1.0;
            at(&mut ui, t, if round % 3 == 2 { &[] } else { &wheel[round % 3] }, &mut build);
            assert_eq!(mem_sys::local_alloc_count(), 0, "a warm kept list frame allocated (round {round})");
        }
        drop(scope);
        assert!(mem_sys::take_reports().is_empty());
    }

    /// GAP U2b.4.13: a kept list's accessibility tree is a rebuilt one's: the same list items, names, states, actions and places,
    /// after a hover, a selection and the keyboard, with the views verified (a kept row's output must equal its rebuild). A kept
    /// table rebuilds its rows when a column's width changes. Both link modes.
    #[test]
    fn a_kept_list_reads_as_a_rebuilt_one() {
        const COLUMNS: [Column; 2] = [Column::new("Name").id(0).w_px(120.0), Column::new("Kind").id(1).share(1.0)];
        let dump = |kept: bool| {
            let (state, table) = (RefCell::new(ListState::new()), RefCell::new(TableState::new()));
            let cells = Cell::new(0usize);
            let mut build = |ui: &mut Ui| {
                ui.column(Node::column().w(Size::Grow).h_px(120.0), |ui| {
                    let mut s = state.borrow_mut();
                    s.revision = kept.then_some(7);
                    ui.selection_list("rows", 30, &|i| i as i64, &mut s, &SelectionList::DEFAULT.row_h(20.0).mode(SelectMode::Multi), &mut |ui, part, _| if let SectionPart::Row(i) = part { ui.item_text(NAMES[i % 10]) });
                });
                ui.column(Node::column().w(Size::Grow).h(Size::Grow), |ui| {
                    let mut t = table.borrow_mut();
                    t.selection.revision = kept.then_some(7);
                    ui.table("table", &COLUMNS, 20, &|i| i as i64, &mut t, &Table::DEFAULT, &mut |ui, row, column, _| { cells.set(cells.get() + 1); ui.item_text(NAMES[(row + column) % 10]) });
                });
            };
            let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
            ui.set_a11y(true);
            at(&mut ui, 1.0, &[], &mut build);
            at(&mut ui, 2.0, &[], &mut build);
            let r = items(&ui, Role::ListItem)[3].rect;
            at(&mut ui, 3.0, &[Event::pointer(Event::POINTER_MOVED, 0, (r.x + 10.0) as f64, (r.y + 10.0) as f64)], &mut build);
            click_at(&mut ui, 4.0, r, &[], false, &mut build);
            press(&mut ui, 5.0, KeyCode::ArrowDown, &[KeyCode::Shift], &mut build);
            at(&mut ui, 6.0, &[], &mut build);
            ui.verify_views(false);
            cells.set(0);
            at(&mut ui, 7.0, &[], &mut build);
            let still = cells.get();
            cells.set(0);
            // a wider window widens the shared column: the kept table's cells are rebuilt to it
            let mut wide = FrameIn::new(400.0, 240.0).time(8.0);
            wide.events = &[];
            ui.frame(&wide, &mut build).unwrap();
            let widened = cells.get();
            let nodes: Vec<_> = ui.a11y_nodes().iter().map(|n| (n.role, ui.a11y_name_of(n).to_string(), n.states, n.actions, n.rect)).collect();
            (nodes, still, widened)
        };
        let (kept, rebuilt) = (dump(true), dump(false));
        assert_eq!(kept.0, rebuilt.0, "a kept list reads as a rebuilt one");
        // the rows in view (5 of the table's 20-point rows under its heading) and the culled ones past them build in a rebuilt table;
        // a kept one builds only the culled ones until a column's width changes
        assert!(kept.1 < rebuilt.1 && kept.2 >= rebuilt.1, "a kept table builds its cells when a column's width changes: {kept:?} {rebuilt:?}", kept = (kept.1, kept.2), rebuilt = (rebuilt.1, rebuilt.2));
    }

    /// GAP U2b.4.14: a kept list's rows past its viewport (overscan, culled) keep their build until they scroll into view. Scrolling
    /// down row by row, a frame builds the rows it brings into view, the rows new to the list's window and the row the pointer
    /// leaves, never another row it held out of view before; warm scroll frames allocate nothing; the accessibility tree after the
    /// scroll is a rebuilt list's. The same for a reorderable list (whose rows in view rebuild every frame). Both link modes.
    #[test]
    fn a_kept_list_keeps_rows_past_its_viewport_until_they_show() {
        let run = |kept: bool, reorder: bool| {
            let (state, built, list) = (RefCell::new(ListState::new()), RefCell::new(Vec::with_capacity(64)), Cell::new(None));
            let mut build = |ui: &mut Ui| {
                let mut s = state.borrow_mut();
                s.revision = kept.then_some(1);
                let r = ui.selection_list("rows", 1000, &|i| i as i64, &mut s, &SelectionList::DEFAULT.row_h(20.0).mode(SelectMode::Multi).reorder(reorder), &mut |ui, part, _| if let SectionPart::Row(i) = part {
                    built.borrow_mut().push(i);
                    ui.item_text(NAMES[i % 10]);
                });
                list.set(Some(r.handle));
            };
            let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
            ui.verify_views(false);
            ui.set_a11y(true);
            // the rows that show in the 240-point window at the painted offset (the list's 1-point inset, 20-point rows)
            let shows = |ui: &Ui, i: usize| { let y = 1.0 + 20.0 * i as f32 - ui.scroll(&list.get().unwrap()).painted; y + 20.0 > 1.0 && y < 239.0 };
            let (wheel, over) = ([Event::pointer(Event::SCROLLED, 0, 0.0, -1.0)], [Event::pointer(Event::POINTER_MOVED, 0, 150.0, 30.0)]);
            let (mut ever, mut stale, mut t, mut hovered, mut showed) = (vec![false; 1000], Vec::new(), 0.0, [usize::MAX; 2], vec![false; 1000]);
            for frame in 0..40 {
                built.borrow_mut().clear();
                t += 1.0;
                let warm = frame >= 20;
                if warm { mem_sys::set_peer(crate::library_counter); }
                let scope = warm.then(mem_sys::warm_scope);
                mem_sys::local_reset();
                at(&mut ui, t, if frame >= 2 { &wheel } else if frame == 1 { &over } else { &[] }, &mut build);
                if warm { assert_eq!(mem_sys::local_alloc_count(), 0, "a warm scroll frame allocated (frame {frame})"); }
                drop(scope);
                // a row built out of view that a frame before built too (the row the pointer leaves rebuilds, as any view it leaves:
                // hover follows the rows a frame late; a reorderable row leaving the view builds once, its handle no longer registered)
                stale.extend(built.borrow().iter().filter(|&&i| !shows(&ui, i) && ever[i] && !hovered.contains(&i) && !(reorder && showed[i])).map(|&i| (frame, i)));
                for (i, s) in showed.iter_mut().enumerate() { *s = shows(&ui, i); }
                hovered = [hovered[1], ((30.0 - 1.0 + ui.scroll(&list.get().unwrap()).painted) / 20.0) as usize];
                for &i in built.borrow().iter() { ever[i] = true; }
            }
            assert!(mem_sys::take_reports().is_empty());
            assert!(ui.scroll(&list.get().unwrap()).painted > 200.0, "the list scrolled");
            let nodes: Vec<_> = ui.a11y_nodes().iter().map(|n| (n.role, ui.a11y_name_of(n).to_string(), n.states, n.actions, n.rect)).collect();
            (stale, nodes)
        };
        for reorder in [false, true] {
            let (kept, rebuilt) = (run(true, reorder), run(false, reorder));
            assert_eq!(kept.0, [], "a kept list rebuilds no row it held out of view (reorder {reorder})");
            assert!(!rebuilt.0.is_empty(), "a list without a revision builds its rows past the viewport every frame");
            assert_eq!(kept.1, rebuilt.1, "a kept list reads as a rebuilt one after scrolling (reorder {reorder})");
        }
    }

    /// U4a.6 fix: a kept list's row box is its row view's box, so a kept row costs one node more than a rebuilt one (its row node),
    /// not two. A kept reorderable list lifts a row by its handle, the row follows the pointer, the release moves it, the app's new
    /// order shows, and its accessibility tree equals a rebuilt list's through the drag and after the move. Both link modes.
    #[test]
    fn a_kept_list_row_is_its_box_and_moves_as_a_rebuilt_one() {
        let run = |kept: bool| {
            let (state, items, moved) = (RefCell::new(ListState::new()), RefCell::new((0..10).collect::<Vec<i64>>()), Cell::new(None));
            let mut build = |ui: &mut Ui| {
                ui.column(Node::DEFAULT.h(Size::Px(200.0)), |ui| {
                    let mut s = state.borrow_mut();
                    s.revision = kept.then_some(3);
                    let n = items.borrow().len();
                    let r = ui.selection_list("rows", n, &|i| items.borrow()[i], &mut s, &SelectionList::DEFAULT.row_h(20.0).reorder(true), &mut |ui, part, _| if let SectionPart::Row(i) = part {
                        ui.row(Node::DEFAULT.h(Size::Grow), |ui| {
                            ui.item_text(NAMES[items.borrow()[i] as usize]);
                            ui.part(crate::Part::HANDLE, Node::DEFAULT.w(Size::Px(20.0)).h(Size::Grow));
                        });
                    });
                    drop(s);
                    if let Some((from, to)) = r.moved {
                        moved.set(r.moved);
                        let mut v = items.borrow_mut();
                        let item = v.remove(from);
                        v.insert(to, item);
                    }
                });
            };
            let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
            ui.set_a11y(true);
            at(&mut ui, 1.0, &[], &mut build);
            let fresh = ui.built_nodes();
            at(&mut ui, 2.0, &[], &mut build);
            let tree = |ui: &Ui| ui.a11y_nodes().iter().map(|n| (n.role, ui.a11y_name_of(n).to_string(), n.states, n.actions, n.rect)).collect::<Vec<_>>();
            let handle = self::items(&ui, Role::Button)[2].rect;
            let (x, y) = ((handle.x + handle.w / 2.0) as f64, (handle.y + handle.h / 2.0) as f64);
            let p = |kind, dy: f64| [Event::pointer(kind, 0, x, y + dy)];
            at(&mut ui, 3.0, &p(Event::POINTER_MOVED, 0.0), &mut build);
            at(&mut ui, 3.1, &p(Event::POINTER_PRESSED, 0.0), &mut build);
            let mut trees = Vec::new();
            for (i, dy) in [20.0, 40.0, 62.0].into_iter().enumerate() {
                at(&mut ui, 3.2 + i as f64 * 0.05, &p(Event::POINTER_MOVED, dy), &mut build);
                trees.push(tree(&ui));
            }
            at(&mut ui, 3.5, &p(Event::POINTER_RELEASED, 62.0), &mut build);
            for t in [4.0, 5.0] { at(&mut ui, t, &[], &mut build); }
            trees.push(tree(&ui));
            (fresh, moved.get(), items.borrow().clone(), trees)
        };
        let (kept, rebuilt) = (run(true), run(false));
        assert_eq!(rebuilt.1, Some((2, 5)), "the lifted row moved");
        assert_eq!((kept.1, &kept.2), (rebuilt.1, &rebuilt.2), "a kept list moves a row as a rebuilt one");
        assert_eq!(kept.3, rebuilt.3, "a kept list reads as a rebuilt one while a row is dragged and after it moved");
        // the 1-point inset and 20-point rows: rows 0..10 all show in the 200-point column
        assert_eq!(kept.0 - rebuilt.0, 10, "a kept row adds its row node to its box, nothing more: {} vs {}", kept.0, rebuilt.0);
    }

    /// The collections are built through their bodies: with a registered body for each kind, the custom structure is in the tree, the
    /// caller's cells run through the row bodies' slots, and a heading body is told its title and sort; a standalone heading too.
    #[test]
    fn each_collection_is_built_through_its_registered_bodies() {
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).expect("library");
        ui.set_a11y(true);
        ui.register_selection_list_body("c", list_row).unwrap();
        ui.register_tree_body("c", tree_row).unwrap();
        ui.register_table_row_body("c", table_row).unwrap();
        ui.register_table_head_body("c", head).unwrap();
        let text = "selection_list.body = c\ntree.body = c\ntable_row.body = c\ntable_head.body = c";
        ui.set_theme(&crate::ThemeHandle::parse(&text).unwrap()).unwrap();
        let nodes = [TreeNode { depth: 0, children: 0 }];
        let (mut list, mut tree, mut table, mut heading) = (ListState::new(), super::TreeState::new(), TableState::new(), TableState::new());
        table.sort = Some((0, Sort::Descending));
        const COLUMNS: [Column; 1] = [Column::new("Name").sortable(true).share(1.0)];
        SEEN.with(|s| s.borrow_mut().clear());
        for _ in 0..2 {
            ui.frame(&FrameIn::new(400.0, 600.0), &mut |ui: &mut Ui| {
                for (key, kind) in [("lists", 0), ("trees", 1), ("tables", 2), ("heads", 3)] {
                    ui.id(key, |ui| { ui.column(Node::DEFAULT.h(Size::Px(80.0)), |ui| match kind {
                        0 => { ui.selection_list("list", 1, &|i| i as i64, &mut list, &SelectionList::DEFAULT, &mut |ui, part, _| if let SectionPart::Row(_) = part { ui.item_text("list row") }); }
                        1 => { ui.tree("tree", &nodes, &mut tree, &mut |ui, _| ui.item_text("tree row")); }
                        2 => { ui.table("table", &COLUMNS, 1, &|i| i as i64, &mut table, &Table::DEFAULT, &mut |ui, _, _, _| ui.item_text("table cell")); }
                        _ => { ui.table_head("head", &[Column::new("Alone")], &mut heading, &TableHead::DEFAULT); }
                    }); });
                }
            }).unwrap();
        }
        let got = SEEN.with(|s| s.borrow().clone());
        for want in ["list 0", "tree 0", "table row 0", "head Name 10", "head Alone 00"] {
            assert!(got.iter().any(|g| g == want), "{want} in {got:?}");
        }
        for kind in ["custom list row", "custom tree row", "custom table row", "custom head"] {
            assert!(testing::find(&ui, Role::Image, kind).is_some(), "the {kind} structure is used");
        }
        assert!(testing::find(&ui, Role::Cell, "table cell").is_some(), "the caller's cell runs in the custom row");
    }

    /// `selection_list` and `table` key row `i` by the item id `id(i)`: a node built in an item's row keeps its key when the items
    /// reorder, in the list (a row) and in the table (a cell).
    #[test]
    fn list_and_table_rows_are_keyed_by_item_id() {
        let (ids, keys) = (RefCell::new([10i64, 20, 30]), RefCell::new(([0i64; 3], [0i64; 3])));
        let (mut list, mut table) = (ListState::new(), TableState::new());
        let mut build = |ui: &mut Ui| {
            ui.column(Node::DEFAULT.h(Size::Px(100.0)), |ui| {
                ui.selection_list("list", 3, &|i| ids.borrow()[i], &mut list, &SelectionList::DEFAULT, &mut |ui, part, _| if let SectionPart::Row(row) = part {
                    keys.borrow_mut().0[row] = ui.node("mark", Node::DEFAULT.w(Size::Px(4.0)).h(Size::Px(4.0))).box_key;
                });
            });
            ui.column(Node::DEFAULT.h(Size::Px(100.0)), |ui| {
                ui.table("table", &[Column::new("A").w_px(60.0)], 3, &|i| ids.borrow()[i], &mut table, &Table::DEFAULT, &mut |ui, row, _, _| {
                    keys.borrow_mut().1[row] = ui.node("mark", Node::DEFAULT.w(Size::Px(4.0)).h(Size::Px(4.0))).box_key;
                });
            });
        };
        let mut ui = crate::doc::frames(2, &mut build);
        let before = *keys.borrow();
        ids.borrow_mut().reverse();
        testing::frame(&mut ui, &[], &mut build);
        let after = *keys.borrow();
        for (b, a) in [(before.0, after.0), (before.1, after.1)] {
            assert_eq!((a[0], a[2]), (b[2], b[0]), "each id's row keeps its key: {b:?} {a:?}");
            assert_ne!(b[0], b[1]);
        }
    }

    /// A frame at time `t` (seconds) with `events`; a frame's time keeps two clicks apart unless they are meant as a double click.
    fn at(ui: &mut Ui, t: f64, events: &[Event], build: &mut dyn FnMut(&mut Ui)) {
        let mut input = FrameIn::new(320.0, 240.0).time(t);
        input.events = &events[..];
        ui.frame(&input, build).expect("frame");
    }
    fn key(kind: u32, k: KeyCode) -> Event { Event::key(kind, k.wire()) }
    /// A click at the centre of `rect` from time `t` with `mods` held (left button, or the right one with `secondary`).
    fn click_at(ui: &mut Ui, t: f64, rect: crate::geom::Rect, mods: &[KeyCode], secondary: bool, build: &mut dyn FnMut(&mut Ui)) {
        let (x, y) = ((rect.x + rect.w / 2.0) as f64, (rect.y + rect.h / 2.0) as f64);
        let mut down: Vec<Event> = mods.iter().map(|m| key(Event::KEY_PRESSED, *m)).collect();
        down.push(Event::pointer(Event::POINTER_PRESSED, secondary as u32, x, y));
        at(ui, t, &down, build);
        let mut up = vec![Event::pointer(Event::POINTER_RELEASED, secondary as u32, x, y)];
        up.extend(mods.iter().map(|m| key(Event::KEY_RELEASED, *m)));
        at(ui, t + 0.05, &up, build);
    }
    /// `k` pressed and released at time `t` with `mods` held.
    fn press(ui: &mut Ui, t: f64, k: KeyCode, mods: &[KeyCode], build: &mut dyn FnMut(&mut Ui)) {
        let mut events: Vec<Event> = mods.iter().map(|m| key(Event::KEY_PRESSED, *m)).collect();
        events.extend([key(Event::KEY_PRESSED, k), key(Event::KEY_RELEASED, k)]);
        events.extend(mods.iter().map(|m| key(Event::KEY_RELEASED, *m)));
        at(ui, t, &events, build);
    }
    /// Keeps a list's response when it reports something (a frame a click changes earlier rows in is built twice; the first build
    /// reports the click).
    fn keep(last: &Cell<ListResponse>, r: ListResponse) { if r.selected.is_some() || r.activated.is_some() || r.secondary.is_some() { last.set(r); } }
    fn items(ui: &Ui, role: Role) -> Vec<pxui_types::ffi::A11yNode> { ui.a11y_nodes().iter().filter(|n| n.is_role(role)).copied().collect() }
    fn on(state: &ListState) -> Vec<usize> { (0..state.rows.len()).filter(|i| state.rows[*i] & ListState::SELECTED != 0).collect() }

    /// The selection lives in the widget: a click selects a row alone, Command toggles one, Shift selects the run from the anchor; arrows
    /// select (Shift extending), Space toggles the keyboard's row (not on Apple), Command-A selects every enabled row, Enter and a double click activate,
    /// a right click reports `secondary`; `selected` names the row of every change the widget made; rows read as selectable list items
    /// with SELECTED on the selected ones, in both link modes.
    #[test]
    fn selection_list_selects_with_the_mouse_and_the_keyboard() {
        let state = RefCell::new(ListState::new());
        let last: Cell<ListResponse> = Cell::new(ListResponse::default());
        let mut build = |ui: &mut Ui| { keep(&last, ui.selection_list("files", 6, &|i| i as i64 * 7, &mut state.borrow_mut(), &SelectionList::DEFAULT.mode(SelectMode::Multi), &mut |ui, part, _| if let SectionPart::Row(row) = part { ui.item_text(["a", "b", "c", "d", "e", "f"][row]) })); };
        let mut ui = crate::doc::frames(2, &mut build);
        let rows = items(&ui, Role::ListItem);
        assert_eq!(rows.len(), 6);
        assert!(rows.iter().all(|r| r.states & state::SELECTABLE != 0 && r.states & state::SELECTED == 0), "selectable rows, none selected");
        let mut t = 1.0;
        let mut click = |ui: &mut Ui, row: usize, mods: &[KeyCode], secondary: bool, build: &mut dyn FnMut(&mut Ui)| { t += 1.0; click_at(ui, t, rows[row].rect, mods, secondary, build); };
        last.set(ListResponse::default());
        click(&mut ui, 1, &[], false, &mut build);
        assert_eq!((on(&state.borrow()), state.borrow().anchor, last.get().selected), (vec![1], Some(1), Some(1)), "a click selects a row alone");
        last.set(ListResponse::default());
        click(&mut ui, 3, &[COMMAND], false, &mut build);
        assert_eq!((on(&state.borrow()), last.get().selected), (vec![1, 3], Some(3)), "Command adds a row");
        last.set(ListResponse::default());
        click(&mut ui, 1, &[COMMAND], false, &mut build);
        assert_eq!((on(&state.borrow()), last.get().selected), (vec![3], Some(1)), "Command toggles one off, and reports it");
        last.set(ListResponse::default());
        click(&mut ui, 5, &[KeyCode::Shift], false, &mut build);
        assert_eq!(on(&state.borrow()), vec![1, 2, 3, 4, 5], "Shift selects the run from the anchor (the row Command last toggled)");
        let rows_now = items(&ui, Role::ListItem);
        assert_eq!(rows_now.iter().filter(|r| r.states & state::SELECTED != 0).count(), 5, "the tree shows the selection");
        last.set(ListResponse::default());
        click(&mut ui, 2, &[], true, &mut build);
        assert_eq!((last.get().secondary, last.get().row.is_some()), (Some(2), true), "a right click reports the row");
        last.set(ListResponse::default());
        press(&mut ui, 20.0, KeyCode::ArrowUp, &[], &mut build);
        assert_eq!((on(&state.borrow()), last.get().selected), (vec![4], Some(4)), "Up selects the row before the keyboard's alone");
        last.set(ListResponse::default());
        press(&mut ui, 21.0, KeyCode::ArrowUp, &[KeyCode::Shift], &mut build);
        assert_eq!(on(&state.borrow()), vec![3, 4], "Shift-Up extends from the anchor");
        last.set(ListResponse::default());
        press(&mut ui, 22.0, KeyCode::Space, &[], &mut build);
        // Space toggles the keyboard's row; on Apple it is the app's (the core's widgets_list_keys_multi checks both platforms)
        let want = if cfg!(any(target_os = "macos", target_os = "ios")) { (vec![3, 4], None) } else { (vec![4], Some(3)) };
        assert_eq!((on(&state.borrow()), last.get().selected), want, "Space toggles the keyboard's row (not on Apple)");
        last.set(ListResponse::default());
        press(&mut ui, 23.0, KeyCode::Char('a'), &[COMMAND], &mut build);
        assert_eq!(on(&state.borrow()), vec![0, 1, 2, 3, 4, 5], "Command-A selects every row");
        last.set(ListResponse::default());
        press(&mut ui, 24.0, KeyCode::Enter, &[], &mut build);
        assert_eq!(last.get().activated, Some(3), "Enter activates the keyboard's row");
        last.set(ListResponse::default());
        at(&mut ui, 25.0, &[], &mut build);
        assert_eq!((last.get().activated, last.get().selected), (None, None), "a quiet frame reports nothing");
        let r = rows[0].rect;
        let (x, y) = ((r.x + 4.0) as f64, (r.y + 4.0) as f64);
        for (dt, kind) in [(0.0, Event::POINTER_PRESSED), (0.05, Event::POINTER_RELEASED), (0.1, Event::POINTER_PRESSED), (0.15, Event::POINTER_RELEASED)] {
            at(&mut ui, 30.0 + dt, &[Event::pointer(kind, 0, x, y)], &mut build);
            if last.get().activated.is_some() { break; }
        }
        assert_eq!(last.get().activated, Some(0), "a double click activates");
    }

    /// A focused list takes the keys it handles from `Ui::key_pressed` (an arrow) and leaves the rest to the app (a Command chord and,
    /// on Apple, Space); it is not a text editor, so `Ui::text_input_focused` stays false. A section list's rows are app content: a
    /// click focuses nothing, and every key stays the app's.
    #[test]
    fn a_focused_list_takes_only_the_keys_it_handles() {
        let (state, table) = (RefCell::new(ListState::new()), RefCell::new(TableState::new()));
        let seen = Cell::new((false, false, false));
        const COLUMNS: [Column; 1] = [Column::new("Title").share(1.0)];
        let cases: [&dyn Fn(&mut Ui); 3] = [
            &|ui| { ui.selection_list("files", 3, &|i| i as i64, &mut state.borrow_mut(), &SelectionList::DEFAULT, &mut |ui, part, _| if let SectionPart::Row(row) = part { ui.item_text(["a", "b", "c"][row]) }); },
            &|ui| { ui.table("songs", &COLUMNS, 3, &|i| i as i64, &mut table.borrow_mut(), &Table::DEFAULT, &mut |ui, row, _, _| ui.item_text(["a", "b", "c"][row])); },
            &|ui| { ui.section_list("plain", &SectionList::new(3).row_h(24.0), &|i| i as i64, &mut |ui, part, _| if let SectionPart::Row(_) = part { ui.node("r", Node::DEFAULT.h(Size::Grow)); }); },
        ];
        for (case, (role, taken)) in cases.iter().zip([(Role::ListItem, true), (Role::Row, true), (Role::Unknown, false)]) {
            let mut build = |ui: &mut Ui| {
                case(ui);
                seen.set((ui.key_pressed(KeyCode::ArrowDown, crate::Mods::ANY), ui.key_pressed(KeyCode::Char('3'), COMMAND_MODS), ui.key_pressed(KeyCode::Space, crate::Mods::ANY)));
            };
            let mut ui = crate::doc::frames(2, &mut build);
            let rect = if role == Role::Unknown { crate::geom::Rect { x: 0.0, y: 24.0, w: 200.0, h: 24.0 } } else { items(&ui, role)[1].rect };
            click_at(&mut ui, 1.0, rect, &[], false, &mut build);
            at(&mut ui, 2.0, &[], &mut build);
            assert!(!ui.text_input_focused(), "{role:?}: a focused list is not a text editor");
            press(&mut ui, 3.0, KeyCode::ArrowDown, &[], &mut build);
            assert_eq!(seen.get().0, !taken, "{role:?}: a focused selection list or table takes the arrow, a section list never");
            press(&mut ui, 4.0, KeyCode::Char('3'), &[COMMAND], &mut build);
            assert!(seen.get().1, "{role:?}: Command-3 stays the app's");
            press(&mut ui, 5.0, KeyCode::Space, &[], &mut build);
            // the doc Ui takes the host's conventions: Space selects in a list everywhere but Apple
            let apple = cfg!(any(target_os = "macos", target_os = "ios"));
            assert_eq!(seen.get().2, apple || !taken, "{role:?}: Space stays the app's on Apple");
        }
    }

    /// Enter activates the keyboard's row only while it is selected, and a selection the app writes (its anchor) brings the keyboard's
    /// row there, so Enter activates the row the app selected.
    #[test]
    fn enter_activates_the_selected_keyboard_row_and_follows_an_app_selection() {
        let state = RefCell::new(ListState::new());
        let last = Cell::new(ListResponse::default());
        let mut build = |ui: &mut Ui| {
            let r = ui.selection_list("files", 3, &|i| i as i64, &mut state.borrow_mut(), &SelectionList::DEFAULT.mode(SelectMode::Multi), &mut |ui, part, _| if let SectionPart::Row(row) = part { ui.item_text(["a", "b", "c"][row]) });
            ui.focus_default(&r.handle);
            last.set(r);
        };
        let mut ui = crate::doc::frames(2, &mut build);
        press(&mut ui, 1.0, KeyCode::Enter, &[], &mut build);
        assert_eq!(last.get().activated, None, "no selection: Enter activates nothing");
        {
            let mut s = state.borrow_mut();
            s.rows = vec![0, 0, ListState::SELECTED];
            s.anchor = Some(2);
        }
        press(&mut ui, 2.0, KeyCode::Enter, &[], &mut build);
        assert_eq!(last.get().activated, Some(2), "the app's selection is the keyboard's row");
        press(&mut ui, 3.0, KeyCode::ArrowUp, &[], &mut build);
        assert_eq!(on(&state.borrow()), vec![1], "arrows go on from there");
    }

    /// `SelectMode::Toggle`: a plain click toggles its row (a quick second click toggles back and activates nothing, `open_on_click`
    /// neither), Shift selects a run, Command-A and Escape as `Multi`. `SelectMode::None`: clicks and keys select nothing and rows are
    /// not selectable; `open_on_click` and a double click activate the pressed row, Enter the keyboard's (U2b.4.33, the exception to
    /// U2b.4.26), and Command-A and Escape stay the app's; in both link modes.
    #[test]
    fn a_toggle_list_toggles_on_a_plain_click_and_a_none_list_selects_nothing() {
        let state = RefCell::new(ListState::new());
        let (mode, last, keys) = (Cell::new(SelectMode::Toggle), Cell::new(ListResponse::default()), Cell::new((false, false)));
        let mut build = |ui: &mut Ui| {
            let r = ui.selection_list("files", 3, &|i| i as i64, &mut state.borrow_mut(), &SelectionList::DEFAULT.mode(mode.get()).open_on_click(true), &mut |ui, part, _| if let SectionPart::Row(row) = part { ui.item_text(["a", "b", "c"][row]) });
            ui.focus_default(&r.handle);
            keep(&last, r);
            keys.set((ui.key_pressed(KeyCode::Char('a'), COMMAND_MODS), ui.key_pressed(KeyCode::Escape, crate::Mods::ANY)));
        };
        let mut ui = crate::doc::frames(2, &mut build);
        let rows: Vec<_> = items(&ui, Role::ListItem).iter().map(|n| n.rect).collect();
        click_at(&mut ui, 1.0, rows[0], &[], false, &mut build);
        click_at(&mut ui, 2.0, rows[2], &[], false, &mut build);
        assert_eq!((on(&state.borrow()), last.get().selected, last.get().activated), (vec![0, 2], Some(2), None), "plain clicks toggle and do not activate");
        click_at(&mut ui, 2.2, rows[2], &[], false, &mut build);
        assert_eq!((on(&state.borrow()), last.get().activated), (vec![0], None), "a quick second click toggles back, no activation");
        click_at(&mut ui, 3.0, rows[0], &[KeyCode::Shift], false, &mut build);
        assert_eq!(on(&state.borrow()), vec![0, 1, 2], "Shift selects the run from the anchor (the row last toggled)");
        press(&mut ui, 4.0, KeyCode::Escape, &[], &mut build);
        assert_eq!((on(&state.borrow()), keys.get().1), (vec![], false), "Escape clears, as Multi");
        press(&mut ui, 5.0, KeyCode::Char('a'), &[COMMAND], &mut build);
        assert_eq!((on(&state.borrow()), keys.get().0), (vec![0, 1, 2], false), "Command-A selects every row, as Multi");

        mode.set(SelectMode::None);
        *state.borrow_mut() = ListState::new();
        last.set(ListResponse::default());
        at(&mut ui, 6.0, &[], &mut build);
        assert!(items(&ui, Role::ListItem).iter().all(|r| r.states & (state::SELECTABLE | state::SELECTED) == 0), "rows are not selectable");
        click_at(&mut ui, 7.0, rows[1], &[], false, &mut build);
        assert_eq!((on(&state.borrow()), last.get().activated, last.get().selected), (vec![], Some(1), None), "a click activates and selects nothing");
        last.set(ListResponse::default());
        click_at(&mut ui, 9.0, rows[2], &[], false, &mut build);
        click_at(&mut ui, 9.2, rows[2], &[], false, &mut build);
        assert_eq!((on(&state.borrow()), last.get().activated), (vec![], Some(2)), "a double click activates");
        last.set(ListResponse::default());
        press(&mut ui, 10.0, KeyCode::ArrowUp, &[], &mut build);
        press(&mut ui, 11.0, KeyCode::Enter, &[], &mut build);
        assert_eq!((on(&state.borrow()), last.get().activated), (vec![], Some(1)), "Enter activates the keyboard's row, selecting nothing");
        press(&mut ui, 12.0, KeyCode::Char('a'), &[COMMAND], &mut build);
        assert_eq!((on(&state.borrow()), keys.get().0), (vec![], true), "Command-A stays the app's");
        state.borrow_mut().rows[0] = ListState::SELECTED;
        press(&mut ui, 13.0, KeyCode::Escape, &[], &mut build);
        assert_eq!((on(&state.borrow()), keys.get().1), (vec![0], true), "Escape stays the app's; an app-written flag holds");
    }

    /// Escape clears a focused multi-selection list's selection and is the list's; with nothing selected, in a single-selection list,
    /// and when the app spends it cancelling a carry (`cancel_carry`), it stays the app's and the selection holds.
    #[test]
    fn escape_clears_a_focused_multi_selection_unless_a_carry_spends_it() {
        let state = RefCell::new(ListState::new());
        let (multi, carry, esc) = (Cell::new(true), Cell::new(false), Cell::new(false));
        let mut build = |ui: &mut Ui| {
            if carry.get() {
                ui.carry(None, "row", "1");
                if ui.key_pressed(KeyCode::Escape, crate::Mods::ANY) { ui.cancel_carry(); }
            }
            let list = if multi.get() { SelectionList::DEFAULT.mode(SelectMode::Multi) } else { SelectionList::DEFAULT };
            let r = ui.selection_list("files", 3, &|i| i as i64, &mut state.borrow_mut(), &list, &mut |ui, part, _| if let SectionPart::Row(row) = part { ui.item_text(["a", "b", "c"][row]) });
            ui.focus_default(&r.handle);
            esc.set(ui.key_pressed(KeyCode::Escape, crate::Mods::ANY));
        };
        let mut ui = crate::doc::frames(2, &mut build);
        press(&mut ui, 1.0, KeyCode::Char('a'), &[COMMAND], &mut build);
        assert_eq!(on(&state.borrow()), vec![0, 1, 2]);
        carry.set(true);
        press(&mut ui, 2.0, KeyCode::Escape, &[], &mut build);
        assert_eq!((on(&state.borrow()), esc.get()), (vec![0, 1, 2], false), "the Escape that cancels a carry is the carry's");
        carry.set(false);
        press(&mut ui, 3.0, KeyCode::Escape, &[], &mut build);
        assert_eq!((on(&state.borrow()), esc.get()), (vec![], false), "Escape clears the selection and is the list's");
        press(&mut ui, 4.0, KeyCode::Escape, &[], &mut build);
        assert!(esc.get(), "with nothing selected Escape stays the app's");
        // a plain held press (a button's macOS semantics) leaves Escape to the selection
        press(&mut ui, 4.5, KeyCode::Char('a'), &[COMMAND], &mut build);
        let row = items(&ui, Role::ListItem)[1].rect;
        let (x, y) = ((row.x + row.w / 2.0) as f64, (row.y + row.h / 2.0) as f64);
        at(&mut ui, 4.6, &[Event::pointer(Event::POINTER_PRESSED, 0, x, y)], &mut build);
        press(&mut ui, 4.7, KeyCode::Escape, &[], &mut build);
        assert!(on(&state.borrow()).is_empty(), "a held press leaves Escape to the selection");
        at(&mut ui, 4.8, &[Event::pointer(Event::POINTER_RELEASED, 0, x, y)], &mut build);
        multi.set(false);
        press(&mut ui, 5.0, KeyCode::ArrowDown, &[], &mut build);
        press(&mut ui, 6.0, KeyCode::Escape, &[], &mut build);
        assert_eq!((on(&state.borrow()).len(), esc.get()), (1, true), "a single-selection list leaves Escape to the app");
    }

    /// `Ui::focus_default` names the list a window's default key target: with nothing focused an arrow press focuses it and moves its
    /// selection (the list takes the arrow; a Command chord stays the app's), a click on empty space gives the focus up and the next
    /// press comes back; a build that names no default leaves the keys to the app, and so does a modal over the list.
    #[test]
    fn focus_default_names_the_list_keys_go_to_while_nothing_is_focused() {
        let state = RefCell::new(ListState::new());
        let (stated, modal, seen) = (Cell::new(true), Cell::new(false), Cell::new((false, false)));
        let mut build = |ui: &mut Ui| {
            ui.node("empty", Node::DEFAULT.h(Size::Px(40.0)).w(Size::Grow));
            let r = ui.selection_list("files", 3, &|i| i as i64, &mut state.borrow_mut(), &SelectionList::DEFAULT, &mut |ui, part, _| if let SectionPart::Row(row) = part { ui.item_text(["a", "b", "c"][row]) });
            if stated.get() { ui.focus_default(&r.handle); }
            if modal.get() { ui.modal("over", &crate::Overlay::DEFAULT, |ui| { ui.label("Sure?", crate::Label::BODY); }); }
            seen.set((ui.key_pressed(KeyCode::ArrowDown, crate::Mods::ANY), ui.key_pressed(KeyCode::Char('3'), COMMAND_MODS)));
        };
        let mut ui = crate::doc::frames(2, &mut build);
        press(&mut ui, 1.0, KeyCode::ArrowDown, &[], &mut build);
        assert_eq!((on(&state.borrow()), seen.get().0), (vec![1], false), "an arrow with nothing focused goes to the default list");
        press(&mut ui, 2.0, KeyCode::ArrowDown, &[], &mut build);
        assert_eq!(on(&state.borrow()), vec![2], "and the list keeps the focus");
        press(&mut ui, 3.0, KeyCode::Char('3'), &[COMMAND], &mut build);
        assert!(seen.get().1, "a Command chord stays the app's");
        click_at(&mut ui, 4.0, crate::geom::Rect { x: 0.0, y: 0.0, w: 200.0, h: 40.0 }, &[], false, &mut build);
        press(&mut ui, 5.0, KeyCode::ArrowUp, &[], &mut build);
        assert_eq!(on(&state.borrow()), vec![1], "after a click on empty space the next press comes back");
        click_at(&mut ui, 6.0, crate::geom::Rect { x: 0.0, y: 0.0, w: 200.0, h: 40.0 }, &[], false, &mut build);
        stated.set(false);
        at(&mut ui, 7.0, &[], &mut build);
        press(&mut ui, 8.0, KeyCode::ArrowUp, &[], &mut build);
        assert_eq!(on(&state.borrow()), vec![1], "a build that names no default leaves the keys to the app");
        stated.set(true);
        modal.set(true);
        at(&mut ui, 9.0, &[], &mut build);
        press(&mut ui, 10.0, KeyCode::ArrowUp, &[], &mut build);
        assert_eq!(on(&state.borrow()), vec![1], "a modal leaves the list behind it out");
    }

    /// A press the focused widget leaves untaken falls through to the default key target: with a single-selection sidebar focused,
    /// Command-A and Escape reach the default multi-selection list; Enter stays with the sidebar, which activates its row.
    #[test]
    fn a_press_the_focused_list_leaves_falls_through_to_the_default_target() {
        let (side, main) = (RefCell::new(ListState::new()), RefCell::new(ListState::new()));
        let (side_r, main_r) = (Cell::new(ListResponse::default()), Cell::new(ListResponse::default()));
        let mut build = |ui: &mut Ui| {
            keep(&side_r, ui.selection_list("side", 2, &|i| i as i64, &mut side.borrow_mut(), &SelectionList::DEFAULT, &mut |ui, part, _| if let SectionPart::Row(row) = part { ui.item_text(["x", "y"][row]) }));
            let r = ui.selection_list("main", 3, &|i| i as i64, &mut main.borrow_mut(), &SelectionList::DEFAULT.mode(SelectMode::Multi), &mut |ui, part, _| if let SectionPart::Row(row) = part { ui.item_text(["a", "b", "c"][row]) });
            ui.focus_default(&r.handle);
            keep(&main_r, r);
        };
        let mut ui = crate::doc::frames(2, &mut build);
        let row = items(&ui, Role::ListItem)[0].rect;
        click_at(&mut ui, 1.0, row, &[], false, &mut build);
        assert_eq!(on(&side.borrow()), vec![0], "a click focuses the sidebar");
        press(&mut ui, 2.0, KeyCode::Char('a'), &[COMMAND], &mut build);
        assert_eq!(on(&main.borrow()), vec![0, 1, 2], "Command-A falls through to the default list");
        press(&mut ui, 3.0, KeyCode::Escape, &[], &mut build);
        assert!(on(&main.borrow()).is_empty(), "Escape falls through and clears it");
        press(&mut ui, 4.0, KeyCode::Char('a'), &[COMMAND], &mut build);
        main_r.set(ListResponse::default());
        press(&mut ui, 5.0, KeyCode::Enter, &[], &mut build);
        assert_eq!((side_r.get().activated, main_r.get().activated), (Some(0), None), "Enter stays with the focused sidebar");
        press(&mut ui, 6.0, KeyCode::ArrowDown, &[], &mut build);
        assert_eq!((on(&side.borrow()), on(&main.borrow())), (vec![1], vec![0, 1, 2]), "the sidebar keeps its arrows");
    }

    /// Rows the app flags DISABLED take no selection or presses and read as disabled; `open_on_click` makes a click activate while arrows
    /// only select; a lead-in, heading and trailer reach the cell builder as their `SectionPart`s.
    #[test]
    fn disabled_rows_open_on_click_and_the_section_parts() {
        let state = RefCell::new(ListState::new());
        state.borrow_mut().rows = vec![0, ListState::DISABLED, 0];
        let last: Cell<ListResponse> = Cell::new(ListResponse::default());
        let parts = Cell::new([false; 3]);
        const OPEN: SelectionList = SelectionList::DEFAULT.open_on_click(true).lead(10.0).header(20.0).trail(30.0);
        let mut build = |ui: &mut Ui| { keep(&last, ui.selection_list("nav", 3, &|i| i as i64, &mut state.borrow_mut(), &OPEN, &mut |ui, part, cell: CellState| {
            let mut p = parts.get();
            match part {
                SectionPart::Leading => p[0] = true,
                SectionPart::Header => p[1] = true,
                SectionPart::Trailing => p[2] = true,
                SectionPart::Row(row) => { assert_eq!(cell.enabled, row != 1); ui.item_text(["x", "y", "z"][row]) }
            }
            parts.set(p);
        })); };
        let mut ui = crate::doc::frames(2, &mut build);
        assert_eq!(parts.get(), [true; 3], "lead-in, heading and trailer are built");
        let rows = items(&ui, Role::ListItem);
        assert!(rows[1].states & state::ENABLED == 0 && rows[0].states & state::ENABLED != 0, "the disabled row reads as disabled");
        last.set(ListResponse::default());
        click_at(&mut ui, 1.0, rows[1].rect, &[], false, &mut build);
        assert_eq!((on(&state.borrow()), last.get().activated, last.get().selected), (vec![], None, None), "a disabled row takes no click");
        last.set(ListResponse::default());
        click_at(&mut ui, 2.0, rows[0].rect, &[], false, &mut build);
        assert_eq!((on(&state.borrow()), last.get().activated), (vec![0], Some(0)), "open_on_click: a click selects and activates");
        last.set(ListResponse::default());
        press(&mut ui, 3.0, KeyCode::ArrowDown, &[], &mut build);
        assert_eq!((on(&state.borrow()), last.get().activated, last.get().selected), (vec![2], None, Some(2)), "arrows only select, stepping over the disabled row");
        assert_eq!(state.borrow().rows[1] & ListState::SELECTED, 0, "the keyboard never selects a disabled row");
    }

    /// U2b.4.37: a table takes the selection list's `SelectMode` and `open_on_click`: `None` + `open_on_click` activates a pressed row
    /// and Return's row, selects nothing, and the arrow keys never activate; `bare` drops the frame's 1-point inset (its rows start at
    /// the table's edge). Both link modes.
    #[test]
    fn a_table_takes_select_mode_open_on_click_and_bare() {
        const COLUMNS: [Column; 1] = [Column::new("Name").share(1.0)];
        let state = RefCell::new(TableState::new());
        let last: Cell<ListResponse> = Cell::new(ListResponse::default());
        let bare = Cell::new(false);
        let mut build = |ui: &mut Ui| {
            let table = Table::DEFAULT.mode(SelectMode::None).open_on_click(true);
            let table = if bare.get() { table.bare() } else { table };
            keep(&last, ui.table("folders", &COLUMNS, 3, &|i| i as i64, &mut state.borrow_mut(), &table, &mut |ui, row, _, _| ui.item_text(["a", "b", "c"][row])).rows);
        };
        let mut ui = crate::doc::frames(2, &mut build);
        let inset = |ui: &Ui| items(ui, Role::Row)[0].rect.x - items(ui, Role::Table)[0].rect.x;
        assert_eq!(inset(&ui), 1.0, "a framed table insets its rows a point");
        let rows = items(&ui, Role::Row);
        last.set(ListResponse::default());
        click_at(&mut ui, 1.0, rows[1].rect, &[], false, &mut build);
        assert_eq!((on(&state.borrow().selection), last.get().activated, last.get().selected), (vec![], Some(1), None), "a press activates and selects nothing");
        for (t, k) in [(2.0, KeyCode::ArrowDown), (3.0, KeyCode::ArrowUp), (4.0, KeyCode::ArrowDown)] {
            last.set(ListResponse::default());
            press(&mut ui, t, k, &[], &mut build);
            assert_eq!((on(&state.borrow().selection), last.get().activated, last.get().selected), (vec![], None, None), "an arrow never activates or selects");
        }
        last.set(ListResponse::default());
        press(&mut ui, 5.0, KeyCode::Enter, &[], &mut build);
        assert_eq!(last.get().activated, Some(2), "Return activates the keyboard's row");
        bare.set(true);
        for t in [6.0, 6.1] { at(&mut ui, t, &[], &mut build); }
        assert_eq!(inset(&ui), 0.0, "a bare table has no inset");
    }

    /// The table's heading cycles the sort by column id (none, ascending, descending, none); shared columns split the width the point
    /// columns leave by weight; a `w_px(0.0)` column is not built and lays out to 0; a grip drag widens its column and reports `resized`.
    #[test]
    fn table_sorts_lays_out_shares_hides_and_resizes() {
        let state = RefCell::new(TableState::new());
        const COLUMNS: [Column; 4] = [Column::new("Title").sortable(true).share(1.0).id(10), Column::new("Album").sortable(true).share(2.0).id(11),
            Column::new("Hidden").w_px(0.0).id(12), Column::new("Time").w_px(60.0).id(13)];
        let last = Cell::new(None);
        let mut build = |ui: &mut Ui| { last.set(Some(ui.table("songs", &COLUMNS, 4, &|i| i as i64, &mut state.borrow_mut(), &Table::DEFAULT.mode(SelectMode::Multi), &mut |ui, row, column, _| ui.item_text(["a", "b", "c", "d"][(row + column) % 4])).head)); };
        let mut ui = crate::doc::frames(2, &mut build);
        let w = |state: &TableState, id: i64| state.widths.iter().find(|(c, _)| *c == id).map(|(_, w)| *w).unwrap();
        assert_eq!(state.borrow().widths.len(), 4);
        assert_eq!(w(&state.borrow(), 12), 0.0, "a hidden column lays out to 0");
        assert_eq!(w(&state.borrow(), 13), 60.0);
        let (title, album) = (w(&state.borrow(), 10), w(&state.borrow(), 11));
        assert!(title > 0.0 && (album - 2.0 * title).abs() <= 1.0, "shares split by weight: {title} {album}");
        assert!(testing::find(&ui, Role::ColumnHeader, "Hidden").is_none() && testing::find(&ui, Role::ColumnHeader, "Sort by Hidden").is_none(), "a hidden column has no heading");
        let mut t = 1.0;
        for want in [Some((10, Sort::Ascending)), Some((10, Sort::Descending)), None, Some((10, Sort::Ascending))] {
            let name = match state.borrow().sort { Some((10, Sort::Ascending)) => "Sort by Title, ascending", Some((10, Sort::Descending)) => "Sort by Title, descending", _ => "Sort by Title" };
            let rect = testing::find(&ui, Role::ColumnHeader, name).unwrap_or_else(|| panic!("{name}"));
            t += 1.0;
            click_at(&mut ui, t, rect, &[], false, &mut build);
            assert_eq!(state.borrow().sort, want, "the heading cycles the sort");
        }
        let time = testing::find(&ui, Role::ColumnHeader, "Time").expect("a non-sortable heading is named by its title");
        let grip = (time.x + time.w) as f64;
        let y = (time.y + time.h / 2.0) as f64;
        let mut resized = false;
        for (i, (kind, x)) in [(Event::POINTER_MOVED, grip), (Event::POINTER_PRESSED, grip), (Event::POINTER_MOVED, grip + 20.0), (Event::POINTER_RELEASED, grip + 20.0)].into_iter().enumerate() {
            at(&mut ui, 20.0 + i as f64 * 0.1, &[Event::pointer(kind, 0, x, y)], &mut build);
            resized |= last.get().unwrap().resized;
        }
        assert!(resized && (w(&state.borrow(), 13) - 80.0).abs() < 0.5, "the grip widens Time: {}", w(&state.borrow(), 13));
        assert!(!last.get().unwrap().sorted);
    }

    /// Warm frames of a selection list and a table allocate nothing in either link mode, including frames where the keyboard moves the
    /// selection and the sort changes its accessible name.
    #[test]
    fn warm_list_and_table_frames_allocate_nothing() {
        mem_sys::set_peer(crate::library_counter);
        let (mut list, mut table) = (ListState::new(), TableState::new());
        const COLUMNS: [Column; 2] = [Column::new("Name").sortable(true).share(1.0), Column::new("Size").w_px(50.0)];
        let mut build = |ui: &mut Ui| {
            ui.column(Node::DEFAULT.h(Size::Px(100.0)), |ui| {
                ui.selection_list("list", 1000, &|i| i as i64, &mut list, &SelectionList::DEFAULT.mode(SelectMode::Multi).header(20.0), &mut |ui, part, _| if let SectionPart::Row(_) = part { ui.item_text("row") });
            });
            ui.column(Node::DEFAULT.h(Size::Px(100.0)), |ui| {
                ui.table("table", &COLUMNS, 1000, &|i| i as i64, &mut table, &Table::DEFAULT, &mut |ui, _, _, _| ui.item_text("cell"));
            });
        };
        let mut ui = crate::doc::frames(2, &mut build);
        let first = items(&ui, Role::ListItem)[0].rect;
        click_at(&mut ui, 1.0, first, &[], false, &mut build);
        let head = testing::find(&ui, Role::ColumnHeader, "Sort by Name").unwrap();
        click_at(&mut ui, 2.0, head, &[], false, &mut build);
        click_at(&mut ui, 3.0, head, &[], false, &mut build);
        for i in 0..20 { press(&mut ui, 4.0 + i as f64, if i % 2 == 0 { KeyCode::ArrowDown } else { KeyCode::ArrowUp }, &[], &mut build); }
        let scope = mem_sys::warm_scope();
        let (down, up) = ([key(Event::KEY_PRESSED, KeyCode::ArrowDown), key(Event::KEY_RELEASED, KeyCode::ArrowDown)], [key(Event::KEY_PRESSED, KeyCode::ArrowUp), key(Event::KEY_RELEASED, KeyCode::ArrowUp)]);
        for i in 0..40 {
            mem_sys::local_reset();
            at(&mut ui, 30.0 + i as f64, if i % 2 == 0 { &down } else { &up }, &mut build);
            assert_eq!(mem_sys::local_alloc_count(), 0, "a warm keyboard frame allocated");
        }
        let rect = testing::find(&ui, Role::ColumnHeader, "Sort by Name, descending").unwrap();
        let (x, y) = ((rect.x + 4.0) as f64, (rect.y + 4.0) as f64);
        for (i, kind) in [Event::POINTER_PRESSED, Event::POINTER_RELEASED, Event::POINTER_PRESSED, Event::POINTER_RELEASED, Event::POINTER_PRESSED, Event::POINTER_RELEASED].into_iter().enumerate() {
            mem_sys::local_reset();
            at(&mut ui, 80.0 + i as f64, &[Event::pointer(kind, 0, x, y)], &mut build);
            assert_eq!(mem_sys::local_alloc_count(), 0, "a warm sort change allocated");
        }
        drop(scope);
        assert!(mem_sys::take_reports().is_empty());
    }

    /// A clickable 40-point source at the top of the window that carries a "song" payload while held.
    fn source(ui: &mut Ui) {
        let src = ui.node("source", Node::DEFAULT.flags(crate::Flags::CLICKABLE).h(Size::Px(40.0)));
        if ui.signal(&src).held { ui.carry(Some(&src), "song", "7"); }
    }
    /// Presses the source, drags to (`x`, `y`) over three frames and releases there, calling `seen` after each frame.
    fn drag_to(ui: &mut Ui, t: f64, x: f64, y: f64, build: &mut dyn FnMut(&mut Ui), seen: &mut dyn FnMut(&Ui, bool)) {
        let p = |kind, x, y| [Event::pointer(kind, 0, x, y)];
        at(ui, t, &p(Event::POINTER_MOVED, 20.0, 20.0), build);
        at(ui, t + 0.1, &p(Event::POINTER_PRESSED, 20.0, 20.0), build);
        for (i, (px, py)) in [(20.0, 30.0), (x, y), (x, y + 0.5), (x, y)].into_iter().enumerate() {
            at(ui, t + 0.2 + i as f64 * 0.1, &p(Event::POINTER_MOVED, px, py), build);
            seen(ui, false);
        }
        at(ui, t + 1.0, &p(Event::POINTER_RELEASED, x, y), build);
        seen(ui, true);
    }

    /// U2b.2: a node without input flags takes a drop: asking `drop_target` makes it a drop zone, so the pointer's hit over it (or
    /// over a child) reports a hover, then the drop in the release frame.
    #[test]
    fn a_plain_node_takes_a_drop() {
        let got = Cell::new((false, false));
        let mut build = |ui: &mut Ui| {
            source(ui);
            let target = ui.node("target", Node::DEFAULT.h(Size::Px(100.0)));
            ui.within(&target, &mut |ui| { ui.node("child", Node::DEFAULT.w(Size::Px(20.0)).h(Size::Px(20.0))); });
            match ui.drop_target(&target) {
                Some(crate::DropRef::Hover(p)) => { assert_eq!((p.kind, p.value), ("song", "7")); got.set((true, got.get().1)); }
                Some(crate::DropRef::Dropped(_)) => got.set((got.get().0, true)),
                None => {}
            }
        };
        let mut ui = crate::doc::frames(2, &mut build);
        drag_to(&mut ui, 1.0, 100.0, 90.0, &mut build, &mut |_, _| {});
        assert_eq!(got.get(), (true, true), "a plain node saw the hover and took the drop");
    }

    /// U2b.2: a reorderable `section_list` reports the insertion index a carried payload is dropped at (before a row over its upper
    /// half, after it over its lower half) and draws the insertion line meanwhile; a selection list with a drop look tells the row
    /// body `drop` 3 over a row and the app takes the drop on the row's box; a reorderable selection list tells the body 1 or 2.
    #[test]
    fn lists_report_where_a_payload_lands() {
        let dropped = Cell::new(None);
        let mut build = |ui: &mut Ui| {
            source(ui);
            let r = ui.section_list("queue", &SectionList::new(5).row_h(20.0).reorder(true), &|i| i as i64 * 10, &mut |ui, part, _| if let SectionPart::Row(_) = part { ui.node("cell", Node::DEFAULT.h(Size::Px(20.0))); });
            if r.drop_at.is_some() { dropped.set(r.drop_at); }
        };
        let mut ui = crate::doc::frames(2, &mut build);
        // the list starts at y 40: row 2 spans 80..100, its lower half 90..100
        let mut counts = Vec::new();
        drag_to(&mut ui, 1.0, 50.0, 95.0, &mut build, &mut |ui, done| if !done { counts.push(ui.built_nodes()) });
        assert_eq!(dropped.get(), Some(3), "dropped over row 2's lower half: inserted at 3");
        // the first carried frame is not over a row yet; the hover frames build one node more, the insertion line
        assert!(counts[1..].iter().all(|n| *n == counts[0] + 1), "{counts:?}");
        dropped.set(None);
        drag_to(&mut ui, 3.0, 50.0, 82.0, &mut build, &mut |_, _| {});
        assert_eq!(dropped.get(), Some(2), "over row 2's upper half: inserted at 2");

        use pxui_types::ffi::PxuiRowConfig;
        thread_local! { static DROPS: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) }; }
        // the body styles its row itself (as LocalWave's sidebar body does): the list's drop look still wins while a payload is over it
        const OWN: crate::theme::States = crate::theme::States::of(crate::theme::Look::NONE.fill(crate::Rgba::rgb(9, 9, 9)));
        fn drop_row(ui: &mut Ui, c: &SelectionListConfig) { DROPS.with(|d| d.borrow_mut().push(c.drop)); ui.style(&c.row, &OWN, crate::theme::State::default()); ui.slot(c.content); }
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).expect("library");
        ui.set_a11y(true);
        ui.register_selection_list_body("drops", drop_row).unwrap();
        ui.set_theme(&crate::ThemeHandle::parse("selection_list.body = drops").unwrap()).unwrap();
        let (state, took, mode) = (RefCell::new(ListState::new()), Cell::new(None), Cell::new(0));
        const LOOK: crate::theme::Look = crate::theme::Look::NONE.fill(crate::Rgba::rgb(0, 128, 255));
        let mut build = |ui: &mut Ui| {
            source(ui);
            let list = if mode.get() == 0 { SelectionList::DEFAULT.row_h(20.0).drop_look(LOOK) } else { SelectionList::DEFAULT.row_h(20.0).reorder(true) };
            let r = ui.selection_list("lists", 5, &|i| i as i64, &mut state.borrow_mut(), &list, &mut |ui, part, cell| if let SectionPart::Row(i) = part {
                ui.item_text("row");
                if let Some(crate::DropRef::Dropped(_)) = ui.drop_target(&cell.handle) { took.set(Some(i)); }
            });
            if r.drop_at.is_some() { took.set(r.drop_at.map(|i| i + 100)); }
        };
        for n in 0..2 { at(&mut ui, n as f64, &[], &mut build); }
        DROPS.with(|d| d.borrow_mut().clear());
        let fill = |ui: &Ui, c: [u8; 4]| ui.layers().flat_map(|l| l.instances.iter()).any(|i| i.color == c);
        let lit = Cell::new(false);
        drag_to(&mut ui, 2.0, 50.0, 41.0 + 20.0 + 10.0, &mut build, &mut |ui, done| if !done { lit.set(lit.get() | fill(ui, [0, 128, 255, 255])) });
        assert_eq!(took.get(), Some(1), "the app took the drop on row 1's box");
        assert!(DROPS.with(|d| d.borrow().contains(&PxuiRowConfig::DROP_OVER)), "the row body was told the payload is over the row");
        assert!(lit.get(), "U2b.4.21: the drop look wins over the body's own row look");
        // U2b.4.21: a NO_DROP row is no drop zone and keeps its look
        state.borrow_mut().rows[1] |= ListState::NO_DROP;
        (took.set(None), lit.set(false));
        DROPS.with(|d| d.borrow_mut().clear());
        drag_to(&mut ui, 3.0, 50.0, 41.0 + 20.0 + 10.0, &mut build, &mut |ui, done| if !done { lit.set(lit.get() | fill(ui, [0, 128, 255, 255])) });
        assert!(!DROPS.with(|d| d.borrow().contains(&PxuiRowConfig::DROP_OVER)) && !lit.get(), "a NO_DROP row neither lights nor is told of the payload");
        state.borrow_mut().rows[1] &= !ListState::NO_DROP;
        mode.set(1);
        DROPS.with(|d| d.borrow_mut().clear());
        drag_to(&mut ui, 5.0, 50.0, 41.0 + 20.0 + 15.0, &mut build, &mut |_, _| {});
        assert_eq!(took.get(), Some(102), "a reorderable selection list reports the insertion index");
        assert!(DROPS.with(|d| d.borrow().contains(&PxuiRowConfig::DROP_AFTER)), "the row body was told the payload lands after the row");
    }

    /// U2b.2: carrying a payload across a reorderable list and a drop-look selection list allocates nothing once warm (both link modes).
    #[test]
    fn a_warm_drag_over_lists_allocates_nothing() {
        mem_sys::set_peer(crate::library_counter);
        let state = RefCell::new(ListState::new());
        const LOOK: crate::theme::Look = crate::theme::Look::NONE.fill(crate::Rgba::rgb(0, 128, 255));
        let mut build = |ui: &mut Ui| {
            source(ui);
            ui.column(Node::DEFAULT.h(Size::Px(100.0)), |ui| {
                ui.section_list("queue", &SectionList::new(500).row_h(20.0).reorder(true), &|i| i as i64, &mut |ui, part, _| if let SectionPart::Row(_) = part { ui.node("cell", Node::DEFAULT.h(Size::Px(20.0))); });
            });
            ui.column(Node::DEFAULT.h(Size::Px(100.0)), |ui| {
                ui.selection_list("lists", 500, &|i| i as i64, &mut state.borrow_mut(), &SelectionList::DEFAULT.row_h(20.0).drop_look(LOOK), &mut |ui, part, cell| if let SectionPart::Row(_) = part {
                    ui.item_text("row");
                    let _ = ui.drop_target(&cell.handle);
                });
            });
        };
        let mut ui = crate::doc::frames(2, &mut build);
        let p = |kind, y| [Event::pointer(kind, 0, 50.0, y)];
        at(&mut ui, 1.0, &p(Event::POINTER_MOVED, 20.0), &mut build);
        at(&mut ui, 1.1, &p(Event::POINTER_PRESSED, 20.0), &mut build);
        let y = |i: usize| 45.0 + (i * 7 % 190) as f64;
        for i in 0..40 { at(&mut ui, 1.2 + i as f64 * 0.02, &p(Event::POINTER_MOVED, y(i)), &mut build); }
        let scope = mem_sys::warm_scope();
        for i in 40..80 {
            mem_sys::local_reset();
            at(&mut ui, 1.2 + i as f64 * 0.02, &p(Event::POINTER_MOVED, y(i)), &mut build);
            assert_eq!(mem_sys::local_alloc_count(), 0, "a warm drag frame over the lists allocated");
        }
        drop(scope);
        assert!(mem_sys::take_reports().is_empty());
    }

    /// A reorderable list of `n` 20-point rows filling a 200-point column at the window's top: each row is a line with a handle at its
    /// right end (x 300..320), and its cell's box goes to `cells` by row. The app applies `moved` to `items`.
    fn handle_list(ui: &mut Ui, items: &RefCell<Vec<i64>>, cells: &RefCell<Vec<(usize, crate::Handle)>>, moved: &Cell<Option<(usize, usize)>>) {
        cells.borrow_mut().clear();
        let r = ui.column(Node::DEFAULT.h(Size::Px(200.0)), |ui| {
            let n = items.borrow().len();
            let r = ui.section_list("queue", &SectionList::new(n).row_h(20.0).reorder(true), &|i| items.borrow()[i], &mut |ui, part, _| if let SectionPart::Row(i) = part {
                ui.row(Node::DEFAULT.h(Size::Grow), |ui| {
                    let c = ui.node("cell", Node::DEFAULT.w(Size::Grow).h(Size::Grow));
                    cells.borrow_mut().push((i, c));
                    ui.part(crate::Part::HANDLE, Node::DEFAULT.w(Size::Px(20.0)).h(Size::Grow));
                });
            });
            if let Some((from, to)) = r.moved {
                moved.set(r.moved);
                let mut v = items.borrow_mut();
                let item = v.remove(from);
                v.insert(to, item);
            }
        });
        let _ = r;
    }
    fn cell_y(cells: &RefCell<Vec<(usize, crate::Handle)>>, ui: &Ui, row: usize) -> f32 { cells.borrow().iter().find(|c| c.0 == row).map(|c| ui.rect(&c.1).y).expect("row built") }

    /// U2b.3: a press on a row's `Part::HANDLE` lifts the row at once; the rows it passes make room, the release reports `moved` with
    /// `to` the final index and the app's new order shows; the handle is a button named Reorder.
    #[test]
    fn a_row_moves_by_its_handle() {
        let (items, cells, moved) = (RefCell::new((0..10).collect::<Vec<i64>>()), RefCell::new(Vec::new()), Cell::new(None));
        let mut build = |ui: &mut Ui| handle_list(ui, &items, &cells, &moved);
        let mut ui = crate::doc::frames(2, &mut build);
        ui.set_a11y(true);
        at(&mut ui, 0.5, &[], &mut build);
        let handles: Vec<_> = self::items(&ui, Role::Button);
        assert!(handles.len() >= 10 && handles.iter().all(|h| ui.a11y_name_of(h) == "Reorder"), "each row's handle is a Reorder button");
        let p = |kind, y| [Event::pointer(kind, 0, 310.0, y)];
        at(&mut ui, 1.0, &p(Event::POINTER_MOVED, 50.0), &mut build);
        at(&mut ui, 1.1, &p(Event::POINTER_PRESSED, 50.0), &mut build);
        // grabbed 10 points below its top: at 112 the lifted row's centre (112) has passed row 5's (110)
        for (i, y) in [70.0, 90.0, 112.0].into_iter().enumerate() { at(&mut ui, 1.2 + i as f64 * 0.05, &p(Event::POINTER_MOVED, y), &mut build); }
        assert_eq!(cell_y(&cells, &ui, 2), 102.0, "the lifted row follows the pointer");
        assert_eq!((cell_y(&cells, &ui, 3), cell_y(&cells, &ui, 5), cell_y(&cells, &ui, 6)), (40.0, 80.0, 120.0), "rows 3 to 5 made room above, row 6 stayed");
        at(&mut ui, 1.5, &p(Event::POINTER_RELEASED, 112.0), &mut build);
        assert_eq!(moved.get(), Some((2, 5)), "the row at 2 now sits at 5");
        assert_eq!(*items.borrow(), [0, 1, 3, 4, 5, 2, 6, 7, 8, 9]);
        assert_eq!((cell_y(&cells, &ui, 2), cell_y(&cells, &ui, 5)), (40.0, 100.0), "the new order shows in the release frame");
        moved.set(None);
        // a press elsewhere on the row moves nothing
        at(&mut ui, 2.0, &[Event::pointer(Event::POINTER_PRESSED, 0, 100.0, 50.0)], &mut build);
        at(&mut ui, 2.1, &[Event::pointer(Event::POINTER_MOVED, 0, 100.0, 150.0)], &mut build);
        at(&mut ui, 2.2, &[Event::pointer(Event::POINTER_RELEASED, 0, 100.0, 150.0)], &mut build);
        assert_eq!(moved.get(), None);
    }

    /// U2b.4.12: `Ui::reordering` is true while a row is lifted by its handle (from its press frame) and false once Escape puts it
    /// back; a press elsewhere on the row lifts nothing.
    #[test]
    fn reordering_reports_a_lifted_row_only() {
        let (items, cells, moved) = (RefCell::new((0..10).collect::<Vec<i64>>()), RefCell::new(Vec::new()), Cell::new(None));
        let mut build = |ui: &mut Ui| handle_list(ui, &items, &cells, &moved);
        let mut ui = crate::doc::frames(2, &mut build);
        assert!(!ui.reordering());
        let p = |kind, x, y| [Event::pointer(kind, 0, x, y)];
        at(&mut ui, 1.0, &p(Event::POINTER_PRESSED, 310.0, 50.0), &mut build);
        assert!(ui.reordering(), "a handle press lifts the row at once");
        at(&mut ui, 1.1, &p(Event::POINTER_MOVED, 310.0, 90.0), &mut build);
        assert!(ui.reordering() && ui.captured(), "the drag holds the pointer");
        at(&mut ui, 1.2, &[key(Event::KEY_PRESSED, KeyCode::Escape)], &mut build);
        at(&mut ui, 1.3, &[], &mut build);
        assert!(!ui.reordering(), "Escape puts the row back");
        at(&mut ui, 1.4, &p(Event::POINTER_RELEASED, 310.0, 90.0), &mut build);
        assert_eq!(moved.get(), None, "a cancelled drag moves nothing");
        at(&mut ui, 2.0, &p(Event::POINTER_PRESSED, 100.0, 50.0), &mut build);
        assert!(!ui.reordering(), "a press elsewhere on the row lifts nothing");
        at(&mut ui, 2.1, &p(Event::POINTER_RELEASED, 100.0, 50.0), &mut build);
    }

    /// U4a.6 (found by LocalWave's songs list): a row dragged past either end of a short list (the lifted row held at the rows' edge)
    /// reaches the last and the first place; a row lifted onto another's middle elsewhere has not passed it.
    #[test]
    fn a_row_dragged_past_the_ends_reaches_the_first_and_last_places() {
        let (items, cells, moved) = (RefCell::new((0..3).collect::<Vec<i64>>()), RefCell::new(Vec::new()), Cell::new(None));
        let mut build = |ui: &mut Ui| handle_list(ui, &items, &cells, &moved);
        let mut ui = crate::doc::frames(2, &mut build);
        let p = |kind, y| [Event::pointer(kind, 0, 310.0, y)];
        for (t, from, to, expect) in [(1.0, 10.0, 150.0, (0, 2)), (2.0, 50.0, -40.0, (2, 0))] {
            at(&mut ui, t, &p(Event::POINTER_MOVED, from), &mut build);
            at(&mut ui, t + 0.1, &p(Event::POINTER_PRESSED, from), &mut build);
            at(&mut ui, t + 0.2, &p(Event::POINTER_MOVED, to), &mut build);
            at(&mut ui, t + 0.3, &p(Event::POINTER_RELEASED, to), &mut build);
            assert_eq!(moved.take(), Some(expect), "dragged from {from} to {to}");
        }
        assert_eq!(*items.borrow(), [0, 1, 2], "to the end and back to the start");
        // grabbed 10 below its top and let go 40 lower: its centre on row 2's middle, short of passing it, so it lands at 1
        let (items, cells, moved) = (RefCell::new((0..5).collect::<Vec<i64>>()), RefCell::new(Vec::new()), Cell::new(None));
        let mut build = |ui: &mut Ui| handle_list(ui, &items, &cells, &moved);
        let mut ui = crate::doc::frames(2, &mut build);
        at(&mut ui, 1.0, &p(Event::POINTER_MOVED, 10.0), &mut build);
        at(&mut ui, 1.1, &p(Event::POINTER_PRESSED, 10.0), &mut build);
        at(&mut ui, 1.2, &p(Event::POINTER_MOVED, 50.0), &mut build);
        at(&mut ui, 1.3, &p(Event::POINTER_RELEASED, 50.0), &mut build);
        assert_eq!(moved.take(), Some((0, 1)));
    }

    /// U4a.5 (found by LocalWave's queue): inside a kept view (`view_of`; a debug build verifies every kept view) the lifted row
    /// follows the pointer and the release's new order shows; a drag outlives its row's place scrolling out of the virtual window; a
    /// cancelled pointer, lost focus or Escape puts the row back.
    #[test]
    fn a_drag_in_a_kept_view_survives_scrolling_and_cancels() {
        let (items, cells, moved) = (RefCell::new((0..100).collect::<Vec<i64>>()), RefCell::new(Vec::new()), Cell::new(None));
        let mut build = |ui: &mut Ui| {
            let order = crate::hash_of(&*items.borrow());
            ui.view_of("rows", &order, |ui| handle_list(ui, &items, &cells, &moved));
        };
        let mut ui = crate::doc::frames(2, &mut build);
        at(&mut ui, 0.5, &[], &mut build);
        let p = |kind, y| [Event::pointer(kind, 0, 300.0, y)];
        at(&mut ui, 0.9, &p(Event::POINTER_MOVED, 50.0), &mut build);
        at(&mut ui, 1.0, &p(Event::POINTER_PRESSED, 50.0), &mut build);
        at(&mut ui, 1.1, &p(Event::POINTER_MOVED, 90.0), &mut build);
        assert_eq!(cell_y(&cells, &ui, 2), 80.0, "the lifted row follows the pointer in the kept view");
        for i in 0..8 {
            at(&mut ui, 1.2 + f64::from(i) * 0.05, &[Event::pointer(Event::SCROLLED, 0, 0.0, -30.0)], &mut build);
        }
        for t in [1.8, 2.5, 2.51] { at(&mut ui, t, &[], &mut build); }
        assert!(cells.borrow().iter().all(|c| c.0 == 2 || c.0 > 2 + 10), "row 2's place scrolled out of the window");
        assert_eq!(cell_y(&cells, &ui, 2), 80.0, "the lifted row is still built under the pointer");
        at(&mut ui, 2.6, &p(Event::POINTER_RELEASED, 90.0), &mut build);
        let (from, to) = moved.get().expect("the drag survived the scroll");
        assert!(from == 2 && to > 12, "it lands where the pointer is in the scrolled rows: {to}");
        assert_eq!(items.borrow()[to], 2);
        for (t, cancel) in [(3.0, Event::new(Event::POINTER_CANCELLED)), (4.0, Event::new(Event::FOCUS_LOST)), (5.0, key(Event::KEY_PRESSED, KeyCode::Escape))] {
            moved.set(None);
            let before = items.borrow().clone();
            at(&mut ui, t - 0.1, &p(Event::POINTER_MOVED, 50.0), &mut build);
            at(&mut ui, t, &p(Event::POINTER_PRESSED, 50.0), &mut build);
            at(&mut ui, t + 0.1, &p(Event::POINTER_MOVED, 150.0), &mut build);
            at(&mut ui, t + 0.2, &[cancel], &mut build);
            at(&mut ui, t + 0.3, &p(Event::POINTER_RELEASED, 150.0), &mut build);
            assert_eq!((moved.get(), &*items.borrow()), (None, &before), "a cancelled drag moves nothing ({})", cancel.kind);
        }
    }

    /// U2b.3: with the theme's move animation on, the passed rows slide to their new places along `motion.slow` instead of jumping.
    #[test]
    fn passed_rows_slide_with_the_theme_motion() {
        let (items, cells, moved) = (RefCell::new((0..10).collect::<Vec<i64>>()), RefCell::new(Vec::new()), Cell::new(None));
        let mut build = |ui: &mut Ui| handle_list(ui, &items, &cells, &moved);
        let mut ui = crate::doc::frames(1, &mut build);
        ui.set_theme(&crate::ThemeHandle::parse("tokens.motion.slow = 0.2").unwrap()).unwrap();
        at(&mut ui, 0.5, &[], &mut build);
        let p = |kind, y| [Event::pointer(kind, 0, 310.0, y)];
        at(&mut ui, 1.0, &p(Event::POINTER_PRESSED, 50.0), &mut build);
        at(&mut ui, 1.02, &p(Event::POINTER_MOVED, 75.0), &mut build);
        at(&mut ui, 1.04, &p(Event::POINTER_MOVED, 75.0), &mut build);
        let mid = cell_y(&cells, &ui, 3);
        assert!(mid < 60.0 && mid > 40.0, "row 3 is on its way up: {mid}");
        at(&mut ui, 1.4, &[], &mut build);
        at(&mut ui, 1.41, &[], &mut build);
        assert_eq!(cell_y(&cells, &ui, 3), 40.0, "and arrived");
        at(&mut ui, 1.5, &p(Event::POINTER_RELEASED, 75.0), &mut build);
        assert_eq!(moved.get(), Some((2, 3)));
    }

    /// U2b.3: Alt with Up or Down moves the focused row, and assistive technology's Move up and Move down on a row (offered on
    /// reorderable rows only) move it the same way; a selection list's flags, keyboard row and anchor travel with the row.
    #[test]
    fn rows_move_by_keyboard_and_accessibility() {
        let (items, cells, moved) = (RefCell::new((0..10).collect::<Vec<i64>>()), RefCell::new(Vec::new()), Cell::new(None));
        let field = Cell::new(None);
        let mut build = |ui: &mut Ui| {
            handle_list(ui, &items, &cells, &moved);
            if field.get().is_none() { field.set(cells.borrow().iter().find(|c| c.0 == 4).map(|c| c.1)); }
        };
        let mut ui = crate::doc::frames(2, &mut build);
        ui.set_a11y(true);
        at(&mut ui, 0.5, &[], &mut build);
        let rows: Vec<_> = self::items(&ui, Role::ListItem);
        assert!(rows.iter().all(|r| r.actions & 384 == 384), "reorderable rows offer Move up and Move down");
        // assistive technology: Move down on the row showing item 1 (row 1)
        let id = rows.iter().find(|r| (r.rect.y - 20.0).abs() < 1.0).expect("row 1").id;
        ui.inject_a11y(&[crate::A11yAction { id, action_code: 256, ..Default::default() }]);
        at(&mut ui, 1.0, &[], &mut build);
        assert_eq!((moved.get(), &items.borrow()[..3]), (Some((1, 2)), &[0, 2, 1][..]));
        ui.inject_a11y(&[crate::A11yAction { id, action_code: 128, ..Default::default() }]);
        at(&mut ui, 1.1, &[], &mut build);
        assert_eq!((moved.get(), &items.borrow()[..3]), (Some((2, 1)), &[0, 1, 2][..]), "the row's node follows its item");

        // the keyboard: a selection list moves its focused keyboard row, the selection with it
        let (state, last, order) = (RefCell::new(ListState::new()), Cell::new(None), RefCell::new((0..6).collect::<Vec<i64>>()));
        let mut build = |ui: &mut Ui| {
            let n = order.borrow().len();
            let r = ui.selection_list("lists", n, &|i| order.borrow()[i], &mut state.borrow_mut(), &SelectionList::DEFAULT.row_h(20.0).reorder(true), &mut |ui, part, _| if let SectionPart::Row(_) = part { ui.item_text("row"); });
            if let Some((from, to)) = r.moved { last.set(r.moved); let mut v = order.borrow_mut(); let x = v.remove(from); v.insert(to, x); }
        };
        let mut ui = crate::doc::frames(2, &mut build);
        ui.set_a11y(true);
        click_at(&mut ui, 1.0, crate::geom::Rect::new(10.0, 41.0, 100.0, 20.0), &[], false, &mut build);
        assert_eq!(on(&state.borrow()), [2]);
        press(&mut ui, 2.0, KeyCode::ArrowDown, &[KeyCode::Alt], &mut build);
        assert_eq!((last.get(), on(&state.borrow()), order.borrow()[3]), (Some((2, 3)), vec![3], 2), "the moved row keeps its selection");
        press(&mut ui, 3.0, KeyCode::ArrowDown, &[], &mut build);
        assert_eq!(on(&state.borrow()), [4], "the keyboard row followed the move");
        press(&mut ui, 4.0, KeyCode::ArrowUp, &[KeyCode::Alt], &mut build);
        assert_eq!((last.get(), order.borrow()[3]), (Some((4, 3)), 4));
        let rows: Vec<_> = self::items(&ui, Role::ListItem);
        assert!(rows.iter().all(|r| r.actions & 384 == 384), "selection list rows offer the Move actions");
        let id = rows.iter().find(|r| (r.rect.y - 1.0).abs() < 1.0).expect("row 0").id;
        ui.inject_a11y(&[crate::A11yAction { id, action_code: 256, ..Default::default() }]);
        at(&mut ui, 5.0, &[], &mut build);
        assert_eq!((last.get(), order.borrow()[1]), (Some((0, 1)), 0));
    }

    /// U2b.3: a registered selection list body builds the row's handle (`Ui::part`) and the row moves by it.
    #[test]
    fn a_row_body_builds_the_handle() {
        fn handled(ui: &mut Ui, c: &SelectionListConfig) {
            ui.row(Node::DEFAULT.h(Size::Grow), |ui| {
                ui.node("content", Node::DEFAULT.w(Size::Grow).h(Size::Grow));
                ui.slot(c.content);
                ui.part(crate::Part::HANDLE, Node::DEFAULT.w(Size::Px(20.0)).h(Size::Grow));
            });
        }
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).expect("library");
        ui.register_selection_list_body("handled", handled).unwrap();
        ui.set_theme(&crate::ThemeHandle::parse("selection_list.body = handled").unwrap()).unwrap();
        let (state, last, order) = (RefCell::new(ListState::new()), Cell::new(None), RefCell::new((0..6).collect::<Vec<i64>>()));
        let mut build = |ui: &mut Ui| {
            let n = order.borrow().len();
            let r = ui.selection_list("lists", n, &|i| order.borrow()[i], &mut state.borrow_mut(), &SelectionList::DEFAULT.row_h(20.0).reorder(true), &mut |_, _, _| {});
            if let Some((from, to)) = r.moved { last.set(r.moved); let mut v = order.borrow_mut(); let x = v.remove(from); v.insert(to, x); }
        };
        for n in 0..2 { at(&mut ui, n as f64, &[], &mut build); }
        let p = |kind, y| [Event::pointer(kind, 0, 305.0, y)];
        at(&mut ui, 2.0, &p(Event::POINTER_PRESSED, 11.0), &mut build);
        at(&mut ui, 2.1, &p(Event::POINTER_MOVED, 40.0), &mut build);
        at(&mut ui, 2.2, &p(Event::POINTER_MOVED, 55.0), &mut build);
        at(&mut ui, 2.3, &p(Event::POINTER_RELEASED, 55.0), &mut build);
        assert_eq!((last.get(), order.borrow()[2]), (Some((0, 2)), 0), "the body's handle moved row 0 to 2");
        assert!(on(&state.borrow()).is_empty(), "the handle press selected nothing");
    }

    /// U2b.3: dragging a row by its handle across 20 rows of a 1,000-row reorderable list, with the move animation on, allocates
    /// nothing once warm (both link modes), the press, the release and the app's reorder included.
    #[test]
    fn a_warm_handle_drag_allocates_nothing() {
        mem_sys::set_peer(crate::library_counter);
        let (items, cells, moved) = (RefCell::new((0..1000).collect::<Vec<i64>>()), RefCell::new(Vec::with_capacity(64)), Cell::new(None));
        let mut build = |ui: &mut Ui| handle_list(ui, &items, &cells, &moved);
        let mut ui = crate::doc::frames(1, &mut build);
        ui.set_theme(&crate::ThemeHandle::parse("tokens.motion.slow = 0.2").unwrap()).unwrap();
        at(&mut ui, 0.5, &[], &mut build);
        // the scrollbar takes the right edge: the handles span x 290..310
        let p = |kind, y| [Event::pointer(kind, 0, 300.0, y)];
        let mut drag = |ui: &mut Ui, t: f64, down: bool, measure: bool| {
            let (from, to) = if down { (10.0, 190.0) } else { (190.0, 10.0) };
            // the press, 24 moves, the release and 20 frames of the rows settling, made on the fly (no allocation in the test either)
            for k in 0..46 {
                let (time, events) = match k {
                    0 => (t, p(Event::POINTER_PRESSED, from)),
                    1..=24 => (t + k as f64 * 0.016, p(Event::POINTER_MOVED, from + (to - from) * k as f64 / 24.0)),
                    25 => (t + 0.5, p(Event::POINTER_RELEASED, to)),
                    _ => (t + 0.5 + (k - 25) as f64 * 0.016, p(Event::POINTER_MOVED, to)),
                };
                if measure { mem_sys::local_reset(); }
                at(ui, time, &events, &mut build);
                if measure { assert_eq!(mem_sys::local_alloc_count(), 0, "a warm handle drag frame at {time} allocated"); }
            }
        };
        for round in 0..4 { drag(&mut ui, 1.0 + round as f64 * 2.0, round % 2 == 0, false); }
        // up from row 9 to the top edge: the lifted row held at the rows' top takes the first place (U4a.6; it stopped short before)
        assert_eq!(moved.get(), Some((9, 0)), "the last warm-up moved a row up 9 places");
        let scope = mem_sys::warm_scope();
        drag(&mut ui, 20.0, true, true);
        drag(&mut ui, 22.0, false, true);
        drop(scope);
        assert!(mem_sys::take_reports().is_empty());
    }

    #[test]
    fn measured_section_follows_growth_without_allocating_or_rebuilding() {
        let count = Cell::new(10_000);
        let height = Cell::new(30.0);
        let builds = Cell::new(0);
        let visited = Cell::new(0);
        let body = Cell::new(None);
        let tail = Cell::new(None);
        let mut build = |ui: &mut Ui| {
            builds.set(builds.get() + 1);
            visited.set(0);
            body.set(Some(ui.section_list("log", &SectionList::new(count.get()).measured().follow_end(true).trail(2.0),
                &|index| index as i64, &mut |ui, part, _| match part {
                    SectionPart::Row(index) => {
                        visited.set(visited.get() + 1);
                        let h = if index + 1 == count.get() { height.get() } else { 20.0 + (index % 8) as f32 };
                        ui.node("message", Node::DEFAULT.h_px(h));
                    }
                    SectionPart::Trailing => tail.set(Some(ui.node("tail", Node::DEFAULT.h_px(2.0)))),
                    _ => {}
                }).handle));
        };
        let mut ui = crate::doc::frames(4, &mut build);
        let assert_frame = |ui: &Ui| {
            assert_eq!(builds.get(), 1);
            assert!((1..40).contains(&visited.get()));
            let list = ui.rect(&body.get().unwrap());
            let end = ui.rect(&tail.get().unwrap());
            assert!((end.y + end.h - list.y - list.h).abs() < 0.1);
        };
        count.set(10_001);
        builds.set(0);
        testing::frame(&mut ui, &[], &mut build);
        assert_frame(&ui);
        mem_sys::set_peer(crate::library_counter);
        for i in 0..8 {
            builds.set(0);
            height.set(30.0 + (i % 2) as f32 * 8.0);
            mem_sys::local_reset();
            testing::frame(&mut ui, &[], &mut build);
            assert_eq!(mem_sys::local_alloc_count(), 0);
            assert_frame(&ui);
        }
        let last = ui.scroll(&body.get().unwrap()).settled;
        testing::frame(&mut ui, &[
            crate::Event::pointer(crate::Event::POINTER_MOVED, 0, 100.0, 100.0),
            crate::Event::pointer(crate::Event::SCROLLED, 0, 0.0, 1.0),
        ], &mut build);
        assert!(ui.scroll(&body.get().unwrap()).settled < last, "wheel input takes priority over following");
    }

    /// Fingers that rest on the trackpad hold a followed list, however little they moved it, while it grows under them.
    #[test]
    fn fingers_at_rest_hold_a_list_that_follows_its_end() {
        let count = Cell::new(400);
        let body = Cell::new(None);
        let mut build = |ui: &mut Ui| {
            let section = SectionList::new(count.get()).row_h(20.0).measured().follow_end(true);
            body.set(Some(ui.section_list("log", &section, &|index| index as i64, &mut |ui, part, _| if let SectionPart::Row(_) = part {
                ui.node("message", Node::DEFAULT.h_px(20.0));
            }).handle));
        };
        let mut ui = crate::doc::frames(4, &mut build);
        let end = ui.scroll(&body.get().unwrap()).settled;
        for step in 0..30 {
            let time = 1.0 + f64::from(step) / 60.0;
            let mut events = vec![crate::Event::pointer(crate::Event::POINTER_MOVED, 0, 100.0, 100.0)];
            // one point every third frame, as a slow drag arrives
            if step % 3 == 0 {
                let mut event = crate::Event::pointer(crate::Event::TRACKPAD_SCROLLED, u32::from(step != 0) as _, 0.0, 1.0);
                event.value = time;
                events.push(event);
            }
            count.set(400 + step as usize);
            ui.frame(&FrameIn::new(320.0, 240.0).time(time).events(&events), &mut build).unwrap();
            let (at, wanted) = (ui.scroll(&body.get().unwrap()).settled, end - (step / 3 + 1) as f32);
            assert!((at - wanted).abs() < 0.01, "step {step}: at {at}, the fingers are at {wanted}");
        }
    }

    #[test]
    fn leaving_the_end_of_a_measured_section_keeps_what_is_in_view() {
        let follow = Cell::new(true);
        let body = Cell::new(None);
        let seen = Cell::new(None);
        let mut build = |ui: &mut Ui| {
            seen.set(None);
            // Every row is far from its estimate, so the first look above the end corrects several of them.
            let section = SectionList::new(400).row_h(64.0).measured().follow_end(follow.get());
            body.set(Some(ui.section_list("log", &section, &|index| index as i64, &mut |ui, part, _| if let SectionPart::Row(index) = part {
                let row = ui.node("message", Node::DEFAULT.h_px(150.0 + (index % 7) as f32 * 40.0));
                if index == 398 { seen.set(Some(row)); }
            }).handle));
        };
        let mut ui = crate::doc::frames(4, &mut build);
        let top = |ui: &Ui| ui.rect(&seen.get().unwrap()).y;
        let still = top(&ui);
        follow.set(false);
        testing::frame(&mut ui, &[], &mut build);
        assert!((top(&ui) - still).abs() < 0.51, "{} moved to {}", still, top(&ui));
        let list = body.get().unwrap();
        for step in 1..12 {
            let at = ui.scroll(&list).settled;
            let row = top(&ui);
            ui.set_scroll_offset(&list, at - 10.0);
            testing::frame(&mut ui, &[], &mut build);
            assert!((top(&ui) - row - 10.0).abs() < 0.51, "step {step}: {row} then {}", top(&ui));
        }
    }

    /// Two fingers dragging up, then lifted: every frame moves what is in view by what the fingers (or the coast) moved, never back.
    #[test]
    fn dragging_up_through_unmeasured_rows_never_jumps() {
        let body = Cell::new(None);
        let rows = std::cell::RefCell::new(Vec::new());
        let mut build = |ui: &mut Ui| {
            rows.borrow_mut().clear();
            let section = SectionList::new(400).row_h(64.0).measured().follow_end(false);
            body.set(Some(ui.section_list("log", &section, &|index| index as i64, &mut |ui, part, _| if let SectionPart::Row(index) = part {
                let row = ui.node("message", Node::DEFAULT.h_px(24.0 + (index * 37 % 11) as f32 * 45.0));
                rows.borrow_mut().push((index, row));
            }).handle));
        };
        let mut ui = crate::doc::frames(3, &mut build);
        ui.set_scroll_offset(&body.get().unwrap(), 64.0 * 390.0);
        for _ in 0..3 { testing::frame(&mut ui, &[], &mut build); }
        let seen = |ui: &Ui| rows.borrow().iter().map(|(index, row)| (*index, ui.rect(row).y)).collect::<Vec<_>>();
        let trackpad = |phase, y, time| {
            let mut event = crate::Event::pointer(crate::Event::TRACKPAD_SCROLLED, phase, 0.0, y);
            event.value = time;
            event
        };
        let mut before = seen(&ui);
        for step in 0..240 {
            let time = 1.0 + f64::from(step) / 60.0;
            let mut events = vec![crate::Event::pointer(crate::Event::POINTER_MOVED, 0, 100.0, 100.0)];
            match step { 0 => events.push(trackpad(0, 0.0, time)), 180 => events.push(trackpad(2, 0.0, time)), 1..180 => events.push(trackpad(1, 23.0, time)), _ => {} }
            ui.frame(&FrameIn::new(320.0, 240.0).time(time).events(&events), &mut build).unwrap();
            let now = seen(&ui);
            let moved = now.iter().find_map(|(index, y)| before.iter().find(|(old, _)| old == index).map(|(_, old)| y - old));
            let moved = moved.expect("the same rows stay in view from frame to frame");
            if (1..180).contains(&step) { assert!((moved - 23.0).abs() < 0.51, "step {step} moved {moved}"); }
            else { assert!((-0.51..60.0).contains(&moved), "step {step} moved {moved}"); }
            before = now;
        }
    }

    #[test]
    fn measured_section_in_a_retained_view_places_rows_by_their_first_measured_heights() {
        // The rows differ from the estimate and all fit, so nothing but the measurement asks for the second build.
        let tail = Cell::new(None);
        let mut build = |ui: &mut Ui| {
            ui.view_of("page", &1, |ui| {
                let section = SectionList::new(3).row_h(40.0).measured().trail(2.0);
                ui.section_list("log", &section, &|i| i as i64, &mut |ui, part, _| match part {
                    SectionPart::Row(_) => { ui.node("row", Node::DEFAULT.h_px(24.0)); }
                    SectionPart::Trailing => tail.set(Some(ui.node("tail", Node::DEFAULT.h_px(2.0)))),
                    _ => {}
                });
            });
        };
        let mut ui = Ui::new(&crate::UiDesc::DEFAULT).unwrap();
        ui.verify_views(false);
        testing::frame(&mut ui, &[], &mut build);
        assert_eq!(ui.rect(&tail.get().unwrap()).y, 72.0);
    }

    #[test]
    fn measured_section_does_not_rebuild_when_all_rows_can_be_scrolled_into_view() {
        let height = Cell::new(160.0);
        let jump = Cell::new(false);
        let builds = Cell::new(0);
        let body = Cell::new(None);
        let tail = Cell::new(None);
        let mut build = |ui: &mut Ui| {
            builds.set(builds.get() + 1);
            ui.column(Node::column().h_px(height.get()), |ui| {
                let section = SectionList::new(2).row_h(40.0).measured().trail(2.0);
                let list = ui.section_list("log", &section, &|i| i as i64, &mut |ui, part, _| match part {
                    SectionPart::Row(_) => { ui.node("row", Node::DEFAULT.h_px(40.0)); }
                    SectionPart::Trailing => tail.set(Some(ui.node("tail", Node::DEFAULT.h_px(2.0)))),
                    _ => {}
                }).handle;
                if jump.get() { ui.set_scroll_offset(&list, f32::MAX); }
                body.set(Some(list));
            });
        };
        let mut ui = crate::doc::frames(3, &mut build);
        height.set(48.0);
        jump.set(true);
        builds.set(0);
        testing::frame(&mut ui, &[], &mut build);
        assert_eq!(builds.get(), 1);
        let list = ui.rect(&body.get().unwrap());
        let end = ui.rect(&tail.get().unwrap());
        assert_eq!(end.y + end.h, list.y + list.h);
    }

    #[test]
    fn measured_section_uses_the_retained_width_when_scrolling_to_new_labels() {
        let builds = Cell::new(0);
        let body = Cell::new(None);
        let mut build = |ui: &mut Ui| {
            builds.set(builds.get() + 1);
            ui.column(Node::column().w_px(240.0).h_px(240.0), |ui| {
                let section = SectionList::new(10_000).row_h(64.0).measured();
                body.set(Some(ui.section_list("log", &section, &|i| i as i64, &mut |ui, part, _| {
                    if let SectionPart::Row(_) = part {
                        ui.column(Node::column().h_px(64.0), |ui| {
                            ui.label("A wrapping label in a narrow measured list", crate::Label::BODY.wrap().grow());
                        });
                    }
                }).handle));
            });
        };
        let mut ui = crate::doc::frames(3, &mut build);
        ui.set_scroll_offset(&body.get().unwrap(), 64.0 * 8_000.0);
        builds.set(0);
        testing::frame(&mut ui, &[], &mut build);
        assert_eq!(builds.get(), 1);
    }

    #[test]
    fn a_new_row_in_a_centered_measure_shapes_its_text_once() {
        let count = Cell::new(2);
        let mut build = |ui: &mut Ui| {
            ui.column(Node::column().w_px(600.0).h_px(400.0), |ui| {
                ui.section_list("log", &SectionList::new(count.get()).row_h(40.0).measured(), &|i| i as i64, &mut |ui, part, _| {
                    if let SectionPart::Row(i) = part {
                        ui.row(Node::row().w(Size::Grow).justify(crate::ui::Justify::Center).pad_x(10.0), |ui| {
                            ui.column(Node::column().w(Size::Grow).max_w(200.0), |ui| {
                                ui.label(&format!("Message {i} wraps in the reading column of a much wider pane"), crate::Label::BODY.wrap().grow());
                            });
                        });
                    }
                });
            });
        };
        let mut ui = crate::doc::frames(3, &mut build);
        let before = ui.text_layout_count();
        count.set(3);
        testing::frame(&mut ui, &[], &mut build);
        testing::frame(&mut ui, &[], &mut build);
        assert_eq!(ui.text_layout_count() - before, 1);
    }

    #[test]
    fn empty_measured_section_yields_to_an_explicit_scroll() {
        let body = Cell::new(None);
        let mut build = |ui: &mut Ui| {
            let section = SectionList::new(0).measured().trail(800.0).follow_end(true);
            body.set(Some(ui.section_list("log", &section, &|_| 0, &mut |_, _, _| {}).handle));
        };
        let mut ui = crate::doc::frames(4, &mut build);
        let list = body.get().unwrap();
        assert!(ui.scroll(&list).settled > 0.0);
        ui.set_scroll_offset(&list, 0.0);
        testing::frame(&mut ui, &[], &mut build);
        assert_eq!(ui.scroll(&list).settled, 0.0);
    }

    #[test]
    fn measured_list_prepend_keeps_the_same_row_and_partial_offset() {
        let first = Cell::new(3);
        let list = Cell::new(None);
        let anchor = Cell::new(None);
        let mut build = |ui: &mut Ui| {
            anchor.set(None);
            let start = first.get();
            list.set(Some(ui.section_list("log", &SectionList::new(40 - start).row_h(20.0).measured().lead(4.0).header(12.0),
                &|index| (index + start) as i64, &mut |ui, part, cell| {
                    if let SectionPart::Row(index) = part {
                        let id = index + start;
                        let height = [37.0, 12.0, 53.0, 34.0].get(id).copied().unwrap_or(19.0);
                        ui.node("message", Node::DEFAULT.h_px(height));
                        if id == 3 { anchor.set(Some(cell.handle)); }
                    }
                }).handle));
        };
        let mut ui = crate::doc::frames(3, &mut build);
        ui.set_scroll_offset(&list.get().unwrap(), 17.0);
        testing::frame(&mut ui, &[], &mut build);
        let row = anchor.get().expect("partly visible first row");
        let y = ui.rect(&row).y;
        assert!(y < 12.0 && y + 34.0 > 12.0, "header covers part of the reading row");
        ui.keep_scroll_on_prepend(&list.get().unwrap(), 3);
        first.set(0);
        testing::frame(&mut ui, &[], &mut build);
        let after = anchor.get().expect("same reading row immediately after prepending");
        assert_eq!(after.box_key, row.box_key);
        assert_eq!(ui.rect(&after).y, y);
        assert_eq!(ui.scroll(&list.get().unwrap()).settled, 17.0 + 37.0 + 12.0 + 53.0);
        testing::frame(&mut ui, &[], &mut build);
        mem_sys::set_peer(crate::library_counter);
        for _ in 0..8 {
            mem_sys::local_reset();
            testing::frame(&mut ui, &[], &mut build);
            assert_eq!(mem_sys::local_alloc_count(), 0);
            assert_eq!(ui.rect(&anchor.get().unwrap()).y, y);
        }
        ui.set_scroll_offset(&list.get().unwrap(), 0.0);
        testing::frame(&mut ui, &[], &mut build);
        assert_eq!(ui.scroll(&list.get().unwrap()).settled, 0.0, "ordinary scrolling resumes");
    }

    /// One `section_list` serves fixed and measured rows: a fixed row's `y` is the lead-in, heading and rows above it, and a measured
    /// row takes the height it lays out to. U2b.4.10: every part is told its `CellState`, a row its own box (a list item the app names
    /// for assistive technology, a reorderable row too), the other parts the empty box. Both link modes.
    #[test]
    fn section_list_serves_fixed_and_measured_rows() {
        let ys = RefCell::new(Vec::new());
        let (tall, rows, parts) = (Cell::new(None), RefCell::new(Vec::new()), Cell::new(0));
        let mut build = |ui: &mut Ui| {
            ys.borrow_mut().clear();
            rows.borrow_mut().clear();
            ui.column(Node::DEFAULT.h(Size::Px(200.0)), |ui| {
                ui.section_list("fixed", &SectionList::new(3).row_h(20.0).lead(30.0).header(10.0), &|i| i as i64, &mut |ui, part, cell| {
                    if let SectionPart::Row(i) = part { ys.borrow_mut().push((i, cell.y)); ui.node("r", Node::DEFAULT.h(Size::Grow)); }
                    else { assert_eq!(cell.handle.box_slot, 0, "{part:?} has no row box"); parts.set(parts.get() + 1); }
                    assert!(cell.enabled && !cell.selected && !cell.focused && !cell.held);
                });
            });
            ui.column(Node::DEFAULT.h(Size::Px(200.0)), |ui| {
                ui.section_list("measured", &SectionList::new(2).row_h(20.0).measured().reorder(true), &|i| i as i64, &mut |ui, part, cell| {
                    if let SectionPart::Row(i) = part {
                        if i == 0 { tall.set(Some(ui.node("tall", Node::DEFAULT.h(Size::Px(50.0))))); }
                        ui.a11y_name(&cell.handle, ["first song", "second song"][i]);
                        rows.borrow_mut().push(cell.handle);
                    }
                });
            });
        };
        let mut ui = crate::doc::frames(2, &mut build);
        ui.set_a11y(true);
        testing::frame(&mut ui, &[], &mut build);
        assert_eq!(ys.borrow()[..3], [(0, 40.0), (1, 60.0), (2, 80.0)]);
        assert_eq!(ui.rect(&tall.get().unwrap()).h, 50.0, "a measured row keeps its own height");
        assert!(parts.get() >= 2, "the lead-in and heading were built");
        assert_eq!(rows.borrow().len(), 2);
        assert_eq!(ui.rect(&rows.borrow()[0]).h, 50.0, "the cell's handle is the row's box");
        let named: Vec<_> = items(&ui, Role::ListItem).iter().map(|n| ui.a11y_name_of(n).to_string()).filter(|n| n.ends_with("song")).collect();
        assert_eq!(named, ["first song", "second song"], "the list items are named through their handle");
    }
}
