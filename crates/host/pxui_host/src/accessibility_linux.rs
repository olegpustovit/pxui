//! AT-SPI2: pxui's accessibility tree published through the library bridge, with actions fed back as input.
use crate::Window;

pub struct Accessibility {
    bridge: Option<pxui::A11yBridge>,
    enabled: bool,
    /// What the Ui was last told, so an idle host's turn makes no library call.
    told: Option<bool>,
    revision: Option<u64>,
}

impl Accessibility {
    pub fn open(window: &mut Window) -> Result<Self, pxui::Error> {
        let bridge = pxui::A11yBridge::connect("pxui_host");
        if let Some(ref bridge) = bridge {
            window.set_wake_fd(bridge.fd());
        }
        let enabled = bridge.is_some();
        Ok(Self { bridge, enabled, told: None, revision: None })
    }

    pub fn force(&mut self, on: bool) {
        if self.bridge.is_some() {
            self.enabled = on;
        }
    }

    /// Call on every turn of the loop, also when nothing is drawn: the bus wakes the window, and a screen reader waits for the answer.
    /// True if it asked for something that the next frame has to do.
    pub fn frame(&mut self, ui: &mut pxui::Ui, surface: u64) -> bool {
        if self.told != Some(self.enabled) {
            ui.set_a11y(self.enabled);
            self.told = Some(self.enabled);
        }
        let Some(bridge) = self.bridge.as_mut().filter(|_| self.enabled) else {
            self.revision = None;
            return false;
        };
        let tree = ui.output().a11y;
        if self.revision != Some(tree.revision) {
            if bridge.update(surface, &tree) {
                self.revision = Some(tree.revision);
            }
        }
        let mut actions = [pxui::A11yAction::default(); 32];
        let mut count = 0;
        let alive = bridge.pump(&mut |action| {
            if count < actions.len() {
                let mut routed = action;
                routed.surface = surface;
                actions[count] = routed;
                count += 1;
            }
        });
        if !alive {
            ui.set_a11y(false);
            (self.enabled, self.told) = (false, Some(false));
            self.revision = None;
            return false;
        }
        if count > 0 {
            ui.inject_a11y(&actions[..count]);
        }
        count > 0
    }

    pub fn notifications(&self) -> u64 { 0 }
}
