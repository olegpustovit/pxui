//! Widget bodies: a theme's `body.KIND` names, by id, the function that builds a widget kind's nodes; behaviour (box, signal, value,
//! keys, focus, accessibility) stays in the widget's method, and what it needs of the structure it reads from the body's parts
//! (`Ui::part`). Each kind is one line of `pxui_types::body_kinds!`; the registry and the `register_*_body` functions below are
//! generated from it, with the kind's config and body type defined here and its default body next to the widget.
//! A config holds only what behaviour already computed (no measuring, formatting or allocation to fill it); the widget's text comes
//! beside it as `&str`. A body never changes the value, the role or the focus.
use crate::ui_core::*;
use crate::opts::ValueFieldOpts;
use crate::ui_kit::part_key;
use pxui_types::ui::DialogButton;
use std::collections::HashMap;

/// What a toggle body is given. It runs with the widget's row entered (`row`, whose `box_key` owns the parts) and builds the row's
/// look, label and switch. Behaviour reads one part: `Part::HIT`, the area that takes presses (the whole row when the body builds none).
///
/// What the caller's `Toggle` asked for, which the body honours or not: `row_h` the row's height (0 the kit's) and `switch_w` and `switch_h`
/// the switch's size (0 the kit's 28 x 14), `inset` the distance of the label and the switch from the row's sides (0 the kit's), `press_row` that a press on the whole row
/// toggles it (behaviour then ignores `Part::HIT`), `detail` a secondary line under the label (empty: none) and `label` the title's text style
/// (`None`: the theme's toggle font; unset fields are the toggle's look); the looks of the switch and of its knob (`pick(State { checked: on })`) come beside the config when the caller
/// gave its own (`None`: the theme's `switch` and `knob`). `state.disabled`: the toggle takes no input. `on` is the value after this frame's
/// flip, `stored` the value the caller passed and `clicked` whether it flipped this frame.
pub struct ToggleConfig {
    pub state: State,
    pub on: bool,
    pub row: Handle,
    pub row_h: f32,
    pub switch_w: f32,
    pub switch_h: f32,
    pub inset: f32,
    pub press_row: bool,
    pub detail: &'static str,
    pub label: Option<pxui_types::text::LabelFields>,
    pub stored: bool,
    pub clicked: bool,
}

pub type ToggleBody = fn(&mut Ui, &ToggleConfig, Option<&States>, Option<&States>, &str);

/// What a slider body is given (and the label beside it, as a `&str`; the label itself is built by behaviour). It runs with `track` entered: the node that takes the pointer and keys (a 20-point stack the
/// full width of the row), and builds the rail, the filled part and the thumb inside it. Behaviour reads two parts to turn the
/// pointer into a value: the rail built as `Part::RAIL` (the pointer maps across its width) and the thumb built as `Part::THUMB`
/// (half its width is kept at each end). A body without them gets the whole `track` and no thumb. `fraction` is the value's
/// place, 0 to 1; the body's own thumb carries it.
pub struct SliderConfig {
    pub state: State,
    pub fraction: f32,
    pub track: Handle,
}

pub type SliderBody = fn(&mut Ui, &SliderConfig, &str);

/// What a progress body is given (and the label beside it, as a `&str`). It runs with the row entered (its `box_key` owns the parts) and builds the label, the track and the
/// bar. Behaviour reads and sets the node built as `Part::TRACK` (the accessible name, number and busy state, the sweep's extent)
/// and `busy_step` moves the node built as `Part::BAR` along it; a determinate bar is the body's own business.
pub struct ProgressConfig {
    pub value: Option<f32>,
    pub row: Handle,
}

pub type ProgressBody = fn(&mut Ui, &ProgressConfig, &str);

/// What a button body is given (the caller's `States`, then the button's text, beside it: `states.pick(state)` is the look the
/// caller asked for). The button is a `row` (its key, hit area, focus and accessible name, the node a press lands on) inside a `line`
/// that places it in its row; both come with their behaviour only, and the body sets their layout and look (`Ui::node_mut`) and
/// builds what is inside `row`, which it runs with entered. `bare`, `icon` and `at_end` are the variant the caller asked for.
/// Behaviour reads no part. `parts` beside the text are the caller's leading icon glyph, detail and accessory (`Button::icon`, `detail`,
/// `accessory`; empty: none).
pub struct ButtonConfig {
    pub state: State,
    pub bare: bool,
    pub icon: bool,
    pub at_end: bool,
    /// What the caller's `Button` asked for, which the body honours or not: the box's width and height (`Fit` is the kit's own), its
    /// placement in the line (`Start`, `Center`; `End` also sets `at_end`) and extra padding inside it.
    pub w: Size,
    pub h: Size,
    pub justify: Justify,
    pub pad: Edges,
    /// The caller asked for `Button::centered`: the box exactly `w` by `h` with nothing around it in its line, its text centred.
    pub centered: bool,
    /// The caller asked for `Button::danger` (a destructive action): the built-in body inks the text in the theme's error colour.
    pub danger: bool,
    pub line: Handle,
    pub row: Handle,
    /// The caller's `Button::label`: the text drawn through the label line box in this style (`None`: the kit's text).
    pub label: Option<pxui_types::text::LabelFields>,
    /// The caller's `Button::axis`, `Button::gap` and `Button::content_align`: how `row` lays out its contents (`None`: the kit's), the
    /// contents placed across the box by `content_align` and centred down it.
    pub axis: Option<Axis>,
    pub gap: f32,
    pub content_align: Option<crate::layout::Along>,
    /// The app's drawing of the caller's `Button::icon`, which wins over the glyph in `parts[0]` (`Ui::icon_draw_in` paints it).
    pub lead_draw: Option<(crate::ui_widgets::IconDraw, [usize; 4])>,
    /// The caller's `Button::icon_size`: the leading icon's square in points (0: the control-high one).
    pub icon_size: f32,
    /// The caller's `Button::detail_label` and `Button::accessory_label` (`None`: the theme's label style).
    pub detail_label: Option<pxui_types::text::LabelFields>,
    pub accessory_label: Option<pxui_types::text::LabelFields>,
}

