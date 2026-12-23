//! Styling: theme files, scoped themes, variants, transitions and animation (headless, no GPU).
use crate::support::*;
use pxui_core::geom::Rgba;
use pxui_core::ui::*;
use std::cell::Cell;

const KIT: &str = include_str!("../../../../../assets/themes/kit.theme");
const DUSK: &str = include_str!("../../../../../assets/themes/dusk.theme");

fn at(t: f64, events: Vec<input::Event>) -> input::frame::Frame {
    frame_at(vec![], 2.0, t, events)
}

/// The shipped default theme file is `Theme::default()` written out, and parses back to it;
/// `RAYS_UPDATE_FIXTURES=1` rewrites it.
pub fn styling_theme_file_round_trip() {
    let base = Theme::default();
    let written = base.write();
    let path = format!("{}/../../../assets/themes/kit.theme", env!("CARGO_MANIFEST_DIR"));
    if std::env::var("RAYS_UPDATE_FIXTURES").as_deref() == Ok("1") {
        std::fs::write(&path, &written).expect("kit.theme");
    }
    check(written == KIT, "themes/kit.theme is not Theme::default().write()");
    check(Theme::parse(KIT, &base) == Ok(base), "kit.theme does not parse back to Theme::default()");
    let dusk = Theme::parse(DUSK, &base).unwrap_or_else(|e| panic!("dusk.theme: {e:?}"));
    check(dusk != base && dusk.tokens.accent == Rgba::rgb(0x3b, 0x82, 0xf6), "dusk.theme did not restyle");
    check(dusk.button.idle.gradient == Some(Rgba::rgb(0x1d, 0x4e, 0xd8)).into() && dusk.button.idle.radius == [5.0; 4], "dusk button");
    check(Theme::parse(&dusk.write(), &base) == Ok(dusk), "a written theme does not round trip");
    // part keys over a base keep the base's other looks; comments and blank lines are skipped
    let t = Theme::parse("# a comment\n\nbutton.hover.fill = #223344  # trailing\n", &dusk).expect("one key");
    check(t.button.hover.fill == Rgba::rgb(0x22, 0x33, 0x44) && t.panel == dusk.panel && t.tokens == dusk.tokens, "a part key changed more than its look");
}

/// Unknown keys and malformed or out-of-range values are errors with their lines; nothing panics.
pub fn styling_theme_file_errors() {
    let text = "tokens.accent = #3b82f6\nbutton.hover.fil = #fff\nbutton.idle.radius = -2\ntokens.motion.fast = soon\nnonsense\nwidget.idle.fill = #000\nbutton.idle.sides = up\nfield.idle.border = #12\ntokens.density = 9\n";
    let errors = Theme::parse(text, &Theme::default()).expect_err("a bad file parsed");
    let lines: Vec<usize> = errors.iter().map(|e| e.line).collect();
    check(lines == [2, 3, 4, 5, 6, 7, 8, 9], &format!("error lines {lines:?}: {errors:?}"));
    check(errors.iter().all(|e| !e.message.is_empty()), "an error without a message");
    for junk in ["=", "= 1", "a =", "\u{0}", "button.idle.radius = 1 2 3", "button.idle.font.size = 99999999999999999999"] {
        check(Theme::parse(junk, &Theme::default()).is_err(), &format!("`{junk}` parsed"));
    }
}

/// `themed` scopes an override to what it builds; a view built under one rebuilds when it changes and
/// is kept while it does not.
pub fn styling_themed_scope() {
    let mut ui = new_ui(None);
    let dusk = Theme::parse(DUSK, &Theme::default()).expect("dusk");
    let base = *ui.theme();
    let (runs, inside, outside) = (Cell::new(0), Cell::new(None), Cell::new(None));
    let which = Cell::new(dusk);
    let mut build = |ui: &mut Ui| {
        let theme = which.get();
        ui.themed(&theme, &mut |ui| {
            inside.set(Some(ui.theme().tokens.accent));
            ui.view("v", 1, Size::Px(200.0), Size::Px(100.0), &mut |ui| {
                runs.set(runs.get() + 1);
                ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
                    ui.button("Go");
                });
            });
        });
        outside.set(Some(ui.theme().tokens.accent));
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    check(inside.get() == Some(dusk.tokens.accent) && outside.get() == Some(base.tokens.accent), "the override leaked or did not apply");
    check(runs.get() == 1, &format!("a view under an unchanged override ran {} builds", runs.get()));
    let has = |ui: &Ui, c: Rgba| ui.output().draw.iter().any(|l| l.instances.iter().any(|i| i.color == [c.r as u8, c.g as u8, c.b as u8, c.a as u8]));
    check(has(&ui, dusk.button.idle.fill), "the view did not paint the override's button");
    which.set(base);
    ui.frame(&at(0.2, vec![]), &mut build);
    check(runs.get() == 2, "a view did not rebuild when its override changed");
    check(!has(&ui, dusk.button.idle.fill), "the old override's look stayed");
    ui.destroy();
}

/// A variant is a `States` value: `button_with` paints its looks.
pub fn styling_variant_states() {
    let mut ui = new_ui(None);
    let red = Rgba::rgb(220, 30, 40);
    let t = *ui.theme();
    let danger = (t.button).idle((t.button.idle).fill(red));
    for k in 0..2 {
        ui.frame(&at(k as f64, vec![]), &mut |ui| {
            ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
                ui.button_opts("Delete", "Delete", None, &ButtonOpts { states: Some(danger), ..ButtonOpts::DEFAULT }, &[""; 3], None, None);
            });
        });
    }
    let fills: Vec<[u8; 4]> = ui.output().draw[0].instances.iter().map(|i| i.color).collect();
    check(fills.contains(&[220, 30, 40, 255]), "the variant's idle fill was not painted");
    ui.destroy();
}

