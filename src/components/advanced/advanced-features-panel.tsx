import { PatrolSequenceEditor } from "../patrol/patrol-sequence-editor";
import { LatencyDashboard } from "../monitoring/latency-dashboard";
import { ProcessMemoryPanel } from "../monitoring/process-memory-panel";
import { ObsSettingsPanel } from "../obs/obs-settings-panel";

/** Advanced: patrol, latency, OBS, process memory (004-4.8). UVC image lives in Settings. */
export function AdvancedFeaturesPanel() {
  return (
    <div className="flex-1 min-h-0 min-w-0 w-full max-w-3xl mx-auto flex flex-col gap-3 overflow-hidden">
      <h1 className="shrink-0 text-lg font-semibold text-content-primary">Advanced</h1>
      <div className="flex-1 min-h-0 overflow-y-auto scrollbar-thin flex flex-col gap-4 pr-0.5">
        <ProcessMemoryPanel />
        <PatrolSequenceEditor />
        <LatencyDashboard />
        <ObsSettingsPanel />
      </div>
    </div>
  );
}