pub type ButtonBody = fn(&mut Ui, &ButtonConfig, &States, &str, [&str; 3]);

/// What an icon button body is given (the look per state, then its label and its icon, beside it). It runs with the button's `node`
/// entered, which carries the key, the hit area and the accessible name; the body sets its size and look (`states.pick(state)`: the
/// caller's looks or the theme's `icon_button`) and draws the icon.
pub struct IconButtonConfig {
    pub state: State,
    pub node: Handle,
    /// What the caller's `IconButton` asked for, which the body honours or not: width and height (`Fit` is the kit's square) and the
    /// scale its contents spring to while pressed (1.0 for none).
    pub w: Size,
    pub h: Size,
    pub press_scale: f32,
    /// The look's text colour for `state`, and the app's drawing when the icon is not a glyph (the `icon` argument is then empty): the
    /// body paints it in the 20-point square (`control_h`) at the centre of its plate with `Ui::icon_draw`.
    pub ink: crate::geom::Rgba,
    pub draw: Option<(crate::ui_widgets::IconDraw, [usize; 4])>,
    /// The curves the press scale runs in on press and back out on release; `None` is the kit's (springs of 60 and 20).
    pub press: Option<&'static [pxui_types::Curve; 2]>,
}

pub type IconButtonBody = fn(&mut Ui, &IconButtonConfig, &States, &str, &str);

/// What a checkbox or radio body is given (the option's text beside it). It runs with the `row` entered, which takes the presses
/// and carries the role, the checked state and the accessible name; the body sets the row's look and builds the box or ring and
/// the label. `state` is hovered, pressed and disabled; `on` is the value. Behaviour reads no part. `size` is the box's side in
/// points and `states` its look per state, the caller's (`Checkbox::size`, `Checkbox::look`) or the theme's; `passive` is a checkbox that
/// takes no input (`Checkbox::passive`): the row is a plain node, and with empty text the body builds no label. Valid for the call.
pub struct CheckConfig {
    pub state: State,
    pub on: bool,
    pub row: Handle,
    pub size: f32,
    pub states: pxui_types::theme::States,
    pub passive: bool,
}

pub type CheckBody = fn(&mut Ui, &CheckConfig, &str);

/// What a section index body is given (the letters beside it): the strip of letters of `Ui::section_index`. It runs with the strip's `node` entered, which takes
/// the press and drag, carries the role, the value and the accessible name, and is a narrow column that grows to its parent's height; the
/// body builds one child per letter (the letters are the second argument), each sharing the height. `state` is hovered, pressed, focused and
/// disabled; `active` is the letter the pointer holds, or the last one chosen. Behaviour reads no part.
pub struct SectionIndexConfig {
    pub state: State,
    pub node: Handle,
    pub active: Option<usize>,
}

pub type SectionIndexBody = fn(&mut Ui, &SectionIndexConfig, &[&str]);

/// What a spinner body is given (its label beside it). It runs with the spinner's `node` entered, which carries the role, the busy
/// state and the accessible name; the body sizes it and builds the dots. `busy_step` turns the nodes built as `Part::dot(i)`, i from
/// 0, until the first missing one: a body with none does not animate.
pub struct SpinnerConfig {
    pub node: Handle,
}

pub type SpinnerBody = fn(&mut Ui, &SpinnerConfig, &str);

/// What a badge body is given (its label, then its text, beside it). It runs with the badge's `node` entered, which carries the
/// role, the accessible name and value and the key `patch_text` finds; the body sizes and looks it and puts the text on it (a count
/// patched later lands there).
pub struct BadgeConfig {
    pub node: Handle,
}

pub type BadgeBody = fn(&mut Ui, &BadgeConfig, &str, &str);

/// What a label body is given (its text beside it). It runs with the label's `node` entered; `first` is whether it is the first
/// thing of its parent (the default body gives it 4 points above when the style leaves the inset to the theme). `style` is the
/// label's style as the caller gave it: a `None` field is the theme's label style (`ui_kit::resolve_label`). `digits` asks for a
/// number drawn one cached character at a time.
pub struct LabelConfig {
    pub node: Handle,
    pub first: bool,
    pub style: pxui_types::text::LabelFields,
    pub digits: bool,
}

pub type LabelBody = fn(&mut Ui, &LabelConfig, &str);

/// What a footer body is given (the key at its end, then the key and what-it-does pairs, beside it). It runs with the footer's `row`
/// entered, which carries the status-bar role, and builds everything: the rule, the hints, the key at the end.
pub struct FooterConfig {
    pub row: Handle,
}

pub type FooterBody = fn(&mut Ui, &FooterConfig, Option<&str>, &[(&str, &str)]);

/// What a grip body is given. It runs with the grip's `grip` box entered: the line between panes, which carries the role and takes
/// the cursor and the drag; its place is the caller's (`floating`: at a rectangle the caller gave, else a 1-point flow child that
/// fills the row or column across, `vertical` for a line between side-by-side panes). The body sets its look, may set its
/// thickness, and sets its press band with `Ui::hit_outset` on `grip` (the box itself when it sets none). Behaviour reads no part.
pub struct GripConfig {
    pub state: State,
    pub vertical: bool,
    pub floating: bool,
    pub grip: Handle,
}

pub type GripBody = fn(&mut Ui, &GripConfig);

