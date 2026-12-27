# Motion and retained views

Use the [app-authoring guide](../crates/public/pxui/src/guide/SKILL.md) for the full widget index. Prefer the animation that owns the surface or gesture already.

| For | Use |
| --- | --- |
| A view or node moving along known tracks | `Ui::animate_keys`. Use separate X, Y and opacity channels for independent timing. |
| An animation that can reverse or be redirected | `motion::Glide`. Sample the old run and use `take_over` at the same time. It keeps both the value and the signed speed. |
| A copy moving between rectangles | Lay the copy out at the destination size. Use `motion::rect_travel` for offset and uniform scale about the copy's top-left. Use the same coordinate space for both rectangles. Keep originals in layout while hiding their ink. |
| A staggered entrance that can mount late | Start the scene clock on intent. Give each row a delay. Use `motion::staggered_entry_keys` and `Keyframes::offset` with elapsed time so a late row joins the existing scene. |
| A menu, dialog or sheet | `PopupPlate` and the regular menu or modal. Native focus and dismissal stay with the surface. |
| A drag-driven edge or vertical transition | `gliding_back` or `vertical_travel`. Read the release event for the offset and signed velocity at lift. The settle completion is a separate event. |
| A leaving pane or decorative copy | `Ui::paint_only_view` keeps a cached view as paint while excluding it from hit testing and accessibility. Declare it under its original parent and use the returned handle to pose it. If the run has expired, stop drawing it. |

## Keep the body stable

Use one sibling key per identity and make `view_of`'s inputs describe all facts its body reads. Changing the inputs rebuilds the body with the same identity. An `always()` counter used as the inputs rebuilds the child on every parent build, including motion frames. Use a stable revision when the visible content, layout and behavior are unchanged. Put the clock and pose outside the body and apply the pose with `set_view` or start keyframes once per transition. Use `Ui::request_frame` for sampled tracks only while motion is active. A request made in the builder schedules a new build even if the host tries `Ui::step` first. Honor reduced motion before scheduling the run.

Give a retained view its size from a stable parent or an explicit input. The retained closure can be skipped, so a width measured only inside it cannot invalidate its own old inputs. When contents depend on the assigned width, measure or compute that width outside and pass it in. If the view depends only on its local bounds or revision, consider `retain_view_on_resize`. Density and a changed size still have their normal invalidation rules.

A stable revision can also go stale when it omits selection, focus-dependent visuals, scroll-dependent content, model updates or captured data. Test the changes that arrive from outside the view. When handing a view to an animation, keep the existing identity through the run so it can retain ink and state.

## Recoloring a kept view

A whole theme change normally rebuilds a view. An instant palette change can recolor eligible root-theme content in place. Use theme tokens and opt each retained child in. A parent cannot keep stale child paint. Use `retain_palette_labels` for plain positioned labels, or `retain_palette_paint` for token-colored canvas shapes and eligible positioned labels. Captured concrete colors, rich text, active node tweens and scoped themes can require rebuilding.

Adding `set_role` to a positioned label can take it out of the label-only path, for example when it gives the label a focusable role. Where the semantics allow it, put the role on a separate semantic container and keep the label's paint in its own opted-in child. Keep the explicit role and accept the rebuild when removing it would change accessibility. Test recoloring in both directions against a fresh frame, including focus and hover.

## Check the animation

- Give custom keyframes in ascending time order and keep the stops on each channel ordered. A same-time X, Y or opacity stop can compose with another channel. Avoid duplicate stops on the same channel unless their start semantics are intentional.
- Inject frame times before, during and after the movement. Test a mid-flight reversal, late arrival, theme switch and reduced motion where applicable. Keep the endpoints, input and accessibility in the assertions.
- Warm the same views, rows and animation storage first. Count builds, layouts and Rust allocations during the run, including reversals. In tests disable `verify_views` when measuring retention, since debug verification intentionally reruns clean bodies. Measure native GPU and allocator activity separately from Rust allocation counts. Check that a settled screen stops requesting frames.

## Next

- A general pane stack needs tests for forward and reverse paint order, clipping, focus and a retaken gesture before it can replace existing page and tab policies. The paint-only primitive is usable today.
- Replacing every `always()` counter requires auditing captured state and dimensions at each call site. Convert small groups with stable inputs and compare frames and build counts before converting more.
- A reusable shared-element coordinator needs a second design with the same landmark lifetime, clipping, interruption and visibility rules. The value track and rectangle geometry are independent of those policies.
