# SDL3 binding contract

## iOS host capability spike

`packaging/ios-spike.sh [iphonesimulator|iphoneos] [build-root]` builds a checksum-verified
static SDL from `packaging/sdl3.lock`, then the Rust `ios_spike` app. Both targets are arm64,
use iOS 18 as the deployment floor and retain the default main-thread stack. The build checks
the archive's architecture, Apple platform and minimum OS. OpenGL, GLES and Vulkan are disabled.

Cross-compiling SDL bindings requires `SDL3_DIR` pointing at that target's installed prefix.
Only its pkg-config metadata supplies static dependencies; never fall back to macOS libraries.
`pxui_sdl::run_app` enters UIKit once through SDL on the process main thread. Layer tokens retain
and release the iOS Metal layer and become invalid before the native view is destroyed.
The iOS reveal path shows/syncs the window without unsupported desktop restoration/positioning.

For a simulator, install the generated `target/aarch64-apple-ios-sim/debug/PXUIHostSpike.app`
with `xcrun simctl install booted`, then `xcrun simctl launch --console booted dev.pxui.host-spike`.
A completed probe prints `PXUI_IOS_SPIKE_OK` with logical/drawable dimensions and scale after
drawing the existing kit gallery through `pxui_host::Graphics` for 182 frames. The last 100 frames,
after 82 warm-up frames, must allocate zero Rust objects across event pumping, UI and draw.
It waits for GPU completion, checks iOS memory metrics, then destroys the window and verifies
layer invalidation. Device bundles need developer provisioning.

This is a capability probe, not a device performance gate. The gallery respects safe areas;
typed touch transport/widget arbitration, keyboard geometry, display-link idle/background control and native document
picker callbacks have simulator checks described in README.md. Long press, interactive edge-back, keyboard
editing/avoidance motion, Dynamic Type, actual provider grants and physical-device qualification
remain open. Create the iOS Metal view before showing the window and hide the window before
detaching its view.

`crates/open/sdl3` provides the safe platform API. Required C/Objective-C++ ABI work
lives under `crates/open/sdl3_sys`. Core, image and mixer cover only Rays's window,
input, image and audio needs; text is `pxui_text` (cosmic-text), not SDL. Runtime must use the ownership-aware safe API.

## Versions and ABI

`packaging/sdl3.lock` owns version floors and tested versions. Build scripts check
headers against the floor and resolve native dependencies through the current
platform discovery path. Compiled header facts and linked runtime facts must
agree on the supported major/minor and satisfy the floor. A tested version is
qualification evidence, not an exact pin.

`crates/open/sdl3_sys/abi.sexp` records reviewed sizes, alignment and offsets used by
the bridge. Native compilation verifies the supported ABI. SDL's own macros
supply flags, keys, buttons and event constants. Shared bridge tags and signatures
must be checked through round-trip tests. Header or library mismatches fail;
an older build cannot silently mask them.

## Thread classes

| Class | Contract |
| --- | --- |
| Pure or any-thread query | Error formatting, immutable handle facts, installed version facts and documented thread-safe native queries acquire/destroy no resources. |
| Initial thread | Initialization, hints, windows, cursors, clipboard, text input, dialogs, event polling, native views, decoding and audio check the initial thread before native calls. |
| Deferred release | A destructor on another thread can only enqueue an opaque token. Drain children before parents on the initial thread. |
| Native callback | Queue an owned result in bounded native storage. Never invoke application update or mutate document state from a callback. |
| Blocking initial-thread call | Preserve the native handle's owner and lifetime through the wait. |

On Apple the check also uses the platform's actual main thread, including before
SDL initializes its thread identity. Diagnostic handle inspection never makes
concurrent ownership mutation valid.

## Callbacks and live resize

Polled events are converted while SDL still owns their pointer payloads; copy
all strings before returning. Decoder results are caller-owned packed RGBA8.
The mixer owns audio-device work. Native dialogs return an id immediately, retain
filters/default paths until completion, queue chosen/cancelled/failed outcomes,
and deliver each result exactly once during initial-thread polling. Refuse a
request beyond the fixed native slot capacity; bound copied path count and bytes.

iOS opening uses UIDocumentPickerViewController with asCopy:NO and retained original NSURLs.
`sdl3::DialogOutcome::Chosen` owns `FileSelection`s from the generic `file_access_sys` crate;
`pxui_sdl::Window` keeps those capabilities separately from portable input paths until taken once
or the next pump. Keep native NSURLs out of the input/renderer ABI. Transfer capabilities to the
file worker before bookmark creation; never reconstruct an iOS grant from a path. Bookmark
creation uses iOS minimal bookmarks, macOS security-scoped bookmarks and balanced start/stop.
The native URL, callback array, event and window paths each release their own retained ownership
on failure, cancellation and teardown. Window close cancels its UIKit picker and reclaims its
completed native slots. File count is limited to 4,096, path payload to 1 MiB, bookmarks to 64 MiB.
Path-only SaveFile returns an explicit error on iOS until source-URL export is implemented.