/// What a panel, window, popup or modal body is given (its label, then the caller's content, beside it). The sheet is `node`, entered:
/// it already carries the kit's look, scroll, clip, size, role and name, which the body may restyle (`Ui::node_mut`, `set_look`) or
/// surround with chrome of its own; it calls `content` once where the content goes. Popup placement, stacking, dismissal and the
/// scroll offset stay with behaviour, which reads the sheet's own box. `window` is the `window` kind (a panel opened with
/// `PanelOpts::window`), the `modal` kind is the sheet a modal or dialog opens, the `popup` kind any other popup.
pub struct PanelConfig {
    pub node: Handle,
    /// How the sheet is presented (`Overlay::present`; centred for every sheet but a modal's): a body may dress a bottom or full-screen
    /// sheet differently. The sheet's place and drag-to-dismiss stay with behaviour.
    pub present: pxui_types::ui::Presentation,
}

pub type PanelBody = fn(&mut Ui, &PanelConfig, &str, &mut dyn FnMut(&mut Ui));

/// What a dialog body is given (its title, its buttons (label, default, cancel, danger, enabled, detail), then the caller's content, beside it). It runs inside the modal's sheet
/// (entered) and builds the title bar, calls `content` once, then builds the buttons; the sheet itself is the `modal` body's.
/// Behaviour reads three kinds of part: the title bar built as `Part::TITLE` (it gets the heading role and the title as name; none, no
/// heading), and button `i` built as `Part::button(i)`, a clickable node (it gets the button role, its label as name and a press on it
/// is the dialog's answer; a disabled button's press is ignored). Escape, a press outside and Enter are behaviour's.
pub type DialogBody = fn(&mut Ui, &str, &[DialogButton], &mut dyn FnMut(&mut Ui));

/// What an inspector section body is given (its label, then the caller's content, beside it). It runs in the section's parent, not
/// entered: `title` is the header box (a full-width row that takes the click, carries the heading role, the expandable and
/// expanded states and the name, and has the height and the gap above it already), `open` its state. The body styles the header
/// (look, inset, text, the disclosure mark; `gap` is the space above that the section's place asks for) and calls `content` once
/// after it when `open`. Behaviour reads no part: a press anywhere on `title` toggles it.
pub struct SectionConfig {
    pub title: Handle,
    pub open: bool,
    pub gap: f32,
}

pub type SectionBody = fn(&mut Ui, &SectionConfig, &str, &mut dyn FnMut(&mut Ui));

/// What an inspector row body is given (its label beside it). It runs with the row entered: a clickable row of the kit's height whose
/// label starts at `label_x` (its inset), carrying the label role and name. The body gives it the look for `state`, puts the label
/// on it fitted into `label_w` points and draws the pin dot when `pin` (`Some(on)`) is given. The control the caller puts
/// in the row is the caller's, at the places the call returns. Behaviour reads no part.
pub struct InspectorRowConfig {
    pub row: Handle,
    pub state: State,
    pub label_w: f32,
    pub pin: Option<bool>,
}

pub type InspectorRowBody = fn(&mut Ui, &InspectorRowConfig, &str);

/// What a split body is given (the two panes' content, beside it). It runs with the `split` box entered and builds, in order, the first
/// pane, the grip and the second pane; each pane is a growing node with `grow` and the minimum along `axis` (`min_a`, `min_b`) that
/// calls its content once. The grip is built with `Ui::grip(format_args!("grip"), axis, None)` (its own body is the `grip` kind's):
/// behaviour reads its signal for the drag and the returned ratio; a body that builds none cannot be resized.
pub struct SplitConfig {
    pub split: Handle,
    pub axis: Axis,
    pub ratio: f32,
    pub min_a: f32,
    pub min_b: f32,
}

pub type SplitBody = fn(&mut Ui, &SplitConfig, &mut dyn FnMut(&mut Ui), &mut dyn FnMut(&mut Ui));

/// What a scroll view body is given (the caller's content beside it). The view is `node`, entered: it carries the scroll flags,
/// the offset, the role and the name, and the kit's look, padding and scrollbar (`Node::bar`: thumb colour, radius, width, gap),
/// which the body may restyle; it calls `content` once. Scrolling, the thumb's drag and the offset are the engine's. Behaviour reads no part.
pub struct ScrollConfig {
    pub node: Handle,
}

pub type ScrollBody = fn(&mut Ui, &ScrollConfig, &mut dyn FnMut(&mut Ui));

/// What a toast body is given (its text beside it). It runs with the toast's `node` entered (keyed by its text, clickable, the
/// status role and the clock behaviour keeps); the body sizes and looks it for `state` (hovered) and puts the text on it. The stack's
/// place, order and gap are behaviour's; a click, or the toast's time, is what dismisses it.
pub struct ToastConfig {
    pub state: State,
    pub node: Handle,
}

pub type ToastBody = fn(&mut Ui, &ToastConfig, &str);

/// What a tooltip body is given (the text's wrapped lines beside it, which behaviour already cut to `width`). It runs with the
/// `tip` sheet entered: a root node `width` x `height` (the room the lines take, whatever the body draws) at the place behaviour chose,
/// with the tooltip role, the full text as name and the overlay order. The body gives it its look and builds the lines.
pub struct TipConfig {
    pub tip: Handle,
    pub width: f32,
    pub height: f32,
}

pub type TipBody = fn(&mut Ui, &TipConfig, &str, &[core::ops::Range<usize>]);

/// What a tab body is given (the tab's text and its detail, a count or badge or empty, beside it). It runs with the tab's `node` entered (the built-in body is called without it):
/// a growing-height row item, keyed by its place in the bar, with the tab role, its name and its selected state; behaviour reads
/// its presses. The body gives it its width (`Size::Px`, the text's by default), its look for `state` (`checked`: it is the tab in
/// use) and the text. A click on a later tab unselects an earlier one in the same frame; a body's own look follows on the next frame.
/// `bar` is the tab list holding the tabs (a row the theme's row high, `space(2)` padding and gap, the header look): a body may
/// restyle or resize it, as a segment body its strip.
pub struct TabConfig {
    pub state: State,
    pub index: usize,
    pub node: Handle,
    pub bar: Handle,
}

