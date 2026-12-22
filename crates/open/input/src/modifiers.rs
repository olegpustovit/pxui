//! A key event names the modifiers held with it, and they may never have been pressed as keys: dictation and automation tools post
//! `Cmd+V` as one key with a flag. The flags are the truth, so those modifiers are pressed for that key and released with it.
use crate::{Event, Key};

const KEYS: [Key; 4] = [Key::Shift, Key::Ctrl, Key::Alt, Key::Meta];

#[derive(Clone, Copy, Debug, Default)]
pub struct Modifiers {
    /// Pressed as keys.
    held: u8,
    /// Pressed for the flags of a key event.
    lent: u8,
}

impl Modifiers {
    /// Reports `key` going down or up with `flags` (shift 1, control 2, alt 4, meta 8), and the modifiers those imply.
    pub fn key(&mut self, key: Key, flags: u8, down: bool, out: &mut Vec<Event>) {
        if let Some(at) = KEYS.iter().position(|modifier| *modifier == key) {
            let bit = 1 << at;
            self.lent &= !bit;
            if down { self.held |= bit } else { self.held &= !bit }
            out.push(if down { Event::KeyPressed(key) } else { Event::KeyReleased(key) });
        } else if down {
            self.give_back(self.lent & !flags, out);
            let missing = flags & 15 & !(self.held | self.lent);
            report(missing, Event::KeyPressed, out);
            self.lent |= missing;
            out.push(Event::KeyPressed(key));
        } else {
            out.push(Event::KeyReleased(key));
            self.give_back(self.lent, out);
        }
    }

    fn give_back(&mut self, bits: u8, out: &mut Vec<Event>) {
        report(bits, Event::KeyReleased, out);
        self.lent &= !bits;
    }
}

fn report(bits: u8, event: fn(Key) -> Event, out: &mut Vec<Event>) {
    for (at, key) in KEYS.into_iter().enumerate() {
        if bits & 1 << at != 0 { out.push(event(key)); }
    }
}

#[test]
fn flags_without_modifier_keys_press_them_for_that_key_only() {
    use Event::{KeyPressed as Down, KeyReleased as Up};
    let v = Key::KeyChar('v');
    let run = |keys: &[(Key, u8, bool)]| {
        let (mut modifiers, mut out) = (Modifiers::default(), Vec::new());
        for &(key, flags, down) in keys { modifiers.key(key, flags, down, &mut out); }
        out
    };
    assert_eq!(run(&[(v, 8, true), (v, 8, false), (v, 0, true)]), [Down(Key::Meta), Down(v), Up(v), Up(Key::Meta), Down(v)]);
    let typed = [(Key::Meta, 8, true), (v, 8, true), (v, 8, false), (Key::Meta, 0, false)];
    assert_eq!(run(&typed), [Down(Key::Meta), Down(v), Up(v), Up(Key::Meta)], "keys pressed as keys are reported once");
}
