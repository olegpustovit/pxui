//! PXUI dependency policy: the rules about this repository's own crates. The engine in main.rs is the
//! one Rays uses (tools/gate there); only this file differs.
use std::collections::{HashMap, HashSet};

pub const TIERS: &[&str] = &["public", "private", "open", "host"];

pub fn tier_allows(from_tier: &str, from_crate: &str, to_tier: &str, to_crate: &str, optional: bool, static_feature: bool) -> bool {
    match from_tier {
        "public" => to_tier == "public" || (from_crate == "pxui" && to_tier == "private" && to_crate == "pxui_abi" && optional && static_feature),
        "private" => to_tier == "private" || to_tier == "open" || (to_tier == "public" && to_crate == "pxui_types"),
        "open" => to_tier == "open",
        "host" => to_tier == "public" || to_tier == "open",
        _ => false,
    }
}

/// Helper leaves any product crate may name.
pub const HELPER_LEAVES: [&str; 1] = ["cfmt"];
/// Leaves a crate may name directly when its allowed dependencies reach them.
pub const OCAML_LEAVES: [&str; 1] = ["input"];

/// Direct production edges. Sys crates own their native ABI bridges.
pub fn direct_allowlist() -> HashMap<&'static str, &'static [&'static str]> {
    HashMap::from([
        ("cfmt", &[][..]),
        ("native_layer_token_sys", &[][..]),
        ("mem_sys", &[][..]),
        ("input", &[][..]),
        ("font_sys", &[][..]),
        ("file_access_sys", &[][..]),
        ("secure_input_sys", &[][..]),
        ("sdl3_sys", &["native_layer_token_sys", "file_access_sys", "secure_input_sys"][..]),
        ("sdl3", &["sdl3_sys", "native_layer_token_sys"][..]),
        ("metal_sys", &["ogpu_core", "native_layer_token_sys"][..]),
        ("vulkan_sys", &["ogpu_core"][..]),
        ("ogpu_core", &["native_layer_token_sys"][..]),
        ("ogpu_mock", &["ogpu_core"][..]),
        ("ogpu_metal", &["ogpu_core", "metal_sys", "native_layer_token_sys"][..]),
        ("ogpu_vulkan", &["ogpu_core", "vulkan_sys", "native_layer_token_sys"][..]),
        // Plain data in (input), a draw list out.
        ("pxui_core", &["input", "cfmt", "pxui_text", "pxui_types"][..]),
        ("pxui_text", &["pxui_types", "font_sys"][..]),
        // The UI painter: the portable GPU API and PXUI's draw list.
        ("pxui_render", &["ogpu_core", "pxui_core", "pxui_types"][..]),
        // The window hosts are leaves: SDL, the input types and the native layer token.
        ("pxui_sdl", &["sdl3", "input", "native_layer_token_sys"][..]),
        ("pxui_host", &["pxui", "pxui_sdl", "pxui_wayland", "pxui_drm", "file_access_sys", "secure_input_sys", "input", "mem_sys", "ogpu_core", "ogpu_metal", "ogpu_vulkan", "metal_sys"][..]),
        // pxui_wayland links libwayland-client, libxkbcommon and (file dialogs through the desktop portal) libdbus-1
        // through its own C shims, like pxui_atspi.
        ("pxui_wayland", &["input", "native_layer_token_sys", "file_access_sys"][..]),
        ("pxui_drm", &["input", "ogpu_core"][..]),
        // The Linux AT-SPI2 bridge: libdbus-1 through its own C shim, over pxui's accessibility tree.
        ("pxui_atspi", &["pxui_core", "pxui_types"][..]),
        ("pxui_abi", &[][..]),
        ("pxui_dylib", &[][..]),
        ("pxui_types", &[][..]),
        // The public wrapper names only the public types; the optional static link is a package-level edge below.
        ("pxui", &["pxui_types"][..]),
        // The kit gallery app: the engine, the painter and the platform's window host and GPU backend.
        // The cross-ABI checks: a tool, so it names the private crates the public ones must not.
        // The direct-engine build of the gallery pages for the A7 bench: a tool, so it names the private engine.
        ("abi_bench", &["pxui_core", "pxui_types"][..]),
        ("abi_equal", &["input", "mem_sys", "pxui", "pxui_core", "pxui_types"][..]),
        ("pxui_gallery", &["pxui", "pxui_host", "input", "mem_sys", "ogpu_core", "pxui_types", "ogpu_metal", "ogpu_vulkan", "pxui_sdl", "pxui_wayland"][..]),
    ])
}

