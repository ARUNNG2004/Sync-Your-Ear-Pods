package com.syncall.mobile

import android.annotation.SuppressLint
import android.bluetooth.BluetoothA2dp
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothHeadset
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.Manifest
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import java.util.concurrent.ConcurrentHashMap
import org.json.JSONObject

/** Finds, pairs and lists Bluetooth devices. Callers check [canUse] / [canScan] first. */
@SuppressLint("MissingPermission")
class Bluetooth(private val context: Context, private val emit: (String, Any) -> Unit) {
  val adapter: BluetoothAdapter? =
    (context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager)?.adapter

  private val main = Handler(Looper.getMainLooper())
  private val profiles = ConcurrentHashMap<Int, BluetoothProfile>()
  private val found = LinkedHashMap<String, BluetoothDevice>()
  private var scanning = false
  private var listening = false
  private var bonding: Pair<String, (String?) -> Unit>? = null

  private fun granted(permission: String) =
    ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED

  fun canUse() = Build.VERSION.SDK_INT < 31 || granted(Manifest.permission.BLUETOOTH_CONNECT)

  fun canScan() =
    if (Build.VERSION.SDK_INT >= 31) granted(Manifest.permission.BLUETOOTH_SCAN) && canUse()
    else granted(Manifest.permission.ACCESS_FINE_LOCATION)

  /** Start following device changes. Safe to call again after a permission was granted. */
  fun listen() {
    if (listening || adapter == null || !canUse()) return
    listening = true
    val filter = IntentFilter().apply {
      addAction(BluetoothDevice.ACTION_FOUND)
      addAction(BluetoothDevice.ACTION_NAME_CHANGED)
      addAction(BluetoothDevice.ACTION_BOND_STATE_CHANGED)
      addAction(BluetoothAdapter.ACTION_DISCOVERY_FINISHED)
      addAction(BluetoothAdapter.ACTION_STATE_CHANGED)
      addAction(BluetoothA2dp.ACTION_CONNECTION_STATE_CHANGED)
      addAction(BluetoothHeadset.ACTION_CONNECTION_STATE_CHANGED)
    }
    // These broadcasts come from the Bluetooth process and only the system may send them.
    ContextCompat.registerReceiver(context, receiver, filter, ContextCompat.RECEIVER_EXPORTED)
    openProfiles()
  }

  private fun openProfiles() {
    val listener = object : BluetoothProfile.ServiceListener {
      override fun onServiceConnected(profile: Int, proxy: BluetoothProfile) {
        profiles[profile] = proxy
        emit("devices-changed", Unit)
      }

      override fun onServiceDisconnected(profile: Int) {
        profiles.remove(profile)
      }
    }
    val wanted = mutableListOf(BluetoothProfile.A2DP, BluetoothProfile.HEADSET)
    if (Build.VERSION.SDK_INT >= 33) wanted += BluetoothProfile.LE_AUDIO
    for (profile in wanted) adapter?.getProfileProxy(context, listener, profile)
  }

