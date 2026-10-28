# Bug B-002 — White flash on startup before UI loads

**Status:** fixed
**Priority:** high
**Component:** index.html, styles.css, tauri.conf.json
**Opened:** 2026-06-14
**Closed:** 2026-06-14
**Fix Task:** `docs/active-tasks/task_b_002_1.md`

---

## Description

When the app starts, the window briefly shows a white flash after the initial black frame and before the dark-themed UI renders. The sequence is: **black (not fully black) → white → loaded UI**.

---

## Expected Behavior

The window background should be dark from the very first frame, eliminating the jarring white flash.

---

## Actual Behavior

A visible white flash occurs between the native window opening and the React UI mounting.

---

## Steps to Reproduce

1. Launch the app (dev or production build).
2. Observe the window content during startup.
3. A brief white flash appears before the dark UI renders.

---

## Environment

- OS: Windows 11 23H2
- Build: debug/dev
- Controller/Camera: N/A

---

## Analysis

### Root Causes (two layers)

The startup sequence actually has **four** stages:

1. **White flash (native WebView):** Tauri creates the OS window and WebView. Before any HTML is loaded, WebView2 on Windows defaults to a **white background**. This is the brief white flash you see *before* the black.
2. **Black (inline style):** The WebView parses `index.html` and our inline `<style>` immediately sets `background: #000000`. This screen is "not pure black" because it's the dark of the inline style.
3. **White (CSS gap):** Between the HTML parsing finishing and the JS bundle loading, there was a gap where no dark background was applied — the inline style covers this now.
4. **Loaded:** React mounts, CSS variables apply, theme syncs.

**Root cause 1 — Native WebView default (white before HTML):**
- WebView2 on Windows renders with a white background by default when no HTML content is loaded yet. This is a platform-level behavior, not solvable via HTML/CSS.

**Root cause 2 — CSS loaded via JS (white during JS fetch):**
- `styles.css` is imported via `main.tsx:5` (`import "./styles/styles.css"`). The CSS file is only fetched **after** the module script loads. Before that, no custom properties or background colors are defined.
- No inline `<style>` existed to set the body background before JS runs.
- `0.3s` CSS transition on `background-color` made the white→dark transition visible.
- `useThemeSync()` runs in `useEffect`, delaying `data-theme="dark"` attribute.

### Fix Applied

**Fix 1 — WebView default background (tauri.conf.json):**
Added `"backgroundColor": "#000000"` under `app.windows[0]`. This sets the WebView2 native background color before any content loads, eliminating the white flash that happens before HTML parsing.

**Fix 2 — Inline background style (index.html):**
Added `<style>html, body, #root { background: #000000; }</style>` in `<head>`. Ensures the WebView renders black from the first parsed frame, regardless of when JS/CSS load.

**Fix 3 — Removed CSS transition (styles.css):**
Removed the `0.3s` transition on `background-color` from `html, body, #root` to prevent visible black→dark fade when React mounts.

**Combined result:** The startup sequence is now seamless: **pure black (WebView native) → black (inline style) → dark UI loads** — no white at any point.
