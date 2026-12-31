/**
 * L3a — WebView2 `sharedbufferreceived` → existing AFPk decode, then `releaseBuffer`.
 *
 * One listener for the window. Frames are routed by `additionalData.cam`.
 * Exactly one `releaseBuffer` per `getBuffer()`, after the camera handler settles
 * (including a dropped frame, a missing camera, or a thrown decode).
 */

export interface SharedBufferMeta {
  cam: string;
  seq: number;
}

export type SharedBufferHandler = (
  raw: ArrayBuffer,
  meta: SharedBufferMeta,
) => void | Promise<void>;

interface SharedBufferEvent {
  additionalData?: unknown;
  getBuffer: () => ArrayBuffer;
}

interface ChromeWebView {
  addEventListener(
    type: "sharedbufferreceived",
    listener: (ev: SharedBufferEvent) => void,
  ): void;
  releaseBuffer: (buffer: ArrayBuffer) => void;
}

const handlers = new Map<string, SharedBufferHandler>();
let installed = false;

function chromeWebView(): ChromeWebView | null {
  const chrome = (globalThis as { chrome?: { webview?: ChromeWebView } }).chrome;
  const wv = chrome?.webview;
  if (!wv?.addEventListener || typeof wv.releaseBuffer !== "function") return null;
  return wv;
}

/** `additionalData` is the parsed `{cam, seq}` object, or occasionally a JSON string. */
export function readSharedBufferMeta(additional: unknown): SharedBufferMeta | null {
  let value = additional;
  if (typeof value === "string") {
    try {
      value = JSON.parse(value) as unknown;
    } catch {
      return null;
    }
  }
  if (!value || typeof value !== "object") return null;
  const cam = (value as { cam?: unknown }).cam;
  if (typeof cam !== "string" || cam.length === 0) return null;
  const seqRaw = (value as { seq?: unknown }).seq;
  const seq = typeof seqRaw === "number" && Number.isFinite(seqRaw) ? seqRaw : 0;
  return { cam, seq };
}

/**
 * Run `handler` when the frame is routable, then release.
 * Release runs even when the handler throws or is absent.
 */
export async function consumeSharedBuffer(args: {
  meta: SharedBufferMeta | null;
  buffer: ArrayBuffer;
  handler: SharedBufferHandler | undefined;
  release: (buffer: ArrayBuffer) => void;
}): Promise<void> {
  try {
    if (args.meta && args.handler) {
      await args.handler(args.buffer, args.meta);
    }
  } catch {
    // A failed decode must not skip releaseBuffer.
  } finally {
    args.release(args.buffer);
  }
}

function ensureListener(): void {
  if (installed) return;
  const wv = chromeWebView();
  if (!wv) return;
  installed = true;
  wv.addEventListener("sharedbufferreceived", (ev) => {
    let buffer: ArrayBuffer;
    try {
      buffer = ev.getBuffer();
    } catch {
      return;
    }
    const meta = readSharedBufferMeta(ev.additionalData);
    const handler = meta ? handlers.get(meta.cam) : undefined;
    void consumeSharedBuffer({
      meta,
      buffer,
      handler,
      release: (b) => {
        try {
          wv.releaseBuffer(b);
        } catch {
          // Already released, or the runtime rejected the buffer.
        }
      },
    });
  });
}

/**
 * Route `sharedbufferreceived` frames whose `cam` matches `cameraId` to `handler`.
 * The handler's returned promise is the decode; `releaseBuffer` waits for it.
 * A synchronous return releases as soon as the handler returns (dropped frame).
 */
export function registerSharedBufferCamera(
  cameraId: string,
  handler: SharedBufferHandler,
): () => void {
  handlers.set(cameraId, handler);
  ensureListener();
  return () => {
    if (handlers.get(cameraId) === handler) handlers.delete(cameraId);
  };
}