/// A hover in a kept view starts the theme's transition: the view builds once for the hover, then the
/// node's instances change frame by frame through the patch path with no build and no allocation, and
/// the frame gate goes idle when it ends.
pub fn styling_transition_without_rebuild() {
    let mut ui = new_ui(None);
    let mut theme = Theme::default();
    theme.tokens.motion.normal = 0.2;
    theme.button.hover.fill = Rgba::rgb(0, 0, 255);
    ui.set_theme(theme);
    let runs = Cell::new(0);
    let mut build = |ui: &mut Ui| {
        ui.view("v", 1, Size::Px(200.0), Size::Px(100.0), &mut |ui| {
            runs.set(runs.get() + 1);
            ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
                ui.button("Go");
            });
        });
    };
    let blue = |ui: &Ui| ui.output().draw[0].instances.iter().filter(|i| i.color[0] == 0 && i.color[1] == 0 && i.color[2] > 0).map(|i| i.color[2]).max();
    ui.frame(&at(0.0, vec![move_to((300, 230))]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    // the button's ground is (17, 14) to (49, 34) in the panel at (12, 12)
    ui.frame(&at(1.0, vec![move_to((24, 24))]), &mut build);
    let after_hover = runs.get();
    check(ui.transitions() == 1, &format!("{} transitions after a hover", ui.transitions()));
    let mut seen = Vec::new();
    for k in 1..=4 {
        let t = 1.0 + 0.04 * k as f64;
        check(ui.wants_frame(&[], t), "the gate idled during a transition");
        mem_sys::local_reset();
        let before = mem_sys::local_alloc_count();
        ui.frame(&at(t, vec![]), &mut build);
        let allocs = mem_sys::local_alloc_count() - before;
        // the first step warms the patch path's scratch layer
        check(k == 1 || allocs == 0, &format!("a transition frame allocated {allocs} times"));
        seen.push(blue(&ui));
    }
    check(runs.get() == after_hover, &format!("the transition rebuilt its view {} times", runs.get() - after_hover));
    check(seen.windows(2).all(|w| w[0] < w[1]), &format!("the fill did not move toward the hover look: {seen:?}"));
    ui.frame(&at(1.3, vec![]), &mut build);
    check(ui.transitions() == 0 && blue(&ui) == Some(255), "the transition did not come to rest on the hover look");
    check(!ui.wants_frame(&[], 2.0), "the gate did not idle after the transition");
    check(runs.get() == after_hover, "resting rebuilt the view");
    ui.destroy();
}

/// A theme swap rebuilds the views once and moves every look to the new theme's over its
/// `motion.normal` through the patch path; at rest the instances equal a fresh build under the new
/// theme, the gate idles, and a warm swap's steps allocate nothing. Reduced motion snaps.
pub fn styling_theme_swap_transition() {
    let dusk = Theme::parse(DUSK, &Theme::default()).expect("dusk");
    let runs = Cell::new(0);
    let mut build = |ui: &mut Ui| {
        ui.view("v", 1, Size::Px(300.0), Size::Px(200.0), &mut |ui| {
            runs.set(runs.get() + 1);
            ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
                ui.label("Swap", pxui_core::ui::Label::DEFAULT);
                ui.button("Go");
                ui.toggle("On", true);
                ui.text_field("Name", "value");
            });
        });
    };
    // the drawn instances in order: a retained layer keeps blank slack where a patched run shrank
    let instances = |ui: &Ui| ui.output().draw.iter().flat_map(|l| l.instances.iter().copied()).filter(|i| !(i.rect == [0.0; 4] && i.color[3] == 0 && i.color2[3] == 0)).collect::<Vec<_>>();
    let fresh = |theme: Theme| {
        let mut ui = new_ui(None);
        ui.set_theme(theme);
        let mut b = |ui: &mut Ui| {
            ui.view("v", 1, Size::Px(300.0), Size::Px(200.0), &mut |ui| {
                ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
                    ui.label("Swap", pxui_core::ui::Label::DEFAULT);
                    ui.button("Go");
                    ui.toggle("On", true);
                    ui.text_field("Name", "value");
                });
            });
        };
        ui.frame(&at(0.0, vec![]), &mut b);
        ui.frame(&at(0.1, vec![]), &mut b);
        let out = instances(&ui);
        ui.destroy();
        out
    };
    let mut ui = new_ui(None);
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    let mut t = 1.0;
    // the kit theme has no motion (a swap to it snaps); give it some
    let mut kit = Theme::default();
    kit.tokens.motion.normal = 0.2;
    for (round, theme) in [dusk, kit, dusk].into_iter().enumerate() {
        let duration = theme.tokens.motion.normal as f64;
        let before = instances(&ui);
        ui.set_theme(theme);
        let built = runs.get();
        ui.frame(&at(t, vec![]), &mut build);
        check(runs.get() == built + 1, "the swap did not rebuild the view once");
        check(ui.transitions() > 4, &format!("round {round}: {} transitions after a swap", ui.transitions()));
        check(instances(&ui) != fresh(theme) && instances(&ui) != before, "the swap frame snapped");
        mem_sys::local_reset();
        let allocs = mem_sys::local_alloc_count();
        let mut steps = 0;
        while ui.wants_frame(&[], t) && steps < 100 {
            t += 1.0 / 60.0;
            ui.frame(&at(t, vec![]), &mut build);
            steps += 1;
        }
        let allocs = mem_sys::local_alloc_count() - allocs;
        check(round == 0 || allocs == 0, &format!("round {round}: {allocs} allocations in {steps} transition steps"));
        check(runs.get() == built + 1, &format!("round {round}: the transition rebuilt the view"));
        check((steps as f64) < duration * 60.0 + 3.0 && steps > 3, &format!("round {round}: {steps} steps for {duration} s"));
        check(ui.transitions() == 0 && !ui.wants_frame(&[], t + 1.0), "the gate did not idle at rest");
        check(instances(&ui) == fresh(theme), &format!("round {round}: at rest the pixels differ from a fresh build"));
        t += 1.0;
    }
    // reduced motion snaps
    let mut still = kit;
    still.tokens.reduced_motion = true;
    ui.set_theme(still);
    ui.frame(&at(t, vec![]), &mut build);
    check(ui.transitions() == 0 && instances(&ui) == fresh(still), "a reduced-motion swap did not snap");
    ui.destroy();
}

fn styling_theme_swap_uses_the_look_at_the_swap() {
    let mut ui = new_ui(None);
    let mut theme = Theme::default();
    theme.tokens.motion.normal = 0.2;
    let (red, green, blue) = (Rgba::rgb(200, 20, 20), Rgba::rgb(20, 200, 20), Rgba::rgb(20, 20, 200));
    let look = |fill| Look::NONE.fill(fill);
    let swatch = |ui: &mut Ui, fill| ui.node("swatch".into(), Node::DEFAULT.w(Size::Px(40.0)).h(Size::Px(20.0)).look(look(fill)));
    let shows = |ui: &Ui, c: Rgba| ui.output().draw.iter().flat_map(|l| &l.instances).any(|i| i.color == [c.r, c.g, c.b, c.a]);
    let handle = Cell::new(None);
    ui.frame(&at(0.0, vec![]), &mut |ui| handle.set(Some(swatch(ui, red))));
    let handle = handle.get().expect("swatch");
    check(ui.patch_fill(&handle, green), "patch before swap");
    ui.set_theme(theme);
    check(ui.patch_fill(&handle, red), "patch after swap");
    let mut build = |ui: &mut Ui| { swatch(ui, blue); };
    ui.frame(&at(1.0, vec![]), &mut build);
    check(shows(&ui, green), "the transition uses the look present when the theme was set");
    ui.frame(&at(1.3, vec![]), &mut build);
    check(shows(&ui, blue) && ui.transitions() == 0, "the swatch reached the declared look");

    theme.tokens.accent = red;
    ui.frame(&at(2.0, vec![]), &mut |ui| {
        let handle = swatch(ui, red);
        ui.set_theme(theme);
        ui.set_look(&handle, look(blue), State::default());
    });
    check(shows(&ui, red), "a mid-build swap captures a redeclared look before paint");
    ui.destroy();
}