/// Package-specific dependency policy for packages whose library crate names collide.
pub fn package_allowlist() -> HashMap<&'static str, &'static [&'static str]> {
    HashMap::from([
        // The public wrapper's optional static link points at the cdylib whose crate name is `pxui`.
        ("pxui", &["pxui", "pxui_types"][..]),
        // libpxui: the exports of pxui_abi (crate name `pxui`) as one C library
        ("pxui_dylib", &["pxui"][..]),
        ("pxui_abi", &["input", "mem_sys", "pxui_core", "pxui_render", "pxui_types", "pxui_text", "pxui_atspi", "ogpu_core", "ogpu_metal", "ogpu_vulkan"][..]),
    ])
}

pub fn local_workspace_only() -> HashSet<&'static str> {
    HashSet::new()
}

pub fn forbidden_reaches() -> HashMap<String, HashSet<String>> {
    let mut rules: HashMap<String, HashSet<String>> = HashMap::new();
    let mut forbid = |library: &str, names: &[&str]| {
        rules.entry(library.to_owned()).or_default().extend(names.iter().map(|name| (*name).to_owned()));
    };
    // GPU backends know nothing about windows, the UI or each other.
    for library in ["ogpu_core", "ogpu_mock", "metal_sys", "vulkan_sys", "ogpu_metal", "ogpu_vulkan"] {
        forbid(library, &["sdl3", "sdl3_sys", "pxui_core", "pxui_text", "pxui_render", "pxui_sdl", "pxui_wayland", "pxui_atspi"]);
    }
    forbid("pxui_sdl", &["ogpu_core"]);
    forbid("pxui_wayland", &["sdl3", "pxui_sdl", "ogpu_core", "pxui_core", "pxui_render"]);
    forbid("pxui_atspi", &["sdl3", "pxui_sdl", "pxui_wayland", "ogpu_core", "pxui_render"]);
    forbid("pxui_core", &["sdl3", "ogpu_core"]);
    forbid("pxui_render", &["sdl3", "metal_sys", "vulkan_sys", "ogpu_metal", "ogpu_vulkan", "ogpu_mock", "mem_sys"]);
    rules
}

/// External crates a package may name (package, dependency); `cc` is allowed everywhere as a build dependency.
// Reuse cosmic-text's Swash rasterizer with an engine-owned output buffer, and Swash's skrifa for the COLR version 1 glyphs it cannot draw.
pub const EXTERNAL_CRATES: &[(&str, &str)] = &[("pxui_text", "cosmic-text"), ("pxui_text", "swash"), ("pxui_text", "skrifa")];

/// Direct edges that are forbidden outright (from, to, reason).
pub const NO_DIRECT: &[(&str, &str, &str)] = &[];

/// Crates whose tests (dev dependencies) may not reach the window host or SDL either.
pub const TESTS_INCLUDED: &[&str] = &["pxui_core", "pxui_text", "pxui_render"];
pub const TESTS_INCLUDED_FORBIDDEN: &[&str] = &["sdl3", "sdl3_sys", "pxui_sdl"];

/// Doctests of the public API run with the docs checks, one `cargo t -p <package> --doc` run per top-level module of
/// the source directory (package, source directory): a whole-crate run exceeds the runner's 60 s limit.
pub const DOCS_CHECKS: &[(&str, &str)] = &[("pxui_types", "crates/public/pxui_types/src"), ("pxui", "crates/public/pxui/src")];

