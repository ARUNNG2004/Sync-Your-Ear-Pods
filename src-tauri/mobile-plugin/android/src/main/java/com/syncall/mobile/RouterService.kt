package com.syncall.mobile

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import androidx.annotation.RequiresApi
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat

/** What to route once the service is allowed to capture audio. */
class RouteRequest(
  val resultCode: Int,
  val data: Intent,
  val rows: List<OutputRow>,
  val bufferMs: Int,
  val done: (String?) -> Unit
)

/** Keeps routing alive while the app is in the background. Android requires this for capturing. */
@RequiresApi(29)
class RouterService : Service() {
  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    if (intent?.action == ACTION_STOP) {
      stopSelf()
      return START_NOT_STICKY
    }
    val route = request ?: run {
      stopSelf()
      return START_NOT_STICKY
    }
    request = null
    try {
      ServiceCompat.startForeground(
        this, 1, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
      )
      val manager = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
      val projection = manager.getMediaProjection(route.resultCode, route.data)
        ?: throw IllegalStateException("Android did not allow audio capture")
      projection.registerCallback(object : MediaProjection.Callback() {
        override fun onStop() = stopSelf()
      }, Handler(Looper.getMainLooper()))
      RouterEngine.start(projection, route.rows, AudioOutputs(this), route.bufferMs)
      route.done(null)
    } catch (e: Exception) {
      route.done(e.message ?: "Could not start audio capture")
      stopSelf()
    }
    return START_NOT_STICKY
  }

  override fun onDestroy() {
    RouterEngine.release()
    RouterEngine.emit("routing-stopped", "Stopped")
    super.onDestroy()
  }

  private fun notification() = run {
    val manager = getSystemService(NotificationManager::class.java)
    manager.createNotificationChannel(
      NotificationChannel(CHANNEL, "Audio routing", NotificationManager.IMPORTANCE_LOW)
    )
    val open = PendingIntent.getActivity(
      this, 0, packageManager.getLaunchIntentForPackage(packageName), PendingIntent.FLAG_IMMUTABLE
    )
    val stop = PendingIntent.getService(
      this, 1, Intent(this, RouterService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE
    )
    NotificationCompat.Builder(this, CHANNEL)
      .setSmallIcon(android.R.drawable.ic_media_play)
      .setContentTitle("SyncAll is routing audio")
      .setContentIntent(open)
      .setOngoing(true)
      .addAction(0, "Stop", stop)
      .build()
  }

  companion object {
    private const val CHANNEL = "routing"
    private const val ACTION_STOP = "com.syncall.mobile.STOP"

    /** Handed over in memory: only this app can start the service. */
    @Volatile var request: RouteRequest? = null
  }
}
