import type { RawReportPayload } from "../lib/constants";
import { useTauriEvent } from "./use-tauri-event";

export function useControllerRawReport(
  controllerId: string,
  onReport: (payload: RawReportPayload) => void,
): void {
  useTauriEvent<RawReportPayload>("controller-raw-report", (payload) => {
    if (payload.controller_id === controllerId) onReport(payload);
  });
}
