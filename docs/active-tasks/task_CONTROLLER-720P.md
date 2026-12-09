# CONTROLLER-720P — Controller settings fit the restored 720p window

**Status:** in progress

At the default 1280×720 window (Windows webview about 1264×681) the byte map and the wizard review grow past the window and are centered, so header and footer actions leave the screen. The naming popover can extend past the bottom edge.

Scope is `src/components/controller/*`. No Rust. Do not edit `src/App.tsx`, `src/components/layout/menu-bar.tsx`, `camera-grid.tsx`, or `src/stores/ui-store.ts`.