  private val receiver = object : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
      val device = IntentCompat.getParcelableExtra(
        intent, BluetoothDevice.EXTRA_DEVICE, BluetoothDevice::class.java
      )
      when (intent.action) {
        BluetoothDevice.ACTION_FOUND, BluetoothDevice.ACTION_NAME_CHANGED -> if (device != null) {
          if (scanning || device.address in found) {
            found[device.address] = device
            publish()
          }
        }
        BluetoothAdapter.ACTION_DISCOVERY_FINISHED -> {
          scanning = false
          publish()
        }
        BluetoothDevice.ACTION_BOND_STATE_CHANGED -> if (device != null) {
          when (device.bondState) {
            BluetoothDevice.BOND_BONDED -> {
              found.remove(device.address)
              publish()
              finishBonding(device.address, null)
            }
            BluetoothDevice.BOND_NONE -> finishBonding(
              device.address,
              "${label(device)} was not paired. Put it in pairing mode, keep it close and try again."
            )
          }
          emit("devices-changed", Unit)
        }
        BluetoothAdapter.ACTION_STATE_CHANGED -> {
          val state = intent.getIntExtra(BluetoothAdapter.EXTRA_STATE, 0)
          if (state == BluetoothAdapter.STATE_ON) openProfiles()
          if (state == BluetoothAdapter.STATE_OFF) {
            scanning = false
            found.clear()
            publish()
          }
          emit("devices-changed", Unit)
        }
        else -> emit("devices-changed", Unit)
      }
    }
  }

  private fun label(device: BluetoothDevice): String {
    val alias = if (Build.VERSION.SDK_INT >= 30) device.alias else null
    return (alias ?: device.name)?.trim().orEmpty()
  }

  fun isConnected(device: BluetoothDevice) = profiles.values.any { proxy ->
    runCatching { device in proxy.connectedDevices }.getOrDefault(false)
  }

  private fun node(device: BluetoothDevice, connected: Boolean): JSObject {
    val type = device.bluetoothClass
    // Android packs major and minor class into one number; the app expects them apart.
    val major = (type?.majorDeviceClass ?: 0) shr 8
    val minor = ((type?.deviceClass ?: 0) and 0xFF) shr 2
    return JSObject()
      .put("address", device.address)
      .put("container", device.address)
      .put("name", label(device))
      .put("class", if (type == null) JSONObject.NULL else JSArray().put(major).put(minor))
      .put("connected", connected)
      .put("lowEnergy", device.type == BluetoothDevice.DEVICE_TYPE_LE)
  }

  fun paired(): Set<BluetoothDevice> =
    if (canUse()) adapter?.takeIf { it.isEnabled }?.bondedDevices.orEmpty() else emptySet()

  /** Paired devices and playback devices; the app merges them into one entry per device. */
  fun snapshot(outputs: List<Output>): JSObject {
    val radio = when {
      adapter == null -> "missing"
      !canUse() -> "needsPermission"
      adapter.isEnabled -> "on"
      else -> "off"
    }
    val paired = paired()
    val nodes = JSArray()
    for (device in paired) nodes.put(node(device, isConnected(device)))
    val endpoints = JSArray()
    for (output in outputs) {
      // Newer Android versions hide part of the address here, so fall back to the name.
      val owner = if (!output.isBluetooth) null else
        paired.firstOrNull { output.id == "bt:${it.address}" }
          ?: paired.firstOrNull { label(it) == output.name || it.name == output.name }
      endpoints.put(
        JSObject()
          .put("id", output.id)
          .put("name", output.name)
          .put("container", owner?.address ?: JSONObject.NULL)
          .put("active", true)
          .put("bluetooth", output.isBluetooth)
          .put("handsFree", false)
      )
    }
    return JSObject().put("radio", radio).put("nodes", nodes).put("endpoints", endpoints)
  }

  private fun publish() {
    val nodes = JSArray()
    for (device in found.values) {
      if (device.bondState != BluetoothDevice.BOND_BONDED) nodes.put(node(device, false))
    }
    emit("bluetooth-discovery", JSObject().put("scanning", scanning).put("nodes", nodes))
  }

  fun startScan(): String? {
    val adapter = adapter ?: return "This phone has no Bluetooth"
    if (!adapter.isEnabled) return "Bluetooth is turned off"
    listen()
    if (adapter.isDiscovering) adapter.cancelDiscovery()
    found.clear()
    scanning = adapter.startDiscovery()
    publish()
    return when {
      scanning -> null
      Build.VERSION.SDK_INT < 31 -> "Turn on Location, then scan again. This Android version needs it to find Bluetooth devices."
      else -> "Android did not start the scan. Wait a moment and try again."
    }
  }

  fun stopScan() {
    if (!canScan()) return
    adapter?.cancelDiscovery()
    if (scanning) {
      scanning = false
      publish()
    }
  }

  /** Calls [done] with `null` once paired, or with a message for the user. */
  fun pair(address: String, done: (String?) -> Unit) {
    val device = adapter?.getRemoteDevice(address.uppercase()) ?: return done("This phone has no Bluetooth")
    stopScan()
    if (device.bondState == BluetoothDevice.BOND_BONDED) return done(null)
    if (bonding != null) return done("Still pairing another device. Wait a moment.")
    bonding = device.address to done
    if (!device.createBond()) {
      return finishBonding(device.address, "Android could not start pairing with ${label(device)}.")
    }
    main.postDelayed({
      finishBonding(device.address, "${label(device)} did not answer. Keep it close and in pairing mode.")
    }, 45_000)
  }

  private fun finishBonding(address: String, error: String?) {
    val (current, done) = bonding ?: return
    if (current != address) return
    bonding = null
    done(error)
  }

  /** Android has no public call for this, so it can be refused. */
  fun forget(address: String): Boolean {
    val device = paired().firstOrNull { it.address.equals(address, ignoreCase = true) } ?: return true
    return runCatching {
      device.javaClass.getMethod("removeBond").invoke(device) as Boolean
    }.getOrDefault(false)
  }

  fun close() {
    if (listening) runCatching { context.unregisterReceiver(receiver) }
    listening = false
    for ((profile, proxy) in profiles) adapter?.closeProfileProxy(profile, proxy)
    profiles.clear()
  }
}
