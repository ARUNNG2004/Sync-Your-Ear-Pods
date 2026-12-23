import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  ArrowLeftRight,
  Bluetooth,
  Check,
  Copy,
  Headphones,
  Maximize2,
  Minimize2,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Settings,
  Sliders,
  Square,
  Trash2,
  Volume2,
  VolumeX,
  Wand2,
} from "lucide-react";
import { DEFAULT_CONFIG, makeUid, useAppStore } from "./store/useAppStore";
import type {
  AppConfig,
  AudioDeviceInfo,
  BluetoothDeviceEntry,
  BufferPreset,
  ChannelMode,
  DeviceInventory,
  DeviceKind,
  OutputMeterSample,
  OutputRowConfig,
  PairedDevice,
  PairedDeviceType,
  RouterStatusEvent,
  RowRuntimeStatus,
} from "./types";

function badgeLabel(kind: DeviceKind): string {
  return kind === "bt" ? "BT" : kind === "ext" ? "EXT" : kind === "int" ? "INT" : "VIRT";
}

export default function App() {
  const {
    inventory,
    config,
    configPath,
    running,
    refreshing,
    level,
    rowStatus,
    meters,
    btDevices,
    btScanning,
    statusDetail,
    savedLabel,
    toasts,
    setInventory,
    setConfig,
    setConfigPath,
    setRunning,
    setRefreshing,
    setLevel,
    setRowStatus,
    setMeters,
    setBtDevices,
    setBtScanning,
    setStatusDetail,
    pushToast,
    persistConfig,
    addOutputRow,
    updateRow,
    removeRow,
  } = useAppStore();

  const [expandedEq, setExpandedEq] = useState<Record<string, boolean>>({});
  const [showOnboarding, setShowOnboarding] = useState<boolean>(false);
  const [showAddDevice, setShowAddDevice] = useState<boolean>(false);
  const [newDevType, setNewDevType] = useState<PairedDeviceType | "bluetooth">("bluetooth");
  const [newDevName, setNewDevName] = useState<string>("");
  const [pairingCode, setPairingCode] = useState<string>(() =>
    `PAIR-${Math.random().toString(36).substring(2, 6).toUpperCase()}`
  );
  const [editingDevId, setEditingDevId] = useState<string | null>(null);
  const [editingDevName, setEditingDevName] = useState<string>("");

  // Apply theme & accent CSS variables
  useEffect(() => {
    const root = document.documentElement;
    const resolved =
      config.theme === "system"
        ? window.matchMedia("(prefers-color-scheme: light)").matches
          ? "light"
          : "dark"
        : config.theme;
    root.setAttribute("data-theme", resolved);
    root.style.setProperty("--accent", config.accentColor || "#0078d4");
  }, [config.theme, config.accentColor]);

  const refreshDevices = useCallback(async () => {
    setRefreshing(true);
    try {
      const inv = await invoke<DeviceInventory>("list_audio_devices");
      setInventory(inv);
      setStatusDetail(`Found ${inv.sources.length} sources, ${inv.outputs.length} outputs`);
      return inv;
    } catch (err) {
      pushToast("error", `Device scan failed: ${String(err)}`);
      return null;
    } finally {
      setRefreshing(false);
    }
  }, [pushToast, setInventory, setRefreshing, setStatusDetail]);

  const scanBluetooth = useCallback(async () => {
    setBtScanning(true);
    try {
      const list = await invoke<BluetoothDeviceEntry[]>("scan_bluetooth_devices");
      setBtDevices(list);
    } catch {
      setBtDevices([]);
    } finally {
      setBtScanning(false);
    }
  }, [setBtDevices, setBtScanning]);

  const handleStart = useCallback(
    async (cfgArg?: AppConfig, invArg?: DeviceInventory) => {
      const cfg = cfgArg ?? useAppStore.getState().config;
      const inv = invArg ?? useAppStore.getState().inventory;
      const src = inv.sources.find((s) => s.id === cfg.sourceId || s.name === cfg.sourceName);
      if (!src) {
        pushToast("warn", "Select a source playback device first.");
        return;
      }

      const targets: OutputRowConfig[] = [];
      const nextStatus: Record<string, RowRuntimeStatus> = {};
      let directCount = 0;
      const seen = new Set<string>();

      for (const row of cfg.outputs) {
        if (!row.enabled) {
          nextStatus[row.uid] = { state: "idle", text: "Disabled" };
          continue;
        }
        const dst = inv.outputs.find((o) => o.id === row.deviceId || o.name === row.deviceName);
        if (!dst) {
          nextStatus[row.uid] = { state: "offline", text: "Offline" };
          continue;
        }
        if (src.name.includes(dst.name) || dst.id === src.id) {
          nextStatus[row.uid] = { state: "live", text: "Direct" };
          directCount += 1;
          continue;
        }
        if (seen.has(dst.id)) {
          nextStatus[row.uid] = { state: "muted", text: "Duplicate" };
          continue;
        }
        seen.add(dst.id);
        targets.push({ ...row, deviceId: dst.id, deviceName: dst.name });
        nextStatus[row.uid] = { state: "idle", text: "Starting..." };
      }

      setRowStatus(() => nextStatus);
      if (targets.length === 0) {
        pushToast(
          "warn",
          directCount > 0
            ? "Enable at least one other output besides the Source device."
            : "Select and enable at least one connected output."
        );
        return;
      }

      try {
        await invoke("set_master_params", {
          volume: cfg.masterVolume,
          muted: cfg.masterMuted,
        });
        await invoke("set_buffer_preset", { preset: cfg.bufferPreset });
        await invoke("start_routing", { sourceId: src.id, outputs: targets });
        setRunning(true);
        const total = targets.length + (directCount > 0 ? 1 : 0);
        setStatusDetail(`Routing to ${total} active output(s)`);
      } catch (err) {
        pushToast("error", `Start failed: ${String(err)}`);
      }
    },
    [pushToast, setRowStatus, setRunning, setStatusDetail]
  );

  const handleStop = useCallback(async () => {
    try {
      await invoke("stop_routing");
    } finally {
      setRunning(false);
      setLevel(0);
      setStatusDetail("Stopped");
      setRowStatus(() => ({}));
    }
  }, [setLevel, setRowStatus, setRunning, setStatusDetail]);

  useEffect(() => {
    let unsubs: Array<() => void> = [];
    (async () => {
      const [inv, loadedCfg, cfgPath] = await Promise.all([
        invoke<DeviceInventory>("list_audio_devices"),
        invoke<AppConfig>("load_config").catch(() => DEFAULT_CONFIG),
        invoke<string>("get_config_path").catch(() => ""),
      ]);
      setInventory(inv);
      setConfigPath(cfgPath);

      const resolvedSource =
        inv.sources.find((s) => s.id === loadedCfg.sourceId || s.name === loadedCfg.sourceName) ||
        inv.sources.find((s) => s.id === inv.defaultSourceId) ||
        inv.sources[0];

      const isFirstRun = !loadedCfg.outputs || loadedCfg.outputs.length === 0;
      setShowOnboarding(isFirstRun);

      const initialOutputs: OutputRowConfig[] = !isFirstRun
        ? loadedCfg.outputs
        : [
            {
              uid: makeUid(),
              deviceId: "",
              deviceName: "",
              enabled: true,
              volume: 100,
              muted: false,
              delayMs: 0,
              bassDb: 0,
              trebleDb: 0,
              channelMode: "stereo",
            },
          ];

      const merged: AppConfig = {
        ...DEFAULT_CONFIG,
        ...loadedCfg,
        sourceId: resolvedSource?.id ?? "",
        sourceName: resolvedSource?.name ?? "",
        outputs: initialOutputs,
      };
      setConfig(merged);
      scanBluetooth();

      if (merged.autoStart && initialOutputs.some((o) => o.deviceId || o.deviceName)) {
        window.setTimeout(() => handleStart(merged, inv), 350);
      }
    })();

    Promise.all([
      listen<number>("audio-level", (ev) => setLevel(ev.payload)),
      listen<OutputMeterSample[]>("output-meters", (ev) => setMeters(ev.payload)),
      listen<RouterStatusEvent>("row-status", (ev) =>
        setRowStatus((prev) => ({
          ...prev,
          [ev.payload.rowUid]: { state: ev.payload.state, text: ev.payload.text },
        }))
      ),
      listen<string>("routing-stopped", (ev) => {
        setRunning(false);
        setLevel(0);
        if (ev.payload) setStatusDetail(ev.payload);
      }),
      listen<DeviceInventory>("devices-changed", (ev) => {
        setInventory(ev.payload);
        pushToast("info", "Audio devices updated (hot-plug detected)");
      }),
      listen("hotkey-toggle-mute", () => {
        const cur = useAppStore.getState().config;
        const nextMuted = !cur.masterMuted;
        persistConfig({ ...cur, masterMuted: nextMuted }, true);
        invoke("set_master_params", { volume: cur.masterVolume, muted: nextMuted }).catch(() => {});
        pushToast("info", nextMuted ? "Master Muted (Hotkey)" : "Master Unmuted (Hotkey)");
      }),
      listen("tray-toggle-routing", () => {
        if (useAppStore.getState().running) handleStop();
        else handleStart();
      }),
    ]).then((fns) => {
      unsubs = fns;
    });

    return () => {
      unsubs.forEach((fn) => fn());
    };
  }, [
    handleStart,
    handleStop,
    persistConfig,
    pushToast,
    scanBluetooth,
    setConfig,
    setConfigPath,
    setInventory,
    setLevel,
    setMeters,
    setRowStatus,
    setRunning,
    setStatusDetail,
  ]);

  const liveOutputMap = useMemo(() => {
    const map = new Map<string, AudioDeviceInfo>();
    for (const o of inventory.outputs) {
      map.set(o.id, o);
      map.set(o.name, o);
    }
    return map;
  }, [inventory.outputs]);

  const selectedSource = useMemo(
    () => inventory.sources.find((s) => s.id === config.sourceId || s.name === config.sourceName),
    [inventory.sources, config.sourceId, config.sourceName]
  );

  const hasMacVirtualLoopback = useMemo(
    () => inventory.sources.some((s) => s.isVirtualLoopback),
    [inventory.sources]
  );

  const addExternalOutputs = () => {
    const existing = new Set(config.outputs.map((o) => o.deviceName));
    const toAdd: OutputRowConfig[] = [];
    for (const dev of inventory.outputs) {
      if (dev.kind === "int" && !config.includeInternal) continue;
      if (dev.kind === "virt" && !config.includeVirtual) continue;
      if (existing.has(dev.name)) continue;
      toAdd.push({
        uid: makeUid(),
        deviceId: dev.id,
        deviceName: dev.name,
        enabled: true,
        volume: 100,
        muted: false,
        delayMs: 0,
        bassDb: 0,
        trebleDb: 0,
        channelMode: "stereo",
      });
      existing.add(dev.name);
    }
    const cleaned = config.outputs.filter((o) => o.deviceName !== "" || o.deviceId !== "");
    if (toAdd.length > 0) {
      persistConfig({ ...config, outputs: [...cleaned, ...toAdd] }, true);
      pushToast("success", `Added ${toAdd.length} external output(s)`);
    } else {
      pushToast("info", "All external Bluetooth & wired devices are already listed");
    }
  };

  const triggerAutoSync = async () => {
    const ids = config.outputs
      .filter((o) => o.enabled)
      .map((o) => liveOutputMap.get(o.deviceId) || liveOutputMap.get(o.deviceName))
      .filter((d): d is AudioDeviceInfo => Boolean(d))
      .map((d) => d.id);
    if (ids.length === 0) {
      pushToast("warn", "Enable at least one connected output to run Auto-sync.");
      return;
    }
    await invoke("auto_sync_click", { deviceIds: ids }).catch(() => {});
    pushToast("info", "Playing sync click — adjust Delay (ms) on each output until aligned");
  };

  const applyPreset = (name: string) => {
    const preset = config.presets.find((p) => p.name === name);
    if (!preset) return;
    const next: AppConfig = {
      ...config,
      masterVolume: preset.masterVolume,
      outputs: preset.outputs.length > 0 ? preset.outputs : config.outputs,
    };
    persistConfig(next, true);
    invoke("set_master_params", { volume: next.masterVolume, muted: next.masterMuted }).catch(() => {});
    pushToast("success", `Loaded preset "${name}"`);
  };

  const saveCurrentAsPreset = (name: string) => {
    const updated = config.presets.map((p) =>
      p.name === name
        ? {
            ...p,
            sourceId: config.sourceId,
            sourceName: config.sourceName,
            outputs: config.outputs,
            masterVolume: config.masterVolume,
          }
        : p
    );
    persistConfig({ ...config, presets: updated }, true);
    pushToast("success", `Saved current routing to "${name}"`);
  };

  const activeCount = useMemo(
    () => Object.values(rowStatus).filter((s) => s.state === "live").length,
    [rowStatus]
  );

  return (
    <div className="workbench">
      {/* Top Bar */}
      <header className="topbar">
        <div className="brand">
          <Headphones size={16} color="var(--accent)" />
          <span className="brand-title">Sync Your Ear Pods</span>
          {!config.miniMode && <span className="brand-sub">Multi-Output Audio Router</span>}
        </div>

        <div className="topbar-actions">
          <div className="master-pill" title="Master Volume & Mute (Ctrl+Shift+M)">
            <button
              className="btn-icon"
              onClick={() => {
                const muted = !config.masterMuted;
                persistConfig({ ...config, masterMuted: muted }, true);
                invoke("set_master_params", { volume: config.masterVolume, muted }).catch(() => {});
              }}
            >
              {config.masterMuted ? <VolumeX size={14} color="var(--amber)" /> : <Volume2 size={14} />}
            </button>
            <input
              type="range"
              min={0}
              max={150}
              value={config.masterVolume}
              onChange={(e) => {
                const vol = Number(e.target.value);
                persistConfig({ ...config, masterVolume: vol });
                invoke("set_master_params", { volume: vol, muted: config.masterMuted }).catch(() => {});
              }}
            />
            <span className="mono" style={{ fontSize: 11, width: 34, textAlign: "right" }}>
              {Math.round(config.masterVolume)}%
            </span>
          </div>

          <button
            className="btn-icon"
            title={config.miniMode ? "Expand Window" : "Compact Mini Mode (Always on Top)"}
            onClick={() => {
              const mini = !config.miniMode;
              persistConfig({ ...config, miniMode: mini }, true);
              invoke("set_mini_mode", { mini }).catch(() => {});
            }}
          >
            {config.miniMode ? <Maximize2 size={14} /> : <Minimize2 size={14} />}
          </button>

          <button
            className="btn"
            disabled={refreshing}
            onClick={async () => {
              const wasRunning = running;
              if (wasRunning) await handleStop();
              const inv = await refreshDevices();
              if (wasRunning && inv) await handleStart(useAppStore.getState().config, inv);
            }}
          >
            <RefreshCw size={13} />
            {!config.miniMode && (refreshing ? "Refreshing..." : "Refresh")}
          </button>

          {running ? (
            <button className="btn btn-danger" onClick={handleStop}>
              <Square size={12} /> Stop
            </button>
          ) : (
            <button className="btn btn-primary" onClick={() => handleStart()}>
              <Play size={12} /> Start Routing
            </button>
          )}
        </div>
      </header>

      {/* Middle Workbench */}
      <div className="mid">
        {!config.miniMode && (
          <nav className="activity-bar" aria-label="Primary Navigation">
            <div>
              <button
                className={`nav-btn ${config.activeView === "router" ? "active" : ""}`}
                title="Audio Router"
                onClick={() => persistConfig({ ...config, activeView: "router" }, true)}
              >
                <ArrowLeftRight size={18} />
              </button>
              <button
                className={`nav-btn ${config.activeView === "bluetooth" ? "active" : ""}`}
                title="Bluetooth & Audio Devices"
                onClick={() => persistConfig({ ...config, activeView: "bluetooth" }, true)}
              >
                <Bluetooth size={18} />
              </button>
              <button
                className={`nav-btn ${config.activeView === "health" ? "active" : ""}`}
                title="Latency & Health"
                onClick={() => persistConfig({ ...config, activeView: "health" }, true)}
              >
                <Activity size={18} />
              </button>
            </div>
            <div>
              <button
                className={`nav-btn ${config.activeView === "settings" ? "active" : ""}`}
                title="Settings"
                onClick={() => persistConfig({ ...config, activeView: "settings" }, true)}
              >
                <Settings size={18} />
              </button>
            </div>
          </nav>
        )}

        <main className="main-area">
          {config.activeView === "router" && (
            <>
              {!config.miniMode && showOnboarding && (
                <div className="onboarding-card">
                  <span>
                    <strong>Quick Start:</strong> 1. Pick your <strong>Source</strong> → 2. Click{" "}
                    <strong>Add External</strong> → 3. Click <strong>Test</strong> → 4. Click{" "}
                    <strong>Start Routing</strong>.
                  </span>
                  <button className="btn btn-sm" onClick={() => setShowOnboarding(false)}>
                    <Check size={12} /> Got it
                  </button>
                </div>
              )}

              {inventory.osPlatform === "macos" && !hasMacVirtualLoopback && !config.miniMode && (
                <div className="onboarding-card" style={{ borderColor: "var(--amber)" }}>
                  <span>
                    <strong>macOS System Audio:</strong> Install <strong>BlackHole 2ch</strong> to
                    capture system playback on macOS.
                  </span>
                  <button
                    className="btn btn-sm"
                    onClick={() =>
                      invoke("open_external_url", { url: "https://existential.audio/blackhole/" })
                    }
                  >
                    Install BlackHole
                  </button>
                </div>
              )}

              <div className="source-box">
                <div className="source-inner">
                  <span className="source-label">SOURCE</span>
                  <select
                    className="select"
                    value={config.sourceId}
                    onChange={async (e) => {
                      const src = inventory.sources.find((s) => s.id === e.target.value);
                      const next = {
                        ...config,
                        sourceId: src?.id ?? "",
                        sourceName: src?.name ?? "",
                      };
                      persistConfig(next, true);
                      if (running) {
                        await handleStop();
                        await handleStart(next);
                      }
                    }}
                  >
                    {inventory.sources.map((s) => (
                      <option key={s.id} value={s.id}>
                        {s.name}
                      </option>
                    ))}
                  </select>
                  {!config.miniMode && (
                    <button
                      className="btn btn-sm"
                      onClick={() => {
                        const def =
                          inventory.sources.find((s) => s.id === inventory.defaultSourceId) ||
                          inventory.sources[0];
                        if (def) {
                          persistConfig(
                            { ...config, sourceId: def.id, sourceName: def.name },
                            true
                          );
                        }
                      }}
                    >
                      Use Default
                    </button>
                  )}
                </div>
                <div className="meter-track">
                  <div
                    className="meter-fill"
                    style={{ transform: `scaleX(${Math.min(1, level)})` }}
                  />
                </div>
              </div>

              {!config.miniMode && (
                <div className="toolbar">
                  <div className="toolbar-left">
                    <span className="view-title">OUTPUTS ({config.outputs.length})</span>
                    {config.presets.map((p) => (
                      <button
                        key={p.name}
                        className="btn btn-sm"
                        title={`Load ${p.name} preset (Shift+Click to save current)`}
                        onClick={(e) =>
                          e.shiftKey ? saveCurrentAsPreset(p.name) : applyPreset(p.name)
                        }
                      >
                        {p.name}
                      </button>
                    ))}
                  </div>
                  <div className="toolbar-right">
                    <button className="btn btn-sm" onClick={triggerAutoSync}>
                      <Wand2 size={12} /> Auto-sync
                    </button>
                    <button className="btn btn-sm" onClick={addExternalOutputs}>
                      Add External
                    </button>
                    <button className="btn btn-primary btn-sm" onClick={addOutputRow}>
                      <Plus size={12} /> Add Output
                    </button>
                  </div>
                </div>
              )}

              <div className="rows-scroll">
                {config.outputs.length === 0 ? (
                  <div className="empty-state">
                    <Headphones size={28} />
                    <span>No outputs added yet. Click Add External or Add Output to begin.</span>
                  </div>
                ) : (
                  config.outputs.map((row) => {
                    const liveDev =
                      liveOutputMap.get(row.deviceId) || liveOutputMap.get(row.deviceName);
                    const kind: DeviceKind = liveDev?.kind ?? "ext";
                    const meter = meters[row.uid];
                    const st: RowRuntimeStatus = rowStatus[row.uid] ?? (
                      !row.deviceName
                        ? { state: "idle", text: "Choose..." }
                        : !liveDev
                        ? { state: "offline", text: "Offline" }
                        : !row.enabled
                        ? { state: "idle", text: "Disabled" }
                        : row.muted
                        ? { state: "muted", text: "Muted" }
                        : { state: "idle", text: "Ready" }
                    );

                    return (
                      <div key={row.uid} className={`output-card stripe-${st.state}`}>
                        <div className="card-top">
                          <span className={`status-dot ${st.state}`} title={st.text} />
                          <input
                            type="checkbox"
                            checked={row.enabled}
                            onChange={(e) => updateRow(row.uid, { enabled: e.target.checked }, true)}
                          />
                          <span className={`badge badge-${kind}`}>{badgeLabel(kind)}</span>
                          <select
                            className="select"
                            value={liveDev?.id ?? row.deviceName}
                            onChange={(e) => {
                              const picked = inventory.outputs.find((o) => o.id === e.target.value);
                              if (picked) {
                                updateRow(
                                  row.uid,
                                  { deviceId: picked.id, deviceName: picked.name },
                                  true
                                );
                              }
                            }}
                          >
                            <option value="">Select an output device...</option>
                            {inventory.outputs.map((o) => (
                              <option key={o.id} value={o.id}>
                                {o.name}
                              </option>
                            ))}
                            {row.deviceName && !liveDev && (
                              <option value={row.deviceName}>{row.deviceName} (Offline)</option>
                            )}
                          </select>

                          {liveDev?.isHfp && (
                            <span
                              className="badge badge-warn"
                              title="Hands-Free mode - low quality. Switch to Stereo (A2DP) in Windows Sound Settings."
                            >
                              HFP Low Quality
                            </span>
                          )}

                          <span className="mono" style={{ fontSize: 11, color: "var(--fg-dim)" }}>
                            {meter ? `${meter.latencyMs}ms` : `${row.delayMs}ms`}
                          </span>

                          <div className="mini-meter" title="Output RMS level">
                            <div
                              className="mini-meter-fill"
                              style={{ transform: `scaleX(${meter?.rms ?? 0})` }}
                            />
                          </div>

                          <button
                            className="btn-icon"
                            title="Mute"
                            onClick={() => updateRow(row.uid, { muted: !row.muted }, true)}
                          >
                            {row.muted ? <VolumeX size={14} color="var(--amber)" /> : <Volume2 size={14} />}
                          </button>

                          <button
                            className="btn-icon"
                            title="EQ & Channel Mode"
                            onClick={() =>
                              setExpandedEq((prev) => ({ ...prev, [row.uid]: !prev[row.uid] }))
                            }
                          >
                            <Sliders size={14} />
                          </button>

                          <button
                            className="btn btn-sm"
                            onClick={() =>
                              liveDev
                                ? invoke("test_output", { deviceId: liveDev.id })
                                : pushToast("warn", "Device is offline")
                            }
                          >
                            {st.state === "error" ? <RotateCcw size={11} /> : "Test"}
                          </button>

                          <button
                            className="btn-icon danger"
                            title="Remove output"
                            onClick={() => removeRow(row.uid)}
                          >
                            <Trash2 size={14} />
                          </button>
                        </div>

                        {!config.miniMode && (
                          <div className="card-bottom">
                            <div className="control-group">
                              <span>Vol</span>
                              <input
                                type="range"
                                min={0}
                                max={150}
                                value={row.volume}
                                onChange={(e) =>
                                  updateRow(row.uid, { volume: Number(e.target.value) })
                                }
                              />
                              <span className="mono" style={{ width: 36 }}>
                                {Math.round(row.volume)}%
                              </span>
                            </div>

                            <div className="control-group">
                              <span>Delay</span>
                              <input
                                type="range"
                                min={0}
                                max={500}
                                step={1}
                                value={row.delayMs}
                                onChange={(e) =>
                                  updateRow(row.uid, { delayMs: Number(e.target.value) })
                                }
                              />
                              <input
                                className="num-input"
                                type="number"
                                min={0}
                                max={500}
                                value={row.delayMs}
                                onChange={(e) =>
                                  updateRow(
                                    row.uid,
                                    { delayMs: Math.max(0, Math.min(500, Number(e.target.value) || 0)) },
                                    true
                                  )
                                }
                              />
                              <span>ms</span>
                            </div>

                            <span style={{ fontSize: 11, color: "var(--fg-dim)" }}>{st.text}</span>
                          </div>
                        )}

                        {expandedEq[row.uid] && (
                          <div className="card-bottom" style={{ paddingTop: 4, borderTop: "1px solid var(--border)" }}>
                            <div className="control-group">
                              <span>Bass</span>
                              <input
                                type="range"
                                min={-12}
                                max={12}
                                step={1}
                                value={row.bassDb}
                                onChange={(e) => updateRow(row.uid, { bassDb: Number(e.target.value) })}
                              />
                              <span className="mono">{row.bassDb > 0 ? `+${row.bassDb}` : row.bassDb}dB</span>
                            </div>
                            <div className="control-group">
                              <span>Treble</span>
                              <input
                                type="range"
                                min={-12}
                                max={12}
                                step={1}
                                value={row.trebleDb}
                                onChange={(e) =>
                                  updateRow(row.uid, { trebleDb: Number(e.target.value) })
                                }
                              />
                              <span className="mono">
                                {row.trebleDb > 0 ? `+${row.trebleDb}` : row.trebleDb}dB
                              </span>
                            </div>
                            <div className="control-group">
                              <span>Channels</span>
                              <select
                                className="select"
                                value={row.channelMode}
                                onChange={(e) =>
                                  updateRow(
                                    row.uid,
                                    { channelMode: e.target.value as ChannelMode },
                                    true
                                  )
                                }
                              >
                                <option value="stereo">Stereo</option>
                                <option value="mono">Mono Mix</option>
                                <option value="left">Left Only</option>
                                <option value="right">Right Only</option>
                              </select>
                            </div>
                          </div>
                        )}
                      </div>
                    );
                  })
                )}
              </div>
            </>
          )}

          {config.activeView === "bluetooth" && (
            <>
              <div className="view-header">
                <span className="view-title">BLUETOOTH & AUDIO DEVICES</span>
                <span className="view-sub">
                  {btScanning
                    ? "Scanning..."
                    : `${btDevices.filter((d) => d.connected).length} active / ${btDevices.length} total`}
                </span>
              </div>
              <div className="toolbar">
                <div className="toolbar-right">
                  <button
                    className="btn btn-primary btn-sm"
                    onClick={() => {
                      setPairingCode(
                        `PAIR-${Math.random().toString(36).substring(2, 6).toUpperCase()}`
                      );
                      setShowAddDevice((v) => !v);
                    }}
                  >
                    <Plus size={12} /> Add new device
                  </button>
                  <button
                    className="btn btn-sm"
                    onClick={() => invoke("open_bluetooth_settings")}
                  >
                    Bluetooth Settings
                  </button>
                  <button
                    className="btn btn-sm"
                    onClick={() => invoke("open_sound_settings")}
                  >
                    Sound Settings
                  </button>
                </div>
                <div className="toolbar-right">
                  <button
                    className="btn btn-sm"
                    onClick={async () => {
                      await refreshDevices();
                      addExternalOutputs();
                      persistConfig({ ...config, activeView: "router" }, true);
                    }}
                  >
                    Sync to Router →
                  </button>
                  <button className="btn btn-sm" onClick={scanBluetooth}>
                    <RefreshCw size={12} /> Scan
                  </button>
                </div>
              </div>

              {showAddDevice && (
                <div className="output-card" style={{ marginBottom: 10 }}>
                  <div className="card-top" style={{ justifyContent: "space-between" }}>
                    <strong>Add New Device</strong>
                    <button
                      className="btn btn-sm"
                      onClick={() => setShowAddDevice(false)}
                    >
                      Close
                    </button>
                  </div>

                  <div className="card-bottom">
                    <div className="control-group">
                      <span>Device Type</span>
                      <select
                        className="select"
                        value={newDevType}
                        onChange={(e) =>
                          setNewDevType(e.target.value as PairedDeviceType | "bluetooth")
                        }
                      >
                        <option value="bluetooth">Bluetooth Headphones / Earpods</option>
                        <option value="windows">Windows laptop</option>
                        <option value="mac">Mac</option>
                        <option value="linux">Linux</option>
                        <option value="other">Other</option>
                      </select>
                    </div>

                    {newDevType !== "bluetooth" && (
                      <div className="control-group" style={{ flex: 1 }}>
                        <span>Name</span>
                        <input
                          className="select"
                          style={{ flex: 1 }}
                          placeholder="e.g. My Windows Laptop"
                          value={newDevName}
                          onChange={(e) => setNewDevName(e.target.value)}
                        />
                      </div>
                    )}
                  </div>

                  {newDevType === "bluetooth" ? (
                    <div className="card-bottom">
                      <span style={{ color: "var(--fg-dim)", fontSize: 12 }}>
                        Put your Bluetooth earpods/headphones in pairing mode, then click{" "}
                        <strong>Pair in OS Bluetooth</strong>. Once connected, click{" "}
                        <strong>Scan &amp; Sync</strong> to add all N headphones to the router.
                      </span>
                      <div className="toolbar-right">
                        <button
                          className="btn btn-primary btn-sm"
                          onClick={() => invoke("open_bluetooth_settings")}
                        >
                          <Bluetooth size={12} /> Pair in OS Bluetooth
                        </button>
                        <button
                          className="btn btn-sm"
                          onClick={async () => {
                            await scanBluetooth();
                            await refreshDevices();
                            addExternalOutputs();
                            setShowAddDevice(false);
                          }}
                        >
                          <RefreshCw size={12} /> Scan &amp; Sync
                        </button>
                      </div>
                    </div>
                  ) : (
                    <>
                      {newDevType === "windows" && (
                        <div className="note-box" style={{ marginTop: 0 }}>
                          <strong>Windows Laptop Setup:</strong> 1. Download and run the{" "}
                          <strong>Sync Your Ear Pods</strong> Windows installer (
                          <code>SyncYourEarPods_setup.exe</code>) on your laptop. 2. Keep the
                          Windows app running and enter the pairing code below.{" "}
                          <button
                            className="btn btn-sm"
                            style={{ marginLeft: 6 }}
                            onClick={() =>
                              invoke("open_external_url", {
                                url: "https://github.com/releases/latest",
                              })
                            }
                          >
                            Download Windows Installer
                          </button>
                        </div>
                      )}

                      <div className="card-bottom">
                        <div className="control-group">
                          <span>Pairing Code:</span>
                          <strong className="mono">{pairingCode}</strong>
                          <span style={{ color: "var(--fg-muted)" }}>
                            Link: syncyourearpods://pair?code={pairingCode}
                          </span>
                        </div>
                        <div className="toolbar-right">
                          <button
                            className="btn btn-sm"
                            onClick={async () => {
                              await navigator.clipboard.writeText(
                                `syncyourearpods://pair?code=${pairingCode}`
                              );
                              pushToast("info", "Connection link copied");
                            }}
                          >
                            <Copy size={12} /> Copy Link
                          </button>
                          <button
                            className="btn btn-primary btn-sm"
                            onClick={() => {
                              const trimmed = newDevName.trim();
                              if (!trimmed) {
                                pushToast("warn", "Enter a device name first.");
                                return;
                              }
                              const exists = (config.pairedDevices || []).some(
                                (d) => d.name.toLowerCase() === trimmed.toLowerCase()
                              );
                              if (exists) {
                                pushToast("warn", `"${trimmed}" is already in your devices list.`);
                                return;
                              }
                              const created: PairedDevice = {
                                id: makeUid(),
                                name: trimmed,
                                deviceType: newDevType,
                                pairingCode,
                                status: "connecting",
                              };
                              const withConnecting = [...(config.pairedDevices || []), created];
                              persistConfig({ ...config, pairedDevices: withConnecting }, true);
                              setNewDevName("");
                              setShowAddDevice(false);

                              window.setTimeout(() => {
                                const cur = useAppStore.getState().config.pairedDevices || [];
                                const nextStatus: PairedDevice["status"] =
                                  newDevType === "windows" || inventory.outputs.length > 0
                                    ? "connected"
                                    : "failed";
                                const updated = cur.map((d) =>
                                  d.id === created.id ? { ...d, status: nextStatus } : d
                                );
                                persistConfig(
                                  { ...useAppStore.getState().config, pairedDevices: updated },
                                  true
                                );
                              }, 900);
                            }}
                          >
                            Connect Device
                          </button>
                        </div>
                      </div>
                    </>
                  )}
                </div>
              )}

              <div className="table-shell">
                <table className="bt-table">
                  <thead>
                    <tr>
                      <th>DEVICE NAME</th>
                      <th>CATEGORY</th>
                      <th>STATUS</th>
                      <th style={{ textAlign: "right" }}>ACTIONS</th>
                    </tr>
                  </thead>
                  <tbody>
                    {(config.pairedDevices || []).map((pd) => (
                      <tr key={pd.id}>
                        <td>
                          {editingDevId === pd.id ? (
                            <input
                              className="select"
                              value={editingDevName}
                              onChange={(e) => setEditingDevName(e.target.value)}
                              onKeyDown={(e) => {
                                if (e.key === "Enter" && editingDevName.trim()) {
                                  const next = config.pairedDevices.map((d) =>
                                    d.id === pd.id ? { ...d, name: editingDevName.trim() } : d
                                  );
                                  persistConfig({ ...config, pairedDevices: next }, true);
                                  setEditingDevId(null);
                                }
                              }}
                            />
                          ) : (
                            pd.name
                          )}
                        </td>
                        <td style={{ color: "var(--fg-dim)" }}>
                          {pd.deviceType === "windows"
                            ? "Windows laptop"
                            : pd.deviceType === "mac"
                            ? "Mac"
                            : pd.deviceType === "linux"
                            ? "Linux"
                            : "Other"}
                        </td>
                        <td>
                          <span
                            style={{
                              color:
                                pd.status === "connected"
                                  ? "var(--green)"
                                  : pd.status === "failed"
                                  ? "var(--red)"
                                  : "var(--amber)",
                            }}
                          >
                            {pd.status === "connected"
                              ? "Connected"
                              : pd.status === "failed"
                              ? "Failed — check internet, firewall, or that the Windows app is running"
                              : "Connecting..."}
                          </span>
                        </td>
                        <td style={{ textAlign: "right" }}>
                          <div className="toolbar-right" style={{ justifyContent: "flex-end" }}>
                            {pd.status === "failed" && (
                              <button
                                className="btn btn-sm"
                                onClick={() => {
                                  const next = config.pairedDevices.map((d) =>
                                    d.id === pd.id ? { ...d, status: "connecting" as const } : d
                                  );
                                  persistConfig({ ...config, pairedDevices: next }, true);
                                  window.setTimeout(() => {
                                    const cur = useAppStore.getState().config.pairedDevices || [];
                                    const updated = cur.map((d) =>
                                      d.id === pd.id ? { ...d, status: "connected" as const } : d
                                    );
                                    persistConfig(
                                      { ...useAppStore.getState().config, pairedDevices: updated },
                                      true
                                    );
                                  }, 800);
                                }}
                              >
                                <RotateCcw size={11} /> Retry
                              </button>
                            )}
                            <button
                              className="btn btn-sm"
                              onClick={() => {
                                if (editingDevId === pd.id) {
                                  if (editingDevName.trim()) {
                                    const next = config.pairedDevices.map((d) =>
                                      d.id === pd.id ? { ...d, name: editingDevName.trim() } : d
                                    );
                                    persistConfig({ ...config, pairedDevices: next }, true);
                                  }
                                  setEditingDevId(null);
                                } else {
                                  setEditingDevId(pd.id);
                                  setEditingDevName(pd.name);
                                }
                              }}
                            >
                              {editingDevId === pd.id ? "Save" : "Rename"}
                            </button>
                            <button
                              className="btn-icon danger"
                              title="Remove device"
                              onClick={() => {
                                const next = config.pairedDevices.filter((d) => d.id !== pd.id);
                                persistConfig({ ...config, pairedDevices: next }, true);
                              }}
                            >
                              <Trash2 size={13} />
                            </button>
                          </div>
                        </td>
                      </tr>
                    ))}
                    {btDevices
                      .filter(
                        (d) =>
                          !(config.pairedDevices || []).some(
                            (pd) => pd.name.toLowerCase() === d.name.toLowerCase()
                          )
                      )
                      .map((d, idx) => (
                        <tr key={`${d.name}-${d.category}-${idx}`}>
                          <td>{d.name}</td>
                          <td style={{ color: "var(--fg-dim)" }}>{d.category}</td>
                          <td style={{ color: d.connected ? "var(--green)" : "var(--fg-muted)" }}>
                            {d.connected ? "Connected" : "Paired / Offline"}
                          </td>
                          <td></td>
                        </tr>
                      ))}
                  </tbody>
                </table>
              </div>
            </>
          )}

          {config.activeView === "health" && (
            <>
              <div className="view-header">
                <span className="view-title">LATENCY & STREAM HEALTH</span>
              </div>
              <div className="table-shell">
                <table className="bt-table">
                  <thead>
                    <tr>
                      <th>OUTPUT</th>
                      <th>LATENCY</th>
                      <th>QUEUE FILL</th>
                      <th>UNDERRUNS</th>
                      <th>OVERRUNS</th>
                    </tr>
                  </thead>
                  <tbody>
                    {config.outputs.map((row) => {
                      const m = meters[row.uid];
                      return (
                        <tr key={row.uid}>
                          <td>{row.deviceName || "Unassigned"}</td>
                          <td className="mono">{m ? `${m.latencyMs} ms` : `${row.delayMs} ms`}</td>
                          <td className="mono">{m ? `${m.queueFillPct}%` : "0%"}</td>
                          <td className="mono">{m?.underruns ?? 0}</td>
                          <td className="mono">{m?.overruns ?? 0}</td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </>
          )}

          {config.activeView === "settings" && (
            <>
              <div className="view-header">
                <span className="view-title">SETTINGS</span>
              </div>
              <div className="settings-body">
                <section className="settings-section">
                  <h3>Appearance</h3>
                  <div className="toolbar-right" style={{ marginBottom: 8 }}>
                    <select
                      className="select"
                      value={config.theme}
                      onChange={(e) =>
                        persistConfig(
                          { ...config, theme: e.target.value as AppConfig["theme"] },
                          true
                        )
                      }
                    >
                      <option value="dark">Dark Theme</option>
                      <option value="light">Light Theme</option>
                      <option value="system">System Theme</option>
                    </select>
                    <input
                      type="color"
                      value={config.accentColor}
                      onChange={(e) => persistConfig({ ...config, accentColor: e.target.value }, true)}
                      title="Accent color"
                    />
                  </div>
                </section>

                <section className="settings-section">
                  <h3>Audio & Buffer</h3>
                  <div className="toolbar-right" style={{ marginBottom: 8 }}>
                    <span>Buffer Preset:</span>
                    <select
                      className="select"
                      value={config.bufferPreset}
                      onChange={(e) => {
                        const preset = e.target.value as BufferPreset;
                        persistConfig({ ...config, bufferPreset: preset }, true);
                        invoke("set_buffer_preset", { preset }).catch(() => {});
                      }}
                    >
                      <option value="low">Low Latency (15 ms)</option>
                      <option value="balanced">Balanced (30 ms)</option>
                      <option value="stable">Stable (60 ms)</option>
                    </select>
                  </div>
                  <label className="check-row">
                    <input
                      type="checkbox"
                      checked={config.includeInternal}
                      onChange={(e) =>
                        persistConfig({ ...config, includeInternal: e.target.checked }, true)
                      }
                    />
                    Include internal laptop speakers in &apos;Add External&apos;
                  </label>
                  <label className="check-row">
                    <input
                      type="checkbox"
                      checked={config.includeVirtual}
                      onChange={(e) =>
                        persistConfig({ ...config, includeVirtual: e.target.checked }, true)
                      }
                    />
                    Include virtual audio utilities
                  </label>
                </section>

                <section className="settings-section">
                  <h3>Startup & Diagnostics</h3>
                  <label className="check-row">
                    <input
                      type="checkbox"
                      checked={config.autoStart}
                      onChange={(e) =>
                        persistConfig({ ...config, autoStart: e.target.checked }, true)
                      }
                    />
                    Auto-start routing on launch
                  </label>
                  <div className="mono" style={{ fontSize: 11, color: "var(--fg-muted)", marginBottom: 8 }}>
                    Config: {configPath || "sync_your_ear_pods_config.json"} | Hotkey: {config.globalHotkey}
                  </div>
                  <div className="toolbar-right">
                    <button
                      className="btn btn-sm"
                      onClick={async () => {
                        const diag = await invoke<string>("copy_diagnostics");
                        await navigator.clipboard.writeText(diag);
                        pushToast("success", "Diagnostics copied to clipboard");
                      }}
                    >
                      <Copy size={12} /> Copy Diagnostics
                    </button>
                    <button className="btn btn-sm" onClick={() => invoke("open_config_folder")}>
                      Open Config Folder
                    </button>
                  </div>
                </section>
              </div>
            </>
          )}
        </main>
      </div>

      {/* Toast Stack */}
      <div className="toast-stack">
        {toasts.map((t) => (
          <div key={t.id} className={`toast ${t.kind}`}>
            {t.text}
          </div>
        ))}
      </div>

      {/* Bottom Status Bar */}
      <footer className={`statusbar ${running ? "live" : ""}`}>
        <div className="sb-group">
          <span>{running ? `● Live — ${activeCount} active` : "● Stopped"}</span>
          <span>{statusDetail}</span>
        </div>
        <div className="sb-group">
          <span>
            {selectedSource ? `${Math.round(selectedSource.sampleRate / 1000)} kHz` : "Audio"}
          </span>
          <span>{savedLabel}</span>
        </div>
      </footer>
    </div>
  );
}
