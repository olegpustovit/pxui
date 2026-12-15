# Known Windows validation failures

These failures reproduced on Windows with Rust 1.99.1 Windows GNU and Vulkan on an RTX 2080 Ti. The text failures reproduced on baseline `36a8603b`. The renderer sources and their Vulkan backend also matched that baseline during the renderer repro.

- `cargo t -p pxui_text --lib layout_cache_tests` fails `stable_slot_reuses_entry_storage_for_changed_text` and `fresh_layouts_reuse_evicted_storage_without_warm_allocations`. The full suite reported 14 engine allocations in the first case and 172 allocations classified outside the shaping library in the second.
- `cargo t -p pxui_render --test gpu_pxui_render shared_` fails `shared_backdrop_blur`, `shared_large_blurred_layer_allocates_nothing`, `shared_backdrop_blur_requires_resize_without_leaking` and `shared_draw_callback_refuses_nested_renderer_resize`. Their shared fixture asks the Vulkan backend to submit work through a borrowed device. The backend reserves submission for the owning application.
