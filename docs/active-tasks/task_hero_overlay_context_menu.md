# Task — Hero Camera Context Menu with Grid & Margin Overlays

**Status:** Done  
**Priority:** Medium  
**Created:** 2026-07-18  

## Scope

Right-click context menu on the hero (active camera) in PiP and hero modes, offering:
- **Grid overlays:** None / Rule of Thirds / Phi Grid / Triangle & Diagonal
- **Margin overlays:** None / 5% / 10% / 15% (Action Safe + Title Safe)

## Implementation

### Files changed

| File | Change |
|------|--------|
| `src/stores/ui-store.ts` | Added `GridOverlay` / `MarginOverlay` types, `heroGridOverlay` + `heroMarginOverlay` persisted fields, setters |
| `src/components/camera/hero-overlay.tsx` | **New** — DOM overlay: SVG grids (viewBox 0–100) + margin divs with clip-path darkened bands, dashed borders, corner labels |
| `src/components/ui/context-menu.tsx` | **New** — Generic theme-aware context menu: fixed positioning, viewport edge clamping, click-outside + Escape dismiss, grouped items with checkmarks |
| `src/components/camera/camera-feed.tsx` | Added `gridOverlay` / `marginOverlay` props, renders `<HeroOverlay>` between canvas and click button |
| `src/components/camera/camera-grid.tsx` | Added `onContextMenu` on hero section (PiP) and `HeroSection` wrapper (hero mode), passes overlay props through `CameraCell` |

### Architecture

- **Static DOM overlay** (not canvas-drawn) — SVG lines for grids, CSS divs for margins. Zero per-frame CPU cost; browser compositor handles rendering.
- **Overlay positioning:** `object-contain` on the overlay container matches the canvas's `object-contain`, keeping grid lines pixel-aligned with the video.
- **State:** Persisted in UI store (`localStorage`) so overlay choice survives reload.
- **Context menu:** Reusable `ContextMenu` component at `z-150`, uses app theme CSS vars (`bg-surface-primary`, `border-border`, `text-content-primary`, `hover:bg-surface-tertiary`).

### Grid overlay geometry

| Grid | Lines |
|------|-------|
| Rule of Thirds | 2H + 2V at 33.33% / 66.67% |
| Phi Grid | 2H + 2V at 38.2% / 61.8% (φ ratios) |
| Triangle & Diagonal | Main diagonal, anti-diagonal, corner-to-opposite-midpoint lines |

### Margin overlay geometry

| Margin | Action Safe inset | Title Safe inset |
|--------|------------------|-----------------|
| 5% | 5% from edges | 2.5% from edges |
| 10% | 10% from edges | 5% from edges |
| 15% | 15% from edges | 7.5% from edges |

Outer band: `bg-black/30` clip-path. Borders: white/40 dashed (Action Safe), white/25 dashed (Title Safe).

## Checklist

- [x] UI store types + persisted state + setters
- [x] HeroOverlay component (SVG grids + margin divs)
- [x] ContextMenu component (theme-aware, reusable)
- [x] CameraFeed props + HeroOverlay rendering
- [x] CameraGrid context menu wiring (PiP hero + hero mode)
- [x] TypeScript check (`tsc --noEmit`) — clean
- [x] Documentation (task doc + spec update + session notes)