/// Crates besides `*_sys` that may use `unsafe`.
pub const UNSAFE_CRATES: &[&str] = &["pxui_drm", "pxui_wayland", "pxui_atspi"]; // own their C shims (Wayland, libdbus-1) and the extern blocks over them, like *_sys crates

/// Files besides those of `UNSAFE_CRATES` that may use `unsafe`, each with its reason.
pub const UNSAFE_FILES: &[(&str, &str)] = &[
    ("crates/public/pxui_types/src/ffi.rs", "Strided reads a caller-owned {ptr, len, stride} span: the one unsafe stepping reader the library, the wrapper and the AT-SPI bridge share"),
    ("crates/private/pxui_abi/src/lib.rs", "the stable ABI requires an unmangled C symbol export"),
    ("crates/private/pxui_abi/src/macros.rs", "the export macro declares the unmangled C symbols and wraps each body against unwinding"),
    ("crates/private/pxui_abi/src/trusted.rs", "the entries the static wrapper calls without the C checks: raw handles in, the same bodies the exports run"),
    ("crates/private/pxui_abi/src/state.rs", "the Ui handle's shared state and the helpers that decode caller-owned C pointers"),
    ("crates/private/pxui_abi/src/ui.rs", "creates and frees the Ui and decodes caller-owned frame, theme and event buffers at the C ABI boundary"),
    ("crates/private/pxui_abi/src/painters.rs", "waiting threads run a borrowed closure: the job is taken back before the borrow ends, as std's scoped threads do"),
    ("crates/private/pxui_abi/src/safety.rs", "tests the exports through raw C handles"),
    ("crates/private/pxui_abi/src/fuzz.rs", "calls every export through raw C handles with garbage arguments"),
    ("crates/private/pxui_core/src/arena.rs", "frame bump arena: canvas closures are written into raw bytes and called through type-erased records"),
    ("crates/private/pxui_render/src/lib.rs", "writes instance bytes into the host-mapped upload ring and views instance structs as bytes"),
    ("crates/private/pxui_abi/src/a11y.rs", "validates and translates caller-owned C ABI pointers at the PXUI FFI boundary"),
    ("crates/private/pxui_abi/src/a11y_state.rs", "validates and translates caller-owned C ABI pointers at the PXUI FFI boundary"),
    ("crates/private/pxui_abi/src/collections.rs", "validates borrowed collection spans and invokes C ABI callbacks"),
    ("crates/private/pxui_abi/src/composite.rs", "validates callback contexts and marshals composite UI data at the C ABI boundary"),
    ("crates/private/pxui_abi/src/image.rs", "validates borrowed GPU image descriptors at the C ABI boundary"),
    ("crates/private/pxui_abi/src/interaction.rs", "validates caller-owned event and output buffers at the C ABI boundary"),
    ("crates/private/pxui_abi/src/kit.rs", "validates callback contexts and caller-owned buffers at the C ABI boundary"),
    ("crates/private/pxui_abi/src/node.rs", "validates C node descriptors and caller-owned strings at the C ABI boundary"),
    ("crates/private/pxui_abi/src/overlays.rs", "validates borrowed overlay strings and callback contexts at the C ABI boundary"),
    ("crates/private/pxui_abi/src/paint.rs", "validates opaque C paint handles and callback contexts at the C ABI boundary"),
    ("crates/private/pxui_abi/src/style.rs", "validates borrowed style descriptors at the C ABI boundary"),
    ("crates/private/pxui_abi/src/text.rs", "validates C text handles and callback contexts at the C ABI boundary"),
    ("crates/private/pxui_abi/src/text_inputs.rs", "validates caller-owned text and callback pointers at the C ABI boundary"),
    ("crates/private/pxui_abi/src/text_width.rs", "validates borrowed text descriptors at the C ABI boundary"),
    ("crates/private/pxui_abi/src/theme.rs", "validates borrowed theme descriptors at the C ABI boundary"),
    ("crates/private/pxui_abi/src/widgets.rs", "validates borrowed widget descriptors and callback contexts at the C ABI boundary"),
    ("crates/public/pxui/src/a11y.rs", "calls the private C ABI through validated safe wrapper methods"),
    ("crates/public/pxui/src/a11y_state.rs", "calls the private C ABI through validated safe wrapper methods"),
    ("crates/public/pxui/src/collections.rs", "calls the private C ABI and passes stack callback contexts with bounded lifetimes"),
    ("crates/public/pxui/src/composite.rs", "calls the private C ABI and contains callback panics before returning to C"),
    ("crates/public/pxui/src/image.rs", "calls the private C ABI with caller-owned GPU image descriptors"),
    ("crates/public/pxui/src/interaction.rs", "calls the private C ABI through safe wrapper methods"),
    ("crates/public/pxui/src/kit.rs", "calls the private C ABI and contains callback panics before returning to C"),
    ("crates/public/pxui/src/lib.rs", "calls the private C ABI through safe wrapper methods and owns opaque handles"),
    ("crates/public/pxui/src/node.rs", "calls the private C ABI through safe wrapper methods"),
    ("crates/public/pxui/src/overlays.rs", "calls the private C ABI and contains callback panics before returning to C"),
    ("crates/public/pxui/src/paint.rs", "calls the private C ABI and contains callback panics before returning to C"),
    ("crates/public/pxui/src/style.rs", "calls the private C ABI through safe wrapper methods"),
    ("crates/public/pxui/src/text.rs", "calls the private text C ABI through safe wrapper methods"),
    ("crates/public/pxui/src/text_inputs.rs", "calls the private C ABI and validates callback inputs"),
    ("crates/public/pxui/src/text_width.rs", "calls the private C ABI through safe wrapper methods"),
    ("crates/public/pxui/src/widgets.rs", "calls the private C ABI through safe wrapper methods"),
    ("crates/private/pxui_abi/src/ui_state.rs", "validates borrowed strings and caller-owned output pointers at the C ABI boundary"),
    ("crates/private/pxui_abi/src/box_ops.rs", "validates box descriptors, borrowed strings, callback contexts and caller-owned outputs at the C ABI boundary"),
    ("crates/private/pxui_abi/src/bodies.rs", "routes the app's widget bodies: trampolines fill the C records, slots lend the caller's content, validated at the C ABI boundary"),
    ("crates/public/pxui/src/bodies.rs", "calls the private C ABI to register typed bodies and contains their panics before returning to C"),
    ("crates/public/pxui/src/macros.rs", "the library! macro declares the extern block that links libpxui"),
    ("crates/private/pxui_abi/src/kit_ext.rs", "validates widget descriptors, borrowed strings, callback contexts and caller-owned outputs at the C ABI boundary"),
    ("crates/public/pxui/src/kit_ext.rs", "calls the private C ABI, passes stack callback contexts and reads borrowed library strings"),
    ("crates/public/pxui/src/theme_scope.rs", "calls the private C ABI and owns the opaque theme handle"),
    ("crates/private/pxui_abi/src/renderer.rs", "adopts the app's native GPU handles, validates caller-owned descriptors and records into the app's command buffer at the C ABI boundary"),
    ("crates/public/pxui_types/src/shape.rs", "stores instances into the library's span of layer storage"),
    ("crates/public/pxui_types/src/layout.rs", "a grid holds its tracks as pointer and length so a node is the same bytes in C; only Grid::new makes one, from 'static slices"),
    ("crates/public/pxui/src/ui_state.rs", "calls the private C ABI through safe wrapper methods"),
    ("crates/public/pxui/src/box_ops.rs", "calls the private C ABI, boxes the hit closure behind its callback and reads borrowed library strings"),
    ("crates/open/ogpu_core/src/backend.rs", "validates and adopts raw native GPU handles at the explicit backend bridge"),
    ("crates/open/ogpu_metal/src/native/pipeline.rs", "calls Metal pipeline functions through the native backend wrapper"),
    ("crates/open/ogpu_metal/src/native/resource.rs", "calls Metal resource functions through the native backend wrapper"),
];