/// `reduced_motion` zeroes the durations: a hover snaps.
pub fn styling_reduced_motion() {
    let mut ui = new_ui(None);
    let mut theme = Theme::default();
    theme.tokens.motion.normal = 0.2;
    theme.tokens.reduced_motion = true;
    ui.set_theme(theme);
    let mut build = |ui: &mut Ui| {
        ui.panel("p", &pxui_core::ui::Overlay::DEFAULT.name("p"), &mut |ui| {
            ui.button("Go");
        });
    };
    ui.frame(&at(0.0, vec![move_to((300, 230))]), &mut build);
    ui.frame(&at(0.1, vec![move_to((24, 24))]), &mut build);
    check(ui.transitions() == 0, "reduced motion animated a hover");
    let handle = ui.box_of_key(key_of(0x2c1b3c6d, "p")).expect("panel");
    let mut samples = [0.0; 16];
    samples[1] = 1.0;
    for (i, curve) in [Curve::Spring { omega: 20.0 }, Curve::Table { duration: 1.0, count: 2, positions: samples, values: samples }, Curve::Steps { duration: 1.0, count: 12 }].into_iter().enumerate() {
        check(ui.animate(&handle, Target::Opacity(0.25 * (i + 1) as f32), curve), "animate refused");
        ui.frame(&at(0.2 + i as f64 * 0.1, vec![]), &mut build);
        check(ui.transitions() == 0, "reduced motion ran an animation");
    }
    ui.destroy();
}

/// Colour tokens in looks (ABI 1.61): a colour spelling the in-band encoding resolves as a token; an animation to a token look ends on
/// the token's entry; a theme swap moves the token look to the dark entry with no change by the app; and an interpolated colour that
/// happens to spell a token is painted as the clear colour it is, never resolved again.
pub fn styling_colour_token_looks() {
    use pxui_types::{geom::Rgba, theme::ColorToken};
    let mut ui = new_ui(None);
    let c = |v: u8| Rgba::gray(v);
    let (marker, never) = (Rgba::rgb(1, 2, 3), Rgba::rgb(4, 5, 6));
    check(ui.set_colors(&[c(240), c(200), marker, never], &[c(16), c(60), marker, never]), "set_colors");
    let spelled = Rgba::rgba(0x54, 0xff, 2, 0);
    let chip = Cell::new(None);
    let mut build = |ui: &mut Ui| {
        ui.view("v", 1, Size::Px(200.0), Size::Px(100.0), &mut |ui| {
            let paper = Look::NONE.fill(Rgba::token(ColorToken(0)));
            chip.set(Some(ui.node("chip".into(), Node::DEFAULT.w(Size::Px(40.0)).h(Size::Px(20.0)).look(paper))));
            ui.node("raw".into(), Node::DEFAULT.w(Size::Px(30.0)).h(Size::Px(20.0)).look(Look::NONE.fill(spelled)));
        });
    };
    let has = |ui: &Ui, color: [u8; 4]| ui.output().draw.iter().flat_map(|l| l.instances.iter()).any(|i| i.color == color);
    let rgba = |c: Rgba| [c.r, c.g, c.b, c.a];
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    check(has(&ui, rgba(c(240))) && has(&ui, rgba(marker)), "a declared token look and a colour spelling token 2 paint their light entries");
    let chip = chip.get().expect("chip");
    let linear = |duration: f32| Curve::Bezier { duration, points: [0.0, 0.0, 1.0, 1.0] };
    check(ui.animate(&chip, Target::Look(Look::NONE.fill(Rgba::token(ColorToken(1)))), linear(0.4)), "animate refused");
    for k in 1..=10 { ui.frame(&at(0.1 + 0.05 * k as f64, vec![]), &mut build); }
    check(ui.transitions() == 0 && has(&ui, rgba(c(200))), "an animation to a token look rests on its entry");
    let mut dark = Theme::default();
    dark.tokens.panel = c(16);
    dark.tokens.dark = true;
    check(dark.tokens.is_dark(), "a dark theme");
    ui.set_theme(dark);
    for k in 1..=20 { ui.frame(&at(1.0 + 0.05 * k as f64, vec![]), &mut build); }
    check(has(&ui, rgba(c(16))) && !has(&ui, rgba(c(240))) && !has(&ui, rgba(c(200))), "the swap moves the token look to its dark entry");
    // from a clear colour spelling 0x50 to one spelling 0x58: halfway is 0x54, 0xff, 3, 0, token 3's spelling
    let clear = |r: u8| Look::NONE.fill(Rgba::rgba(r, 0xff, 3, 0));
    check(ui.animate(&chip, Target::Look(clear(0x50)), linear(0.0)), "animate refused");
    ui.frame(&at(3.0, vec![]), &mut build);
    check(ui.animate(&chip, Target::Look(clear(0x58)), linear(1.0)), "animate refused");
    ui.frame(&at(3.0, vec![]), &mut build);
    ui.frame(&at(3.5, vec![]), &mut build);
    check(has(&ui, [0x54, 0xff, 3, 0]) && !has(&ui, rgba(never)), "an interpolated colour is never resolved as a token");
    ui.destroy();
}

