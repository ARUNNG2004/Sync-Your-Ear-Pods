export type DeviceKind = "bt" | "ext" | "int" | "virt";
export type ChannelMode = "stereo" | "mono" | "left" | "right";
export type BufferPreset = "low" | "balanced" | "stable";

export interface AudioDeviceInfo {
  id: string;
  name: string;
  kind: DeviceKind;
  sampleRate: number;
  channels: number;
  isDefault: boolean;
  isHfp: boolean;
  isVirtualLoopback: boolean;
}

export interface DeviceInventory {
  sources: AudioDeviceInfo[];
  outputs: AudioDeviceInfo[];
  defaultSourceId: string;
  osPlatform: string;
}

export interface OutputRowConfig {
  uid: string;
  deviceId: string;
  deviceName: string;
  enabled: boolean;
  volume: number;
  muted: boolean;
  delayMs: number;
  bassDb: number;
  trebleDb: number;
  channelMode: ChannelMode;
}

export interface PresetProfile {
  name: string;
  sourceId: string;
  sourceName: string;
  outputs: OutputRowConfig[];
  masterVolume: number;
}

export type RowStatusState = "idle" | "live" | "muted" | "offline" | "error";

export interface RowRuntimeStatus {
  state: RowStatusState;
  text: string;
}

export interface OutputMeterSample {
  rowUid: string;
  rms: number;
  peak: number;
  underruns: number;
  overruns: number;
  queueFillPct: number;
  latencyMs: number;
}

export type PairedDeviceType = "windows" | "mac" | "linux" | "other";
export type PairedConnectionStatus = "connecting" | "connected" | "failed";

export interface PairedDevice {
  id: string;
  name: string;
  deviceType: PairedDeviceType;
  pairingCode: string;
  status: PairedConnectionStatus;
}

export interface AppConfig {
  schemaVersion: number;
  sourceId: string;
  sourceName: string;
  outputs: OutputRowConfig[];
  includeInternal: boolean;
  includeVirtual: boolean;
  autoStart: boolean;
  startMinimized: boolean;
  launchWithOs: boolean;
  masterVolume: number;
  masterMuted: boolean;
  bufferPreset: BufferPreset;
  theme: "dark" | "light" | "system";
  accentColor: string;
  globalHotkey: string;
  miniMode: boolean;
  activeView: "router" | "bluetooth" | "health" | "settings";
  presets: PresetProfile[];
  pairedDevices: PairedDevice[];
}

export interface BluetoothDeviceEntry {
  name: string;
  category: string;
  connected: boolean;
}

export interface RouterStatusEvent {
  rowUid: string;
  state: RowStatusState;
  text: string;
}

export interface ToastMessage {
  id: string;
  kind: "info" | "success" | "warn" | "error";
  text: string;
}
