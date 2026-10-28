# Bug B-030 — HeroOverlay zero-size when using aspect-ratio without size constraints

**Status:** resolved  
**Priority:** medium  
**Component:** `hero-overlay.tsx` / `camera-feed.tsx`  
**Opened:** 2026-07-18  

---

## Description

The `HeroOverlay` component renders with correct aspect-ratio proportions but has zero visible size. The inner wrapper uses `aspect-ratio` via CSS to match the video frame, but without explicit width/height or flex sizing, the element collapses to zero dimensions inside the absolutely-positioned parent.

## Root Cause

The overlay is structured as:

```tsx
<div className="absolute inset-0 pointer-events-none z-10 flex items-center justify-center">
  <div className="relative" style={{ aspectRatio: "16/9" }}>
    {/* grid SVGs and margin divs */}
  </div>
</div>
```

The inner `<div>` has `aspect-ratio: 16/9` but no explicit width or height. Inside a flex container with `items-center justify-center`, the element has no intrinsic size to base the aspect ratio on, so it collapses to 0×0.

The canvas, by contrast, works because it has `className="w-full h-full object-contain"` — the `w-full h-full` gives it explicit sizing, and `object-contain` handles the letterboxing.

## Expected Behavior

The overlay should fill the same visual area as the video frame inside the canvas, accounting for `object-contain` letterboxing. Grid lines and margin bands should be visible and aligned with the video content.

## Fix Direction

The overlay container needs explicit sizing that matches the canvas's rendered video area. Options:

1. **Match canvas sizing:** Give the overlay `className="w-full h-full object-contain"` with the same `aspectRatio` as the video frame (dynamic, from frame dimensions). This mirrors the canvas's own sizing behavior.
2. **Use the container ref:** Read the canvas's `getBoundingClientRect()` and compute the visible video area, then size the overlay to match. More accurate but requires a ref + effect.
3. **CSS-only with known aspect:** If the video is always 16:9 (UVC default), hardcode `aspectRatio: "16/9"` with `w-full max-h-full` or `h-full max-w-full` to let the browser compute the other dimension.

Option 1 or 3 is simplest. The aspect ratio should ideally come from the video frame dimensions (passed as a prop or read from the canvas) rather than being hardcoded, to handle non-16:9 sources.

## Affected Files

- `src/components/camera/hero-overlay.tsx` — inner container sizing
- `src/components/camera/camera-feed.tsx` — may need to pass frame dimensions as prop

## Resolution

The outer overlay div is set as a CSS size container (`container-type: size`). The inner div computes its dimensions explicitly using `min()` with container query units:

```tsx
<div
  className="absolute inset-0 pointer-events-none z-10 flex items-center justify-center"
  style={{ containerType: 'size' }}
>
  <div
    className="relative"
    style={{
      width:  `min(100cqw, calc(100cqh * ${ar}))`,
      height: `min(100cqh, calc(100cqw / ${ar}))`,
    }}
  >
```

This replicates `object-contain` behavior on a plain div — the overlay always maintains the video's exact aspect ratio and centers via the parent's flex layout. No refs, effects, or `aspect-ratio` CSS property needed.

**Note:** An earlier attempt using `w-full h-full` + `aspect-ratio` failed because setting both dimensions explicitly makes the browser ignore the ratio, causing the SVG grids to stretch.

