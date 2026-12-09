import { create } from "zustand";
import { immer } from "zustand/middleware/immer";

/** Generic so later failures (camera save, and anything else) reuse `push(message, kind)`. */
export type ToastKind = "info" | "success" | "warning" | "error";

export interface Toast {
  id: string;
  message: string;
  kind: ToastKind;
}

/** Spec §7.3 auto-dismiss. Long enough to read a command error. */
export const TOAST_DISMISS_MS = 4000;
/** Error toasts stay up long enough to read (Guiro hands-on, #142). */
export const TOAST_ERROR_DISMISS_MS = 30_000;
/**
 * Identical messages inside this window share one toast.
 * A sliding window, so a failing hotkey mashed faster than once a second does not stack.
 */
export const TOAST_COALESCE_MS = 1000;
export const TOAST_CAP = 3;

interface ToastState {
  toasts: Toast[];
  push: (message: string, kind: ToastKind) => void;
  dismiss: (id: string) => void;
}

const timers = new Map<string, ReturnType<typeof setTimeout>>();
/** id → Date.now() of the last push that this toast absorbed. */
const shownAt = new Map<string, number>();
let nextId = 0;

function clearTimer(id: string): void {
  const handle = timers.get(id);
  if (handle === undefined) return;
  clearTimeout(handle);
  timers.delete(id);
}

function dismissDelayMs(id: string): number {
  const toast = useToastStore.getState().toasts.find((t) => t.id === id);
  return toast?.kind === "error" ? TOAST_ERROR_DISMISS_MS : TOAST_DISMISS_MS;
}

function scheduleDismiss(id: string): void {
  clearTimer(id);
  const handle = setTimeout(() => {
    useToastStore.getState().dismiss(id);
  }, dismissDelayMs(id));
  timers.set(id, handle);
}

/** Drop pending auto-dismiss timers. The surface calls this on unmount. */
export function clearToastTimers(): void {
  for (const id of [...timers.keys()]) clearTimer(id);
}

/** Re-arm timers cleared by an unmount, without shortening a toast that already has one. */
export function armToastTimers(): void {
  for (const toast of useToastStore.getState().toasts) {
    if (!timers.has(toast.id)) scheduleDismiss(toast.id);
  }
}

export const useToastStore = create<ToastState>()(
  immer((set, get) => ({
    toasts: [],

    push: (message, kind) => {
      const now = Date.now();
      const existing = get().toasts.find((toast) => toast.message === message);
      if (existing) {
        const at = shownAt.get(existing.id);
        if (at !== undefined && now - at < TOAST_COALESCE_MS) {
          shownAt.set(existing.id, now);
          scheduleDismiss(existing.id);
          return;
        }
      }

      const overflow = get().toasts.length >= TOAST_CAP ? get().toasts[0] : undefined;
      if (overflow) {
        clearTimer(overflow.id);
        shownAt.delete(overflow.id);
      }

      const id = `toast-${++nextId}`;
      shownAt.set(id, now);
      set((state) => {
        if (overflow) {
          const index = state.toasts.findIndex((toast) => toast.id === overflow.id);
          if (index !== -1) state.toasts.splice(index, 1);
        }
        state.toasts.push({ id, message, kind });
      });
      scheduleDismiss(id);
    },

    dismiss: (id) => {
      clearTimer(id);
      shownAt.delete(id);
      set((state) => {
        const index = state.toasts.findIndex((toast) => toast.id === id);
        if (index !== -1) state.toasts.splice(index, 1);
      });
    },
  })),
);
