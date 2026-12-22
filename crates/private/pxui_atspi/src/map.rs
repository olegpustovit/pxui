//! PXUI roles, states and actions as AT-SPI2 constants (AtspiRole, AtspiStateType in atspi-constants.h).
//! Plain tables, built on every target so the mapping is tested anywhere.
use pxui_core::a11y::{A11yNode, Role, actions, state};

/// (PXUI role, AtspiRole, role name as at-spi2 spells it).
pub const ROLES: &[(Role, u32, &str)] = &[
    (Role::Unknown, 67, "unknown"),
    (Role::Window, 23, "frame"),
    (Role::Dialog, 16, "dialog"),
    (Role::Panel, 39, "panel"),
    (Role::Group, 99, "grouping"),
    (Role::Label, 29, "label"),
    (Role::Heading, 83, "heading"),
    (Role::Paragraph, 73, "paragraph"),
    (Role::Link, 88, "link"),
    (Role::Button, 43, "push button"),
    (Role::Toggle, 62, "toggle button"),
    (Role::CheckBox, 7, "check box"),
    (Role::Radio, 44, "radio button"),
    (Role::Slider, 51, "slider"),
    (Role::SpinButton, 52, "spin button"),
    (Role::Progress, 42, "progress bar"),
    (Role::TextField, 79, "entry"),
    (Role::TextArea, 61, "text"),
    (Role::ComboBox, 11, "combo box"),
    (Role::List, 98, "list box"),
    (Role::ListItem, 32, "list item"),
    (Role::Tree, 65, "tree"),
    (Role::TreeItem, 91, "tree item"),
    (Role::Table, 55, "table"),
    (Role::Row, 90, "table row"),
    (Role::Cell, 56, "table cell"),
    (Role::ColumnHeader, 10, "column header"),
    (Role::TabList, 38, "page tab list"),
    (Role::Tab, 37, "page tab"),
    (Role::TabPanel, 39, "panel"),
    (Role::MenuBar, 34, "menu bar"),
    (Role::Menu, 33, "menu"),
    (Role::MenuItem, 35, "menu item"),
    (Role::Toolbar, 63, "tool bar"),
    (Role::StatusBar, 54, "status bar"),
    (Role::Tooltip, 64, "tool tip"),
    (Role::ScrollArea, 49, "scroll pane"),
    (Role::ScrollBar, 48, "scroll bar"),
    (Role::Splitter, 53, "split pane"),
    (Role::Image, 27, "image"),
    (Role::Canvas, 6, "canvas"),
    (Role::Separator, 50, "separator"),
];
pub const ROLE_APPLICATION: u32 = 75;

pub fn role(role: Role) -> (u32, &'static str) {
    ROLES.iter().find(|r| r.0 == role).map_or((67, "unknown"), |r| (r.1, r.2))
}

/// A secure text field uses the AT-SPI password text role.
pub fn node_role(node: &A11yNode) -> (u32, &'static str) {
    if node.role == Role::TextField && node.states & state::SECURE != 0 { (40, "password text") }
    else { role(node.role) }
}

/// AtspiStateType values used here.
pub mod atspi_state {
    pub const ACTIVE: u32 = 1;
    pub const BUSY: u32 = 3;
    pub const CHECKED: u32 = 4;
    pub const COLLAPSED: u32 = 5;
    pub const EDITABLE: u32 = 7;
    pub const ENABLED: u32 = 8;
    pub const EXPANDABLE: u32 = 9;
    pub const EXPANDED: u32 = 10;
    pub const FOCUSABLE: u32 = 11;
    pub const FOCUSED: u32 = 12;
    pub const HORIZONTAL: u32 = 14;
    pub const MODAL: u32 = 16;
    pub const MULTI_LINE: u32 = 17;
    pub const PRESSED: u32 = 20;
    pub const SELECTABLE: u32 = 22;
    pub const SELECTED: u32 = 23;
    pub const SENSITIVE: u32 = 24;
    pub const SHOWING: u32 = 25;
    pub const SINGLE_LINE: u32 = 26;
    pub const VERTICAL: u32 = 29;
    pub const VISIBLE: u32 = 30;
    pub const INDETERMINATE: u32 = 32;
    pub const IS_DEFAULT: u32 = 39;
    pub const CHECKABLE: u32 = 41;
    pub const READ_ONLY: u32 = 43;
}

/// (PXUI state bit, the AT-SPI states it sets with their StateChanged detail names).
pub const STATES: &[(u32, &[(u32, &str)])] = {
    use atspi_state as s;
    &[
        (state::FOCUSABLE, &[(s::FOCUSABLE, "focusable")]),
        (state::FOCUSED, &[(s::FOCUSED, "focused")]),
        (state::ENABLED, &[(s::ENABLED, "enabled"), (s::SENSITIVE, "sensitive")]),
        (state::CHECKABLE, &[(s::CHECKABLE, "checkable")]),
        (state::CHECKED, &[(s::CHECKED, "checked")]),
        (state::MIXED, &[(s::INDETERMINATE, "indeterminate")]),
        (state::SELECTABLE, &[(s::SELECTABLE, "selectable")]),
        (state::SELECTED, &[(s::SELECTED, "selected")]),
        (state::EXPANDABLE, &[(s::EXPANDABLE, "expandable")]),
        (state::EXPANDED, &[(s::EXPANDED, "expanded")]),
        (state::EDITABLE, &[(s::EDITABLE, "editable")]),
        (state::MULTILINE, &[(s::MULTI_LINE, "multi-line")]),
        (state::READ_ONLY, &[(s::READ_ONLY, "read-only")]),
        (state::VISIBLE, &[(s::VISIBLE, "visible"), (s::SHOWING, "showing")]),
        (state::PRESSED, &[(s::PRESSED, "pressed")]),
        (state::MODAL, &[(s::MODAL, "modal")]),
        (state::ACTIVE, &[(s::ACTIVE, "active")]),
        (state::HORIZONTAL, &[(s::HORIZONTAL, "horizontal")]),
        (state::VERTICAL, &[(s::VERTICAL, "vertical")]),
        (state::BUSY, &[(s::BUSY, "busy")]),
        (state::DEFAULT, &[(s::IS_DEFAULT, "default")]),
    ]
};

