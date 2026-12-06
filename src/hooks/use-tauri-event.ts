import { useEffect, useRef } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

type EventCallback<T> = (payload: T) => void;

export function useTauriEvent<T>(
  event: string,
  handler: EventCallback<T>,
  deps: unknown[] = [],
  enabled = true,
): void {
  const handlerRef = useRef(handler);
  handlerRef.current = handler;

  useEffect(() => {
    if (!enabled) return;

    let cancelled = false;
    let unlisten: UnlistenFn | undefined;

    void listen<T>(event, (e) => {
      if (cancelled) return;
      handlerRef.current(e.payload);
    }).then((fn) => {
      if (cancelled) {
        fn();
        return;
      }
      unlisten = fn;
    });

    return () => {
      cancelled = true;
      if (unlisten) {
        unlisten();
        unlisten = undefined;
      }
    };
  }, [event, enabled, ...deps]);
}
