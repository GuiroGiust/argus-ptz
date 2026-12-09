type Handler = (event: { payload: unknown }) => void;

const handlers = new Map<string, Set<Handler>>();

export class Channel<T = unknown> {
  onmessage: ((payload: T) => void) | null = null;
}

export async function invoke(cmd: string): Promise<unknown> {
  const audit = (window as unknown as { __AUDIT__?: Record<string, unknown> }).__AUDIT__ ?? {};
  if (cmd === "load_vendor_profile") return audit.vendorProfile ?? null;
  if (cmd === "list_controller_profiles") return audit.profiles ?? [];
  if (cmd === "list_controllers") return audit.controllers ?? [];
  if (cmd === "load_controller_profile") return null;
  if (cmd === "save_vendor_profile") return null;
  if (cmd === "open_profiles_folder") return null;
  return null;
}

export async function listen(event: string, handler: Handler): Promise<() => void> {
  let set = handlers.get(event);
  if (!set) {
    set = new Set();
    handlers.set(event, set);
  }
  set.add(handler);
  return () => {
    set?.delete(handler);
  };
}

export function emit(event: string, payload: unknown) {
  for (const handler of handlers.get(event) ?? []) handler({ payload });
}

export function getCurrentWindow() {
  return {
    minimize: async () => {},
    toggleMaximize: async () => {},
    close: async () => {},
    isMaximized: async () => false,
    onResized: async () => () => {},
  };
}
