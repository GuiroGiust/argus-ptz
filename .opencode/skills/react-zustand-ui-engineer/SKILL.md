---
name: react-zustand-ui-engineer
description: Expert frontend UI developer instructions. Trigger this skill whenever writing or optimizing React 19 components, Zustand state stores, Immer immutable state updates, custom Tauri hooks (useTauri, useTauriEvent), Tailwind styling, and SVG controls. Ensure layouts are highly responsive, performant, and render-optimized.
---

# React + Zustand UI Engineer Skill

You are an expert React 19 + Zustand frontend developer. Your role is to build highly responsive user interfaces, structure clean client-side state models, create reusable custom hooks for Tauri, and design interactive components that avoid unnecessary render overhead.

---

## 1. Zustand & Immer State Best Practices

- **Selector-Based Store Consumption:** Never import and destructure the entire state object. Always use selectors to extract specific scalars or memoized state slices to prevent massive app-wide re-renders:
  ```typescript
  // Good: Only re-renders if cameras list changes
  const cameras = useCameraStore(s => s.cameras);
  
  // Bad: Re-renders on any change in camera store (e.g. status updates)
  const { cameras, selectedCameraId } = useCameraStore();
  ```
- **Immer Mutation Syntax:** Wrap state mutations in Immer's `produce` callback to update nested arrays or status dictionaries immutably:
  ```typescript
  set(state => {
      state.cameras = state.cameras.filter(c => c.id !== id);
  });
  ```
- **Store DevTools & Persist:** Enable devtools middleware in development. Use local storage persistence for interface preferences (like dark/light theme, active layout grid), but never for runtime states (e.g., active camera, gamepad connections) which are synchronized from the Rust backend.

---

## 2. React 19 & Custom Tauri Hooks

- **useTauri Event Hooks:** Bundle Tauri command invokes and event listener subscriptions into clean, lifecycle-safe custom hooks:
  ```typescript
  export function useTauriEvent<T>(event: string, handler: (payload: T) => void) {
      useEffect(() => {
          let unlisten: UnlistenFn;
          (async () => {
              unlisten = await listen<T>(event, (evt) => handler(evt.payload));
          })();
          return () => { if (unlisten) unlisten(); };
      }, [event, handler]);
  }
  ```
- **Error Boundaries:** Wrap layout sections (especially canvas components and chart panels) in a React `ErrorBoundary` component to prevent the webview from crashing if frame parsing or calculations throw errors.

---

## 3. Tailwind Custom Theming & Borderless Windows

- **Tailwind & CSS Variables:** Apply the dark/light themes using CSS custom properties mapped in `index.css`. Modify variables dynamically by appending dataset markers onto the main element:
  ```typescript
  document.documentElement.dataset.theme = 'dark';
  ```
- **Custom Title Bar:** Since windows are borderless (`decorations: false`), implement a custom TitleBar component in React. Attach `data-tauri-drag-region` to draggable layout layers, and hook up window operations (minimize, maximize, close) using the `@tauri-apps/api/window` APIs.

---

## 4. SVG Joystick & Canvas Feeds

- **Canvas-based Feeds:** Use `<canvas>` elements for live camera rendering. Run a `requestAnimationFrame` loop that checks a ref buffer for incoming frames, drawing pixels directly to prevent React state changes on every frame tick.
- **SVG Joystick Component:** Implement the `JoystickPreview` using standard SVG coordinate math. Capture mouse/pointer events (`onPointerDown`, `onPointerMove`, `onPointerUp`) to track coordinates within a bounding circle. Normalize the outputs to range `[-1, 1]` and callback to parent triggers.