pub type TabBody = fn(&mut Ui, &TabConfig, &str, &str);

/// What a segmented-control body is given (the option's text beside it). It runs with the segment's `node` entered: a radio-role item
/// keyed by its item id (or by its place in the strip for an item without one), checked when it is the choice; behaviour reads its
/// presses. `selected` is the choice's index (`None`: no option is chosen) and `group` the strip's key. The chosen segment's body
/// (`state.checked`) has that segment's `node`, so it finds the choice by its state, not by a key: to slide one marker between
/// segments it builds the marker into `strip` (`Ui::within`) under one fixed key, at its own `node`'s rectangle. The body gives the
/// segment its width, inset, look for `state` (`checked`) and text.
///
/// the look per state the caller asked for comes beside the config (`None`: the theme's `segment`); `grow`: the caller asked each
/// segment to share the strip's width (the strip fills its line or is `Segmented::size` wide) instead of the text's; `padding` the text's
/// inset and half the room around it, `min_segment` a segment's least width (0: none). `state.disabled`: the strip takes no input. `line`
/// (the row the strip sits in) and `strip` (the group of segments) are the container, which a body may restyle; the built-in one does not.
/// `state.focused`: the segment holds the keyboard focus (the strip's one Tab stop).
pub struct SegmentConfig {
    pub state: State,
    pub index: usize,
    pub selected: Option<usize>,
    /// The choice the caller passed (clamped to the options), before this frame's press or key moved `selected`; `None` for no choice.
    pub stored: Option<usize>,
    pub group: i64,
    pub node: Handle,
    pub grow: bool,
    pub padding: f32,
    pub min_segment: f32,
    pub line: Handle,
    pub strip: Handle,
}

pub type SegmentBody = fn(&mut Ui, &SegmentConfig, Option<&States>, &str);

/// What a dropdown body is given (the chosen option's text beside it). It runs inside the `button` (entered): the combo box that takes
/// the presses and keys, with its role, expanded state and name; `key` is the dropdown's own key (the built-in body keys its text and
/// chevron from it). The body gives the button its look for `state` and builds what shows in it. The open menu is built after the body
/// returns, under the button; its rows are the `menu_item` kind's.
pub struct DropdownConfig {
    pub state: State,
    pub open: bool,
    pub key: i64,
    pub button: Handle,
}

pub type DropdownBody = fn(&mut Ui, &DropdownConfig, &str);

/// What a menu bar title (`menu_bar`) or a row of a dropdown's or menu bar's open menu (`menu_item`) body is given (its text beside
/// it). It runs with the item's `node` entered (the built-in body is called without it): a row item with the menu-item role (and, for a
/// title, its expandable and expanded states) whose presses and hover behaviour reads. `state.checked` is a title's menu being open or
/// a row being the lit one. The body gives the item its size, inset, look and text.
pub struct MenuItemConfig {
    pub state: State,
    pub index: usize,
    pub node: Handle,
}

pub type MenuItemBody = fn(&mut Ui, &MenuItemConfig, &str);

/// What a context menu row body is given (its text, then its shortcut, beside it). It runs with the `row` entered: a row of the kit's
/// height that takes the click and the pointer when it is enabled, with the menu-item role and its checked and expandable states.
/// The body gives it the look for `state` (`hovered`: the pointer, or its submenu is open; `disabled`) with `danger` picking the
/// error look, its inset, text and what sits in it: the current-choice mark (`selected`), a colour `swatch`, a submenu `chevron`, the
/// shortcut. `lead` and `swatch_pad` are the menu's room for the mark and the swatches. `state.checked` is the row being the current
/// choice of a settings menu (`MenuItem::selected`; the theme's `checked` menu look). Separators are behaviour's.
pub struct MenuRowConfig {
    pub state: State,
    pub index: i64,
    pub row: Handle,
    pub selected: bool,
    pub chevron: bool,
    pub danger: bool,
    pub lead: f32,
    pub swatch_pad: f32,
    pub swatch: Option<crate::geom::Rgba>,
    /// the row's height in points (the menu's `row_h`; the theme's row by default): the node is this high
    pub row_h: f32,
}

pub type MenuRowBody = fn(&mut Ui, &MenuRowConfig, &str, Option<&str>);

/// What a `selection_list` or `table` row body is given (the row's content beside it: the text, or the caller's cells, which it calls
/// once where it goes). It runs with the `row` entered (the built-in body is called without owning parts): a full-width row item that
/// carries the kit's look and padding, its role, selected state and presses; the body may restyle it (`Ui::node_mut`, `set_look`) and
/// builds what is inside. The row is the list's own row box: a layout the body sets keeps the row where the list places it. `state`: hovered, pressed, `checked` (selected), `focused` (the keyboard's row). Which rows are built, the
/// selection and the keys are behaviour's. In a table the content is the cells, built with their widths and roles.
pub struct RowConfig {
    pub state: State,
    pub index: usize,
    pub row: Handle,
    /// A carried payload: 0 none, 1 would land before the row, 2 after it (a reorderable list; the body draws the insertion line),
    /// 3 over the row (a list with a drop look, which behaviour has applied to the row).
    pub drop: u8,
    /// The insertion line's look (the list's drop look, else the theme's accent).
    pub line: Look,
}

pub type RowBody = fn(&mut Ui, &RowConfig, &mut dyn FnMut(&mut Ui));