/// `animate` moves a node's offset and opacity on a spring between frames and settles.
pub fn styling_animate_spring() {
    let mut ui = new_ui(None);
    let chip = Cell::new(None);
    let mut build = |ui: &mut Ui| {
        ui.view("v", 1, Size::Px(200.0), Size::Px(100.0), &mut |ui| {
            let look = Look::NONE.fill(Rgba::rgb(200, 40, 40));
            chip.set(Some(ui.node("chip".into(), Node::DEFAULT.w(Size::Px(40.0)).h(Size::Px(20.0)).look(look))));
        });
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    let chip = chip.get().expect("chip");
    let x0 = |ui: &Ui| ui.output().draw[0].instances.iter().find(|i| i.color[0] == 200).map(|i| i.rect[0]);
    check(ui.animate(&chip, Target::Offset(30.0, 0.0), Curve::Spring { omega: 30.0 }), "animate refused");
    check(ui.wants_frame(&[], 0.1), "an animation did not ask for a frame");
    let mut xs = Vec::new();
    for k in 1..=40 {
        ui.frame(&at(0.1 + 0.02 * k as f64, vec![]), &mut build);
        xs.push(x0(&ui).unwrap_or(f32::NAN));
        if ui.transitions() == 0 {
            break;
        }
    }
    check(xs.windows(2).all(|w| w[0] <= w[1]) && xs[0] > 0.0, &format!("a critically damped spring overshot or stood: {xs:?}"));
    check(ui.transitions() == 0 && *xs.last().unwrap() == 30.0, &format!("the spring did not settle on 30: {xs:?}"));
    check(!ui.wants_frame(&[], 5.0), "the gate did not idle after the spring");
    ui.destroy();
}

/// The first paint patch may occur after the UI has settled and become allocation-free.
pub fn styling_first_transition_patch_allocates_nothing() {
    let mut ui = new_ui(None);
    let node = Cell::new(None);
    let mut build = |ui: &mut Ui| {
        ui.view("v", 1, Size::Px(200.0), Size::Px(100.0), &mut |ui| {
            node.set(Some(ui.node("chip".into(), Node::DEFAULT.w_px(20.0).h_px(20.0)
                .look(Look::NONE.fill(Rgba::rgb(200, 40, 40))))));
        });
    };
    for tick in 0..4 {
        ui.frame(&at(f64::from(tick) / 10.0, vec![]), &mut build);
        ui.drawn(0);
    }
    let curve = Curve::Bezier { duration: 0.2, points: [0.0, 0.0, 1.0, 1.0] };
    assert!(ui.animate(&node.get().unwrap(), Target::Offset(10.0, 0.0), curve));
    let settled = at(0.6, vec![]);
    mem_sys::local_reset();
    ui.frame(&settled, &mut build);
    assert_eq!(mem_sys::local_alloc_count(), 0);
    assert_eq!(ui.transitions(), 0);
    assert!(ui.output().draw[0].instances.iter().any(|i| i.color[0] == 200 && i.rect[0] == 10.0));
    ui.destroy();
}

/// Shared and interleaved curves keep each tween's exact progress as time advances.
pub fn styling_interleaved_curves() {
    let mut ui = new_ui(None);
    let handles = Cell::new([None; 4]);
    let x_for = |ui: &Ui, i: usize| ui.output().draw[0].instances.iter().find(|v| v.color[0] == 10 + i as u8).unwrap().rect[0];
    let curves = [
        Curve::Bezier { duration: 1.0, points: [0.25, 0.1, 0.25, 1.0] },
        Curve::Bezier { duration: 1.0, points: [0.25, 0.1, 0.25, 1.0] },
        Curve::Bezier { duration: 1.0, points: [0.42, 0.0, 1.0, 1.0] },
        Curve::Spring { omega: 10.0 },
    ];
    let mut build = |ui: &mut Ui| {
        ui.view("v", 1, Size::Px(200.0), Size::Px(100.0), &mut |ui| {
            let mut nodes = [None; 4];
            for i in 0..4 {
                nodes[i] = Some(ui.node_keyed(int_key(123, i as i64), Node::DEFAULT.w_px(10.0).h_px(10.0).look(Look::NONE.fill(Rgba::rgb(10 + i as u8, 20, 30)))));
            }
            handles.set(nodes);
        });
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    for (h, curve) in handles.get().iter().zip(curves) {
        check(ui.animate(&h.unwrap(), Target::Offset(40.0, 0.0), curve), "animate refused");
    }
    for t in [0.2, 0.3, 0.6, 0.9] {
        ui.frame(&at(t, vec![]), &mut build);
        for (i, curve) in curves.iter().enumerate() {
            let x = x_for(&ui, i);
            check((x - 40.0 * curve.at((t - 0.1) as f32)).abs() < 0.001, "curve memo reused another curve or time");
        }
    }
    // A shared curve retargets from the currently displayed pose, even before the old run ends.
    for step in 0..6 {
        let t = 1.0 + step as f64 * 0.05;
        ui.frame(&at(t, vec![]), &mut build);
        let from: [f32; 4] = std::array::from_fn(|i| x_for(&ui, i));
        let target = if step % 2 == 0 { 10.0 } else { 60.0 };
        mem_sys::local_reset();
        for h in handles.get() { check(ui.animate(&h.unwrap(), Target::Offset(target, 0.0), curves[0]), "retarget refused"); }
        let next = t + 0.01;
        ui.frame(&at(next, vec![]), &mut build);
        if step > 0 { assert_eq!(mem_sys::local_alloc_count(), 0, "warm retarget allocated"); }
        let p = curves[0].at((next - t) as f32);
        for (i, from) in from.into_iter().enumerate() {
            let x = x_for(&ui, i);
            check((x - (from + (target - from) * p)).abs() < 0.001, "retarget reused an old progress sample");
        }
    }
    // Zero durations with opposite signs give different progress before the start time.
    ui.frame(&at(3.0, vec![]), &mut build);
    let from = [x_for(&ui, 0), x_for(&ui, 1)];
    let instant = [0.0, -0.0].map(|duration| curves[0].with_duration(duration));
    for (i, curve) in instant.into_iter().enumerate() {
        check(ui.animate(&handles.get()[i].unwrap(), Target::Offset(20.0, 0.0), curve), "animate refused");
    }
    ui.frame(&at(2.9, vec![]), &mut build);
    for (i, curve) in instant.into_iter().enumerate() {
        let expected = from[i] + (20.0 - from[i]) * curve.at(-0.1);
        check((x_for(&ui, i) - expected).abs() < 0.001, "curve memo merged signed durations");
    }
    ui.destroy();
}

/// Colour-only transitions leave unused shadow slots empty while appearing shadows retain room.
pub fn styling_transitions_keep_only_used_shadows() {
    let mut ui = new_ui(None);
    let handles = Cell::new([None; 3]);
    let mut build = |ui: &mut Ui| {
        ui.view("shadows", 1, Size::Px(300.0), Size::Px(80.0), &mut |ui| {
            handles.set(std::array::from_fn(|i| Some(ui.node_keyed(int_key(456, i as i64), Node::DEFAULT.w_px(30.0).h_px(20.0).at(i as f32 * 80.0, 0.0).look(Look::NONE.fill(Rgba::rgb(200, 40, 40)))))));
        });
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    let curve = Curve::Bezier { duration: 0.5, points: [0.25, 0.1, 0.25, 1.0] };
    for (i, h) in handles.get().into_iter().enumerate() {
        let mut look = Look::NONE.fill(Rgba::rgb(40, 40, 200));
        if i > 0 {
            look.shadows[0] = Shadow::NONE.color(Rgba::BLACK).blur(4.0);
            look.shadows[0].inner = i == 2;
        }
        assert!(ui.animate(&h.unwrap(), Target::Look(look), curve));
    }
    for tick in 0..12 {
        mem_sys::local_reset();
        ui.frame(&at(0.1 + tick as f64 * 0.03, vec![]), &mut build);
        if tick > 0 { assert_eq!(mem_sys::local_alloc_count(), 0); }
        let shadows = ui.output().draw[0].instances.iter().filter(|i| i.kind == pxui_core::draw::kind::SHADOW).count();
        assert_eq!(shadows, 2, "unused shadows must stay absent; appearing shadows need room even at zero alpha");
    }
    ui.frame(&at(0.7, vec![]), &mut build);
    assert_eq!(ui.transitions(), 0);
    for h in handles.get() { assert!(ui.animate(&h.unwrap(), Target::Look(Look::NONE.fill(Rgba::rgb(200, 40, 40))), curve)); }
    for tick in 0..12 {
        mem_sys::local_reset();
        ui.frame(&at(0.7 + tick as f64 * 0.03, vec![]), &mut build);
        assert_eq!(mem_sys::local_alloc_count(), 0);
        assert_eq!(ui.output().draw[0].instances.iter().filter(|i| i.kind == pxui_core::draw::kind::SHADOW).count(), 2, "disappearing shadows need room until the transition ends");
    }
    ui.frame(&at(1.3, vec![]), &mut build);
    assert_eq!(ui.transitions(), 0);
    assert!(!ui.output().draw[0].instances.iter().any(|i| i.kind == pxui_core::draw::kind::SHADOW));
    ui.destroy();
}

/// Text-only transitions change glyph ink without adding invisible background or shadow instances.
pub fn styling_text_transition_keeps_only_glyphs() {
    let mut ui = new_ui(None);
    let handle = Cell::new(None);
    let mut build = |ui: &mut Ui| {
        ui.view("text", 1, Size::Px(100.0), Size::Px(40.0), &mut |ui| {
            let h = ui.node("label".into(), Node::DEFAULT.w_px(80.0).h_px(20.0).look(Look::NONE.text(Rgba::rgb(200, 40, 40))));
            ui.text(&h, "AB");
            handle.set(Some(h));
        });
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    let look = Look::NONE.text(Rgba::rgb(40, 40, 200));
    assert!(ui.animate(&handle.get().unwrap(), Target::Look(look), Curve::Bezier { duration: 0.5, points: [0.25, 0.1, 0.25, 1.0] }));
    for tick in 0..12 {
        mem_sys::local_reset();
        ui.frame(&at(0.1 + tick as f64 * 0.03, vec![]), &mut build);
        if tick > 0 { assert_eq!(mem_sys::local_alloc_count(), 0); }
        let instances = &ui.output().draw[0].instances;
        assert_eq!(instances.len(), 2);
        assert!(instances.iter().all(|i| i.kind == pxui_core::draw::kind::MASK));
    }
    ui.frame(&at(0.7, vec![]), &mut build);
    assert_eq!(ui.transitions(), 0);
    assert!(ui.output().draw[0].instances.iter().all(|i| i.color == [40, 40, 200, 255]));
    ui.destroy();
}

/// Keyframes: each stop reached at its time along its segment's curve, channels kept between stops;
/// the run rests on the last stop without rebuilding its view, and a warm run allocates nothing.
pub fn styling_animate_keys() {
    let mut ui = new_ui(None);
    let chip = Cell::new(None);
    let runs = Cell::new(0);
    let mut build = |ui: &mut Ui| {
        ui.view("v", 1, Size::Px(200.0), Size::Px(100.0), &mut |ui| {
            runs.set(runs.get() + 1);
            let look = Look::NONE.fill(Rgba::rgb(200, 40, 40));
            chip.set(Some(ui.node("chip".into(), Node::DEFAULT.w(Size::Px(40.0)).h(Size::Px(20.0)).look(look))));
        });
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    let chip = chip.get().expect("chip");
    let shown = |ui: &Ui| ui.output().draw[0].instances.iter().find(|i| i.color[0] == 200).map(|i| (i.rect[0], i.color[3] as i32));
    let linear = Curve::Bezier { duration: 0.0, points: [0.0, 0.0, 1.0, 1.0] };
    let keys = [Keyframe::opacity(0.1, 0.0).curve(linear), Keyframe::opacity(0.3, 1.0).curve(linear), Keyframe::offset(0.4, 20.0, 0.0).curve(linear)];
    let built = runs.get();
    let mut t0 = 0.1;
    for round in 0..2 {
        check(ui.animate_keys(&chip, &keys, &Keyframes::DEFAULT), "animate_keys refused");
        let frames: Vec<_> = [0.05, 0.1, 0.2, 0.35, 0.5].iter().map(|dt| at(t0 + dt, vec![])).collect();
        let mut seen = Vec::with_capacity(frames.len());
        mem_sys::local_reset();
        let allocs = mem_sys::local_alloc_count();
        for f in &frames {
            ui.frame(f, &mut build);
            seen.push(shown(&ui));
        }
        let allocs = mem_sys::local_alloc_count() - allocs;
        let near = |s: Option<(f32, i32)>, x: f32, a: i32| s.is_some_and(|(sx, sa)| (sx - x).abs() < 0.01 && (sa - a).abs() <= 2);
        check(near(seen[0], 0.0, 128), &format!("halfway to transparent: {seen:?}"));
        check(seen[1].is_none_or(|(_, a)| a == 0), &format!("transparent at the first stop: {seen:?}"));
        check(near(seen[2], 0.0, 128), &format!("halfway back to opaque: {seen:?}"));
        check(near(seen[3], 10.0, 255), &format!("halfway along the offset segment, opacity kept: {seen:?}"));
        check(near(seen[4], 20.0, 255) && ui.transitions() == 0, &format!("rests on the last stop: {seen:?}"));
        check(!ui.wants_frame(&[], t0 + 1.0), "the gate did not idle after the keyframes");
        check(round == 0 || allocs == 0, &format!("a warm keyframed run allocated {allocs} times"));
        // the next run starts where this one rested: back to 0 first
        ui.animate(&chip, Target::Offset(0.0, 0.0), Curve::Bezier { duration: 0.0, points: [0.0, 0.0, 1.0, 1.0] });
        ui.frame(&at(t0 + 0.6, vec![]), &mut build);
        t0 += 0.6;
    }
    check(runs.get() == built, "keyframes rebuilt the view");
    ui.destroy();
}

/// Animated independent axes preserve the anchor, nested hit/accessible geometry and manual transforms.
pub fn styling_animate_scale() {
    let mut ui = new_ui(None);
    ui.set_a11y(true);
    let (outer, button, flat, clicks) = (Cell::new(None), Cell::new(None), Cell::new(None), Cell::new(0));
    let mut build = |ui: &mut Ui| {
        let v = ui.view("outer", 1, Size::Px(100.0), Size::Px(80.0), &mut |ui| {
            let inner = ui.view("inner", 1, Size::Px(50.0), Size::Px(40.0), &mut |ui| {
                let b = ui.node("button".into(), Node::DEFAULT.flags(Flags::CLICKABLE).role(Role::Button).w(Size::Px(20.0)).h(Size::Px(10.0)).look(Look::NONE.fill(Rgba::rgb(9, 9, 9))));
                ui.a11y_name(&b, "Scaled");
                if ui.signal_owned(&b).clicked { clicks.set(clicks.get() + 1); }
                button.set(Some(b));
            });
            ui.node_mut(&inner).at = Some((20.0, 10.0)).into();
        });
        ui.node_mut(&v).at = Some((60.0, 40.0)).into();
        outer.set(Some(v));
        flat.set(Some(ui.view_flat("flat", 1, Size::Px(1.0), Size::Px(1.0), &mut |_| {})));
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    let (outer, button, flat) = (outer.get().unwrap(), button.get().unwrap(), flat.get().unwrap());
    let linear = Curve::Bezier { duration: 0.2, points: [0.0, 0.0, 1.0, 1.0] };
    let instant = Curve::Steps { duration: 0.0, count: 1 };
    let near = |a: Rect, b: Rect| [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h].iter().all(|d| d.abs() < 0.002);
    let shown = |ui: &Ui, expected: Rect| {
        let actual = ui.rect(&button);
        assert!(near(actual, expected), "rect {actual:?}, expected {expected:?}");
        let tree = ui.output().a11y;
        let accessible = tree.nodes.iter().find(|n| tree.str(n.name) == "Scaled").unwrap().rect;
        assert!(near(accessible, expected), "accessible rect {accessible:?}, expected {expected:?}");
        let out = ui.output();
        let i = out.draw[0].instances.iter().find(|i| i.color[0] == 9).unwrap();
        let e = out.views.iter().find(|(id, _)| *id == i.view).unwrap().1;
        let map = |x: f32, y: f32| {
            let (x, y) = (x + e.offset[0] - e.pivot[0], y + e.offset[1] - e.pivot[1]);
            let [a, b, c, d] = e.transform;
            (e.pivot[0] + e.scale * (a * x + b * y), e.pivot[1] + e.scale * (c * x + d * y))
        };
        let corners = [(i.rect[0], i.rect[1]), (i.rect[2], i.rect[1]), (i.rect[0], i.rect[3]), (i.rect[2], i.rect[3])].map(|(x, y)| map(x, y));
        let low = corners.iter().fold((f32::INFINITY, f32::INFINITY), |a, b| (a.0.min(b.0), a.1.min(b.1)));
        let high = corners.iter().fold((f32::NEG_INFINITY, f32::NEG_INFINITY), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        assert!(near(Rect::new(low.0, low.1, high.0 - low.0, high.1 - low.1), expected), "painter corners {corners:?}");
    };
    let target = Target::Scale { x: 2.0, y: 0.5, anchor: (1.0, 1.0) };
    assert!(!ui.animate(&button, target, linear) && !ui.animate(&flat, target, linear));
    let key = Keyframe::scale(0.2, 2.0, 0.5).anchor(1.0, 1.0).curve(linear);
    assert!(!ui.animate_keys(&button, &[key], &Keyframes::DEFAULT) && !ui.animate_keys(&flat, &[key], &Keyframes::DEFAULT));
    assert!(ui.animate(&outer, target, linear));
    ui.frame(&at(0.2, vec![]), &mut build);
    shown(&ui, Rect::new(40.0, 67.5, 30.0, 7.5));
    assert_eq!(ui.transitions(), 1);
    ui.frame(&at(0.3, vec![]), &mut build);
    shown(&ui, Rect::new(0.0, 85.0, 40.0, 5.0));
    assert_eq!(ui.transitions(), 0);
    assert!(!ui.wants_frame(&[], 0.31));
    ui.frame(&at(0.4, vec![press((10, 87)), release((10, 87))]), &mut build);
    assert_eq!(clicks.get(), 1);
    ui.frame(&at(0.5, vec![press((90, 55)), release((90, 55))]), &mut build);
    assert_eq!(clicks.get(), 1);
    assert!(ui.animate(&outer, Target::Scale { x: 0.0, y: 1.0, anchor: (0.0, 0.0) }, instant));
    ui.frame(&at(0.6, vec![]), &mut build);
    ui.frame(&at(0.7, vec![press((60, 55)), release((60, 55))]), &mut build);
    assert_eq!(clicks.get(), 1, "a collapsed scale cannot be hit");
    assert!(ui.animate(&outer, Target::Scale { x: -1.0, y: 1.0, anchor: (0.0, 0.0) }, instant));
    ui.frame(&at(0.8, vec![]), &mut build);
    shown(&ui, Rect::new(20.0, 50.0, 20.0, 10.0));
    ui.frame(&at(0.9, vec![press((30, 55)), release((30, 55))]), &mut build);
    assert_eq!(clicks.get(), 2, "a reflected scale keeps inverse hit testing");
    ui.view_transform(&outer, 1.5, [0.0, -1.0, 1.0, 0.0], (0.0, 0.0));
    assert!(ui.animate(&outer, Target::Scale { x: 2.0, y: 0.5, anchor: (0.0, 0.0) }, instant));
    ui.frame(&at(1.0, vec![]), &mut build);
    shown(&ui, Rect::new(0.0, 55.0, 30.0, 15.0));
    ui.destroy();
}

/// A wiped view: its entry's clip opens from nothing shown, moves with the view and lets go of it at rest.
pub fn styling_view_reveal_wipes() {
    let mut ui = new_ui(None);
    let view = Cell::new(None);
    let mut build = |ui: &mut Ui| {
        view.set(Some(ui.view("v", 1, Size::Px(100.0), Size::Px(50.0), &mut |ui| {
            ui.node("chip".into(), Node::DEFAULT.w(Size::Px(100.0)).h(Size::Px(50.0)).look(Look::NONE.fill(Rgba::rgb(9, 9, 9))));
        })));
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    let v = view.get().unwrap();
    let whole = ui.output().views[0].1.clip;
    let linear = Curve::Bezier { duration: 0.0, points: [0.0, 0.0, 1.0, 1.0] };
    let keys = [Keyframe::reveal(0.0, [0.0, 0.0, 1.0, 0.0]), Keyframe::offset(0.0, 20.0, 0.0), Keyframe::reveal(0.2, [0.0; 4]).curve(linear), Keyframe::offset(0.2, 0.0, 0.0).curve(linear)];
    assert!(ui.animate_keys(&v, &keys, &Keyframes::DEFAULT));
    ui.frame(&at(0.0, vec![]), &mut build);
    assert!(ui.wants_frame(&[], 0.01), "a view with nothing shown yet still opens");
    ui.frame(&at(0.1, vec![]), &mut build);
    let clip = ui.output().views[0].1.clip;
    assert!((clip[2] - clip[0] - 50.0).abs() <= 1.0, "half open: {clip:?}");
    ui.frame(&at(0.3, vec![]), &mut build);
    assert_eq!((ui.output().views[0].1.clip, ui.transitions()), (whole, 0));
    ui.destroy();
}

/// A scaled view: its entry carries the transform, and hit testing goes through the inverse.
pub fn styling_view_transform_hits() {
    let mut ui = new_ui(None);
    let (view, clicked) = (Cell::new(None), Cell::new(false));
    let mut build = |ui: &mut Ui| {
        view.set(Some(ui.view("v", 1, Size::Px(100.0), Size::Px(50.0), &mut |ui| {
            let h = ui.node("chip".into(), Node::DEFAULT.flags(Flags::CLICKABLE).w(Size::Px(40.0)).h(Size::Px(20.0)).look(Look::NONE.fill(Rgba::rgb(9, 9, 9))));
            clicked.set(clicked.get() || ui.signal_owned(&h).clicked);
        })));
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.view_transform(&view.get().unwrap(), 2.0, [1.0, 0.0, 0.0, 1.0], (0.0, 0.0));
    let entry = ui.output().views.iter().find(|(i, _)| *i != 0).map(|(_, e)| *e).expect("an entry");
    check(entry.scale == 2.0 && entry.pivot == [0.0, 0.0], &format!("the entry lost the transform: {entry:?}"));
    ui.frame(&at(0.1, vec![press((60, 30)), release((60, 30))]), &mut build);
    check(clicked.get(), "a click on the scaled chip (60, 30) missed");
    clicked.set(false);
    ui.frame(&at(0.2, vec![press((90, 45)), release((90, 45))]), &mut build);
    check(!clicked.get(), "a click past the scaled chip hit it");
    ui.view_scale(&view.get().unwrap(), 1.0);
    ui.frame(&at(0.3, vec![press((60, 30)), release((60, 30))]), &mut build);
    check(!clicked.get(), "an unscaled chip took a click at (60, 30)");
    ui.destroy();
}

/// Nested views inherit the transform of the views around them: a button in a view inside a scaled
/// and offset view is drawn, hit, reported by `rect` and damaged where the composed transform puts
/// it; opacity composes too.
pub fn styling_nested_view_transform() {
    let mut ui = new_ui(None);
    let (outer, btn, clicked) = (Cell::new(None), Cell::new(None), Cell::new(0));
    let mut build = |ui: &mut Ui| {
        outer.set(Some(ui.view("outer", 1, Size::Px(200.0), Size::Px(150.0), &mut |ui| {
            ui.view("inner", 1, Size::Px(100.0), Size::Px(60.0), &mut |ui| {
                let h = ui.node("btn".into(), Node::DEFAULT.flags(Flags::CLICKABLE).w(Size::Px(40.0)).h(Size::Px(20.0)).at(10.0, 10.0).look(Look::NONE.fill(Rgba::rgb(9, 9, 9))));
                btn.set(Some(h));
                if ui.signal_owned(&h).clicked {
                    clicked.set(clicked.get() + 1);
                }
            });
        })));
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    ui.frame(&at(0.1, vec![]), &mut build);
    let (outer, btn) = (outer.get().unwrap(), btn.get().unwrap());
    // twice the size about the outer view's corner, after moving it by (30, 20); half as opaque
    ui.view_offset(&outer, 30.0, 20.0);
    ui.view_transform(&outer, 2.0, [1.0, 0.0, 0.0, 1.0], (0.0, 0.0));
    ui.view_opacity(&outer, 0.5);
    let drawn = Rect::new(50.0, 40.0, 80.0, 40.0);
    let r = ui.rect(&btn);
    check(r == drawn, &format!("rect {r:?}, drawn at {drawn:?}"));
    // the painter's entry for the button's instance maps its rect to the drawn one
    let out = ui.output();
    let i = out.draw[0].instances.iter().find(|i| i.color[0] == 9).copied().expect("the button's instance");
    let e = out.views.iter().find(|(k, _)| *k == i.view).map(|(_, e)| *e).expect("its entry");
    let map = |x: f32, y: f32| {
        let (px, py) = (x + e.offset[0] - e.pivot[0], y + e.offset[1] - e.pivot[1]);
        let [a, b, c, d] = e.transform;
        (e.pivot[0] + e.scale * (a * px + b * py), e.pivot[1] + e.scale * (c * px + d * py))
    };
    let (p0, p1) = (map(i.rect[0], i.rect[1]), map(i.rect[2], i.rect[3]));
    let close = |a: f32, b: f32| (a - b).abs() < 0.01;
    check(close(p0.0, 50.0) && close(p0.1, 40.0) && close(p1.0, 130.0) && close(p1.1, 80.0), &format!("the painter shows the button at {p0:?} to {p1:?}"));
    check((e.opacity - 0.5).abs() < 1e-6, &format!("the inner entry's opacity {}", e.opacity));
    // a patch damages the drawn rectangle (the host drew the moved view first)
    ui.drawn(0);
    check(ui.patch_fill(&btn, Rgba::rgb(9, 9, 10)), "patch refused");
    let d = ui.output().damage.bounds().expect("a patch damages");
    check(d.x <= 50.0 && d.y <= 40.0 && d.x + d.w >= 130.0 && d.y + d.h >= 80.0 && d.w <= 82.0 && d.h <= 42.0, &format!("damage {d:?}, drawn at {drawn:?}"));
    // a click where it is drawn, outside where layout put it, hits it; one where layout put it misses
    ui.frame(&at(0.2, vec![press((120, 70)), release((120, 70))]), &mut build);
    check(clicked.get() == 1, "a click on the drawn button missed");
    ui.frame(&at(0.3, vec![press((45, 35)), release((45, 35))]), &mut build);
    check(clicked.get() == 1, "a click where layout put the button hit it");
    ui.destroy();
}

/// A backdrop blur is a plain record the host fulfils: the view's shown rectangle, its sigma and where
/// its run starts in its layer.
pub fn styling_backdrop_blur_record() {
    let mut ui = new_ui(None);
    let view = Cell::new(None);
    let under = Cell::new(None);
    let mut build = |ui: &mut Ui| {
        let node = Node::DEFAULT.w(Size::Px(10.0)).h(Size::Px(30.0)).look(Look::NONE.fill(Rgba::rgb(1, 2, 3)));
        under.set(Some(ui.node("under".into(), node)));
        view.set(Some(ui.view("glass", 1, Size::Px(120.0), Size::Px(40.0), &mut |ui| {
            ui.node("pane".into(), Node::DEFAULT.w(Size::Px(120.0)).h(Size::Px(40.0)).look(Look::NONE.fill(Rgba::rgba(255, 255, 255, 80))));
        })));
    };
    ui.frame(&at(0.0, vec![]), &mut build);
    check(ui.output().blurs.is_empty(), "a blur nobody asked for");
    ui.view_backdrop_blur(&view.get().unwrap(), 6.0);
    ui.frame(&at(0.1, vec![]), &mut build);
    let blurs = ui.output().blurs.to_vec();
    check(blurs.len() == 1 && blurs[0].sigma == 6.0 && blurs[0].saturation == 1.0 && blurs[0].rect == Rect::new(0.0, 30.0, 120.0, 40.0), &format!("blur record {blurs:?}"));
    let layer = &ui.output().draw[blurs[0].layer];
    check(blurs[0].at_instance >= 1 && layer.instances[blurs[0].at_instance as usize].color == [255, 255, 255, 80], "the blur does not start at the view's run");
    ui.drawn(0);
    assert!(ui.patch_fill(&under.get().unwrap(), Rgba::WHITE));
    let damage = ui.output().damage;
    assert!(damage.covers(blurs[0].rect), "a change above the blur touched its sampling footprint");
    ui.drawn(0);
    ui.view_offset(&view.get().unwrap(), 10.0, 0.0);
    check(ui.output().blurs[0].rect == Rect::new(10.0, 30.0, 120.0, 40.0), "the blur did not follow the view");
    ui.view_backdrop_saturation(&view.get().unwrap(), 0.9);
    check(ui.output().blurs[0].saturation == 0.9, "the blur did not update saturation");
    assert!(ui.output().damage.covers(ui.output().blurs[0].rect));
    for invalid in [-1.0, f32::NAN, f32::INFINITY] {
        ui.view_backdrop_saturation(&view.get().unwrap(), invalid);
        check(ui.output().blurs[0].saturation == 0.9, "invalid saturation changed the view");
    }
    ui.frame(&at(0.2, vec![]), &mut build);
    check(ui.output().blurs[0].saturation == 0.9, "retained view lost saturation");
    ui.destroy();
}

/// Images fit and nine-slice through the painter, and an icon is one glyph of a named font.
pub fn styling_images_and_icons() {
    let mut ui = new_ui(None);
    let image = Image { handle: std::rc::Rc::new(7u8), width: 64, height: 32, alpha: 0 };
    for k in 0..2 {
        let image = image.clone();
        ui.frame(&at(k as f64, vec![]), &mut |ui| {
            let b = ui.node("art".into(), Node::DEFAULT.w(Size::Px(100.0)).h(Size::Px(100.0)));
            let image = image.clone();
            ui.canvas(&b, move |p, r| {
                p.image_fit(r.x, r.y, r.w, r.h, &image, Fit::Contain, Rgba::WHITE);
                p.image_nine(r.x, r.y, r.w, r.h, &image, [8.0, 8.0, 8.0, 8.0], Rgba::rgba(255, 255, 255, 128));
                check(p.icon((0.0, 0.0), 0, 13.0, '\u{2192}', Rgba::BLACK) > 0.0, "an icon with no advance");
            });
        });
    }
    let layer = &ui.output().draw[0];
    let images: Vec<_> = layer.instances.iter().filter(|i| i.kind == pxui_core::draw::kind::IMAGE).collect();
    check(images.len() == 10, &format!("{} image instances, not 1 fitted and 9 sliced", images.len()));
    check(images[0].rect == [0.0, 25.0, 100.0, 75.0], &format!("contain placed the image at {:?}", images[0].rect));
    check(images[1..].iter().all(|i| i.color == [255, 255, 255, 128]), "the slices lost their tint");
    check(layer.breaks.first().is_some_and(|b| b.image == 0) && layer.images.len() == 1, "one break to the image");
    check(layer.instances.iter().any(|i| i.kind == pxui_core::draw::kind::MASK), "the icon drew no glyph");
    ui.destroy();
}

/// `theme::Watch` reports a changed file once, reads nothing before its poll is due.
fn styling_theme_watch() {
    let dir = std::env::temp_dir().join(format!("pxui-watch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.theme");
    std::fs::write(&path, "row_h = 24\n").unwrap();
    let mut w = pxui_core::theme::Watch::new(&path, 1.0);
    check(!w.poll(0.0) && w.next_poll() == 1.0, "an unchanged file reported a change");
    let f = std::fs::File::options().write(true).open(&path).unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
    check(!w.poll(0.5), "a poll before it was due read the file");
    check(w.poll(1.0) && !w.poll(2.0), "a change was missed or reported twice");
    std::fs::remove_dir_all(&dir).unwrap();
}

pub const CASES: &[(&str, fn())] = &[
    ("styling_interleaved_curves", styling_interleaved_curves),
    ("styling_text_transition_keeps_only_glyphs", styling_text_transition_keeps_only_glyphs),
    ("styling_transitions_keep_only_used_shadows", styling_transitions_keep_only_used_shadows),
    ("styling_animate_scale", styling_animate_scale),
    ("styling_theme_watch", styling_theme_watch),
    ("styling_view_reveal_wipes", styling_view_reveal_wipes),
    ("styling_view_transform_hits", styling_view_transform_hits),
    ("styling_backdrop_blur_record", styling_backdrop_blur_record),
    ("styling_images_and_icons", styling_images_and_icons),
    ("styling_theme_file_round_trip", styling_theme_file_round_trip),
    ("styling_theme_file_errors", styling_theme_file_errors),
    ("styling_themed_scope", styling_themed_scope),
    ("styling_variant_states", styling_variant_states),
    ("styling_transition_without_rebuild", styling_transition_without_rebuild),
    ("styling_reduced_motion", styling_reduced_motion),
    ("styling_theme_swap_transition", styling_theme_swap_transition),
    ("styling_theme_swap_uses_the_look_at_the_swap", styling_theme_swap_uses_the_look_at_the_swap),
    ("styling_animate_spring", styling_animate_spring),
    ("styling_first_transition_patch_allocates_nothing", styling_first_transition_patch_allocates_nothing),
    ("styling_colour_token_looks", styling_colour_token_looks),
    ("styling_animate_keys", styling_animate_keys),
    ("styling_nested_view_transform", styling_nested_view_transform),
];
