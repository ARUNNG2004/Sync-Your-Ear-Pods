import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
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
import { DevicesView } from "./components/DevicesView";
import { DEFAULT_CONFIG, findOutput, findSource, newOutputRow, useAppStore } from "./store/useAppStore";
import type {
  AppConfig,
  AudioDeviceInfo,
  BufferPreset,
  ChannelMode,
  DeviceInventory,
  DeviceKind,
  DeviceSnapshot,
  OutputMeterSample,
  OutputRowConfig,
  RouterStatusEvent,
  RowRuntimeStatus,
} from "./types";

/** Black or white, whichever is easier to read on the accent color. */
function textOn(hex: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.19 ? "#000000" : "#ffffff";
}

function badgeLabel(kind: DeviceKind): string {
  return kind === "bt" ? "BT" : kind === "ext" ? "EXT" : kind === "int" ? "INT" : "VIRT";
}

/** Value of the "System default" entry in the source list. */
const FOLLOW_DEFAULT = "system-default";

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
    setStatusDetail,
    pushToast,
    persistConfig,
    addOutputRow,
    addOutputs,
    updateRow,
    removeRow,
  } = useAppStore();

  const [expandedEq, setExpandedEq] = useState<Record<string, boolean>>({});
  const [showOnboarding, setShowOnboarding] = useState<boolean>(false);
  const isAndroid = inventory.osPlatform === "android";
  const isWindows = inventory.osPlatform === "windows";

  // Apply theme & accent CSS variables (before painting, so the wrong theme never flashes)
  useLayoutEffect(() => {
    const root = document.documentElement;
    const resolved =
      config.theme === "system"
        ? window.matchMedia("(prefers-color-scheme: light)").matches
          ? "light"
          : "dark"
        : config.theme;
    root.setAttribute("data-theme", resolved);
    const accent = config.accentColor || "#0078d4";
    root.style.setProperty("--accent", accent);
    root.style.setProperty("--on-accent", textOn(accent));
    const color = getComputedStyle(root).getPropertyValue("--chrome").trim();
    invoke("set_system_bars", { color, dark: resolved === "dark" }).catch(() => {});
  }, [config.theme, config.accentColor]);

  /** Source of the running session, to notice when the system default moves away from it. */
  const routedSource = useRef("");
  /** Routing should be on. Stays true while it waits for a second device to connect. */
  const wantsRouting = useRef(false);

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

  const handleStart = useCallback(
    async (cfgArg?: AppConfig, invArg?: DeviceInventory, automatic = false) => {
      const cfg = cfgArg ?? useAppStore.getState().config;
      const inv = invArg ?? useAppStore.getState().inventory;
      const src = findSource(inv, cfg);
      if (!src) {
        pushToast("warn", "Select a source playback device first.");
        return;
      }

      const targets: OutputRowConfig[] = [];
      const nextStatus: Record<string, RowRuntimeStatus> = {};
      const onAndroid = inv.osPlatform === "android";
      let directCount = 0;
      let copyCount = 0;
      const seen = new Set<string>();

      for (const row of cfg.outputs) {
        if (!row.enabled) {
          nextStatus[row.uid] = { state: "idle", text: "Disabled" };
          continue;
        }
        const dst = findOutput(inv.outputs, row);
        if (!dst) {
          nextStatus[row.uid] = { state: "offline", text: "Offline" };
          continue;
        }
        // Only Linux names its loopback sources after the output ("Monitor of ...").
        const isSource =
          dst.id === src.id || (inv.osPlatform === "linux" && src.name.includes(dst.name));
        if (isSource) {
          nextStatus[row.uid] = { state: "live", text: "Direct" };
          directCount += 1;
          // Android can move its own sound to another device at any time, so its engine needs to
          // know this row as well.
          if (onAndroid && !seen.has(dst.id)) {
            seen.add(dst.id);
            targets.push({ ...row, deviceId: dst.id, deviceName: dst.name });
          }
          continue;
        }
        if (seen.has(dst.id)) {
          nextStatus[row.uid] = { state: "muted", text: "Duplicate" };
          continue;
        }
        seen.add(dst.id);
        copyCount += 1;
        targets.push({ ...row, deviceId: dst.id, deviceName: dst.name });
        nextStatus[row.uid] = { state: "idle", text: "Starting..." };
      }

      setRowStatus(() => nextStatus);
      // A running Android session waits for the other device to come back.
      if (copyCount === 0 && !(onAndroid && useAppStore.getState().running)) {
        if (automatic) {
          wantsRouting.current = true;
          setStatusDetail("Waiting for another headset to connect");
          return;
        }
        pushToast(
          "warn",
          directCount > 0
            ? "Your sound already plays there. Add and enable another output to share it."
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
        routedSource.current = src.id;
        wantsRouting.current = true;
        setRunning(true);
        const total = copyCount + (directCount > 0 ? 1 : 0);
        setStatusDetail(`Routing to ${total} active output(s)`);
      } catch (err) {
        pushToast("error", `Start failed: ${String(err)}`);
      }
    },
    [pushToast, setRowStatus, setRunning, setStatusDetail]
  );

  const handleStop = useCallback(async () => {
    wantsRouting.current = false;
    try {
      await invoke("stop_routing");
    } finally {
      setRunning(false);
      setLevel(0);
      setStatusDetail("Stopped");
      setRowStatus(() => ({}));
    }
  }, [setLevel, setRowStatus, setRunning, setStatusDetail]);

  /** Apply added or reconnected outputs to a running session. */
  const restartRouting = useCallback(async () => {
    const state = useAppStore.getState();
    if (!state.running && !wantsRouting.current) return;
    // Android swaps the outputs in place; stopping there would ask to allow capturing again.
    if (state.inventory.osPlatform !== "android") await handleStop();
    await handleStart(undefined, undefined, state.inventory.osPlatform === "windows");
  }, [handleStart, handleStop]);

  /** Put every connected headset and external device into the router. Returns how many were new. */
  const addConnected = useCallback(() => {
    // Read the store, not a render: callers may just have refreshed the devices.
    const { config: cfg, inventory: inv } = useAppStore.getState();
    return addOutputs(
      inv.outputs.filter(
        (d) =>
          (d.kind !== "int" || cfg.includeInternal) && (d.kind !== "virt" || cfg.includeVirtual)
      )
    );
  }, [addOutputs]);

  /** Connect the paired headsets that the router uses but that are not connected yet. */
  const reconnectSaved = useCallback(async () => {
    const { devices } = await invoke<DeviceSnapshot>("list_known_devices");
    for (const device of devices) {
      const { config: cfg, inventory: inv } = useAppStore.getState();
      const wanted = cfg.outputs.some(
        (row) => row.enabled && row.deviceName.includes(device.name) && !findOutput(inv.outputs, row)
      );
      if (!wanted || device.transport !== "bluetooth" || !device.canPlay || device.outputId) continue;
      // Switched off or out of range is normal here. The hotplug event picks up the ones that work.
      await invoke("connect_bluetooth_device", { id: device.id }).catch(() => {});
    }
  }, []);

  useEffect(() => {
    let unsubs: Array<() => void> = [];
    let disposed = false;
    (async () => {
      const [inv, loadedCfg, cfgPath] = await Promise.all([
        invoke<DeviceInventory>("list_audio_devices").catch((err) => {
          pushToast("error", `Device scan failed: ${String(err)}`);
          return useAppStore.getState().inventory;
        }),
        invoke<AppConfig>("load_config").catch(() => DEFAULT_CONFIG),
        invoke<string>("get_config_path").catch(() => ""),
      ]);
      setInventory(inv);
      setConfigPath(cfgPath);

      const resolvedSource =
        findSource(inv, loadedCfg) ||
        inv.sources.find((s) => s.id === inv.defaultSourceId) ||
        inv.sources[0];

      const isFirstRun = !loadedCfg.outputs || loadedCfg.outputs.length === 0;
      setShowOnboarding(isFirstRun);

      const initialOutputs: OutputRowConfig[] = !isFirstRun
        ? loadedCfg.outputs
        : [newOutputRow()];

      const merged: AppConfig = {
        ...DEFAULT_CONFIG,
        ...loadedCfg,
        sourceId: resolvedSource?.id ?? "",
        sourceName: resolvedSource?.name ?? "",
        outputs: initialOutputs,
      };
      if (disposed) return;
      setConfig(merged);

      if (merged.autoStart && inv.osPlatform === "windows") {
        addConnected();
        await handleStart(undefined, undefined, true);
        reconnectSaved().catch(() => {});
      } else if (merged.autoStart && initialOutputs.some((o) => o.deviceId || o.deviceName)) {
        window.setTimeout(() => handleStart(merged, inv), 350);
      }
    })();

    Promise.all([
      listen<number>("audio-level", (ev) => {
        // One last reading can arrive just after stopping.
        if (useAppStore.getState().running) setLevel(ev.payload);
      }),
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
        const ids = (inv: DeviceInventory) => inv.outputs.map((o) => o.id).join("|");
        const { inventory: before, config: cfg } = useAppStore.getState();
        const isWin = ev.payload.osPlatform === "windows";
        const changed = ids(ev.payload) !== ids(before);
        setInventory(ev.payload);
        if (changed) pushToast("info", "Audio devices updated");
        // Windows moves its sound to a headset that connects. Capture there from now on, or the
        // other outputs get silence.
        const next = findSource(ev.payload, cfg);
        const moved =
          isWin &&
          cfg.followDefaultSource &&
          wantsRouting.current &&
          next !== undefined &&
          next.id !== routedSource.current;
        if (changed && isWin && cfg.autoStart && wantsRouting.current) addConnected();
        if (moved) pushToast("info", `Source is now ${next.name.replace(" [Loopback]", "")}`);
        // A headset that connects while routing is on starts playing right away.
        if (moved || (changed && (isWin || ev.payload.osPlatform === "android"))) restartRouting();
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
      if (disposed) fns.forEach((fn) => fn());
      else unsubs = fns;
    });

    return () => {
      disposed = true;
      unsubs.forEach((fn) => fn());
    };
  }, [
    addConnected,
    handleStart,
    handleStop,
    persistConfig,
    pushToast,
    reconnectSaved,
    restartRouting,
    setConfig,
    setConfigPath,
    setInventory,
    setLevel,
    setMeters,
    setRowStatus,
    setRunning,
    setStatusDetail,
  ]);

  const selectedSource = useMemo(
    () => findSource(inventory, config),
    [inventory, config]
  );

  const defaultSource = inventory.sources.find((s) => s.id === inventory.defaultSourceId);
  const followsDefault = isWindows && config.followDefaultSource;

  const hasMacVirtualLoopback = useMemo(
    () => inventory.sources.some((s) => s.isVirtualLoopback),
    [inventory.sources]
  );

  const addExternalOutputs = useCallback(async () => {
    const added = addConnected();
    if (added > 0) {
      pushToast("success", `Added ${added} device(s) to the router`);
      await restartRouting();
    } else {
      pushToast("info", "All connected external devices are already in the router");
    }
  }, [addConnected, pushToast, restartRouting]);

  const triggerAutoSync = async () => {
    const ids = config.outputs
      .filter((o) => o.enabled)
      .map((o) => findOutput(inventory.outputs, o))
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
            sourceId: selectedSource?.id ?? config.sourceId,
            sourceName: selectedSource?.name ?? config.sourceName,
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
          <span className="brand-title">SyncAll</span>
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

          {!isAndroid && (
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
          )}

          <button
            className="btn"
            disabled={refreshing}
            onClick={async () => {
              if (await refreshDevices()) await restartRouting();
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
                    value={followsDefault ? FOLLOW_DEFAULT : (selectedSource?.id ?? "")}
                    onChange={async (e) => {
                      const follow = e.target.value === FOLLOW_DEFAULT;
                      const id = follow ? inventory.defaultSourceId : e.target.value;
                      const src = inventory.sources.find((s) => s.id === id);
                      const next = {
                        ...config,
                        sourceId: src?.id ?? "",
                        sourceName: src?.name ?? "",
                        followDefaultSource: follow,
                      };
                      persistConfig(next, true);
                      if (running) {
                        await handleStop();
                        await handleStart(next);
                      }
                    }}
                  >
                    {isWindows && (
                      <option value={FOLLOW_DEFAULT}>
                        System default
                        {defaultSource && ` (now ${defaultSource.name.replace(" [Loopback]", "")})`}
                      </option>
                    )}
                    {inventory.sources.map((s) => (
                      <option key={s.id} value={s.id}>
                        {s.name}
                      </option>
                    ))}
                  </select>
                  {!config.miniMode && (
                    <button
                      className="btn btn-sm"
                      onClick={async () => {
                        const def = defaultSource || inventory.sources[0];
                        if (!def) return;
                        persistConfig(
                          {
                            ...config,
                            sourceId: def.id,
                            sourceName: def.name,
                            followDefaultSource: true,
                          },
                          true
                        );
                        if (isWindows && def.id !== routedSource.current) await restartRouting();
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
                    const liveDev = findOutput(inventory.outputs, row);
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
                                ? invoke("test_output", { deviceId: liveDev.id }).catch((err) =>
                                    pushToast("error", String(err))
                                  )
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
            <DevicesView
              restartRouting={restartRouting}
              addAllToRouter={async () => {
                await refreshDevices();
                await addExternalOutputs();
                const latest = useAppStore.getState().config;
                persistConfig({ ...latest, activeView: "router" }, true);
              }}
            />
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
                    {isWindows
                      ? "Set up automatically: add connected headsets and start routing"
                      : "Auto-start routing on launch"}
                  </label>
                  <div className="mono" style={{ fontSize: 11, color: "var(--fg-muted)", marginBottom: 8 }}>
                    Config: {configPath || "sync_your_ear_pods_config.json"}
                    {!isAndroid && ` | Hotkey: ${config.globalHotkey}`}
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
                    {!isAndroid && (
                      <button className="btn btn-sm" onClick={() => invoke("open_config_folder")}>
                        Open Config Folder
                      </button>
                    )}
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