/// What a tree row body is given (the row's content beside it). Like `RowConfig`; `node` is the tree node the row shows, `depth` its
/// level, `has` whether it has children and `open` whether they show. Behaviour reads one part: the node built as `Part::DISCLOSURE`
/// (a press on it expands or collapses). The built-in body builds the disclosure mark (a spacer without children) and then the content.
pub struct TreeRowConfig {
    pub state: State,
    pub index: usize,
    pub node: usize,
    pub depth: usize,
    pub has: bool,
    pub open: bool,
    pub row: Handle,
}

pub type TreeRowBody = fn(&mut Ui, &TreeRowConfig, &mut dyn FnMut(&mut Ui));

/// What a table header cell body is given (the column's title beside it). It runs with the cell's `node` entered: the column's width,
/// the column-header role and name, and the presses (a click is the sort intent). `ascending` is the sort direction when the table is
/// sorted by this column. The body gives the node its look for `state` (`checked`: it is the sorted column) and builds the title and
/// the sort mark. The resize grip after it is behaviour's.
pub struct TableHeadConfig {
    pub state: State,
    pub index: usize,
    pub ascending: Option<bool>,
    pub node: Handle,
}

pub type TableHeadBody = fn(&mut Ui, &TableHeadConfig, &str);

/// What a picker row body is given (the row's label, its detail and the query that was typed, beside it). It runs with the `row`
/// entered: a clickable row of the kit's height with the list-item role and its name; behaviour reads its click. The body gives it the
/// look for `state` (`checked`: the keyboard's row; `hovered`), with `doomed` (armed for deletion) and `unavailable` (cannot be
/// picked) its looks, and builds the label (the query's letters in the accent), the detail, the colour `swatch` when the picker marks
/// rows (`marked`) and the Enter hint on the keyboard's row. It may lay the row out with `set_node_layout` (its height: the results
/// measure their rows). `head` (U2b.4.15) is the heading of the group the row starts (`PickRow::heading`): a box above the row that
/// behaviour made (its text, the heading role and name), which the body lays out and styles as a button body its `line`. `image`
/// (U2b.4.15) is the row's image (`Picker::image`), drawn in the art slot.
pub struct PickerRowConfig {
    pub state: State,
    pub index: i64,
    pub current: bool,
    pub doomed: bool,
    pub unavailable: bool,
    pub marked: bool,
    pub swatch: Option<crate::geom::Rgba>,
    /// The row's artwork or icon slot (`PickRow::art`): the built-in body draws a glyph in a row-high square before the label and leaves an
    /// image id's square empty; a registered body draws either. A row without art has no slot.
    pub art: Option<pxui_types::ui::PickArt>,
    pub row: Handle,
    pub image: Option<crate::ui_core::Image>,
    pub head: Option<Handle>,
}

pub type PickerRowBody = fn(&mut Ui, &PickerRowConfig, &str, &str, &str);

/// What a search field body is given (its icon beside it, then `editor`). It runs with the `well` entered (a node of the kit's key
/// with no layout or look yet, which the body sizes and styles for `state`) and builds what is in it, in order: the icon,
/// the editing surface (it calls `editor` once, which builds the editing node, runs the editing and returns whether the query is not
/// empty) and, when it is not, the clear button. `key` is the field's own. Behaviour reads one part: the node built as `Part::CLEAR`
/// (it takes the pointer, a press on it clears the query; behaviour gives it the button role and the name Clear, and its state as `clear`). Caret, selection, undo and the
/// accessible text are the editing node's, which behaviour made. A body that builds `Part::EDITOR` before calling `editor` gets that
/// node as the editing node (U2b.4.4, as a text field body's): behaviour makes it focusable with the text field role, keeps its look
/// (a body restyles it for the placeholder after `editor` answers empty) and places the caret and paints focused text in its font.
pub struct SearchFieldConfig {
    pub state: State,
    pub well: Handle,
    pub key: i64,
    /// The field's line (the kit's row: the control height, `space(2)` at each side), which a body sizes with `set_node_layout` as a
    /// button body sizes its `line` (U2b.4.8).
    pub line: Handle,
    /// The clear key's state (`Part::CLEAR`: hovered, pressed), which behaviour owns as it owns the key's press, role and name; a
    /// body styles the key it builds for it (`style`), so every state's look follows the kit's priority (U2b.4.23).
    pub clear: State,
}

pub type SearchFieldBody = fn(&mut Ui, &SearchFieldConfig, &str, &mut dyn FnMut(&mut Ui) -> bool);

/// What a text field body is given (the field's label, then its value, beside it). It runs with the `row` entered: a row of the kit's
/// height that takes presses on its `Part::EDITOR` (the whole row until one has been laid out) and carries the role, name and value.
/// The body gives it its look for `state` (`hovered`, `focused`), the inset, the label, and builds the editing surface as
/// `Part::EDITOR`: a node whose rectangle behaviour reads for the caret and the I-beam, which shows `value` unless `state.focused`
/// (then behaviour paints the text, caret and selection on it). The part's font is used for both paint and hit-testing. A custom
/// selection fill on the part uses the field theme's checked text ink for the selected run. A body with no part edits on the row.
pub struct TextFieldConfig {
    pub state: State,
    pub row: Handle,
}

pub type TextFieldBody = fn(&mut Ui, &TextFieldConfig, &str, &str);

/// What a line field body is given (what it shows beside it: the placeholder while the text is empty, else the text). It runs with the
/// `field` entered, the box that takes presses and keys and is the editing surface: the body gives it its look for `state`
/// (`focused`; `empty`: the text is, so the placeholder shows) and an inset of 2 points at the start (where editing places the text),
/// and puts the shown text on it unless focused (behaviour then paints the text, caret and selection). It may build more nodes inside.
pub struct LineFieldConfig {
    pub state: State,
    pub empty: bool,
    pub field: Handle,
}

