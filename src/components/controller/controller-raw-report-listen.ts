import type { RawReportPayload } from "../../lib/constants";

export type ControllerRawReportEvent = { payload: RawReportPayload };

export type UnlistenControllerRawReport = () => void;

export type ListenControllerRawReport = (
  event: "controller-raw-report",
  handler: (event: ControllerRawReportEvent) => void,
) => Promise<UnlistenControllerRawReport>;

export function bindControllerRawReportListen(options: {
  loadingProfile: boolean;
  controllerId: string;
  onReport: (payload: RawReportPayload) => void;
  listen: ListenControllerRawReport;
}): () => void {
  if (options.loadingProfile) {
    return () => {};
  }

  let cancelled = false;
  let unlisten: UnlistenControllerRawReport | null = null;

  options
    .listen("controller-raw-report", (event) => {
      if (!cancelled && event.payload.controller_id === options.controllerId) {
        options.onReport(event.payload);
      }
    })
    .then((fn) => {
      if (cancelled) {
        fn();
        return;
      }
      unlisten = fn;
    })
    .catch((err: unknown) => {
      console.warn("ControllerByteMapper: listen failed", err);
    });

  return () => {
    cancelled = true;
    if (unlisten != null) {
      unlisten();
      unlisten = null;
    }
  };
}
