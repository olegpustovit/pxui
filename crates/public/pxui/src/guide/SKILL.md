---
name: pxui-app
description: Write pxui application UI code in the current public API shape (const style values, keyed interactive widgets, zero warm allocation). Use when adding or changing anything in an app built on pxui - windows, panels, splits, scrolling, lists, trees, tables, text entry, menus, overlays, custom-drawn canvases, input, styling.
---

# Writing a pxui app

Every Rust block below is compiled and run by `cargo t -p pxui --doc` (it is the `guide` module's doctest set), so
a sample that stops matching the API fails CI. The code is the reference for signatures: read the `///` comment of
the function you call (what it does, `Allocates:`, `Identity:`, `Panics:`, example).

The rule of an app on pxui: **compose pxui widgets; a canvas only for custom drawing; when pxui lacks something, add it to
pxui.** Find the job in the index below before writing any node, hit test or scroll offset of your own.

## Find the widget first

Every call is a method of `Ui` and documented at its definition under `crates/public/pxui/src/` (the file in the last
column); its style value (`Split`, `Tabs`, `Overlay`, ...) has a `DEFAULT` and const builders.

| Need | Call | Docs |
|---|---|---|
| Lay children out in a row, a column or on top of each other | `row`, `column`, `stack(Node, f)`; a bare leaf is `node(key, Node)` | `author/layout.rs` |
| Two panes with a draggable divider (nest for three or more) | `split(key, ratio, &Split, a, b)` | `author/layout.rs` |
| A region that scrolls, with the theme's scrollers | `scroll_view(key, Node, f)`; read or move it with `scroll`, `set_scroll_offset`, `reveal` | `author/overlay.rs`, `box_ops.rs` |
| A long list of equal rows | `list(key, count, row_h, row_key, f)` | `author/layout.rs` |
| A list with a lead-in, a sticky heading, measured or reorderable rows | `section_list(key, &SectionList, row_key, build)` | `author/collection.rs` |
| A list whose rows are selected (click, Shift, Command, arrows, Return) | `selection_list(key, count, row_key, &mut ListState, &SelectionList, cell)` | `author/collection.rs` |
| A grid of cells (covers, thumbnails) | `grid_list(key, count, &GridList, build)` | `author/collection.rs` |
| An outline that opens and closes (files, a hierarchy) | `tree(key, &[TreeNode], &mut TreeState, cell)` | `author/collection.rs` |
| Rows in sortable, resizable columns | `table(key, &[Column], rows, row_key, &mut TableState, &Table, cell)`; the heading alone is `table_head` | `author/collection.rs` |
| The kit's text row or cell inside a list, tree or table | `item_text(text)` | `collections.rs` |
| Pick one of a few, all visible | `tabs`, `segmented`, `radio(key, &[Segment], selected, &style)` | `author/kit.rs`, `author/toggle.rs` |
| Pick one from a menu | `dropdown(key, text, &[Segment], selected, &Dropdown)` | `author/kit.rs` |
| On or off | `toggle`, `checkbox(key, text, on, &style)` | `author/toggle.rs`, `author/kit.rs` |
| A number in a range | `slider(key, text, value, range, &Slider)`; a bare track you paint is `scrub` | `author/kit.rs`, `author/fields.rs` |
| A section that folds | `disclosure(key, text, open, &Disclosure, f)` | `author/kit.rs` |
| Progress, a busy mark, a count | `progress`, `spinner`, `badge` | `author/kit.rs` |
| One line of text entry | `text_field(key, value, &TextField)` | `author/fields.rs` |
| Many lines of text entry, or code with colours and completion | `text_area(key, value, Node, &TextArea, &AreaCallbacks)`; wrapped prose is `text_area_prose` | `author/fields.rs`, `prose.rs` |
| A search box with its icon and clear button | `search_field(key, value, &SearchField)` | `author/fields.rs` |
| Type-to-filter over rows (a command palette, "go to file") | `picker(key, placeholder, query, &Picker, fill)` | `author/overlay.rs` |
| Anything that is pressed and is none of the above | `pressable(key, Node, &Pressable, f)`, `button`, `button_content`, `icon_button` | `author/press.rs`, `author/button.rs` |
| A floating panel that stays | `panel(key, &Overlay, f)` | `author/overlay.rs` |
| A popup that a press outside or Escape dismisses | `popup(key, &Overlay, f)` | `author/overlay.rs` |
| A sheet next to something (a popover, a hover card) | `anchored(key, anchor_rect, &Overlay, f)` | `author/overlay.rs` |
| A modal sheet: centred, from the bottom, from the top or full window | `modal(key, &Overlay, f)` with `Overlay::present(Presentation::..)`; with buttons, `dialog` | `author/overlay.rs`, `author/dialog.rs` |
| A menu at a point; a context menu | `menu(key, at, &[MenuItem], &Menu)`, opened where `ui.context_at(&handle)` or `Response::secondary` says | `author/menu.rs`, `box_ops.rs` |
| A menu bar in the window | `menu_bar(key, &[MenuBarMenu], &MenuBar)` | `author/menu.rs` |
| A tooltip | `tooltip(&handle, text)` after declaring the node | `overlays.rs` |
| Passing notices | `toasts(key, &[Toast], seconds)` | `author/overlay.rs` |
| A picture | `image(key, name, &Image, &ImageStyle)`; decoding and textures are `pxui::images` and `pxui_host::Graphics` | `author/layout.rs`, `images.rs` |
| Drag something onto something | `carry`, `carrying`, `drop_target`; declare `drop_target` every build for system files, match `PayloadRef::FILES` and read `payload.files()` on `DropRef::Dropped` (claimed drops leave routed input) | `box_ops.rs` |
| Independent horizontal, vertical and opacity timing | animate_keys with Keyframe::offset_x and offset_y | kit.rs |
| A finite animation with a specified initial speed | Curve::Glide with animate or animate_keys | kit_ext.rs, kit.rs |
| Read or reverse a running scalar animation | motion::Glide | motion.rs |
| Move and scale a kept copy between two rectangles | motion::rect_travel | motion.rs |
| Play a staggered slide and fade, including rows mounted late | motion::staggered_entry_keys and Keyframes::offset | motion.rs |
| Leading-edge navigation with a catchable glide | gesture with GestureOpts::gliding_back | box_ops.rs |
| Swipe actions, pull to refresh, long press | `gesture(&handle, &GestureOpts)` | `box_ops.rs` |
| Shapes, curves and text you place yourself | `canvas(&handle, paint)`: see "Custom drawing" | `paint.rs` |

A window's skeleton is these composed, never drawn: panes in a `split`, each pane a `column` of a bar (a `row`), and a
`scroll_view`, list, tree or text area that fills the rest.

```rust
use pxui::{ui::{Node, Size}, Label, Segment, Split, Tabs, TextField, TreeNode, TreeState};
const SHELL: Split = Split::DEFAULT.min_a(160.0).min_b(240.0);
const PAGES: Tabs = Tabs::DEFAULT.name("Pages");
const PAGE_NAMES: [Segment; 2] = [Segment::new("Source"), Segment::new("History")];
const FILTER: TextField = TextField::DEFAULT.name("Filter files");
let nodes = [TreeNode { depth: 0, children: 1 }, TreeNode { depth: 1, children: 0 }];
let names = ["src", "main.rs"];
let mut files = TreeState { open: vec![1, 0], ..TreeState::new() };
let (mut ratio, mut page, mut filter) = (0.25, Some(0), String::new());
pxui::doc::frames(2, &mut |ui| {
    let split = ui.split("shell", ratio, &SHELL, &mut |ui| {
        if let Some(text) = ui.text_field("filter", &filter, &FILTER).changed { filter = text.to_owned(); }
        ui.tree("files", &nodes, &mut files, &mut |ui, node| ui.item_text(names[node]));
    }, &mut |ui| {
        let tabs = ui.tabs("pages", &PAGE_NAMES, page, &PAGES);
        if tabs.response.changed { page = tabs.chosen; }
        ui.scroll_view("page", Node::column().h(Size::Grow), |ui| { ui.label("fn main() {}", Label::MONO); });
    });
    if let Some(dragged) = split.ratio { ratio = dragged; }
});
assert_eq!(files.visible, [0, 1]);
```

A split whose set of panes changes (a panel opens or closes) sits inside `ui.id(key, ..)` keyed by what is open, like any
container under an `if`.

## The shape

- Build shared style values as constants using presets and const builders. `Button::DEFAULT` and `Label::BODY` are starting points. A one-off style can be built inline, including options such as `.disabled(!ready)` that depend on the model.
- Use the kit call for each widget. `button(key, text, &style)` supplies text and `button_content` supplies custom children. The C ABI’s `*_plain` entries serve the string-only fast path. Use a registered body and theme variant to change a kit widget's structure.
- Interactive calls take their identity first. Static labels already follow their sibling position. Use `id` to give a section its own key scope, and use `view_of` or virtual collections to retain stable content.

## Keys

A key is a `&'static str` or an item id (`i64`/`u64`). Never the display text: text changes (translation, a
counter, a song title) would reset the widget's hover, press, focus and animation state, and two equal texts
collide. A list row is keyed by its model id, so reordering moves its state with it.

## Windows and the frame loop

`pxui` itself is data in (events, a size, a scale, a time), data out (a draw list and requests). On macOS and Linux the
window, GPU and system integration are `pxui_host` (`Window`, `Graphics`, `Platform`, `Events`, `Accessibility`) over
`pxui_sdl` on macOS and `pxui_wayland` on Linux. A macOS app's whole loop is the runnable `crates/host/pxui_host/examples/window.rs`
(`cargo run -p pxui_host --example window`). Its steps, in order, every frame:

1. `platform.pump(&mut window, &mut events)` appends the window's input; `false` means the window closed.
2. `ui.frame(&FrameIn::new(w, h).scale(window.scale() as f32).time(window.time()).events(encoded.encode(&events)), build)`.
3. `platform.apply(&mut window, &ui)` gives the system what the frame asked for: the cursor, the clipboard and the text input
   area (a focused `text_field` turns the keyboard's text events and the IME on and off by itself; an app never calls
   `Window::set_text_input` for pxui's own fields).
4. `graphics.draw(&mut window, &ui, None)`, then `window.wait(ui.repaint_at())`: sleep until input arrives or pxui wants
   the next frame (an animation, a caret blink). No timer, no polling. Give another thread a `window.waker()` and call `wake()` on it.
   The app asks for a frame after changing its model with `ui.request_frame()`.

`Window::open(title, w, h)` opens a window with a fixed size on macOS and a resizable one on Wayland.
Call `window.set_resizable(true)` for a document window on either host. This also enables zoom and full screen on macOS.
Call `window.set_min_size(w, h)` to keep its layout usable. `window.set_fullscreen(bool)` enters and leaves
full screen. Read the state back with `window.min_size()`, `window.resizable()` and `window.fullscreen()`. Change the
window title with `window.set_title(title)` and read the last title supplied by the app with `window.title()`.
`window.size()` is in logical points and `window.scale()` the pixels per point; pass both every frame and a resize needs no
other code. After the pump, `platform.frame_input(frame)` supplies system preferences to the frame. Use
`platform.appearance()` and `platform.reduced_motion()` for your own colours and motion. Linux appearance can be
unknown until the settings portal answers. On macOS, for the scroller style too, keep a `window.preferences(wake)` monitor. `Chrome`
(`pxui_host::Chrome`) is the unified title bar with the content under the traffic lights; a plain window does not need it.

For a screenshot, open with `Window::open_with` and `hidden` true. `graphics.screenshot(&mut window, &ui)` returns
the drawable width and height and top-down RGBA bytes. For a link, request `pxui::ui::Cursor::Pointer` while it is
hovered and call `platform.open_url` on activation. `ui.request_media_paste()` asks for files or an image on paste.

A second surface is a second `Ui` with its own window. The draw layers stay valid until the next mutable call on the `Ui`.

## Rows, labels and pressables

```rust
use pxui::{theme::ColorToken, ui::{Node, Look, Role, Size, States}, Label, Pressable};

const ROW: Node = Node::row().h(Size::Px(44.0)).role(Role::Button);
const LIST_ROW: States = States::of(Look::NONE); // the app's theme look per state
const TITLE: Label = Label::BODY.size(15.0).bold();
const DIM: Label = Label::BODY.color(ColorToken(3));

struct Song { id: u64, title: String, duration: String }

let songs = [Song { id: 7, title: "Blue in Green".into(), duration: "5:37".into() }];
let mut played = None;
let mut build = |ui: &mut pxui::Ui| {
    for song in &songs {
        let row = ui.pressable(song.id, ROW, &Pressable::DEFAULT.look(&LIST_ROW), |ui, _state| {
            ui.label(&song.title, TITLE.grow());
            ui.label(&song.duration, DIM);
        });
        if row.clicked { played = Some(song.id); }
    }
};
let mut ui = pxui::doc::frames(1, &mut build);
pxui::testing::click(&mut ui, 20.0, 20.0, &mut build);
assert_eq!(played, Some(7));
```

`pressable` looks the row by its state (`Pressable::look`, `selected`, `enabled`, `tab_stop`), gives the
contents that state, and returns a `Response` (`clicked`, `hovered`, `held`, `focused`, `secondary` for a
context menu, `handle`; take a gesture with `ui.gesture(&row.handle, ..)`). The app reads it and
records an intent; it does not mutate the model inside the build. For contents that give under a press, wrap them:
`ui.press_scale(state.pressed, 0.96, |ui| ..)`, in a `pressable` or in a registered button body.

Sheets move by the theme, not by the app: `ThemeHandle::modal_motion(backdrop)` makes every modal and dialog arrive and
leave over a fading backdrop. Stop declaring the modal to close it; the kit plays its way out.

## No formatting and no Vec per frame

A warm frame allocates nothing (the test suite counts). So:

- `ui.label(&text, style)` for text you already own (a cached `String` on the model).
- `ui.label_fmt(format_args!(..), style)` formats into a 128-byte stack buffer for short, changing text.
- `ui.label_digits(format_args!(..), style)` is for clocks and counters: pinned digit glyphs, no shaping.
- Never `format!`, `to_string`, `collect` or `Vec::new` inside a build or a `view_of`/`list` closure. Make the string
  when the data changes, on the model.

```rust
use pxui::Label;
const CLOCK: Label = Label::MONO;
let (m, s, index, total) = (3, 7, 4, 120);
pxui::doc::frames(2, &mut |ui| {
    ui.label_fmt(format_args!("{} of {}", index + 1, total), Label::CAPTION);
    ui.label_digits(format_args!("{m}:{s:02}"), CLOCK);
});
```

## Buttons

`button(key, text, &Button)` for text; `button_content(key, &Button, |ui, state| ..)` when you draw the
contents. `state` is a by-value snapshot (`hovered`, `pressed`, `focused`, `disabled`, `checked`) read before the closure
runs. Give a content button a size and a `name` (its accessible name). `icon_button(key, Icon, name, &IconButton)`
is the glyph or drawn-icon button; `name` is the accessible name. `Ui::disabled(flag, |ui| ..)` disables every
interactive widget inside.

```rust
use pxui::{ui::Node, Button, Icon, IconButton};
const SAVE: Button = Button::sized(90.0, 30.0);
const DELETE: Button = Button::sized(120.0, 30.0).danger();
const KEY: IconButton = IconButton::sized(36.0, 36.0).press_scale(0.96);
let mut play = false;
pxui::doc::frames(2, &mut |ui| {
    ui.button("save", "Save", &SAVE);
    ui.disabled(!play, |ui| { ui.button("clear", "Clear offline cache", &DELETE); });
    if ui.icon_button("play", Icon::Glyph('>'), "Play", &KEY).clicked { play = true; }
    let pill = Button::sized(90.0, 30.0).name("Shuffle");
    ui.button_content("shuffle", &pill, |ui, state| {
        let side = if state.pressed { 14.0 } else { 16.0 };
        ui.node("icon", Node::DEFAULT.w_px(side).h_px(side));
    });
});
```

## Editing text

Use `text_field_styled(key, value, &field, label, placeholder, placeholder_color)` for a borderless line with the
font, tracking, weight and line height of a label. Its parent supplies the insets. The placeholder uses the same
metrics and disappears as soon as the user types or starts composing.

For a Markdown draft use `text_area_prose`. Leave the column's height at Fit with a maximum to grow as words wrap
and scroll after that. Keep the returned text in the model. The editor owns the caret, selection, IME and undo.
On the frame that accepts a mention or a toolbar edit, call `text_area_prose_replace` instead with the same key and
the replacement string. This inserts at the caret or replaces the selection as one undo step. Add the area's origin
to the returned `caret` rectangle to anchor a popup in window points.

Tab traverses by default. Give the node `Flags::KEEP_TAB` to let the app handle Tab. Command-Enter (Ctrl-Enter where the platform is not Apple's) reports
`submitted` without inserting a newline. A popup that takes a key first can check `ui.key_pressed` and set
`ProseArea::menu_input` to suspend editor input for that frame.

## Toggles and segmented controls

For a track with a name and no visible caption use `Slider::DEFAULT.caption(false)`. Add `.step(1.0)` for integer
steps from the minimum. `Slider`, `Scrubber` and `Segmented` take `.tab_stop(false)` for a pointer-only control.

`toggle(key, text, on, &Toggle)` returns a `Response`: the new value is `on != response.changed`; the app owns
the value. `segmented(key, &[Segment], selected, &Segmented)` takes the choice as `Option<usize>` (`None`: none
chosen) and returns a `PickResponse`: `response` (`changed` when the choice moved), `chosen`, and `secondary`, the
option a right/two-finger press began on (a context-menu request, never a choice). The strip is one Tab stop, the
chosen option; Left/Right move the focus and the choice. Segments are `Segment::new(text)` values in a `const` array,
never `&[&str]`.

```rust
use pxui::{Segment, Segmented, Toggle};
const SETTING: Toggle = Toggle::DEFAULT.row_h(52.0);
const LOOKS: Segmented = Segmented::DEFAULT.h_px(28.0).name("Appearance");
const OPTIONS: [Segment; 3] = [Segment::new("System"), Segment::new("Light"), Segment::new("Dark")];
let (mut offline, mut look) = (false, Some(0));
pxui::doc::frames(2, &mut |ui| {
    if ui.toggle("offline", "Offline mode", offline, &SETTING).changed { offline = !offline; }
    let strip = ui.segmented("appearance", &OPTIONS, look, &LOOKS);
    if strip.response.changed { look = strip.chosen; }
});
```

## Menus and dialogs

Call them every frame while open; stop when they report a result. A menu is a `const` `[MenuItem]` plus a `Menu`;
empty text is a separator. `menu.chosen` is the row index; `menu.dismissed` is Escape or a press outside. A dialog
takes `const` `[DialogButton]`, a `Dialog`, and a body closure; `chosen` is the button index.

```rust
use pxui::{ui::{Menu, MenuItem}, Dialog, DialogButton, Label};
const ITEMS: [MenuItem; 3] = [MenuItem::new("Play next"), MenuItem::new("Add to playlist"), MenuItem::new("Delete").danger()];
const MENU: Menu = Menu::DEFAULT.row_h(36.0);
const BUTTONS: [DialogButton; 2] = [DialogButton::new("Cancel").cancel(), DialogButton::new("Delete").primary().danger()];
let (mut chosen, mut confirmed) = (None, None);
pxui::doc::frames(2, &mut |ui| {
    chosen = ui.menu("song-menu", pxui::Point::new(10.0, 10.0), &ITEMS, &MENU).chosen;
    confirmed = ui.dialog("delete", "Delete song", &BUTTONS, &Dialog::DEFAULT, &mut |ui: &mut pxui::Ui| {
        ui.label("This cannot be undone.", Label::BODY);
    }).chosen;
});
assert!(chosen.is_none() && confirmed.is_none());
```

## Overlays

`panel`, `popup`, `modal`, `anchored`, `menu`, `dialog`, `picker` and `toasts` are placed at the window's root and painted
on top wherever in the build they are called. Call one every frame while the app's own state says it is open, **before**
the content it covers (so that the frame it opens on already shields what is under it), and drop that state when the
response says `open == false`. Escape and a press outside close either one by default. A popup closes when the window
loses focus. A modal stays open across a visit to another window. Set `Overlay::dismiss_outside(false)` to keep
the modal open through outside presses too. A sheet scrolls its own overflow (`Overlay::max_h`; a
`Presentation::Full` sheet is a scroll box), so its content needs no `scroll_view`.

```rust
use pxui::{ui::{Overlay, Rect, Toast}, Button, Label};
const DETAILS: Overlay = Overlay::DEFAULT.w_px(260.0).name("Details");
let (mut details, mut saved) = (true, true);
pxui::doc::frames(2, &mut |ui| {
    // overlays first, while their state is set; then the window's content
    if details && !ui.modal("details", &DETAILS, |ui| { ui.label("Three callers", Label::BODY); }).open { details = false; }
    if saved && ui.toasts("notices", &[Toast::new(1, "Saved")], 3.0).chosen.is_some() { saved = false; }
    let more = ui.button("more", "More", &Button::DEFAULT);
    ui.tooltip(&more.handle, "Show the callers");
    if more.clicked { details = true; }
    ui.anchored("hint", Rect::new(20.0, 40.0, 60.0, 20.0), &Overlay::DEFAULT, |ui| { ui.label("Hint", Label::CAPTION); });
});
assert!(details && saved);
```

### Shared elements in a transition

When a title or a cover travels between two pages, leave both layout slots present and suppress their paint while the travelling copy is visible. Draw the decorative copy in a retained view inside an absolutely placed node above the pages in their enclosing stack. Set the travelling view's offset, X/Y scale and opacity as its path changes. Draw the copy on a canvas with the same text style or image descriptor so it adds no second accessibility node. The active page still owns the original accessible name and its controls.

## Lists, views and layout

Keep a `TextWorker` alive and attach it with `ui.set_text_worker(Some(&worker))` between frames. Virtual lists
then prepare unseen rows ahead of the viewport, including the spans of a `text_line_box`. For a scroll view, ask for
upcoming plain text with `prewarm_text` using the same label and inner width as the eventual line box.

Use `SectionList::content_w_px(width)` when long rows should scroll sideways while the list virtualizes vertically.
A selection list takes `.tab_stop(false)` to leave Tab to the app and `.look(&ROWS)` to style the rows. A row can
choose its own states with `cell.look(ui, &states)` and use `cell.hovered` to reveal a control.

`ui.list(key, count, row_h, &|i| id, |ui, i| ..)` virtualizes: only the rows in view are built, so a
100,000-song library costs what a screen costs. The `id` closure gives each row its model id (the key; unique among
rows). `view_of(key, &inputs, |ui| ..)` rebuilds its subtree only when `inputs` (anything `Hash`) changes: list in
| Keep outgoing paint without input or accessibility | `ui.paint_only_view(&previous_handle)` keeps a still-cached view without calling its builder. A current handle makes a decorative view inert. |
| Replace the scrim or edge ground of one modal | `ui.modal_surfaces(scrim, ground)` immediately before the modal. Pass a transparent colour to omit paint or None to keep the default. |
| Gliding edge-back release | `ui.edge_back_travel(&region)` after `gesture` with `gliding_back()` gives inward points and release speed. `released` and `release_commits` describe lift for both axes. `committed` and `returned` describe completion. |
| Open a menu or modal from its key | `ui.popup_plate(&PopupPlate::menu(key_rect))` before the surface. The paper and the staggered ink use separate poses. |
| Open a bottom sheet | Declare `ui.popup_plate(&PopupPlate::bottom_sheet())` before a modal with `Presentation::Bottom`. Its paper and content slide together at full opacity, and its scrim follows the sheet. |
| Step within an open menu | `ui.popup_plate_step(&plate, step, pressed_row_y)` before the same `ui.menu` key. The paper resizes and the new rows take focus immediately. |
| Inset a centered modal’s paper during arrival | `ui.popup_plate_with_paper_inset(&plate, points)` before the modal. The form, scrim and resting paper keep their usual bounds. |
| Show a dialog or card scrim immediately | Pass `plate.instant_scrim()` to `ui.popup_plate`. The scrim uses its usual fade on close. |
| Direct vertical presentation or dismissal | `ui.vertical_travel(&region, signed_distance, threshold, exclude)` gives point travel, release speed and a catchable settle. |
`inputs` everything the closure reads, or it goes stale. `row`, `column` and `stack` take a `Node` and the children
closure and no key: each is the n-th container of its scope. Put a container under `if`, `match` or a loop, or one that
animates, inside `ui.id(key, |ui| ..)` so its identity survives siblings coming and going.

```rust
use pxui::{ui::{Node, Size}, Label};
const BAR: Node = Node::row().h(Size::Px(44.0));
let titles = ["Blue in Green", "So What", "Flamenco Sketches"];
pxui::doc::frames(2, &mut |ui| {
    ui.column(Node::column(), |ui| {
        ui.view_of("header", &titles.len(), |ui| {
            ui.row(BAR, |ui| { ui.label_fmt(format_args!("{} songs", titles.len()), Label::TITLE); });
        });
        ui.list("songs", titles.len(), 44.0, &|i| i as i64, |ui, i| { ui.label(titles[i], Label::BODY); });
    });
});
```

Choosing a list: `list` for plain rows; `selection_list` when PXUI keeps the selection (`ListState`); `section_list`
for a lead-in, a sticky heading or measured rows. A navigation list whose current row lives in your model (a sidebar,
a file browser over rows you flatten yourself) is a `selection_list` with `SelectMode::None` and `open_on_click(true)`:
a click or Return activates a row and nothing is selected. Lists scroll vertically only; content wider than its view
goes in a `scroll_view`, which scrolls both ways (`scroll`, `scroll_x`, `set_scroll_offset`, `set_scroll_offset_x`).

```rust
use pxui::{ui::SectionPart, ListState, SelectMode, SelectionList};
const NAV: SelectionList = SelectionList::DEFAULT.mode(SelectMode::None).open_on_click(true).bare().row_h(22.0);
let (names, mut state, mut current) = (["src", "lib.rs", "main.rs"], ListState::new(), 1);
pxui::doc::frames(2, &mut |ui| {
    let files = ui.selection_list("files", names.len(), &|i| i as i64, &mut state, &NAV, &mut |ui, part, _cell| {
        if let SectionPart::Row(row) = part { ui.item_text(names[row]); }
    });
    if let Some(row) = files.activated { current = row; }
});
assert_eq!(current, 1);
```

## Custom drawing

A canvas is right for what no widget is: a map, a graph, a chart, a waveform, a timeline's clips. It is wrong for anything
that is a control, a list, text entry or a scrolling region: those are in the index, and a canvas that imitates one has no
keyboard, focus, IME, accessibility or system scrolling feel until the app rebuilds each of them.

- The node gets its size from layout like any other; `ui.canvas(&node, |paint, rect| ..)` draws in window points inside
  `rect`, the node's final rectangle. The closure is kept until the node repaints, so it is `'static`, owns what it draws
  (copies, or an `Rc` of the model) and never calls the `Ui`. Clip it with `Flags::CLIP` on the box around it.
- Draw a two-colour strip with `paint.fill(rect, Fill::linear(start, end, angle))`. As on `Look`, 90 degrees runs left to
  right and 180 top to bottom. Both colours can name theme tokens, even in a retained canvas.
- To grow a wire, pass the start and end parameters (0 to 1) to `curve_trim` or `cubic_trim` before the stroke.
  `dashed_curve` and `dashed_cubic` use the same four points on and three off as `dashed`.
- A span's colour includes its opacity for that draw. Pass an unbounded width (0) to `text_spans` for a single
  left-to-right line with no tracking to reuse its shaping at different fractional sizes. Use `ui.now()` for the
  frame time when animating a camera or a fade.
- Input is the node's `ui.signal(&node)`: `hovered`, `pressed`, `clicked`, `double_clicked`, `dragging` with `drag`,
  `pointer`, `press_point`, `button`, `scroll`, `pinch`. The node needs `Flags::CLICKABLE` to be hovered, pressed and
  dragged. Never keep your own hover or hit rectangles for the node itself; hit-test only *inside* the drawing (which
  symbol of the map is at `signal.pointer`).
- A canvas with its own camera adds `Flags::GESTURES`: the wheel, a trackpad's two-finger travel and its pinch over the node
  then come to it (and not to a scroll box around it). `ui.travel(&node)` is how far to move the content this frame, in
  points, the system's momentum after a lift included; `signal.pinch` is the zoom factor, about `signal.pointer`. A mouse
  wheel has `travel.precise == false` (a map usually zooms by `signal.scroll.1` steps then). No raw events, no scroll flags.
- Name it: `ui.set_role(&node, Role::Panel, A11yStates::NONE)` and `ui.a11y_name(&node, "Dependency map")`. A part of the
  drawing a person presses on its own (a node of a graph) is better a `pressable` child placed with `Node::at` than a
  rectangle the canvas remembers: it is then focusable and named.
- Controls float over a canvas as ordinary nodes in the same `stack` (a legend, a zoom slider, a caption). Only a node with an
  input flag (`CLICKABLE`, `FOCUSABLE`, a scroll flag, `GESTURES`, `BLOCKING`) is hit-tested: rows, columns and labels laid
  over the canvas let every press, wheel and pinch through to it, the controls among them take their own, and
  `Flags::BLOCKING` makes a plain box opaque to the pointer.
- A drawing that is merely taller or wider than its pane (a long chart) is a canvas node at its full size inside a
  `scroll_view`: pxui scrolls it. Only a drawing with its own camera (pan and zoom about a point) keeps a transform, and it
  feeds that transform from the signal.

```rust
use pxui::{geom::{Rect, Rgba}, ui::{Flags, Node, Size}, A11yStates, Fill, Role};
const FRAME: Node = Node::stack().w(Size::Grow).h(Size::Grow).flags(Flags::CLIP);
const MAP: Node = Node::DEFAULT.w(Size::Grow).h(Size::Grow).flags(Flags::CLICKABLE.or(Flags::GESTURES));
let (mut pan, mut zoom, mut picked) = ((0.0f32, 0.0f32), 1.0f64, None);
let mut build = |ui: &mut pxui::Ui| {
    ui.stack(FRAME, |ui| {
        let map = ui.node("map", MAP);
        ui.set_role(&map, Role::Panel, A11yStates::NONE);
        ui.a11y_name(&map, "Dependency map");
        let signal = ui.signal(&map);
        let travel = ui.travel(&map);
        if signal.dragging { pan = (pan.0 + signal.drag.0, pan.1 + signal.drag.1); }
        if travel.precise { pan = (pan.0 + travel.delta.0, pan.1 + travel.delta.1); } // two fingers pan
        zoom *= signal.pinch * f64::from(1.0 + 0.1 * signal.scroll.1 * f32::from(!travel.precise)); // a pinch or a mouse wheel zooms
        if signal.clicked { picked = Some(signal.release_point); }
        let camera = pan;
        ui.canvas(&map, move |paint, rect| {
            paint.fill(Rect::new(rect.x + camera.0, rect.y + camera.1, 24.0, 24.0), Fill::new(Rgba::rgb(40, 120, 220)));
        });
    });
};
let mut ui = pxui::doc::frames(1, &mut build);
pxui::testing::click(&mut ui, 30.0, 30.0, &mut build);
// two fingers travel 6 points right and 4 down over the map (phase 1: moved), then a pinch
use pxui::Event;
let (mut fingers, mut pinch) = (Event::pointer(Event::TRACKPAD_SCROLLED, 1, -6.0, 4.0), Event::new(Event::PINCHED));
(fingers.value, pinch.value) = (0.1, 1.25); // the event's time; the pinch's factor
pxui::testing::frame(&mut ui, &[fingers, pinch], &mut build);
assert_eq!((picked, pan, zoom), (Some((30.0, 30.0)), (6.0, 4.0), 1.25));
```

## Input conventions

- Widgets take their own input. The app reads a `Response` (or `ui.signal(&response.handle)` for the rest) and records an
  intent. Raw events are for the host loop, not for a screen.
- **When a signal is valid.** During a build, `ui.signal(&node)` is this frame's events hit-tested against the layout of
  the frame before: a node declared for the first time has a quiet signal. `ui.rect(&node)` during a build is last frame's
  rectangle (zero for a new node); after `frame` returns it is this frame's. A canvas closure's `rect` is always final.
- **A trackpad gesture arrives twice**: as wheel steps (`Event::Scrolled`, what a mouse wheel sends) and as precise
  travel in points with phases (`Event::TrackpadScrolled`: touched, moved, lifted, then the system's momentum). They are
  the same motion; a frame that has the precise form uses it and ignores the wheel copy, as pxui's scroll boxes do.
  `Signal::scroll` is the wheel steps only; `ui.travel(&node)` has already made the choice and gives points.
- **Signs.** A scroll event's delta and `Signal::scroll` are `(x, y)` with x positive to the right and y positive away from
  the user: the content moves by `(-x, y)` (it follows the fingers), so a scroll offset changes by `(x, -y)`.
  `Travel::delta` is already the content's motion: right and down positive.
- `Signal::pinch` is the product of the frame's pinch factors (1 when none); zoom about `Signal::pointer`, which is where
  the system anchors a trackpad pinch.
- **Which nodes get the wheel, the trackpad and the pinch.** The topmost node under the pointer that is a scroll box
  (`Flags::SCROLL`, `SCROLL_X`: every `scroll_view`, list, tree, table and text area) or is flagged `Flags::GESTURES` (a
  canvas with its own camera). Wheel and trackpad motion prefer a box that scrolls along the dominant axis.
  A gesture node takes either axis. A resting touch chooses again on first motion, then stays with that node until lift.
- **Gestures the frame has no event for** (smart zoom's two-finger double tap, rotation, swipe, force click) come from
  `Window::gestures` with a window point each; `ui.root_at(point, &[Key::Resolved(node.box_key)])` between frames says
  whether that point is over your node, by pxui's own hit testing.
- **A text field under a finger (iOS).** A tap places the caret. A long press, a double tap (it selects the word), a tap at the
  caret of the focused field or on its selection, and a drag that selects bring up the system's edit menu when the finger lifts:
  Cut, Copy, Paste, Select and Select All, as the field and the pasteboard allow. A secure field never offers Cut, Copy or
  Select. It works in every single-line field on `pxui_host`; the app does nothing for it. Text areas have no such menu yet.
- **Shortcuts.** Read `ui.key_pressed(KeyCode, Mods)` after building the widgets: a focused list, button or menu has then
  taken the keys it handles. A focused text editor does not hide keys, so gate every shortcut without Command or Control on
  `!ui.text_input_focused()`.
- **Tab stops.** A `pressable` and every kit control is a Tab stop (a segmented strip, tab bar or radio group is one stop: its
  chosen option; a slider and a scrubber: the track); `Pressable::tab_stop(false)` takes a pressable out of the order (a
  breadcrumb, a drop target). Tab and Shift-Tab move the focus before the app sees the key, unless a text area holds it:
  an app does not use a bare Tab as a shortcut of its own.
- A `text_area` reports `submitted` on Command-Return (Return breaks the line); `TextArea::select(start, end)` gives a new
  area the keyboard.
- A right click, Control-click or two-finger click is `Response::secondary` on a widget and `ui.context_at(&node)` on a
  node; open a `menu` there. A double click is `Signal::double_clicked`. The pointer's shape is `ui.request_cursor`.

```rust
use pxui::{KeyCode, Mods};
let mut searches = 0;
let mut build = |ui: &mut pxui::Ui| {
    ui.button("run", "Run", &pxui::Button::DEFAULT);
    // after the widgets: a plain letter is a shortcut only while nobody is typing
    if !ui.text_input_focused() && ui.key_pressed(KeyCode::Char('/'), Mods::NONE) { searches += 1; }
};
let mut ui = pxui::doc::frames(1, &mut build);
pxui::testing::key(&mut ui, KeyCode::Char('/'), &mut build);
assert_eq!(searches, 1);
```

## Styling to a design

- Text fields and text areas offer Cut, Copy, Paste and Select All on that same gesture. Secure fields
  disable Cut and Copy. To supply a custom menu for an editor, handle the gesture with
  `ui.context_at` on the editor or its parent before the frame ends.
- **A node's default size is `Grow` wide and `Fit` tall.** `Node::row()` and `Node::column()` therefore stretch across
  their parent; a word-sized item in a bar is `.w(Size::Fit)`, a pane that fills is `.h(Size::Grow)`.
- **Fonts.** Hand the design's font files to `UiDesc::fonts(&[FontData(bytes), ..])`; the first is the kit's face.
  `Label::font(n)` selects the family of the n-th file (0 the first) and `Label::weight(w)` the face of that family whose
  weight is nearest among the registered files: register a family's Regular, Medium, SemiBold and Bold files and choose
  between them with `weight` alone.
- **Text already has the weight of macOS**, its font smoothing, on every platform. There is nothing to switch on or off, and no
  heavier face to choose to make up for thin text.
- **Colours are tokens, never literals in a style.** The kit's own colours are `Tokens` (`panel`, `foreground`, `accent`,
  ...) given to `ThemeHandle::from_tokens`; the app's palette is numbered `ColorToken`s filled with
  `ThemeHandle::set_color`. A label takes `Label::color(token)`, a look `Rgba::token(token)`, a canvas resolves one with
  `paint.color(token)`. Light and dark are two themes; `ui.set_theme(&theme)` between frames swaps every colour at once.
- **Looks.** A `Look` is fill, border, radius, shadow and text colour; a `States` is a look per state (idle, hover, pressed,
  focus, disabled, checked). `Pressable::look(&STATES)` and every kit style's `look` take one, so hover and press
  feedback is a table, not code. A whole kit widget is restyled once in the theme, restructured with a body (next section).
- **Placing things** is `Node`'s const builders (`pxui_types/src/node.rs`): `w`/`h` with `Size::{Px, Fit, Grow, Pct}`, `min_w`,
  `max_w`, `pad`, `margin`, `gap`, `align`, `justify`, `wrap`, `grow`, and `at(x, y)` with `z` for a node placed over its
  siblings in a `stack`.
- Style values are `const`: one named constant per role of the design (`TITLE`, `DIM`, `CHIP`), built with the const
  builders, shared by every call site.

```rust
use pxui::{theme::ColorToken, ui::{Look, Node, Size, States}, FontData, Label, Pressable, Rgba, ThemeHandle, Ui, UiDesc};
const INK: ColorToken = ColorToken(0);
const ACCENT: ColorToken = ColorToken(1);
const TITLE: Label = Label::BODY.font(0).size(15.0).weight(600).color(INK);
const CHIP_NODE: Node = Node::row().w(Size::Fit).h(Size::Px(24.0));
const CHIP_IDLE: Look = Look::NONE.radius(6.0);
const CHIP: States = States::of(CHIP_IDLE).hover(CHIP_IDLE.fill(Rgba::token(ACCENT)));
let fonts = [FontData(pxui::pragmasevka())]; // the design's files, regular first
let mut ui = Ui::new(&UiDesc::DEFAULT.fonts(&fonts)).expect("library");
let mut light = ThemeHandle::default();
light.set_color(INK, Rgba::rgb(24, 24, 27));
light.set_color(ACCENT, Rgba::rgb(255, 128, 0));
ui.set_theme(&light).expect("theme");
ui.frame(&pxui::FrameIn::new(320.0, 200.0), &mut |ui| {
    ui.pressable("branch", CHIP_NODE, &Pressable::DEFAULT.look(&CHIP).tab_stop(false), |ui, _state| { ui.label("main", TITLE); });
    assert_eq!(ui.color(ACCENT), Rgba::rgb(255, 128, 0));
}).expect("frame");
```

## Do not

- No hand-made scrollers, scroll offsets or wheel handling for a region that scrolls: `scroll_view`, a list, a tree.
- No hand-made dividers or drag-to-resize: `split`; column widths are `table`.
- No hand-made text entry (a caret, key-to-character tables, selection): `text_field`, `text_area`, `search_field`.
- No hit rectangles or hover tracking for controls: `pressable` and its `Response`; a canvas hit-tests only its drawing.
- No hand-cut text: `Label::ellipsis()`, `ellipsis_middle()` and `Flags::FIT_TEXT` cut to the room there is.
- No raw event reading in a screen, no `Window::set_text_input` for pxui's own fields, no timers to repaint.
- No copy of a widget drawn on a canvas because its look was wrong: a look is the theme's, a structure is a body.
- When pxui lacks what the app needs, add it to pxui (with its doc comment and test) and use it from the app.

## Widget bodies: structure belongs to the app, looks to the theme

Every widget kind with a body (label, button, icon button, toggle, segment, dialog, menu row, ...) is built through
its body. The app registers one with `ui.register_<kind>_body(name, fn)` (a plain `fn(&mut Ui, &Config)`, before
the first frame) and a theme file selects it with `button.body = name`. The body decides structure (parts, nesting,
sizes); the theme decides colours, fonts and state transitions. A call's style value reaches the body in its
config, and `.variant(n)` on a style picks between structures of one body per call. Do not draw a widget by hand to
get a different structure; register a body. A theme built in code selects a body with one line of theme text:
`theme.apply("segmented.body = words")`.

```rust
use pxui::{bodies::ButtonConfig, Button, Size, Ui, UiDesc};
fn pill(ui: &mut Ui, c: &ButtonConfig) {
    let mut row = ui.node_layout(&c.row);
    (row.w, row.h) = (Size::Px(120.0), Size::Px(40.0));
    ui.set_node_layout(&c.row, &row);
}
let mut ui = Ui::new(&UiDesc::DEFAULT).expect("library");
ui.register_button_body("pill", pill).expect("registered");
const WIDE: Button = Button::DEFAULT.variant(1);
let _ = WIDE;
```

A body, a cell and an accessory run in the frame, so they keep its rules: no `String`, no new `Vec`, `label_fmt` for text that
changes, nothing built for rows out of view. A customized widget costs what the stock one costs: a warm frame allocates
nothing. If a body cannot reach a state or a slot it needs, extend PXUI; do not replace the widget with a `pressable`.

## Checklist

1. Style values are `const`; builders only.
2. Keys are static strings or ids, never display text.
3. Intents leave the build as values (`Response`, `chosen`, `changed`); the controller applies them.
4. Nothing allocates in a build: no `format!`, no `Vec`, no `String` building; cache text on the model.
5. Long collections go through `list`; unchanged panels through `view_of`.
6. Structure changes are widget bodies, look changes are theme tokens.
7. Add a test that runs two warm frames under the counting allocator when you add a screen.
8. Every panel is widgets from the index; a canvas appears only where "Custom drawing" allows it.
