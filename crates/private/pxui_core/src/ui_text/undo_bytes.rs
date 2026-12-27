//! Short undo deltas travel inline. Longer ones share their text across branched histories.
use std::rc::Rc;

const INLINE: usize = 64;

#[derive(Clone)]
pub(super) enum UndoBytes {
    Short { bytes: [u8; INLINE], len: u8 },
    Long(Rc<String>),
}

impl UndoBytes {
    pub(super) fn from_str(text: &str) -> Self {
        let mut bytes = [0; INLINE];
        if text.len() <= INLINE {
            bytes[..text.len()].copy_from_slice(text.as_bytes());
            Self::Short { bytes, len: text.len() as u8 }
        } else {
            Self::Long(Rc::new(text.to_owned()))
        }
    }

    pub(super) fn as_str(&self) -> &str {
        match self {
            Self::Short { bytes, len } => std::str::from_utf8(&bytes[..usize::from(*len)]).expect("undo stores UTF-8"),
            Self::Long(text) => text,
        }
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Short { len, .. } => usize::from(*len),
            Self::Long(text) => text.len(),
        }
    }

    pub(super) fn is_empty(&self) -> bool { self.len() == 0 }

    pub(super) fn heap_bytes(&self) -> usize {
        match self {
            Self::Short { .. } => 0,
            Self::Long(text) => text.capacity(),
        }
    }

    pub(super) fn push_str(&mut self, text: &str) {
        match self {
            Self::Short { bytes, len } if usize::from(*len) + text.len() <= INLINE => {
                let start = usize::from(*len);
                bytes[start..start + text.len()].copy_from_slice(text.as_bytes());
                *len += text.len() as u8;
            }
            Self::Short { .. } => {
                let mut value = String::with_capacity((self.len() + text.len()).max(INLINE * 2));
                value.push_str(self.as_str());
                value.push_str(text);
                *self = Self::Long(Rc::new(value));
            }
            Self::Long(value) => Rc::make_mut(value).push_str(text),
        }
    }
}
