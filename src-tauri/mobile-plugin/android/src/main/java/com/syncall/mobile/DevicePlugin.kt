package com.syncall.mobile

import android.Manifest
import android.app.Activity
import android.bluetooth.BluetoothAdapter
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.View
import android.webkit.WebView
import androidx.activity.result.ActivityResult
import androidx.annotation.RequiresApi
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import kotlin.concurrent.thread

@InvokeArg
class EventHandlerArgs {
  lateinit var handler: Channel
}

@InvokeArg
class IdArgs {
  var id: String = ""
}

@InvokeArg
class PageArgs {
  var page: String = ""
}

@InvokeArg
class BarArgs {
  var color: String = "#000000"
  var dark: Boolean = true
}

@InvokeArg
class MasterArgs {
  var volume: Float = 100f
  var muted: Boolean = false
}

@InvokeArg
class RouteArgs {
  var outputs: List<OutputRow> = emptyList()
  var bufferMs: Int = 30
}

@TauriPlugin(
  permissions = [
    Permission(
      strings = [Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT],
      alias = "bluetooth"
    ),
    Permission(strings = [Manifest.permission.ACCESS_FINE_LOCATION], alias = "location"),
    Permission(strings = [Manifest.permission.RECORD_AUDIO], alias = "audio"),
    Permission(strings = [Manifest.permission.POST_NOTIFICATIONS], alias = "notifications")
  ]
)
class DevicePlugin(private val activity: Activity) : Plugin(activity) {
  private val context: Context = activity.applicationContext
  private val outputs = AudioOutputs(context)
  private val bluetooth = Bluetooth(context, ::emit)
  private val main = Handler(Looper.getMainLooper())
  private var handler: Channel? = null

  private val scanAlias get() = if (Build.VERSION.SDK_INT >= 31) "bluetooth" else "location"

  private fun emit(name: String, payload: Any) {
    // Every "something changed" event carries the current outputs, like on the desktop.
    val body = if (name == "devices-changed") outputs.inventory() else payload
    handler?.send(JSObject().put("name", name).put("payload", body))
  }