pub type LineFieldBody = fn(&mut Ui, &LineFieldConfig, &str);

/// What a value field body is given (the text it shows beside it, and the caller's `ValueFieldOpts`). It runs with the `field` entered,
/// the box that takes the pointer and the keys and is the editing surface. `state.focused` is the field being edited (behaviour then
/// paints the text, caret and selection and the body leaves the inside alone); `invalid` is the text being refused. The body gives
/// the box its look and builds the fraction line, the placeholder, the lead and the trail and the value, `w` x `h` points, with the
/// text starting 2 points in (where editing places it).
pub struct ValueFieldConfig {
    pub state: State,
    pub invalid: bool,
    pub w: f32,
    pub h: f32,
    pub field: Handle,
}

pub type ValueFieldBody = fn(&mut Ui, &ValueFieldConfig, &ValueFieldOpts, &str);

/// What a picker's search field body is given (its placeholder beside it). It runs with the `search` entered, the box that takes
/// presses and keys and is the editing surface: the body gives it its look for `state` (`focused`; a field `resting` has the hairline
/// and no caret) and builds the `/` prefix when `slash` and, while `empty`, the placeholder. Editing places the query `prefix` points
/// in from the box's start plus `inset` more (behaviour paints it, the caret and the selection, over the body's nodes): the body
/// leaves that room. A body that builds `Part::EDITOR` gets that node as the editing surface instead (U2b.4.15, as a search field
/// body's, U2b.4.4): behaviour paints the query, the caret and the selection on it in its look's font, 2 points in, and places the
/// caret by its rectangle as last laid out; the box keeps the keyboard, the presses and the text field role.
pub struct PickerFieldConfig {
    pub state: State,
    pub empty: bool,
    pub slash: bool,
    pub prefix: f32,
    pub inset: f32,
    pub search: Handle,
    /// The results region (U2b.4.16): the scrolling list of rows, built before the body runs, `Fit` high and at most `limit` rows of
    /// the kit's height; a body lays it out with `set_node_layout` (its maximum and minimum height, its padding inside the scroll) as
    /// a search field body sizes its `line`.
    pub list: Handle,
}

pub type PickerFieldBody = fn(&mut Ui, &PickerFieldConfig, &str);

/// The longest body name, in bytes: a longer one registers nothing (the registry's memory is bounded per `Ui`: 65,535 names a
/// kind, each at most this long).
pub const MAX_BODY_NAME: usize = 64;

fn kind_index(kind: &str) -> usize {
    Bodies::KINDS.iter().position(|k| *k == kind).unwrap_or(0)
}

/// Run kind `$kind`'s body for widget `$ui`: the built-in `$default` (a direct call) for body 0, else the registered one,
/// `$default` again for an id this `Ui` registered nothing under. The arguments follow the `&mut Ui`.
macro_rules! body_call {
    ($ui:ident, $kind:ident, $default:ident($($arg:expr),*)) => {
        match $ui.theme().body.$kind {
            BodyId(0) => $default($ui, $($arg),*),
            id => match $ui.bodies.$kind.get((id.0 as usize).wrapping_sub(1)).copied().flatten() {
                Some(body) => body($ui, $($arg),*),
                None => $default($ui, $($arg),*),
            },
        }
    };
}
pub(crate) use body_call;

/// Make `$key` the widget whose parts `Ui::part` keys, enter `$node`, run kind `$kind`'s body and restore both. With `flat` the
/// built-in body (which builds no parts and no children, so needs neither) is called as it is.
macro_rules! in_body {
    (flat; $ui:ident, $key:expr, $node:expr, $kind:ident, $default:ident($($arg:expr),*)) => {
        match $ui.theme().body.$kind {
            BodyId(0) => $default($ui, $($arg),*),
            id => match $ui.bodies.$kind.get((id.0 as usize).wrapping_sub(1)).copied().flatten() {
                Some(body) => {
                    let owner = core::mem::replace(&mut $ui.part_owner, $key);
                    let saved = $ui.enter(&$node);
                    body($ui, $($arg),*);
                    $ui.leave(saved);
                    $ui.part_owner = owner;
                }
                None => $default($ui, $($arg),*),
            },
        }
    };
    ($ui:ident, $key:expr, $node:expr, $kind:ident, $default:ident($($arg:expr),*)) => {{
        let owner = core::mem::replace(&mut $ui.part_owner, $key);
        let saved = $ui.enter(&$node);
        $crate::bodies::body_call!($ui, $kind, $default($($arg),*));
        $ui.leave(saved);
        $ui.part_owner = owner;
    }};
}
pub(crate) use in_body;

/// `in_body!` for a widget whose body runs where it was called, with no node entered (an inspector section: its header and its content
/// are siblings). The built-in body is called as it is; a registered one first becomes the owner of `Ui::part`.
macro_rules! in_place {
    ($ui:ident, $key:expr, $kind:ident, $default:ident($($arg:expr),*)) => {
        match $ui.theme().body.$kind {
            BodyId(0) => $default($ui, $($arg),*),
            id => match $ui.bodies.$kind.get((id.0 as usize).wrapping_sub(1)).copied().flatten() {
                Some(body) => {
                    let owner = core::mem::replace(&mut $ui.part_owner, $key);
                    body($ui, $($arg),*);
                    $ui.part_owner = owner;
                }
                None => $default($ui, $($arg),*),
            },
        }
    };
}
pub(crate) use in_place;

/// Kind `$kind`'s registered body, `None` for the built-in (body 0, or an id nothing was registered under): a collection resolves it once
/// before its item loop.
macro_rules! body_of {
    ($ui:ident, $kind:ident) => {
        match $ui.theme().body.$kind {
            BodyId(0) => None,
            id => $ui.bodies.$kind.get((id.0 as usize).wrapping_sub(1)).copied().flatten(),
        }
    };
}
pub(crate) use body_of;

