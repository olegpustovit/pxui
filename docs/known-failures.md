# Known validation failures

## Windows

These failures reproduced on Windows with Rust 1.99.1 Windows GNU and Vulkan on an RTX 2080 Ti. The text failures reproduced on baseline `36a8603b`. The renderer sources and their Vulkan backend also matched that baseline during the renderer repro.

- `cargo t -p pxui_text --lib layout_cache_tests` fails `stable_slot_reuses_entry_storage_for_changed_text` and `fresh_layouts_reuse_evicted_storage_without_warm_allocations`. The full suite reported 14 engine allocations in the first case and 172 allocations classified outside the shaping library in the second.
- `cargo t -p pxui_render --test gpu_pxui_render shared_` fails `shared_backdrop_blur`, `shared_large_blurred_layer_allocates_nothing`, `shared_backdrop_blur_requires_resize_without_leaking` and `shared_draw_callback_refuses_nested_renderer_resize`. Their shared fixture asks the Vulkan backend to submit work through a borrowed device. The backend reserves submission for the owning application.

## macOS

- `RAYS_SLOW=1 cargo t --release -p pxui_gallery --no-default-features abi_bench_pages` exceeds the 3% dynamic-wrapper instruction budget on Controls, Overlays, and Lists at both `36a8603b` and `7c99bff3`. In three alternating runs on the same Apple Silicon Mac mini, the Overlays wall-time overhead was 5.43–5.83% at `36a8603b` and 6.27–6.51% at `7c99bff3`, against a 6% cap. The Overlays retired-instruction ratio was 1.03138 on both pins.
- A click on a text field and a letter typed right after it lose the letter when the app reads both at once, after a slow frame. The field takes the focus in the build, and only then does the host turn SDL's text input on; SDL makes a key's text as AppKit hands it the key, so a key that came before has none. (Wayland's host adds the text of such keys itself.) Test idea, not written: open a window with a field, post a mouse click and a key as `NSEvent`s with `-[NSApplication postEvent:atStart:]`, only then pump, run two frames and expect the letter in the field. SDL's own event queue cannot stand in, because its text events are made earlier.
