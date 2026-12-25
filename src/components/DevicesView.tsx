import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Bluetooth, Plus, RefreshCw, Trash2, X } from "lucide-react";
import { findOutput, useAppStore } from "../store/useAppStore";
import type {
  DeviceEntry,
  DeviceInventory,
  DeviceSnapshot,
  DeviceType,
  DiscoveryUpdate,
  FoundDevice,
  PairingRequest,
} from "../types";

const TYPE_LABEL: Record<DeviceType, string> = {
  headphones: "Headphones",
  speaker: "Speaker",
  tv: "TV",
  phone: "Phone",
  computer: "Computer",
  other: "Other",
};

const TRANSPORT_LABEL: Record<DeviceEntry["transport"], string> = {
  bluetooth: "Bluetooth",
  wired: "Wired",
  builtIn: "Built-in",
  virtual: "Virtual",
};

const EMPTY: DeviceSnapshot = { radio: "unknown", canPair: false, canConnect: false, devices: [] };
const NOTHING_FOUND: DiscoveryUpdate = { scanning: false, devices: [] };

function statusOf(device: DeviceEntry): { text: string; color: string } {
  if (!device.connected) return { text: "Paired, not connected", color: "var(--fg-muted)" };
  if (!device.canPlay) return { text: "Connected, no audio output", color: "var(--fg-muted)" };
  if (!device.outputId) return { text: "Connected, audio not ready", color: "var(--amber)" };
  return { text: "Connected", color: "var(--green)" };
}

interface Props {
  restartRouting: () => Promise<void>;
  addAllToRouter: () => Promise<void>;
}

