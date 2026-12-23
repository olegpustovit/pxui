//! The system owns the pointer during a file drag. Its coordinates can differ from
//! the mouse snapshot, and a complete drop can arrive without a prior motion.
use super::{Event, HIT_FLAGS, Key, Payload, Ui, p32};

pub(super) struct FileDrag {
    pub position: Option<(f32, f32)>,
    pub hot: i64,
    pub payload: Payload,
    pub drop_index: Option<usize>,
    // Survives a second layout build, which gets no events of its own.
    pub claimed: Option<usize>,
}

impl Default for FileDrag {
    fn default() -> Self {
        Self {
            position: None,
            hot: 0,
            payload: Payload {
                kind: "files".into(),
                value: String::new(),
            },
            drop_index: None,
            claimed: None,
        }
    }
}

impl Ui {
    fn file_hit(&mut self, point: (f32, f32)) -> i64 {
        for i in (0..self.hit_count).rev() {
            let h = self.hits[i];
            if (h.file_target || h.flags.any(HIT_FLAGS)) && self.hit_contains(i, point) {
                // An outside press can dismiss a modal. An outside drop cannot enter it.
                if self.modal_target(h.key) != h.key {
                    return 0;
                }
                // Stop at the first exposed hit, even when none of its ancestors takes files.
                let mut hit = h;
                while !hit.file_target {
                    let Some(parent) = self.hit_index(hit.parent) else {
                        return 0;
                    };
                    hit = self.hits[parent];
                }
                return hit.key;
            }
        }
        0
    }

    pub(super) fn route_files(&mut self, fresh: bool) {
        let old = self.files.hot;
        let released = self.files.drop_index.take().is_some();
        if fresh {
            self.files.claimed = None;
        }
        if released {
            self.files.payload.value.clear();
        }
        let mut drop_at = None;
        let events = if fresh { &self.routed_events[..] } else { &[] };
        for (i, (_, event, _)) in events.iter().enumerate() {
            match event {
                Event::FileDragMoved(point) => self.files.position = Some(p32(*point)),
                Event::FileDragEnded
                | Event::FocusLost
                | Event::Closed
                | Event::KeyPressed(Key::Escape) => self.files.position = None,
                Event::FilesDropped { position, paths } => {
                    self.files.position = None;
                    if let Ok(paths) = paths
                        && !paths.is_empty()
                        && paths.iter().all(|p| !p.is_empty())
                    {
                        drop_at = Some((i, p32(*position)));
                    }
                }
                Event::FilesDroppedBytes { position, .. } => {
                    self.files.position = None;
                    drop_at = Some((i, p32(*position)));
                }
                _ => {}
            }
        }
        // Wayland emits FileDragEnded after FilesDropped in the same pump.
        let point = drop_at.map(|(_, at)| at).or(self.files.position);
        let hot = point.map_or(0, |p| self.file_hit(p));
        self.files.hot = hot;
        if old != hot || released || drop_at.is_some() {
            self.mark_key(old);
            self.mark_key(hot);
        }
        if let Some((i, _)) = drop_at
            && hot != 0
        {
            let value = &mut self.files.payload.value;
            match &self.routed_events[i].1 {
                Event::FilesDropped {
                    paths: Ok(paths), ..
                } => {
                    for (n, path) in paths.iter().enumerate() {
                        if n != 0 {
                            value.push('\0');
                        }
                        value.push_str(path);
                    }
                }
                Event::FilesDroppedBytes { paths, .. } => {
                    // A valid path is nonempty, leaving an initial NUL free to mark a hex batch.
                    value.push('\0');
                    input::wire::append_file_bytes(value, paths);
                }
                _ => return,
            }
            self.files.drop_index = Some(i);
        }
    }
}
