//! The standard editing menu sits over the window, including when its field is in a popup.
use super::{Event, Key, MouseButton, Platform, ROOT_KEY, Role, Ui, a11y_state, key_of};
use pxui_types::{geom::Point, ui::{Menu, MenuContext, MenuItem}};

const MENU: &str = "###pxui-edit-menu";

#[derive(Default)]
pub(super) struct ContextMenu {
    pub(super) claimed: bool,
    open: Option<Open>,
    action: Option<(i64, char)>,
}

#[derive(Clone, Copy)]
struct Open {
    editor: i64,
    point: Point,
    selected: bool,
}

impl Ui {
    pub(crate) fn under_editor_menu(&self, key: i64) -> bool {
        self.context_menu.open.is_some() && self.routed_modal == Some(key_of(ROOT_KEY, MENU))
            && self.under_routed_modal(key)
    }

    pub(super) fn route_context_menu_action(&mut self) {
        let Some((editor, letter)) = self.context_menu.action.take() else { return; };
        if self.focus == editor && self.edits_text(editor) {
            let command = if self.platform() == Platform::Apple { Key::Meta } else { Key::Ctrl };
            self.accumulator(editor).keys.push((Event::KeyPressed(Key::KeyChar(letter)), vec![command]));
        }
    }

    pub(super) fn draw_context_menu(&mut self) {
        let mut input_from = 0;
        if self.context_menu.open.is_none() && !self.context_menu.claimed
            && self.frame_events().iter().any(|e| matches!(e, Event::PointerReleased(MouseButton::RightButton, _)))
        {
            let release = self.signals.iter().find_map(|(&key, signal)| {
                let (x, y) = signal.release_point;
                let (px, py) = signal.press_point;
                (signal.released && signal.button == Some(MouseButton::RightButton)
                    && (x - px).hypot(y - py) < 4.0).then_some((key, Point::new(x, y)))
            });
            if let Some((target, point)) = release {
                let mut editor = 0;
                self.hit_ancestors(target, &mut |key| {
                    if editor == 0 && self.edits_text(key) {
                        editor = key;
                    }
                });
                if editor != 0 {
                    let selected = self.edit_owner == editor && self.edit_anchor != self.edit_caret;
                    self.context_menu.open = Some(Open { editor, point, selected });
                    input_from = self.frame_events().len();
                }
            }
        }
        let Some(open) = self.context_menu.open else { return; };
        let Some(editor) = self.box_of_key(open.editor).filter(|b| {
            let slot = &self.slots[b.box_slot];
            (slot.touched == self.frame_number || self.kept_now(slot.owner))
                && matches!(slot.node.role, Role::TextField | Role::TextArea)
                && slot.node.a11y & a11y_state::EDITABLE != 0
        }) else {
            self.context_menu.open = None;
            return;
        };
        let secure = self.a11y_states(open.editor) & a11y_state::SECURE != 0;
        let items = [
            MenuItem::new("Cut").disabled(secure || !open.selected),
            MenuItem::new("Copy").disabled(secure || !open.selected),
            MenuItem::new("Paste"),
            MenuItem::new("Select All"),
        ];
        let modal = self.modal_key;
        let extras = std::mem::take(&mut self.modal_extra);
        let menu = Menu::DEFAULT.name("Text editing").context(MenuContext { input_from, ..MenuContext::DEFAULT });
        let saved = self.enter_root();
        let result = self.menu(MENU.into(), open.point, &items, &menu);
        self.leave(saved);
        if result.dismissed || result.chosen.is_some() {
            self.context_menu.open = None;
            self.modal_key = modal;
            self.modal_extra = extras;
            if !self.frame_events().contains(&Event::FocusLost) {
                self.focus_box(&editor);
            }
            match result.chosen {
                Some(2) => self.request_paste(),
                Some(index) => self.context_menu.action = Some((open.editor, ['x', 'c', 'v', 'a'][index])),
                None => {}
            }
            self.request_frame();
        }
    }
}
