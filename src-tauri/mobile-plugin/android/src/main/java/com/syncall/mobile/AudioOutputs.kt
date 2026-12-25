package com.syncall.mobile

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Build
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject

/** A playback device, with an id that survives reconnecting (Android's own id does not). */
class Output(val id: String, val name: String, val kind: String, val info: AudioDeviceInfo) {
  val isBluetooth get() = kind == "bt"
}

val MEDIA_ATTRIBUTES: AudioAttributes = AudioAttributes.Builder()
  .setUsage(AudioAttributes.USAGE_MEDIA)
  .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
  .build()

class AudioOutputs(context: Context) {
  val manager = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager

  /** Every device that can play media, once. Call-only paths (earpiece, SCO) are left out. */
  fun list(): List<Output> =
    manager.getDevices(AudioManager.GET_DEVICES_OUTPUTS).mapNotNull(::describe).distinctBy { it.id }

  fun find(id: String): Output? = list().firstOrNull { it.id == id }

  private fun describe(info: AudioDeviceInfo): Output? {
    val product = info.productName?.toString()?.trim().orEmpty()
    return when (info.type) {
      AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> Output("speaker", "Phone speaker", "int", info)
      AudioDeviceInfo.TYPE_WIRED_HEADSET,
      AudioDeviceInfo.TYPE_WIRED_HEADPHONES -> Output("wired", "Wired headphones", "ext", info)
      AudioDeviceInfo.TYPE_USB_HEADSET,
      AudioDeviceInfo.TYPE_USB_DEVICE,
      AudioDeviceInfo.TYPE_USB_ACCESSORY ->
        Output("usb:$product", product.ifEmpty { "USB audio" }, "ext", info)
      AudioDeviceInfo.TYPE_HDMI -> Output("hdmi", "HDMI", "ext", info)
      AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
      AudioDeviceInfo.TYPE_BLE_HEADSET,
      AudioDeviceInfo.TYPE_BLE_SPEAKER,
      AudioDeviceInfo.TYPE_HEARING_AID -> {
        val address = if (Build.VERSION.SDK_INT >= 28) info.address else ""
        Output("bt:${address.ifEmpty { product }}", product.ifEmpty { "Bluetooth audio" }, "bt", info)
      }
      else -> null
    }
  }

  /** The device Android plays media on by itself. */
  fun current(all: List<Output> = list()): Output? {
    if (Build.VERSION.SDK_INT >= 33) {
      val ids = manager.getAudioDevicesForAttributes(MEDIA_ATTRIBUTES).map { it.id }
      all.firstOrNull { it.info.id in ids }?.let { return it }
    }
    return all.firstOrNull { it.isBluetooth } ?: all.firstOrNull { it.kind == "ext" } ?: all.firstOrNull()
  }

  fun inventory(): JSObject {
    val all = list()
    val current = current(all)
    val outputs = JSArray()
    for (output in all) outputs.put(entry(output.id, output.name, output.kind, output == current))
    // The source shares its id with the device that already plays it, so the app does not send
    // that device a second, delayed copy.
    val sourceId = current?.id ?: "phone"
    return JSObject()
      .put("sources", JSArray().put(entry(sourceId, "Phone audio", "int", true)))
      .put("outputs", outputs)
      .put("defaultSourceId", sourceId)
      .put("osPlatform", "android")
  }

  private fun entry(id: String, name: String, kind: String, isDefault: Boolean) = JSObject()
    .put("id", id)
    .put("name", name)
    .put("kind", kind)
    .put("sampleRate", SAMPLE_RATE)
    .put("channels", 2)
    .put("isDefault", isDefault)
    .put("isHfp", false)
    .put("isVirtualLoopback", false)
}
