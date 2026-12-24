# Input on macOS: what PXUI delivers against AppKit

An audit of the input a PXUI app receives on macOS, measured against what AppKit gives a native app.
"Delivered" means an app gets it through `pxui_sdl::Window` and `pxui::Ui` today; each gap says what is
missing and whether this document's round closed it. Bar for touch-style gestures: LocalWave's iOS
handling (`pxui_core::ui_core::touch`: axis lock, slop, release velocity, catch-a-coast).

Paths: SDL3 events and AppKit monitors enter through `sdl3_sys` (`bridge.c`, `platform.c`, `pointing.m`),
become `sdl3::Event`, are routed per window and translated by `pxui_sdl` into `input::Event`, and reach the
engine as the frame's events. `Window::gestures` is a second, typed channel for what `input::Event` has
no shape for.

## Summary

| Area | AppKit gives | PXUI today | Gap |
| --- | --- | --- | --- |
| Trackpad scroll | precise deltas, phases, system momentum, natural direction | `TrackpadScrolled { delta, phase, time }` with Touched/Moved/Lifted/Momentum from an NSEvent monitor; the system's momentum and direction setting are kept | none known |
| Mouse wheel | line deltas, shift for horizontal | `Scrolled` | none known |
| Scroll views | momentum, rubber band, overlay scrollers that follow the system setting | `Flags::SCROLL`/`SCROLL_X`, `ui.scroll_view`, virtual lists; `Environment::overlay_scrollers` from `Window::preferences` | rubber banding at the ends is the engine's own, not the system's |
| Pinch | magnification steps, began/changed/ended, location | before: `Pinched(scale)` steps only. Now also `Gesture::Magnify { at, scale, phase }` | closed (macOS) |
| Smart zoom | two-finger double tap | before: nothing. Now `Gesture::SmartMagnify { at }` | closed (macOS) |
| Rotate | degrees with phases | before: nothing. Now `Gesture::Rotate` | closed (macOS) |
| Swipe | three-finger page swipe | before: nothing. Now `Gesture::Swipe` | closed (macOS); direction values are not covered by a synthetic test |
| Force Touch | pressure and stage | before: nothing. Now `Gesture::Pressure` | closed in code; AppKit offers no way to build a pressure event, so it has no automated test |
| Click count | double and triple click by the system's interval and distance | before: apps timed presses themselves. Now `Gesture::Click { count, modifiers }` | closed (macOS); not yet part of `input::Event` |
| Pointer | move, drag, five buttons, cursor shapes | `PointerMoved/Pressed/Released/Cancelled`, `Window::set_cursor` | no enter/leave event (only `FocusLost`); no tablet tilt or pen pressure |
| Keyboard | key down/up, repeat flag, modifier flags on every event, key equivalents | `KeyPressed/KeyReleased`; modifiers arrive as their own keys | SDL's repeat flag is dropped in `translate`: a repeat is indistinguishable from a press; no per-event modifier flags; no main-menu key equivalents |
| Text | insertText, marked text, input sources, emoji picker, dictation | `TextInput`, `TextEditing` (IME marked text), `Window::set_text_input` with the caret area, `set_surrounding_text` | no "look up" or services menu; spelling and autocorrect are not offered |
| Text editing | NSTextView behaviours | `ui.text_field`, `text_area`, `search_field`: selection, word and line motion, clipboard, undo, IME | an app must use these widgets to get them; a hand-drawn field gets none |
| Context menus | NSMenu at the click | `Ui::context_at`, `context_clicked`, PXUI-drawn menus | not native NSMenu: no services items, no system look |
| Menu bar | NSMenu main menu | `Ui::menu_bar` draws an in-window bar | no native application menu beyond SDL's default |
| File drag and drop | dragging destination with position and types | `FilesDropped`, `FileDragMoved`, `FileDragEnded`, `Ui::drop_target`; on Wayland `LinkDropped` for one link, read from the window's events | files and, on Wayland, links: no text or image drops; no drag source to other apps |
| Window resize | live resize, zoom, full screen, tabbing | `Resized`, `PixelSizeChanged`, a live-resize callback that keeps drawing inside AppKit's tracking loop, native zoom and full-screen controls (`Chrome`) | no window tabs; no restoration of frame by the system (an app saves its own size) |
| Display change | backing scale and colour space notifications | `PixelSizeChanged` and the window's scale on the next pump | colour space changes are not reported |
| Appearance | light/dark, reduced motion, scroller style | `Window::preferences`, cached by notifications | accent colour and increased contrast are not read |
| Focus traversal | key view loop, full keyboard access | Tab and Shift-Tab between focusable widgets, `focus_box`, `focus_default` | does not read the system's "keyboard navigation" setting |
| Accessibility | NSAccessibility tree, actions, notifications | `Ui::set_a11y`, roles, names, values and actions, bridged to NSAccessibility (`sdl3_sys::ax`) and AT-SPI2 on Linux | an app must name its custom-drawn content; canvases are opaque unless it does |

## What this round added

- `sdl3_sys::pointing` decodes four more AppKit event types (smart magnify, rotate, swipe, pressure)
  into the fixed 512-sample ring it already kept for scroll, magnify and presses. No allocation.
- `pxui_sdl::gesture` and `Window::gestures(&mut Vec<Gesture>)`: the typed channel. Positions are logical
  points. The first call starts observing the window. Off macOS it appends nothing.
- `cargo run -p pxui_sdl --example gestures` prints every gesture and scroll phase a window receives.

Measured with `mem_sys`'s counter: decoding and reading six gestures per frame allocates nothing after two
warm-up rounds (`sdl3` `cocoa_layer_ownership_and_trackpad_phases`, `pxui_sdl`
`window_native_gestures_are_typed_and_allocate_nothing`).

## How it is tested, and what is not

The tests build real `NSEvent` objects from window-server gesture records inside the process and pass
them through the same decoding as live events. They do not pass through the window server: posting
events to the system needs the Accessibility permission (`CGPreflightPostEventAccess` is false for an
unprivileged test process), and the routing of a live event to a window needs a visible, frontmost
window. So these stay manual, with the example above:

1. Two-finger scroll over the window: `Touched`, `Moved`..., `Lifted`, then `Momentum` lines that die out.
2. Pinch: one `Magnify` with `Began`, steps with `Changed` whose `at` is under the fingers, one `Ended`.
3. Two-finger double tap: one `SmartMagnify` at the pointer.
4. Two-finger rotate: `Rotate` steps, counterclockwise positive.
5. Double and triple click: `Click` with count 2, then 3.
6. Force click on a Force Touch trackpad: `Pressure` rising to stage 2.

## Still open

- Key repeat flag and per-event modifier flags in `input::Event` (needs a wire change; the wire is part
  of the frozen ABI's event record and must be extended by its append-only rules).
- Pointer enter/leave, pen and tablet data.
- Native `NSMenu` context menus and application menu.
- Drag and drop of anything but files, and dragging out.
- Gestures on Windows and Linux: precision-touchpad pinch arrives as `Pinched` only; smart zoom,
  rotation and click counts have no source there yet.
