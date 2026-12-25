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
  /** Other ids of the same physical device. */
  aliasIds?: string[];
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

export interface AppConfig {
  schemaVersion: number;
  sourceId: string;
  sourceName: string;
  /** Windows: capture whatever device the system plays on, also when that changes. */
  followDefaultSource: boolean;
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
}

export type DeviceType = "headphones" | "speaker" | "tv" | "phone" | "computer" | "other";
export type Transport = "bluetooth" | "wired" | "builtIn" | "virtual";
export type RadioState = "on" | "off" | "missing" | "needsPermission" | "unknown";

/** One physical device that is paired, plugged in or built in. */
export interface DeviceEntry {
  id: string;
  name: string;
  deviceType: DeviceType;
  transport: Transport;
  connected: boolean;
  canPlay: boolean;
  /** Router output to play through; null until the device is ready for audio. */
  outputId: string | null;
}

export interface DeviceSnapshot {
  radio: RadioState;
  canPair: boolean;
  canConnect: boolean;
  devices: DeviceEntry[];
}

/** A nearby device that is not paired yet. */
export interface FoundDevice {
  id: string;
  address: string;
  name: string;
  deviceType: DeviceType;
  canPlay: boolean;
}

export interface DiscoveryUpdate {
  scanning: boolean;
  devices: FoundDevice[];
}

export interface PairingRequest {
  name: string;
  kind: "confirm" | "enter" | "display";
  pin: string;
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
