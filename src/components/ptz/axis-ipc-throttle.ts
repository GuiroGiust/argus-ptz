export type AxisTriple = { pan: number; tilt: number; zoom: number };

export type AxisIpcThrottleOptions = {
  intervalMs: number;
  send: (axes: AxisTriple) => void;
  /** Injectable for tests. Defaults to Date.now / setTimeout / clearTimeout. */
  now?: () => number;
  schedule?: (fn: () => void, ms: number) => ReturnType<typeof setTimeout>;
  clear?: (id: ReturnType<typeof setTimeout>) => void;
};

export type AxisIpcThrottle = {
  /** Leading send if outside window; else store pending and schedule trailing flush. */
  schedule: (axes: AxisTriple) => void;
  /** Cancel pending trailing timer + clear pending. Reset so next schedule leads immediately. Never call send. */
  cancel: () => void;
};

export function createAxisIpcThrottle(
  options: AxisIpcThrottleOptions,
): AxisIpcThrottle {
  const { intervalMs, send } = options;
  const now = options.now ?? (() => Date.now());
  const scheduleFn =
    options.schedule ??
    ((fn: () => void, ms: number) => setTimeout(fn, ms));
  const clearFn = options.clear ?? ((id: ReturnType<typeof setTimeout>) => clearTimeout(id));

  let lastSentAt: number | null = null;
  let pending: AxisTriple | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;

  const schedule = (axes: AxisTriple) => {
    const t = now();
    const elapsed = lastSentAt === null ? Infinity : t - lastSentAt;

    if (elapsed >= intervalMs) {
      if (timer !== null) {
        clearFn(timer);
        timer = null;
      }
      pending = null;
      send(axes);
      lastSentAt = t;
      return;
    }

    pending = axes;
    if (timer === null) {
      const delay = Math.max(0, intervalMs - elapsed);
      timer = scheduleFn(() => {
        timer = null;
        if (pending !== null) {
          const next = pending;
          pending = null;
          send(next);
          lastSentAt = now();
        }
      }, delay);
    }
  };

  const cancel = () => {
    if (timer !== null) {
      clearFn(timer);
      timer = null;
    }
    pending = null;
    lastSentAt = null;
  };

  return { schedule, cancel };
}