// The tokens between `<` and `>`, one list per top-level comma-separated parameter (empty lists for trailing commas).
fn generic_parameters<'a>(tokens: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut depth = 0i32;
    let mut parameters: Vec<Vec<&str>> = vec![Vec::new()];
    for (at, token) in tokens.iter().enumerate() {
        match *token {
            "(" | "[" | "<" => depth += 1,
            ")" | "]" => depth -= 1,
            ">" if at == 0 || tokens[at - 1] != "-" => depth -= 1,
            "," if depth == 0 => { parameters.push(Vec::new()); continue; }
            _ => {}
        }
        if let Some(parameter) = parameters.last_mut() { parameter.push(token); }
    }
    parameters
}

/// The public wrapper (`crates/public/pxui`) is safe Rust over a C ABI, and two shape rules that hold elsewhere cannot hold
/// there. It is one policy, not a list of lines:
/// - `catch_unwind`: an app closure that panics inside a library callback must not unwind through C; the wrapper catches it
///   in every trampoline and resumes it at the call that ran the callback.
/// - lifetime parameters on structs: a value that borrows library memory (a frame, a painter, a text service) is tied to its `Ui`
///   by a lifetime, which is how Rust says the library's pointer is valid only that long.
/// Type parameters there are `shim_allows`'s alone.
pub fn wrapper_allows(path: &str, rule: &str) -> bool {
    // a lifetime-only struct or enum borrows its inputs and does not monomorphise: public types may have them
    if rule == "struct lifetime" && path.starts_with("crates/public/pxui_types/src/") { return true; }
    if !path.starts_with("crates/public/pxui/src/") { return false; }
    matches!(rule, "catch_unwind" | "struct lifetime")
}

