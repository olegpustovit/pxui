//! Simulator probe for iOS notification permission, remote push delegate hooks,
//! foreground banners and `xcrun simctl push` URL tap delivery.
use pxui_host::{Events, Platform};
use pxui_sdl::Window;
use sdl3_sys::test_util as native;

pub struct Probe {
    phase: u8,
    deadline: f64,
    wait_simctl: bool,
    saw_permission: bool,
    saw_token: bool,
    saw_error: bool,
    saw_url: bool,
    saw_push_url: Option<String>,
    events: Vec<input::Event>,
    encoded: Events,
}

impl Probe {
    pub fn new(now: f64) -> Self {
        let wait_simctl = std::env::var_os("PXUI_IOS_PUSH_WAIT").is_some();
        Self {
            phase: 0,
            deadline: now + if wait_simctl { 20.0 } else { 10.0 },
            wait_simctl,
            saw_permission: false,
            saw_token: false,
            saw_error: false,
            saw_url: false,
            saw_push_url: None,
            events: Vec::with_capacity(32),
            encoded: Events::default(),
        }
    }

    pub fn step(
        &mut self,
        window: &mut Window,
        platform: &mut Platform,
        ui: &mut pxui::Ui,
        gallery: &mut pxui_gallery::Gallery,
    ) -> Result<bool, String> {
        if window.time() >= self.deadline {
            return Err(format!(
                "iOS push probe timed out at phase {} (perm={}, tok={}, err={}, url={}, banners={})",
                self.phase,
                self.saw_permission,
                self.saw_token,
                self.saw_error,
                self.saw_url,
                native::foreground_banners()
            ));
        }
        self.events.clear();
        if !platform.pump(window, &mut self.events).map_err(|e| e.to_string())? {
            return Err("Window closed during push probe".into());
        }
        if !self.events.is_empty() {
            let wire = self.encoded.encode(&self.events);
            let extent = window.extent();
            let frame = pxui::FrameIn::new(extent.logical.0 as f32, extent.logical.1 as f32)
                .scale(window.scale() as f32)
                .time(window.time())
                .events(wire);
            ui.frame(&frame, &mut |ui| {
                pxui_gallery::app(ui, gallery);
            })
            .map_err(|code| format!("push event frame rejected ({code})"))?;
        }
        for event in &self.events {
            match event {
                input::Event::NotificationPermission(granted) => {
                    self.saw_permission = true;
                    println!("PXUI_IOS_PUSH_PERMISSION granted={granted}");
                }
                input::Event::RemoteNotificationToken(bytes) => {
                    if bytes.as_slice() == [0x00, 0xde, 0xad, 0xbe, 0xef] {
                        self.saw_token = true;
                    }
                    println!("PXUI_IOS_PUSH_TOKEN len={}", bytes.len());
                }
                input::Event::RemoteNotificationError(msg) => {
                    if msg == "sim apns error" {
                        self.saw_error = true;
                    }
                    println!("PXUI_IOS_PUSH_ERROR msg={msg}");
                }
                input::Event::OpenUrl(url) => {
                    gallery.handle_open_url(url);
                    if self.phase >= 2 {
                        self.saw_push_url = Some(url.clone());
                        println!("PXUI_IOS_PUSH_OPENED url={url}");
                    } else if url == "agentpack://sessions/mac/1" {
                        self.saw_url = true;
                    }
                }
                _ => {}
            }
        }
        match self.phase {
            0 => {
                if !native::notification_delegate_active() {
                    return Err("iOS notification or UIApplicationDelegate hooks are not active".into());
                }
                platform.register_remote_notifications().map_err(|e| e.to_string())?;
                if !native::deliver_remote_token(&[0x00, 0xde, 0xad, 0xbe, 0xef]) {
                    return Err("hooked didRegisterForRemoteNotificationsWithDeviceToken failed".into());
                }
                if !native::deliver_remote_error("sim apns error") {
                    return Err("hooked didFailToRegisterForRemoteNotificationsWithError failed".into());
                }
                if !native::deliver_url("agentpack://sessions/mac/1") {
                    return Err("hooked application:openURL:options: failed".into());
                }
                if std::env::var_os("PXUI_IOS_PUSH_PROMPT").is_some() {
                    platform.request_notification_permission().map_err(|e| e.to_string())?;
                } else {
                    let _ = native::deliver_notification_permission(true);
                }
                println!("PXUI_IOS_PUSH_READY");
                self.phase = 1;
                Ok(false)
            }
            1 => {
                if self.saw_token && self.saw_error && self.saw_url && self.saw_permission {
                    if !self.wait_simctl {
                        println!("PXUI_IOS_PUSH_OK simctl=false");
                        return Ok(true);
                    }
                    if native::foreground_banners() > 0 {
                        println!("PXUI_IOS_PUSH_BANNER_OK count={}", native::foreground_banners());
                        if !native::tap_last_presented_notification() {
                            return Err("could not invoke didReceiveNotificationResponse for presented push".into());
                        }
                        self.phase = 2;
                    }
                }
                Ok(false)
            }
            2 => {
                if let Some(url) = &self.saw_push_url {
                    println!("PXUI_IOS_PUSH_OK simctl=true url={url}");
                    return Ok(true);
                }
                Ok(false)
            }
            _ => Ok(true),
        }
    }
}