  private val deviceCallback = object : AudioDeviceCallback() {
    override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) = changed()
    override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) = changed()

    private fun changed() {
      val present = outputs.list().map { it.id }.toSet()
      thread { RouterEngine.dropMissing(present) }
      emit("devices-changed", Unit)
    }
  }

  override fun load(webView: WebView) {
    super.load(webView)
    RouterEngine.emit = ::emit
    keepClearOfSystemBars()
  }

  /** Android draws apps behind the status and navigation bars; keep the page between them. */
  private fun keepClearOfSystemBars() {
    val content = activity.findViewById<View>(android.R.id.content) ?: return
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val area = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or
          WindowInsetsCompat.Type.displayCutout() or
          WindowInsetsCompat.Type.ime()
      )
      view.setPadding(area.left, area.top, area.right, area.bottom)
      WindowInsetsCompat.CONSUMED
    }
    ViewCompat.requestApplyInsets(content)
  }

  override fun onDestroy(activity: AppCompatActivity) {
    if (activity != this.activity || !activity.isFinishing) return
    outputs.manager.unregisterAudioDeviceCallback(deviceCallback)
    bluetooth.close()
  }

  @Command
  fun setEventHandler(invoke: Invoke) {
    handler = invoke.parseArgs(EventHandlerArgs::class.java).handler
    outputs.manager.registerAudioDeviceCallback(deviceCallback, main)
    bluetooth.listen()
    invoke.resolve()
  }

  @Command
  fun setSystemBars(invoke: Invoke) {
    val args = invoke.parseArgs(BarArgs::class.java)
    activity.runOnUiThread {
      val content = activity.findViewById<View>(android.R.id.content)
      runCatching { content.setBackgroundColor(Color.parseColor(args.color)) }
      WindowCompat.getInsetsController(activity.window, content).apply {
        isAppearanceLightStatusBars = !args.dark
        isAppearanceLightNavigationBars = !args.dark
      }
    }
    invoke.resolve()
  }

  @Command
  fun listOutputs(invoke: Invoke) = invoke.resolve(outputs.inventory())

  @Command
  fun snapshot(invoke: Invoke) = invoke.resolve(bluetooth.snapshot(outputs.list()))

  // --- Bluetooth ---

  @Command
  fun enableBluetooth(invoke: Invoke) {
    if (bluetooth.canUse()) turnOnBluetooth(invoke)
    else requestPermissionForAlias("bluetooth", invoke, "bluetoothAllowed")
  }

  @PermissionCallback
  fun bluetoothAllowed(invoke: Invoke) {
    if (!bluetooth.canUse()) return invoke.reject(NEEDS_NEARBY)
    bluetooth.listen()
    turnOnBluetooth(invoke)
  }

  private fun turnOnBluetooth(invoke: Invoke) {
    val adapter = bluetooth.adapter ?: return invoke.reject("This phone has no Bluetooth")
    if (adapter.isEnabled) return invoke.resolve()
    startActivityForResult(invoke, Intent(BluetoothAdapter.ACTION_REQUEST_ENABLE), "bluetoothTurnedOn")
  }

  @ActivityCallback
  fun bluetoothTurnedOn(invoke: Invoke, result: ActivityResult) {
    if (result.resultCode == Activity.RESULT_OK) invoke.resolve()
    else invoke.reject("Bluetooth is still turned off")
  }

  @Command
  fun startScan(invoke: Invoke) {
    if (bluetooth.canScan()) scan(invoke)
    else requestPermissionForAlias(scanAlias, invoke, "scanAllowed")
  }

  @PermissionCallback
  fun scanAllowed(invoke: Invoke) {
    if (bluetooth.canScan()) scan(invoke)
    else invoke.reject(if (Build.VERSION.SDK_INT >= 31) NEEDS_NEARBY else "Allow Location so the app can find Bluetooth devices")
  }

  private fun scan(invoke: Invoke) = activity.runOnUiThread {
    val error = bluetooth.startScan()
    if (error == null) invoke.resolve() else invoke.reject(error)
  }

  @Command
  fun stopScan(invoke: Invoke) = activity.runOnUiThread {
    bluetooth.stopScan()
    invoke.resolve()
  }

  @Command
  fun pair(invoke: Invoke) {
    val address = invoke.parseArgs(IdArgs::class.java).id
    activity.runOnUiThread {
      bluetooth.pair(address) { error -> if (error == null) invoke.resolve() else invoke.reject(error) }
    }
  }

  @Command
  fun forget(invoke: Invoke) {
    if (bluetooth.forget(invoke.parseArgs(IdArgs::class.java).id)) return invoke.resolve()
    openPage("bluetooth")
    invoke.reject("Android only lets you forget a device in its own Bluetooth settings")
  }

  @Command
  fun openSettings(invoke: Invoke) {
    openPage(invoke.parseArgs(PageArgs::class.java).page)
    invoke.resolve()
  }

  private fun openPage(page: String) {
    val action = if (page == "sound") Settings.ACTION_SOUND_SETTINGS else Settings.ACTION_BLUETOOTH_SETTINGS
    activity.startActivity(Intent(action))
  }

  // --- Routing ---

  @Command
  fun testOutput(invoke: Invoke) {
    val output = outputs.find(invoke.parseArgs(IdArgs::class.java).id)
      ?: return invoke.reject("That device is not connected")
    RouterEngine.test(output) { error ->
      if (error == null) invoke.resolve() else invoke.reject(error)
    }
  }

  @Command
  fun setMaster(invoke: Invoke) {
    val args = invoke.parseArgs(MasterArgs::class.java)
    RouterEngine.master.volume = args.volume
    RouterEngine.master.muted = args.muted
    invoke.resolve()
  }

  @Command
  fun updateOutput(invoke: Invoke) {
    RouterEngine.update(invoke.parseArgs(OutputRow::class.java))
    invoke.resolve()
  }

  @Command
  fun startRouting(invoke: Invoke) {
    if (Build.VERSION.SDK_INT < 29) {
      return invoke.reject("Playing phone audio on several devices needs Android 10 or newer")
    }
    if (RouterEngine.isRunning) {
      val args = invoke.parseArgs(RouteArgs::class.java)
      RouterEngine.play(args.outputs, outputs, args.bufferMs)
      return invoke.resolve()
    }
    val aliases = if (Build.VERSION.SDK_INT >= 33) arrayOf("audio", "notifications") else arrayOf("audio")
    if (allowed(Manifest.permission.RECORD_AUDIO)) askToCapture(invoke)
    else requestPermissionForAliases(aliases, invoke, "audioAllowed")
  }

  private fun allowed(permission: String) =
    ContextCompat.checkSelfPermission(context, permission) == android.content.pm.PackageManager.PERMISSION_GRANTED

  @PermissionCallback
  fun audioAllowed(invoke: Invoke) {
    // Notifications are optional, audio is not.
    if (Build.VERSION.SDK_INT >= 29 && allowed(Manifest.permission.RECORD_AUDIO)) askToCapture(invoke)
    else invoke.reject("Allow audio recording so the app can copy what the phone is playing")
  }

  @RequiresApi(29)
  private fun askToCapture(invoke: Invoke) {
    val manager = context.getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
    val intent = if (Build.VERSION.SDK_INT >= 34) {
      // Whole phone, not a single app: otherwise only that app's sound is captured.
      manager.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
    } else {
      manager.createScreenCaptureIntent()
    }
    startActivityForResult(invoke, intent, "captureAllowed")
  }

  @ActivityCallback
  fun captureAllowed(invoke: Invoke, result: ActivityResult) {
    val data = result.data
    if (Build.VERSION.SDK_INT < 29 || result.resultCode != Activity.RESULT_OK || data == null) {
      return invoke.reject("Audio capture was not allowed")
    }
    val args = invoke.parseArgs(RouteArgs::class.java)
    RouterService.request = RouteRequest(result.resultCode, data, args.outputs, args.bufferMs) { error ->
      if (error == null) invoke.resolve() else invoke.reject(error)
    }
    ContextCompat.startForegroundService(context, Intent(context, RouterService::class.java))
  }

  @Command
  fun stopRouting(invoke: Invoke) {
    if (Build.VERSION.SDK_INT >= 29) context.stopService(Intent(context, RouterService::class.java))
    invoke.resolve()
  }

  companion object {
    private const val NEEDS_NEARBY = "Allow \"Nearby devices\" for this app so it can use Bluetooth"
  }
}