export function DevicesView({ restartRouting, addAllToRouter }: Props) {
  const { inventory, config, setInventory, addOutputs, pushToast } = useAppStore();
  const [snapshot, setSnapshot] = useState<DeviceSnapshot>(EMPTY);
  const [loading, setLoading] = useState(true);
  const [adding, setAdding] = useState(false);
  const [discovery, setDiscovery] = useState<DiscoveryUpdate>(NOTHING_FOUND);
  const [showOther, setShowOther] = useState(false);
  /** Id of the device being paired, connected or removed. The radio handles one at a time. */
  const [busy, setBusy] = useState<string | null>(null);
  const [pinRequest, setPinRequest] = useState<PairingRequest | null>(null);
  const [pin, setPin] = useState("");
  const [confirmRemove, setConfirmRemove] = useState<string | null>(null);
  const addingRef = useRef(false);

  const fail = useCallback((err: unknown) => pushToast("error", String(err)), [pushToast]);

  const reload = useCallback(async () => {
    try {
      setSnapshot(await invoke<DeviceSnapshot>("list_known_devices"));
    } catch (err) {
      fail(err);
    } finally {
      setLoading(false);
    }
  }, [fail]);

  // The inventory changes whenever a device connects, disconnects or is plugged in.
  useEffect(() => {
    reload();
  }, [reload, inventory]);

  const scan = useCallback(async () => {
    setDiscovery({ scanning: true, devices: [] });
    try {
      await invoke("start_bluetooth_discovery");
    } catch (err) {
      setDiscovery(NOTHING_FOUND);
      fail(err);
    }
  }, [fail]);

  const setAddingOpen = useCallback((open: boolean) => {
    addingRef.current = open;
    setAdding(open);
    if (!open) {
      setDiscovery(NOTHING_FOUND);
      invoke("stop_bluetooth_discovery").catch(() => {});
    }
  }, []);

  useEffect(() => {
    let disposed = false;
    const stops = [
      listen<DiscoveryUpdate>("bluetooth-discovery", (ev) => {
        if (!disposed && addingRef.current) setDiscovery(ev.payload);
      }),
      listen<PairingRequest>("bluetooth-pairing", (ev) => {
        if (disposed) return;
        setPin(ev.payload.kind === "enter" ? "0000" : ev.payload.pin);
        setPinRequest(ev.payload);
      }),
    ];
    return () => {
      disposed = true;
      stops.forEach((stop) => stop.then((fn) => fn()));
      if (addingRef.current) invoke("stop_bluetooth_discovery").catch(() => {});
    };
  }, []);

  /** Put a ready device into the router. Returns false if it has no audio output yet. */
  const addToRouter = useCallback(
    async (outputId: string | null) => {
      const inv = await invoke<DeviceInventory>("list_audio_devices");
      setInventory(inv);
      const output = inv.outputs.find((o) => o.id === outputId);
      if (!output) return false;
      addOutputs([output]);
      await restartRouting();
      return true;
    },
    [addOutputs, restartRouting, setInventory]
  );

  const run = async (id: string, work: () => Promise<void>) => {
    setBusy(id);
    try {
      await work();
    } catch (err) {
      fail(err);
    } finally {
      setBusy(null);
      setPinRequest(null);
      await reload();
    }
  };

  const pair = (found: FoundDevice) =>
    run(found.id, async () => {
      try {
        const device = await invoke<DeviceEntry>("pair_bluetooth_device", { id: found.id });
        setDiscovery((d) => ({ ...d, devices: d.devices.filter((x) => x.id !== found.id) }));
        if (await addToRouter(device.outputId)) {
          pushToast("success", `${device.name} is connected and in the router`);
        } else {
          pushToast("warn", `${device.name} is paired. Connect it from the list to use it.`);
        }
      } finally {
        // Pairing pauses the scan. Resume it so the next device can be added right away.
        if (addingRef.current) scan();
      }
    });

  const connect = (device: DeviceEntry) =>
    run(device.id, async () => {
      await invoke("connect_bluetooth_device", { id: device.id });
      if (!snapshot.canConnect) return; // opened the system settings instead
      const fresh = await invoke<DeviceSnapshot>("list_known_devices");
      const ready = fresh.devices.find((d) => d.id === device.id);
      if (ready && (await addToRouter(ready.outputId))) {
        pushToast("success", `${device.name} is connected and in the router`);
      }
    });

  const disconnect = (device: DeviceEntry) =>
    run(device.id, () => invoke("disconnect_bluetooth_device", { id: device.id }));

  const remove = (device: DeviceEntry) =>
    run(device.id, async () => {
      setConfirmRemove(null);
      await invoke("remove_bluetooth_device", { id: device.id });
      pushToast("info", `${device.name} was removed`);
    });

  const answerPin = (accept: boolean) => {
    invoke("answer_bluetooth_pairing", { accept, pin }).catch(fail);
    setPinRequest(null);
  };

  const enableBluetooth = async () => {
    try {
      await invoke("enable_bluetooth");
      await reload();
    } catch (err) {
      fail(err);
    }
  };

  const inRouter = new Set(config.outputs.map((row) => findOutput(inventory.outputs, row)?.id));
  const devices = snapshot.devices.filter((d) => d.transport !== "virtual" || config.includeVirtual);
  const hiddenVirtual = snapshot.devices.length - devices.length;
  const audioFound = discovery.devices.filter((d) => d.canPlay);
  const otherFound = discovery.devices.filter((d) => !d.canPlay);
  const radioBlocked = snapshot.radio === "off" || snapshot.radio === "needsPermission";

  return (
    <>
      <div className="view-header">
        <span className="view-title">BLUETOOTH & AUDIO DEVICES</span>
        <span className="view-sub">
          {loading
            ? "Loading..."
            : `${devices.filter((d) => d.connected).length} connected / ${devices.length} total`}
        </span>
      </div>

      {(radioBlocked || snapshot.radio === "missing") && (
        <div className="onboarding-card" style={{ borderColor: "var(--amber)" }}>
          <span>
            {snapshot.radio === "off" && "Bluetooth is turned off."}
            {snapshot.radio === "needsPermission" &&
              "SyncAll needs permission to find and list your Bluetooth devices."}
            {snapshot.radio === "missing" && "No Bluetooth adapter found on this device."}
          </span>
          {radioBlocked && (
            <button className="btn btn-primary btn-sm" onClick={enableBluetooth}>
              {snapshot.radio === "off" ? "Turn on" : "Allow"}
            </button>
          )}
        </div>
      )}

      <div className="toolbar">
        <div className="toolbar-right">
          <button
            className="btn btn-primary btn-sm"
            disabled={snapshot.radio === "missing" || radioBlocked}
            onClick={() => {
              if (!snapshot.canPair) {
                invoke("open_bluetooth_settings").catch(fail);
              } else if (adding) {
                setAddingOpen(false);
              } else {
                setAddingOpen(true);
                scan();
              }
            }}
          >
            <Plus size={12} /> Add Bluetooth device
          </button>
          <button className="btn btn-sm" onClick={reload}>
            <RefreshCw size={12} /> Refresh list
          </button>
        </div>
        <div className="toolbar-right">
          <button className="btn btn-sm" onClick={() => invoke("open_sound_settings").catch(fail)}>
            Sound Settings
          </button>
          <button className="btn btn-sm" onClick={() => addAllToRouter().catch(fail)}>
            Add all to router →
          </button>
        </div>
      </div>

      {adding && (
        <section className="add-panel" aria-label="Add Bluetooth device">
          <div className="add-panel-head">
            <div>
              <strong>Add Bluetooth devices</strong>
              <p>
                Put each headset in pairing mode (usually: hold its button until the light blinks).
                It appears here. You can add as many as you like, one after another.
              </p>
            </div>
            <button className="btn-icon" title="Close" onClick={() => setAddingOpen(false)}>
              <X size={14} />
            </button>
          </div>

          {pinRequest && (
            <div className="pin-box" role="alertdialog" aria-label="Pairing code">
              {pinRequest.kind === "confirm" && (
                <span>
                  Does <strong>{pinRequest.name}</strong> show the code{" "}
                  <strong className="mono">{pinRequest.pin}</strong>?
                </span>
              )}
              {pinRequest.kind === "display" && (
                <span>
                  Type <strong className="mono">{pinRequest.pin}</strong> on{" "}
                  <strong>{pinRequest.name}</strong>.
                </span>
              )}
              {pinRequest.kind === "enter" && (
                <label>
                  Code for <strong>{pinRequest.name}</strong> (often 0000 or 1234){" "}
                  <input
                    className="select mono"
                    value={pin}
                    onChange={(e) => setPin(e.target.value)}
                    autoFocus
                  />
                </label>
              )}
              {pinRequest.kind !== "display" && (
                <div className="toolbar-right">
                  <button className="btn btn-primary btn-sm" onClick={() => answerPin(true)}>
                    {pinRequest.kind === "confirm" ? "Yes, pair" : "Pair"}
                  </button>
                  <button className="btn btn-sm" onClick={() => answerPin(false)}>
                    Cancel
                  </button>
                </div>
              )}
            </div>
          )}

          <ul className="found-list">
            {[...audioFound, ...(showOther ? otherFound : [])].map((d) => (
              <li key={d.id}>
                <Bluetooth size={14} />
                <span className="found-name">{d.name}</span>
                <span className="found-type">{TYPE_LABEL[d.deviceType]}</span>
                <button
                  className="btn btn-primary btn-sm"
                  disabled={busy !== null}
                  onClick={() => pair(d)}
                >
                  {busy === d.id ? "Pairing..." : "Pair"}
                </button>
              </li>
            ))}
          </ul>

          <div className="add-panel-foot">
            <span>
              {busy
                ? "Pairing can take up to 30 seconds."
                : discovery.scanning
                  ? "Searching for nearby devices..."
                  : audioFound.length > 0
                    ? "Search finished."
                    : "No headphones or speakers found. Check that yours is in pairing mode."}
            </span>
            <div className="toolbar-right">
              {otherFound.length > 0 && (
                <button className="btn btn-sm" onClick={() => setShowOther((v) => !v)}>
                  {showOther ? "Hide" : "Show"} {otherFound.length} non-audio
                </button>
              )}
              <button
                className="btn btn-sm"
                disabled={discovery.scanning || busy !== null}
                onClick={scan}
              >
                <RefreshCw size={12} /> Search again
              </button>
            </div>
          </div>
        </section>
      )}

      <div className="table-shell">
        <table className="bt-table device-table">
          <thead>
            <tr>
              <th>DEVICE</th>
              <th>TYPE</th>
              <th>STATUS</th>
              <th style={{ textAlign: "right" }}>ACTIONS</th>
            </tr>
          </thead>
          <tbody>
            {devices.map((d) => {
              const status = statusOf(d);
              const waiting = busy === d.id;
              const isBluetooth = d.transport === "bluetooth";
              return (
                <tr key={d.id}>
                  <td className="device-name">{d.name}</td>
                  <td className="device-type">
                    {TRANSPORT_LABEL[d.transport]} · {TYPE_LABEL[d.deviceType]}
                  </td>
                  <td className="device-status" style={{ color: status.color }}>
                    {waiting ? "Working..." : status.text}
                  </td>
                  <td className="device-actions">
                    {confirmRemove === d.id ? (
                      <div className="toolbar-right">
                        <span>Forget this device?</span>
                        <button className="btn btn-danger btn-sm" onClick={() => remove(d)}>
                          Forget
                        </button>
                        <button className="btn btn-sm" onClick={() => setConfirmRemove(null)}>
                          Keep
                        </button>
                      </div>
                    ) : (
                      <div className="toolbar-right">
                        {d.outputId && (
                          <>
                            <button
                              className="btn btn-sm"
                              disabled={busy !== null || inRouter.has(d.outputId)}
                              onClick={() => run(d.id, async () => void (await addToRouter(d.outputId)))}
                            >
                              {inRouter.has(d.outputId) ? "In router" : "Add to router"}
                            </button>
                            <button
                              className="btn btn-sm"
                              onClick={() =>
                                invoke("test_output", { deviceId: d.outputId }).catch(fail)
                              }
                            >
                              Test
                            </button>
                          </>
                        )}
                        {isBluetooth && d.canPlay && !d.outputId && (
                          <button
                            className="btn btn-primary btn-sm"
                            disabled={busy !== null || snapshot.radio === "off"}
                            onClick={() => connect(d)}
                          >
                            {snapshot.canConnect ? "Connect" : "Connect in settings"}
                          </button>
                        )}
                        {isBluetooth && d.outputId && snapshot.canConnect && (
                          <button
                            className="btn btn-sm"
                            disabled={busy !== null}
                            onClick={() => disconnect(d)}
                          >
                            Disconnect
                          </button>
                        )}
                        {isBluetooth && snapshot.canPair && (
                          <button
                            className="btn-icon danger"
                            title={`Forget ${d.name}`}
                            aria-label={`Forget ${d.name}`}
                            disabled={busy !== null}
                            onClick={() => setConfirmRemove(d.id)}
                          >
                            <Trash2 size={13} />
                          </button>
                        )}
                      </div>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {!loading && devices.length === 0 && (
          <div className="empty-state">
            <Bluetooth size={28} />
            <span>No devices yet. Add your first Bluetooth headset above.</span>
          </div>
        )}
      </div>

      {(hiddenVirtual > 0 || inventory.osPlatform === "android") && (
        <p className="view-note">
          {inventory.osPlatform === "android" &&
            "Android plays to one Bluetooth headset at a time. You can add wired or USB headphones or the phone speaker; the router tells you if your phone can't play on both. "}
          {hiddenVirtual > 0 &&
            `${hiddenVirtual} virtual audio device(s) hidden. Turn on "Include virtual audio utilities" in Settings to show them.`}
        </p>
      )}
    </>
  );
}