/// Wrapper shims (every file of `crates/public/pxui/src/`): a function may take type parameters when it is nothing but a
/// forwarding call, so each instantiation costs one call and the body it forwards to is compiled once.
/// - the type parameters are lifetimes, `F: Fn/FnMut(..)` (the children closure), `T: Hash` / `T: Hash + ?Sized`
///   or `K: Into<Key>`;
/// - the function is `#[inline]`;
/// - the body is one expression of at most 40 tokens: no statement, binding, block or control flow.
/// The body it forwards to must not be `#[inline(always)]` (checked by the caller, across the wrapper's files). Any other generic
/// function, struct or impl there fails; the one boxed canvas closure is an allowlisted row.
pub fn shim_allows(path: &str, generics: &[&str], inline: bool, body: &[&str]) -> bool {
    if !path.starts_with("crates/public/pxui/src/") || !inline || generics.is_empty() { return false; }
    let shaped = generic_parameters(generics).iter().filter(|parameter| !parameter.is_empty()).all(|parameter| match parameter.as_slice() {
        ["'", ..] => true,
        ["F", ":", bound, "(", ..] => matches!(*bound, "Fn" | "FnMut"),
        ["T", ":", "Hash"] | ["T", ":", "Hash", "+", "?", "Sized"] => true,
        ["K", ":", "Into", "<", "Key", ">"] => true,
        _ => false,
    });
    shaped && body.len() <= 40 && body.last() == Some(&")")
        && !body.iter().any(|token| matches!(*token, ";" | "{" | "}" | "let" | "if" | "match" | "for" | "while" | "loop" | "unsafe" | "return" | "?"))
}

