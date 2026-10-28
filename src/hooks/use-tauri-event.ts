import { useEffect } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

type EventCallback<T> = (payload: T) => void;

export function useTauriEvent<T>(
  event: string,
  handler: EventCallback<T>,
  deps: unknown[] = [],
): void {
  useEffect(() => {
    let unlisten: UnlistenFn;

    const setup = async () => {
      unlisten = await listen<T>(event, (e) => {
        handler(e.payload);
      });
    };

    setup();

    return () => {
      if (unlisten) unlisten();
    };
  }, [event, ...deps]);
}
