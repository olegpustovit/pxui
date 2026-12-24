//! The text of an event, held in place while it is short.

const IN_PLACE: usize = 22;

/// Text that needs no memory of its own up to 22 bytes: a typed character or an input method's word is made, copied and
/// dropped without an allocation. Reads as a `str`.
#[derive(Clone)]
pub struct EventText(Held);

#[derive(Clone)]
enum Held { InPlace { len: u8, bytes: [u8; IN_PLACE] }, Heap(Box<str>) }

impl EventText {
    pub fn as_str(&self) -> &str {
        match &self.0 {
            // whole text always: `from` copied it from a str
            Held::InPlace { len, bytes } => std::str::from_utf8(&bytes[..usize::from(*len)]).unwrap_or_default(),
            Held::Heap(text) => text,
        }
    }

    pub fn clear(&mut self) { *self = EventText::default(); }

    /// Empties the text and overwrites its bytes first, for a password typed.
    pub fn wipe(&mut self) {
        match &mut self.0 {
            Held::InPlace { bytes, .. } => { bytes.fill(0); std::hint::black_box(bytes); }
            Held::Heap(text) => {
                let mut bytes = Box::<[u8]>::from(std::mem::take(text));
                bytes.fill(0);
                std::hint::black_box(&bytes);
            }
        }
        self.clear();
    }
}

impl std::ops::Deref for EventText {
    type Target = str;
    fn deref(&self) -> &str { self.as_str() }
}

impl Default for EventText {
    fn default() -> EventText { EventText::from("") }
}

impl From<&str> for EventText {
    fn from(text: &str) -> EventText {
        if text.len() > IN_PLACE { return EventText(Held::Heap(text.into())); }
        let mut bytes = [0; IN_PLACE];
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        EventText(Held::InPlace { len: text.len() as u8, bytes })
    }
}

impl From<String> for EventText {
    fn from(text: String) -> EventText { if text.len() > IN_PLACE { EventText(Held::Heap(text.into())) } else { EventText::from(text.as_str()) } }
}

impl PartialEq for EventText {
    fn eq(&self, other: &EventText) -> bool { self.as_str() == other.as_str() }
}

impl Eq for EventText {}

impl PartialEq<str> for EventText {
    fn eq(&self, other: &str) -> bool { self.as_str() == other }
}

impl std::fmt::Debug for EventText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { std::fmt::Debug::fmt(self.as_str(), f) }
}

impl std::fmt::Display for EventText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_in_place_up_to_22_bytes_and_reads_the_same_beyond() {
        assert_eq!(size_of::<EventText>(), size_of::<String>(), "an event is no larger than with a String");
        for text in ["", "a", "é", "中文输入法七", "0123456789012345678901", "01234567890123456789012", "a longer text, pasted by an input method: 中文"] {
            for made in [EventText::from(text), EventText::from(text.to_owned())] {
                assert_eq!(matches!(made.0, Held::InPlace { .. }), text.len() <= IN_PLACE, "{text}");
                assert_eq!((made.as_str(), made.clone(), format!("{made:?} {made}")), (text, made.clone(), format!("{text:?} {text}")));
                let (mut wiped, mut cleared) = (made.clone(), made);
                wiped.wipe();
                cleared.clear();
                assert_eq!((wiped.as_str(), cleared.as_str()), ("", ""));
            }
        }
    }
}