/// `in_body!` for one item of a collection, with `$body` resolved by `body_of!`: the built-in body is called with `$node` entered (with
/// `flat`, as it is: it builds no children; with `place`, nothing is entered) and owns no parts; a registered one gets both.
macro_rules! in_item {
    (place; $ui:ident, $body:expr, $key:expr, $default:ident($($arg:expr),*)) => {
        match $body {
            None => $default($ui, $($arg),*),
            Some(body) => {
                let owner = core::mem::replace(&mut $ui.part_owner, $key);
                body($ui, $($arg),*);
                $ui.part_owner = owner;
            }
        }
    };
    (flat; $ui:ident, $body:expr, $key:expr, $node:expr, $default:ident($($arg:expr),*)) => {
        match $body {
            None => $default($ui, $($arg),*),
            Some(body) => {
                let owner = core::mem::replace(&mut $ui.part_owner, $key);
                let saved = $ui.enter(&$node);
                body($ui, $($arg),*);
                $ui.leave(saved);
                $ui.part_owner = owner;
            }
        }
    };
    ($ui:ident, $body:expr, $key:expr, $node:expr, $default:ident($($arg:expr),*)) => {
        match $body {
            None => {
                let saved = $ui.enter(&$node);
                $default($ui, $($arg),*);
                $ui.leave(saved);
            }
            Some(body) => {
                let owner = core::mem::replace(&mut $ui.part_owner, $key);
                let saved = $ui.enter(&$node);
                body($ui, $($arg),*);
                $ui.leave(saved);
                $ui.part_owner = owner;
            }
        }
    };
}
pub(crate) use in_item;

/// Each kind's built-in body, by `body_kinds!` name; a kind missing here fails to compile in `register_builtin_bodies`.
macro_rules! builtin {
    (toggle) => { crate::ui_kit::default_toggle };
    (slider) => { crate::ui_widgets::default_slider };
    (progress) => { crate::ui_widgets::default_progress };
    (button) => { crate::ui_kit::default_button };
    (icon_button) => { crate::ui_widgets::default_icon_button };
    (checkbox) => { crate::ui_widgets::default_checkbox };
    (radio) => { crate::ui_widgets::default_radio };
    (spinner) => { crate::ui_widgets::default_spinner };
    (badge) => { crate::ui_widgets::default_badge };
    (label) => { crate::ui_kit::default_label };
    (footer) => { crate::ui_kit::default_footer };
    (grip) => { crate::ui_kit::default_grip };
    (panel) => { crate::ui_kit::default_panel };
    (window) => { crate::ui_kit::default_panel };
    (popup) => { crate::ui_kit::default_panel };
    (modal) => { crate::ui_kit::default_panel };
    (dialog) => { crate::ui_widgets::default_dialog };
    (inspector_section) => { crate::kit_ext::default_section };
    (inspector_row) => { crate::kit_ext::default_inspector_row };
    (split) => { crate::ui_kit::default_split };
    (scroll_view) => { crate::ui_widgets::default_scroll };
    (toasts) => { crate::ui_widgets::default_toast };
    (tooltip) => { crate::ui_core::default_tip };
    (tabs) => { crate::ui_widgets::default_tab };
    (segmented) => { crate::ui_widgets::default_segment };
    (dropdown) => { crate::ui_widgets::default_dropdown };
    (menu_bar) => { crate::ui_widgets::default_menu_title };
    (menu_item) => { crate::ui_widgets::default_menu_item };
    (menu_row) => { crate::ui_text::default_menu_row };
    (selection_list) => { crate::ui_widgets::default_row };
    (tree) => { crate::ui_widgets::default_tree_row };
    (table_row) => { crate::ui_widgets::default_row };
    (table_head) => { crate::ui_widgets::default_table_head };
    (picker) => { crate::kit_ext::default_picker_row };
    (search_field) => { crate::ui_widgets::default_search_field };
    (text_field) => { crate::ui_text::default_text_field };
    (line_field) => { crate::kit_ext::default_line_field };
    (value_field) => { crate::kit_ext::default_value_field };
    (picker_field) => { crate::kit_ext::default_picker_field };
    (section_index) => { crate::ui_widgets::default_section_index };
}