/// pxui may reach the window surface and its pacing primitives in these platform files.
const METAL_SURFACE: &[&str] = &[
    "crates/open/metal_sys/src/native/frames.mm",
    "crates/open/metal_sys/src/native/generated_metal.mm",
    "crates/open/metal_sys/src/native/surface.mm",
    "crates/open/ogpu_core/src/surface.rs",
    "crates/open/sdl3_sys/src/chrome.m",
    "crates/open/sdl3_sys/src/ios.m",
    "crates/open/sdl3_sys/src/metal_link.h",
    "crates/open/sdl3_sys/src/metal_link.m",
    "crates/open/sdl3_sys/src/pacing_mac.m",
];

pub fn platform_compositor_symbol<'a>(path: &str, code: &'a str) -> Option<&'a str> {
    let code = code.trim_start();
    if code.starts_with("//") || code.starts_with("/*") || code.starts_with("* ") { return None; }
    if (path.ends_with(".m") || path.ends_with(".mm") || path.ends_with(".h"))
        && code.split("[CAMetalLayer layer]").any(|part| {
            part.split('.').skip(1).any(|property| {
                property.trim_start().split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next() == Some("layer")
            }) || part.contains(" layer]")
        })
    {
        return Some("NSView layer access");
    }
    code.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').find(|symbol| {
        match *symbol {
            "CAMetalLayer" | "CAMetalDrawable" | "CAMetalDisplayLink" | "CAMetalDisplayLinkUpdate"
            | "CAMetalDisplayLinkDelegate" | "CADisplayLink" | "CAFrameRateRange" | "CAFrameRateRangeMake"
            | "CACurrentMediaTime" => !METAL_SURFACE.contains(&path),
            "setLayer" | "makeBackingLayer" | "wantsLayer" | "setWantsLayer" | "layerContentsRedrawPolicy"
            | "sublayers" | "setSublayers" | "addSublayer" | "insertSublayer" | "replaceSublayer"
            | "removeFromSuperlayer" | "presentationLayer" | "modelLayer" | "addAnimation"
            | "removeAnimationForKey" | "removeAllAnimations" | "presentsWithTransaction"
            | "CAPropertyAnimation" | "CATransition" | "CAMediaTimingFunction" | "CAAnimationGroup"
            | "CAAnimation" | "CAKeyframeAnimation" | "CASpringAnimation" | "CABasicAnimation"
            | "CALayer" | "CATransaction" | "CARenderer" | "CAShapeLayer" | "CAGradientLayer"
            | "CATextLayer" | "CATiledLayer" | "CAReplicatorLayer" | "CATransformLayer" | "CAEmitterLayer" => true,
            _ => ["wl_subsurface", "wl_subcompositor", "wp_alpha_modifier"].iter().any(|prefix| symbol.starts_with(prefix))
                || (symbol.contains("animation") && ["wp_", "zwp_", "zwlr_", "weston_", "ext_", "zcosmic_", "org_kde_"]
                    .iter().any(|prefix| symbol.starts_with(prefix))),
        }
    })
}

#[cfg(test)]
mod compositor_tests {
    use super::platform_compositor_symbol as check;

    #[test]
    fn surface_symbols_are_scoped_and_compositor_symbols_are_forbidden() {
        let surface = "crates/open/metal_sys/src/native/frames.mm";
        assert_eq!(check(surface, "id<CAMetalDrawable> drawable;"), None);
        assert_eq!(check("unlisted.mm", "CAMetalLayer *target;"), Some("CAMetalLayer"));
        assert_eq!(check(surface, "[CATransaction commit];"), Some("CATransaction"));
        assert_eq!(check(surface, "view.layer.sublayers = nil;"), Some("NSView layer access"));
        assert_eq!(check(surface, "view.layer=[CAMetalLayer layer];"), Some("NSView layer access"));
        assert_eq!(check("shim.c", "wl_subsurface_set_position(a, x, y);"), Some("wl_subsurface_set_position"));
        assert_eq!(check("shim.c", "ext_surface_animation_v1;"), Some("ext_surface_animation_v1"));
        assert_eq!(check("shim.c", "wl_surface_frame(surface);"), None);
    }
}