Live resize may redraw the last settled scene from the platform event pump.
The callback is guarded against reentry and only runs on the main thread during
our poll. It performs no update, effects, autosave, reload, event polling or clock
tick. Preserve a failure for the next normal loop boundary. Programmatic resizes
exercise coherent dimensions; a real border-drag check establishes responsiveness.

On macOS the app loop also dispatches `Signal::LiveResize` from AppKit's tracking
loop with the current extent and display-link drawable. Build and draw from
settled app state there. Input, effects and the normal frame schedule resume
after tracking. Keep the previous drawable at its own scale until a new one is
ready.

## Events and coordinates

Select platform-specific ABI code and link flags in the owning sys build script.
AppKit messages require autorelease pools. Window decorations and phased scroll
handling stay behind the platform boundary.

- Preserve queue order for key, pointer, wheel, text/IME, pinch, window, drop and
  dialog events. Skip unsupported kinds without losing later events.
- Keys use native keycode macros. Letter/digit shortcuts retain physical-layout
  fallback, while committed text remains a separate event. Unknown keys preserve
  their native code. Control-click mapping belongs to SDL's configured hint.
- Preserve fractional logical coordinates, wheel direction, pointer position and
  ordered motion. Trackpad phases and timestamps remain distinct from ordinary
  wheel events; do not apply natural-scroll inversion twice.
- The pxui_sdl host disables SDL mouse-from-touch and touch-from-mouse emulation: the engine
  arbitrates typed contacts. Low-level sdl3 callers retain control of their own hints. Forward
  real mouse events independently; never turn a finger release into a mouse release.
- Logical resize and drawable-pixel changes update runtime facts coherently.
  Do not poll window dimensions every frame. Hidden, minimized or occluded
  windows idle; visibility recovery must still be observed.
- Activate native text input only while a text field is focused. Preserve IME
  ranges, file-drag positions/end, pinch factors and asynchronous dialog ids.
  Field-specific autocorrection/capitalization/action options must not change other native fields.
  iOS marked-text notifications come only from SDL's owned hidden field. Copy their payloads
  before callbacks return; bound the queue to 64 events / 1 MiB and surface overflow as an error.
  Validate generation/window identity when transferring payload ownership and free pending data
  on window destruction. Convert native UTF-16 marked selection offsets to Unicode scalar offsets.
- Focus loss clears held keys/buttons; pointer cancellation remains distinct.

## Ownership and errors

Explicit destruction is idempotent. Generation checks reject stale use and
parent destruction with live children. Validate dimensions, stride, lengths,
numeric ranges and embedded NULs before allocation or decoding. Copy native
error text before another native call; a retained diagnostic remains unchanged.
A failed image/audio reload preserves the previous usable resource.

Failure coverage includes absent video/audio drivers, invalid dimensions and
names, missing/malformed image/audio inputs, unsupported native window
views, invalid dialog filters/paths/capacity, wrong-thread calls and destroyed
parents. Event tests cover every translated/skipped kind and copied payload
lifetimes. Lifecycle checks verify bounded handles and native memory.

Still-image support covers installed decoders and their alpha/orientation/failure
behavior; animation is not silently added. Font tests cover platform discovery,
`RAYS_UI_FONT`, UTF-8, metrics, styles, setters and density. Text caches are bounded.
Mixer tests cover device/memory creation, copied loads/reloads, playback, loops,
gain, fades, pause/resume, stop, channel ownership and failure paths.

Run `cargo t -p sdl3` and `cargo t -p sdl3_sys`; use native qualification for
window/lifecycle checks. Historical migrations and sanitizer findings live in
[history](../docs/history/README.md).

### Idle dialog completion

The callback release-publishes the copied result before posting the existing SDL host wake.
Selection, cancellation and failure all wake an idle event host without a polling timer.
The typed event/async-dialog regression checks `event::wait(0)` before consuming each outcome;
its pre-fix run fails on selection. After the fix, the SDL and pxui_sdl matrix passes all
19 checks in 7.228 seconds wall (2.909 seconds summed), including native window/input cases.
The dependency gate passes. Logs: `/tmp/localwave-files-dialog-wake-before.log` and
`/tmp/localwave-files-dialog-host-tests.log`. This does not qualify real sandbox picker access.