macro_rules! registry {
    ($($kind:ident $register:ident $body:ident $config:ident $wrapper:ident),* $(,)?) => {
        /// The bodies an app registered in this `Ui`, one list per widget kind: a theme's `BodyId` n picks entry n - 1, and
        /// `names[kind]` maps the names registered here to their ids, numbered from 1 in this `Ui`'s order of first registration (ids
        /// are per `Ui`; a theme carried to another `Ui` is resolved there by name, `Ui::named_body`). Bounded: 65,535 names a kind of
        /// at most `MAX_BODY_NAME` bytes, freed with the `Ui`. Filled at start-up; a frame only reads it.
        pub(crate) struct BodyTable {
            $(pub(crate) $kind: Vec<Option<$body>>,)*
            names: Vec<HashMap<String, BodyId>>,
            /// the row a list, tree or table view is building (`Ui::item`); here, not in `Ui`, so `Ui` stays the size it was
            pub(crate) item: UiBox,
            /// what `item` is a row of: `ITEM_NONE`, `ITEM_LIST`, `ITEM_TREE` or `ITEM_TABLE` (`Ui::item_text` puts its text by it)
            pub(crate) item_kind: u8,
            /// an opaque pointer of the host that registered bodies (the C ABI's state): what a registered body's trampoline finds its caller's data by
            host: *mut core::ffi::c_void,
            /// the variant the widget call in progress asked for (`Ui::set_variant`) and the body kind it is for
            pub(crate) variant: u16,
            pub(crate) variant_kind: u32,
        }

        impl Default for BodyTable {
            fn default() -> BodyTable {
                BodyTable { $($kind: Vec::new(),)* names: Bodies::KINDS.iter().map(|_| HashMap::new()).collect(), item: UiBox { index: 0, box_key: 0, box_slot: 0, generation: 0, ui: 0 }, item_kind: crate::ui_widgets::ITEM_NONE, host: core::ptr::null_mut(), variant: 0, variant_kind: 0 }
            }
        }

        impl BodyTable {
            /// The id of `name` for kind number `kind` in this `Ui`, numbered when new; `None` for `default` (the built-in body), for a
            /// name longer than `MAX_BODY_NAME` and for a new name once the kind has 65,535.
            fn id_of(&mut self, kind: usize, name: &str) -> Option<BodyId> {
                if name == "default" || name.len() > MAX_BODY_NAME {
                    return None;
                }
                let names = &mut self.names[kind];
                if let Some(&id) = names.get(name) {
                    return Some(id);
                }
                let id = BodyId(u16::try_from(names.len() + 1).ok()?);
                names.insert(name.to_owned(), id);
                Some(id)
            }
        }

        impl Ui {
            $(
                #[doc = concat!("Register `body` as the ", stringify!($kind), " body called `name`, for a theme's `body.", stringify!($kind), "` (or `", stringify!($kind), ".body = NAME` in a theme file).")]
                /// Registering a name again replaces its body and keeps its id; `default` is the built-in body and registers nothing.
                /// A name's id is this `Ui`'s (numbered from 1 in its order of first registration). At most 65,535 names a kind, each
                /// at most `MAX_BODY_NAME` bytes: a new one past that, or a longer one, registers nothing and returns `BodyId::DEFAULT`.
                pub fn $register(&mut self, name: &str, body: $body) -> BodyId {
                    let kind = kind_index(stringify!($kind));
                    let Some(id) = self.bodies.id_of(kind, name) else { return BodyId::DEFAULT };
                    let at = id.0 as usize - 1;
                    if self.bodies.$kind.len() <= at { self.bodies.$kind.resize(at + 1, None) }
                    self.bodies.$kind[at] = Some(body);
                    id
                }
            )*

            /// Register every kind's built-in body under `name` and return the `Bodies` selecting them all: the same drawing through
            /// the registry and an indirect call (the gate's "every kind overridden by a copy of the default").
            pub fn register_builtin_bodies(&mut self, name: &str) -> Bodies {
                let mut bodies = Bodies::default();
                $(bodies.$kind = self.$register(name, builtin!($kind));)*
                bodies
            }
        }
    };
}

pxui_types::body_kinds!(registry);

impl Ui {
    /// Sets the variant the widget call in progress hands its registered bodies of kind number `kind` (0: none). The wrapper sets it
    /// before the call and clears it after; only a trampoline of that kind reads it (into its config), and it keeps it 0 while the app's
    /// body runs, so no other kind built inside the call, and no widget built inside a body, is given it.
    pub fn set_variant(&mut self, kind: u32, variant: u16) {
        self.bodies.variant = variant;
        self.bodies.variant_kind = kind;
    }

    /// The variant `set_variant` left for body kind number `kind`; 0 for any other kind.
    #[inline(always)]
    pub fn variant_of(&self, kind: u32) -> u16 {
        if self.bodies.variant_kind == kind { self.bodies.variant } else { 0 }
    }

    /// Keep `host` for the registered bodies' trampolines (`body_host`).
    pub fn set_body_host(&mut self, host: *mut core::ffi::c_void) {
        self.bodies.host = host;
    }

    /// The pointer `set_body_host` kept, null before.
    pub fn body_host(&self) -> *mut core::ffi::c_void {
        self.bodies.host
    }

    /// `Theme::parse` where `KIND.body = NAME` names the bodies this `Ui` registered; an unregistered name is a `ThemeError`.
    pub fn parse_theme(&self, text: &str, base: &Theme) -> Result<Theme, Vec<crate::theme::ThemeError>> {
        Theme::parse_bodies(text, base, &|kind, name| self.named_body(kind, name))
    }

    /// The id this `Ui` registered `name` under for the widget kind named `kind` (one of `Bodies::KINDS`): `BodyId::DEFAULT` for
    /// `default`, `None` for a name it has not registered. Ids are per `Ui`: a theme whose names were resolved in another `Ui` is
    /// resolved again here by name. Allocates nothing.
    pub fn named_body(&self, kind: &str, name: &str) -> Option<BodyId> {
        if name == "default" {
            return Some(BodyId::DEFAULT);
        }
        self.bodies.names[kind_index(kind)].get(name).copied()
    }

    /// A node of the widget whose body is building, found again by its role: keyed from the widget and `part`, so behaviour
    /// reads its rectangle (`part_rect`) without a table. A body builds the parts its widget's config lists with this.
    pub fn part(&mut self, part: Part, node: Node) -> Handle {
        let b = self.node_keyed(part_key(self.part_owner, part), node);
        self.note_part(part, b);
        b
    }

    /// The key `Ui::part` gives `part` of the widget whose body is building.
    pub fn own_part_key(&self, part: Part) -> i64 {
        part_key(self.part_owner, part)
    }

    /// The box of `part` of the widget keyed `owner`, if it was built.
    pub fn part_box(&self, owner: i64, part: Part) -> Option<UiBox> {
        self.box_of_key(part_key(owner, part)).filter(|b| self.live(b))
    }

    /// The rectangle `part` of the widget keyed `owner` had last frame; `None` before it has been laid out (its first frame) or if
    /// the body builds none.
    pub fn part_rect(&self, owner: i64, part: Part) -> Option<Rect> {
        self.part_box(owner, part).map(|b| self.rect(&b)).filter(|r| r.w > 0.0 && r.h > 0.0)
    }
}
