//! Two text fields to touch by hand (`PXUI_IOS_EDIT_MENU=1`): the edit menu needs a real finger, or a tool that taps the simulator.
use pxui_host::{Events, Graphics, Platform};
use pxui_sdl::ios::{Schedule, Signal};

pub fn run() -> Result<(), String> {
    struct App { ui: pxui::Ui, graphics: Graphics, platform: Platform, encoded: Events, events: Vec<input::Event> }
    let (mut app, mut values) = (None::<App>, ["hello world".to_owned(), "secret".to_owned()]);
    pxui_sdl::ios::run("PXUI edit menu", 390, 844, Box::new(move |window, signal| {
        if signal == Signal::Initialize {
            let mut ui = pxui::Ui::new(&pxui::UiDesc::new(pxui::Platform::Apple)).map_err(|error| format!("{error:?}"))?;
            let graphics = Graphics::open(window, &mut ui).map_err(|error| error.to_string())?;
            app = Some(App { ui, graphics, platform: Platform::default(), encoded: Events::default(), events: Vec::new() });
        }
        if signal == Signal::Finish {
            return app.take().map_or(Ok(()), |app| app.graphics.close().map_err(|error| error.to_string())).map(|()| Schedule::Exit);
        }
        let Some(App { ui, graphics, platform, encoded, events }) = &mut app else { return Err("no window".into()) };
        if signal != Signal::Frame { return Ok(Schedule::NextFrame); }
        events.clear();
        if !platform.pump(window, events).map_err(|error| error.to_string())? { return Ok(Schedule::Exit); }
        let (w, h) = window.size();
        let frame = pxui::FrameIn::new(w as f32, h as f32).scale(window.scale() as f32).time(window.time())
            .environment(platform.environment()).keyboard(platform.keyboard()).events(encoded.encode(events));
        ui.frame(&frame, &mut |ui| {
            use pxui::{Label, Node, Size, TextField};
            ui.scroll_view("page", Node::column().h(Size::Grow), |ui| {
                ui.node("top", Node::DEFAULT.h_px(200.0));
                for (value, (key, secure)) in values.iter_mut().zip([("Plain", false), ("Secure", true)]) {
                    if let Some(text) = ui.text_field(key, value, &TextField::DEFAULT.name(key).secure(secure)).changed { *value = text.to_owned(); }
                    ui.label_fmt(format_args!("{key}: {value}"), Label::BODY);
                    ui.node(i64::from(secure), Node::DEFAULT.h_px(60.0));
                }
            });
        }).map_err(|error| format!("{error:?}"))?;
        platform.apply(window, ui).map_err(|error| error.to_string())?;
        graphics.draw(window, ui, None).map_err(|error| error.to_string())?;
        Ok(Schedule::WaitUntil(ui.repaint_at()))
    }))
}