/// The AT-SPI state set of `node` as GetState's two 32-bit words.
pub fn states(node: &A11yNode) -> [u32; 2] {
    let mut set = [0u32; 2];
    let mut add = |s: u32| set[(s / 32) as usize] |= 1 << (s % 32);
    for (bit, atspi) in STATES {
        if node.states & bit != 0 {
            atspi.iter().for_each(|s| add(s.0));
        }
    }
    if node.states & state::EDITABLE != 0 && node.states & state::MULTILINE == 0 {
        add(atspi_state::SINGLE_LINE);
    }
    if node.states & (state::EXPANDABLE | state::EXPANDED) == state::EXPANDABLE {
        add(atspi_state::COLLAPSED);
    }
    set
}

/// The Action interface's actions: (PXUI action, AT-SPI name, description). Focus, SetValue and Scroll go
/// through Component.GrabFocus, Value.CurrentValue and Component.ScrollTo instead.
pub const ACTIONS: &[(pxui_core::a11y::Action, &str, &str)] = &[
    (pxui_core::a11y::Action::Press, "click", "Activate"),
    (pxui_core::a11y::Action::Expand, "expand", "Expand"),
    (pxui_core::a11y::Action::Collapse, "collapse", "Collapse"),
    (pxui_core::a11y::Action::MoveUp, "move-up", "Move up"),
    (pxui_core::a11y::Action::MoveDown, "move-down", "Move down"),
];

/// The node's `k`th Action-interface action, and how many it has.
pub fn node_action(node: &A11yNode, k: usize) -> Option<&'static (pxui_core::a11y::Action, &'static str, &'static str)> {
    ACTIONS.iter().filter(|a| node.actions & a.0 as u32 != 0).nth(k)
}

pub fn node_action_count(node: &A11yNode) -> usize {
    ACTIONS.iter().filter(|a| node.actions & a.0 as u32 != 0).count()
}

pub fn has_action_interface(node: &A11yNode) -> bool {
    node.actions & (actions::PRESS | actions::EXPAND | actions::COLLAPSE | actions::MOVE_UP | actions::MOVE_DOWN) != 0
}

/// The edit that turns `before` into `after` as AT-SPI `TextChanged` wants it: (offset, deleted
/// text, inserted text) around their common prefix and suffix, offsets in characters.
pub fn text_edit<'a>(before: &'a str, after: &'a str) -> (i32, &'a str, &'a str) {
    let prefix: usize = before.chars().zip(after.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    let (b, a) = (&before[prefix..], &after[prefix..]);
    let suffix: usize = b.chars().rev().zip(a.chars().rev()).take_while(|(x, y)| x == y).map(|(x, _)| x.len_utf8()).sum();
    let suffix = suffix.min(b.len()).min(a.len());
    (before[..prefix].chars().count() as i32, &b[..b.len() - suffix], &a[..a.len() - suffix])
}

/// `GetStringAtOffset`'s span (character offsets, end exclusive) around character `k` of `text` for
/// AT-SPI granularity 0 char, 1 word, 2 sentence, 3 line, 4 paragraph: a word is a run of
/// alphanumerics (a non-word character is its own span), a sentence ends after `.`, `!` or `?` and
/// the spaces that follow, a line and a paragraph end after a newline.
pub fn text_span(text: &str, k: i32, granularity: u32) -> (i32, i32) {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len() as i32;
    let k = k.clamp(0, n);
    if granularity == 0 || n == 0 {
        return (k, (k + 1).min(n));
    }
    let at = (k.min(n - 1)) as usize;
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let (mut s, mut e) = (at, at + 1);
    match granularity {
        1 if word(chars[at]) => {
            while s > 0 && word(chars[s - 1]) { s -= 1; }
            while e < chars.len() && word(chars[e]) { e += 1; }
        }
        1 => {}
        2 => {
            let end = |i: usize| matches!(chars[i], '.' | '!' | '?');
            while s > 0 && !(end(s - 1) && (s == chars.len() || chars[s].is_whitespace() || !end(s))) { s -= 1; }
            while s < at && chars[s].is_whitespace() { s += 1; }
            while e < chars.len() && !end(e - 1) { e += 1; }
            while e < chars.len() && chars[e].is_whitespace() { e += 1; }
        }
        _ => {
            while s > 0 && chars[s - 1] != '\n' { s -= 1; }
            while e < chars.len() && chars[e - 1] != '\n' { e += 1; }
        }
    }
    (s as i32, e as i32)
}
