//! The gate for docs/text-weight.md: text has the weight that macOS gives it, measured as its ink. Do not relax it to make text
//! thinner: that weight was lost once, on 9 December 2026, by a change that took it for darkening.
use pxui::{Label, Text, Ui, UiDesc};

const TEXT: &str = "Hamburgefonstiv 0123";
/// Pixels an em, then the summed 8-bit coverage of `TEXT` as CoreText of macOS 27.0.1 draws it with font smoothing: black on white,
/// white on black. Without smoothing CoreText has 12 to 15 % less ink in black, and 12 to 33 % less in white.
type Row = (f32, u32, u32);
const INTER: [Row; 7] = [
    (12.0, 92_896, 116_557), (14.0, 126_363, 158_741), (18.0, 209_106, 262_724), (23.1, 346_436, 410_131),
    (28.0, 510_344, 574_324), (40.0, 1_046_815, 1_092_301), (64.0, 2_594_124, 2_594_124),
];
const PRAGMASEVKA: [Row; 7] = [
    (12.0, 89_836, 109_796), (14.0, 120_635, 149_593), (18.0, 194_049, 236_817), (23.1, 327_922, 388_948),
    (28.0, 481_705, 543_313), (40.0, 983_258, 1_026_547), (64.0, 2_443_892, 2_443_892),
];

#[test]
fn text_has_the_ink_that_coretext_gives_it() {
    let inter: &[u8] = include_bytes!("../../../../assets/fonts/Inter-Regular.ttf");
    let ui = Ui::new(&UiDesc::DEFAULT).unwrap();
    let mut pixels = Vec::new();
    for (name, font, rows) in [("Inter", inter, INTER), ("Pragmasevka", pxui::pragmasevka(), PRAGMASEVKA)] {
        let mut text = Text::new(&[font]).unwrap();
        for (size, black, white) in rows {
            let style = ui.resolve(&Label::BODY.size(size).weight(400));
            // The curve that thickens light ink stops short of CoreText's outline by up to 5 % in a line.
            for (ink, expected, least) in [(0, black, 0.97), (255, white, 0.93)] {
                text.rasterize_rgba(TEXT, &style, 0.0, 1.0, [ink, ink, ink, 255], &mut pixels).unwrap();
                let found: u32 = pixels.chunks_exact(4).map(|p| u32::from(p[3])).sum();
                let ratio = f64::from(found) / f64::from(expected);
                println!("{name} {size} px in {ink}: {ratio:.3}");
                assert!((least..=1.03).contains(&ratio), "{name} at {size} px in {ink}: {ratio:.3} of CoreText's ink");
            }
        }
    }
}
