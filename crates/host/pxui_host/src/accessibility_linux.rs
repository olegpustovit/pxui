//! AT-SPI2: pxui's accessibility tree published through the library bridge, with actions fed back as input.
use crate::Window;

pub struct Accessibility {
    bridge: pxui::A11yBridge,
    enabled: bool,
    revision: Option<u64>,
}

impl Accessibility {
    pub fn open(window: &mut Window) -> Result<Self, pxui::Error> {
        let bridge = pxui::A11yBridge::connect("pxui_host")
            .ok_or(pxui::Error::Host("could not open accessibility bridge"))?;
        window.set_wake_fd(bridge.fd());
        Ok(Self { bridge, enabled: true, revision: None })
    }

    pub fn force(&mut self, on: bool) {
        self.enabled = on;
    }

    pub fn frame(&mut self, ui: &mut pxui::Ui, surface: u64) {
        ui.set_a11y(self.enabled);
        if !self.enabled {
            self.revision = None;
            return;
        }
        let tree = ui.output().a11y;
        if self.revision != Some(tree.revision) {
            if self.bridge.update(surface, &tree) {
                self.revision = Some(tree.revision);
            }
        }
        let mut actions = [pxui::A11yAction::default(); 32];
        let mut count = 0;
        let alive = self.bridge.pump(&mut |action| {
            if count < actions.len() {
                let mut routed = action;
                routed.surface = surface;
                actions[count] = routed;
                count += 1;
            }
        });
        if !alive {
            ui.set_a11y(false);
            self.enabled = false;
            self.revision = None;
            return;
        }
        if count > 0 {
            ui.inject_a11y(&actions[..count]);
        }
    }

    pub fn notifications(&self) -> u64 { 0 }
}
