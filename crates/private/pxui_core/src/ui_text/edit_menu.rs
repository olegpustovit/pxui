//! When a touch opens the system's edit menu over the focused single-line editor, and what the menu offers. The engine only states it
//! (`PlatformOut::edit_menu`); the iOS host shows UIKit's menu there and sends a chosen command back as that command's keys.
use super::text_selection;
use crate::ui_core::Ui;
use pxui_types::ui::TextEdit;

/// Bits of the first byte of `PlatformOut::edit_menu`; 0 is a closed menu. Paste is always offered: the host knows the pasteboard.
pub(crate) const OPEN: u8 = 1;
pub(crate) const COPY: u8 = 2;
pub(crate) const SELECT: u8 = 4;
pub(crate) const SELECT_ALL: u8 = 8;

#[derive(Clone, Copy, Default)]
pub(crate) struct EditMenu {
    /// the editor whose menu is open (0: none), and the one whose menu the last contact closed
    open: i64,
    closed: i64,
    /// the editor had the focus before this frame's events
    pub(crate) was_focused: bool,
    /// the editor the contact pressed; whether its lift opens the menu however short it was; whether the press left the selection alone
    pressed: i64,
    opens: bool,
    kept: bool,
    /// the contact lifted, and had been down as long as a long press
    lifted: bool,
    held: bool,
    flags: u8,
    /// counts openings: the system takes its menu away under a touch that may open an equal one in the same frame
    serial: u8,
    /// the end of the selection away from the caret, in points from the input area's left
    pub(crate) anchor_x: u16,
}

impl EditMenu {
    /// A contact anywhere closes the menu, as the system does.
    pub(crate) fn touch_began(&mut self) {
        self.closed = std::mem::take(&mut self.open);
        (self.pressed, self.opens, self.kept, self.lifted) = (0, false, false, false);
    }

    pub(crate) fn touch_lifted(&mut self, held: bool) { (self.lifted, self.held) = (true, held); }

    pub(crate) fn close(&mut self) { self.open = 0; }
}

impl Ui {
    /// A finger pressed the loaded editor at the byte `at`; `near` are the bytes a finger's reach to either side. Returns whether the
    /// press leaves the selection alone: one tap on it asks for the menu.
    pub(crate) fn edit_menu_press(&mut self, edit: &TextEdit, clicks: i64, at: usize, near: (usize, usize)) -> bool {
        let (start, stop) = text_selection(edit);
        let menu = &mut self.edit_menu;
        let single = clicks < 2 && menu.was_focused;
        menu.pressed = self.edit_owner;
        menu.kept = single && start <= at && at < stop;
        let on_caret = single && start == stop && near.0 <= start && start <= near.1;
        menu.opens = clicks >= 2 || (menu.kept || on_caret) && menu.closed != self.edit_owner;
        menu.kept
    }

    /// The first motion of a finger that pressed on the selection: it selects from there, as any drag.
    pub(crate) fn edit_menu_drag(&mut self) -> bool { std::mem::take(&mut self.edit_menu.kept) }

    /// Opens the loaded editor's menu if the finger's lift asks for it, and keeps what an open one offers current.
    pub(crate) fn update_edit_menu(&mut self, edit: &TextEdit) {
        let (secure, moved) = (self.edit_secure, (self.edit_caret, self.edit_anchor) != (edit.caret, edit.anchor));
        let menu = &mut self.edit_menu;
        let selected = edit.caret != edit.anchor;
        if menu.pressed == self.edit_owner && std::mem::take(&mut menu.lifted) {
            if menu.opens || menu.held || selected && !menu.kept {
                menu.open = self.edit_owner;
                menu.serial = menu.serial.wrapping_add(1);
            }
        } else if menu.open == self.edit_owner && moved && !selected {
            menu.close();
        }
        if menu.open == self.edit_owner {
            let (start, stop) = text_selection(edit);
            // a secure field selects as one word, so that nothing shows where its words end
            menu.flags = OPEN
                | if selected && !secure { COPY } else { 0 }
                | if !selected && !secure && !edit.text.is_empty() { SELECT } else { 0 }
                | if stop - start < edit.text.len() { SELECT_ALL } else { 0 };
        }
    }

    /// States the menu of the finished frame: only the focused editor has one, and none while an input method composes.
    pub(crate) fn finish_edit_menu(&mut self) -> (u8, u8, u16) {
        if self.edit_menu.open != self.focus_key() || !self.composition().is_empty() { self.edit_menu.close(); }
        let menu = &self.edit_menu;
        if menu.open == 0 { (0, 0, 0) } else { (menu.flags, menu.serial, menu.anchor_x) }
    }
}
