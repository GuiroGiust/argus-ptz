# CONTROLLER-720P implementation plan

1. Render each controller settings screen and wizard step at 1264×681, 1280×720, and 1920×1080. Record controls that cannot be scrolled into view.
2. Cap the dialog at the viewport (`max-h-screen`, horizontal `px-2`) with `overflow-hidden`. Keep it a centered card so a short step still shrink-wraps.
3. Put wizard actions in a footer sibling of an `overflow-y-auto` body. Give the raw-byte pane and the overview table their own overflow.
4. Measure the naming popover and clamp it inside the viewport, flipping above the anchor when the bottom edge is too close. Cap its height and scroll inside it.
5. Re-render. 1920×1080 keeps the same card width, type size, and control placement when the content already fit.
6. Unit-test the clamp and the body/footer split. Run `tsc` and vitest.
