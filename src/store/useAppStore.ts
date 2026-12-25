import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import type {
  AppConfig,
  AudioDeviceInfo,
  DeviceInventory,
  OutputMeterSample,
  OutputRowConfig,
  RowRuntimeStatus,
  ToastMessage,
} from "../types";

export const DEFAULT_CONFIG: AppConfig = {
  schemaVersion: 3,
  sourceId: "",
  sourceName: "",
  followDefaultSource: true,
  outputs: [],
  includeInternal: false,
  includeVirtual: false,
  autoStart: false,
  startMinimized: false,
  launchWithOs: false,
  masterVolume: 100,
  masterMuted: false,
  bufferPreset: "balanced",
  theme: "dark",
  accentColor: "#0078d4",
  globalHotkey: "Ctrl+Shift+M",
  miniMode: false,
  activeView: "router",
  presets: [
    { name: "Gaming", sourceId: "", sourceName: "", outputs: [], masterVolume: 100 },
    { name: "Party", sourceId: "", sourceName: "", outputs: [], masterVolume: 120 },
    { name: "Night", sourceId: "", sourceName: "", outputs: [], masterVolume: 65 },
  ],
};

export function makeUid(): string {
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`;
}

export function newOutputRow(device?: AudioDeviceInfo): OutputRowConfig {
  return {
    uid: makeUid(),
    deviceId: device?.id ?? "",
    deviceName: device?.name ?? "",
    enabled: true,
    volume: 100,
    muted: false,
    delayMs: 0,
    bassDb: 0,
    trebleDb: 0,
    channelMode: "stereo",
  };
}

/** Find the connected device of a saved row. Ids win: two headsets can share a name. */
export function findOutput(
  outputs: AudioDeviceInfo[],
  row: Pick<OutputRowConfig, "deviceId" | "deviceName">
): AudioDeviceInfo | undefined {
  return (
    outputs.find((o) => o.id === row.deviceId) ??
    outputs.find((o) => row.deviceId && o.aliasIds?.includes(row.deviceId)) ??
    outputs.find((o) => row.deviceName && o.name === row.deviceName)
  );
}

/** The device to capture: the one Windows plays on, unless the user picked a fixed one. */
export function findSource(
  inv: DeviceInventory,
  cfg: Pick<AppConfig, "sourceId" | "sourceName" | "followDefaultSource">
): AudioDeviceInfo | undefined {
  const followed =
    inv.osPlatform === "windows" && cfg.followDefaultSource
      ? inv.sources.find((s) => s.id === inv.defaultSourceId)
      : undefined;
  return (
    followed ??
    inv.sources.find((s) => s.id === cfg.sourceId) ??
    inv.sources.find((s) => s.name === cfg.sourceName)
  );
}

interface AppStore {
  inventory: DeviceInventory;
  config: AppConfig;
  configPath: string;
  running: boolean;
  refreshing: boolean;
  level: number;
  rowStatus: Record<string, RowRuntimeStatus>;
  meters: Record<string, OutputMeterSample>;
  statusDetail: string;
  savedLabel: string;
  toasts: ToastMessage[];
  setInventory: (inv: DeviceInventory) => void;
  setConfig: (cfg: AppConfig) => void;
  setConfigPath: (p: string) => void;
  setRunning: (r: boolean) => void;
  setRefreshing: (r: boolean) => void;
  setLevel: (l: number) => void;
  setRowStatus: (fn: (prev: Record<string, RowRuntimeStatus>) => Record<string, RowRuntimeStatus>) => void;
  setMeters: (samples: OutputMeterSample[]) => void;
  setStatusDetail: (s: string) => void;
  setSavedLabel: (s: string) => void;
  pushToast: (kind: ToastMessage["kind"], text: string) => void;
  dismissToast: (id: string) => void;
  persistConfig: (next: AppConfig, immediate?: boolean) => void;
  addOutputRow: () => void;
  /** Add devices that are not in the router yet. Returns how many were added. */
  addOutputs: (devices: AudioDeviceInfo[]) => number;
  updateRow: (uid: string, patch: Partial<OutputRowConfig>, immediate?: boolean) => void;
  removeRow: (uid: string) => void;
}

let saveTimer: number | null = null;

export const useAppStore = create<AppStore>((set, get) => ({
  inventory: { sources: [], outputs: [], defaultSourceId: "", osPlatform: "windows" },
  config: DEFAULT_CONFIG,
  configPath: "",
  running: false,
  refreshing: false,
  level: 0,
  rowStatus: {},
  meters: {},
  statusDetail: "Ready",
  savedLabel: "Config ready",
  toasts: [],

  setInventory: (inventory) => set({ inventory }),
  setConfig: (config) => set({ config }),
  setConfigPath: (configPath) => set({ configPath }),
  setRunning: (running) => set({ running }),
  setRefreshing: (refreshing) => set({ refreshing }),
  setLevel: (level) => set({ level }),
  setRowStatus: (fn) => set((s) => ({ rowStatus: fn(s.rowStatus) })),
  setMeters: (samples) =>
    set((s) => {
      const next = { ...s.meters };
      for (const m of samples) {
        next[m.rowUid] = m;
      }
      return { meters: next };
    }),
  setStatusDetail: (statusDetail) => set({ statusDetail }),
  setSavedLabel: (savedLabel) => set({ savedLabel }),

  pushToast: (kind, text) => {
    const id = makeUid();
    set((s) => ({ toasts: [...s.toasts.slice(-3), { id, kind, text }] }));
    window.setTimeout(() => {
      get().dismissToast(id);
    }, 3800);
  },

  dismissToast: (id) =>
    set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),

  persistConfig: (next, immediate = false) => {
    set({ config: next });
    if (saveTimer !== null) window.clearTimeout(saveTimer);
    const runSave = () => {
      invoke("save_config", { config: next })
        .then(() => {
          const now = new Date();
          const hh = String(now.getHours()).padStart(2, "0");
          const mm = String(now.getMinutes()).padStart(2, "0");
          set({ savedLabel: `Saved ${hh}:${mm}` });
        })
        .catch(() => {});
    };
    if (immediate) runSave();
    else saveTimer = window.setTimeout(runSave, 300);
  },

  addOutputRow: () => {
    const { config, persistConfig } = get();
    persistConfig({ ...config, outputs: [...config.outputs, newOutputRow()] }, true);
  },

  addOutputs: (devices) => {
    const { config, inventory, persistConfig } = get();
    const inRouter = new Set(config.outputs.map((row) => findOutput(inventory.outputs, row)?.id));
    const missing = devices.filter((d) => !inRouter.has(d.id));
    if (missing.length > 0) {
      const chosen = config.outputs.filter((row) => row.deviceId || row.deviceName);
      const added = missing.map((d) => newOutputRow(d));
      persistConfig({ ...config, outputs: [...chosen, ...added] }, true);
    }
    return missing.length;
  },

  updateRow: (uid, patch, immediate = false) => {
    const { config, running, persistConfig } = get();
    const nextOutputs = config.outputs.map((r) => (r.uid === uid ? { ...r, ...patch } : r));
    persistConfig({ ...config, outputs: nextOutputs }, immediate);
    if (running) {
      const updated = nextOutputs.find((r) => r.uid === uid);
      if (updated) {
        invoke("update_output_params", {
          rowUid: uid,
          enabled: updated.enabled,
          volume: updated.volume,
          muted: updated.muted,
          delayMs: updated.delayMs,
          bassDb: updated.bassDb,
          trebleDb: updated.trebleDb,
          channelMode: updated.channelMode,
        }).catch(() => {});
      }
    }
  },

  removeRow: (uid) => {
    const { config, running, persistConfig, pushToast } = get();
    if (running) {
      pushToast("warn", "Stop routing before removing an output");
      return;
    }
    persistConfig({ ...config, outputs: config.outputs.filter((r) => r.uid !== uid) }, true);
  },
}));
