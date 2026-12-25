package com.syncall.mobile

import android.annotation.SuppressLint
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.projection.MediaProjection
import android.os.Build
import android.os.Process
import androidx.annotation.RequiresApi
import app.tauri.annotation.InvokeArg
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

const val SAMPLE_RATE = 48_000

/** 10 ms of stereo audio. */
private const val BLOCK = SAMPLE_RATE / 100 * 2
private const val MAX_DELAY_MS = 500
private const val METER_INTERVAL_MS = 60L
private const val DIRECT_INTERVAL_MS = 500L
private const val CANNOT_SHARE = "This phone can't play here and on its current device at the same time"

/** One row of the router, as the app sends it. */
@InvokeArg
class OutputRow {
  var uid: String = ""
  var deviceId: String = ""
  var deviceName: String = ""
  @Volatile var enabled: Boolean = true
  @Volatile var volume: Float = 100f
  @Volatile var muted: Boolean = false
  @Volatile var delayMs: Int = 0
  @Volatile var bassDb: Float = 0f
  @Volatile var trebleDb: Float = 0f
  @Volatile var channelMode: String = "stereo"

  fun update(from: OutputRow) {
    enabled = from.enabled
    volume = from.volume
    muted = from.muted
    delayMs = from.delayMs
    bassDb = from.bassDb
    trebleDb = from.trebleDb
    channelMode = from.channelMode
  }
}

private fun newTrack(output: Output, bufferMs: Int, mode: Int): AudioTrack {
  val format = AudioFormat.Builder()
    .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
    .setSampleRate(SAMPLE_RATE)
    .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
    .build()
  val attributes = AudioAttributes.Builder(MEDIA_ATTRIBUTES).apply {
    // Never capture our own playback again.
    if (Build.VERSION.SDK_INT >= 29) setAllowedCapturePolicy(AudioAttributes.ALLOW_CAPTURE_BY_NONE)
  }.build()
  val smallest = AudioTrack.getMinBufferSize(
    SAMPLE_RATE, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_FLOAT
  )
  val track = AudioTrack.Builder()
    .setAudioAttributes(attributes)
    .setAudioFormat(format)
    .setTransferMode(AudioTrack.MODE_STREAM)
    .setBufferSizeInBytes(max(smallest, SAMPLE_RATE * bufferMs / 1000 * 2 * Float.SIZE_BYTES))
    .apply { if (Build.VERSION.SDK_INT >= 26) setPerformanceMode(mode) }
    .build()
  track.preferredDevice = output.info
  return track
}

/** Each of these can get its own mixer. Other apps' music rarely uses the first one. */
private val MIXERS = if (Build.VERSION.SDK_INT >= 26) {
  listOf(
    AudioTrack.PERFORMANCE_MODE_LOW_LATENCY,
    AudioTrack.PERFORMANCE_MODE_NONE,
    AudioTrack.PERFORMANCE_MODE_POWER_SAVING
  )
} else listOf(0)

private fun AudioTrack.playsOn(output: Output) = routedDevice?.id == output.info.id

/**
 * Open a track that really plays on [output]. Everything in one of Android's mixers goes to the
 * same device, whatever device was asked for, so try the mixers until the sound ends up in the
 * right place. `null` if this phone cannot use the device next to what is already playing.
 */
private fun openTrack(output: Output, bufferMs: Int): AudioTrack? {
  val silence = FloatArray(BLOCK)
  for (mode in MIXERS) {
    val track = newTrack(output, bufferMs, mode)
    track.play()
    // Android decides on the device once the track plays. Until then it reports the one we asked
    // for, so let it settle before believing the answer.
    repeat(40) {
      track.write(silence, 0, silence.size, AudioTrack.WRITE_NON_BLOCKING)
      Thread.sleep(10)
    }
    if (track.playsOn(output)) return track
    track.release()
  }
  return null
}

/** Plays the captured audio on one device, with that row's volume, delay and tone. */
private class OutputWorker(
  val row: OutputRow,
  private val output: Output,
  private val bufferMs: Int,
  private val onStatus: (uid: String, state: String, text: String) -> Unit
) {
  val deviceId get() = output.id
  private val queue = ArrayBlockingQueue<FloatArray>(16)
  @Volatile private var running = true
  @Volatile private var underruns = 0
  @Volatile private var overruns = 0
  @Volatile private var rms = 0f
  @Volatile private var peak = 0f
  @Volatile private var latencyMs = 0

  private val delayLine = FloatArray((MAX_DELAY_MS + 50) * SAMPLE_RATE / 1000 * 2)
  private var delayPos = 0
  private val low = FloatArray(2)
  private val high = FloatArray(2)
  private var status = ""

  private val worker = thread(name = "syncall-output", start = false) { run() }

  fun start() = worker.start()

  fun stop() {
    running = false
    if (Thread.currentThread() != worker) runCatching { worker.join(500) }
  }

  fun offer(block: FloatArray) {
    if (queue.offer(block)) return
    // This device is slower than the source: drop the backlog so it stays in sync.
    queue.clear()
    queue.offer(block)
    overruns++
  }

  private fun report(state: String, text: String) {
    if (status == text) return
    status = text
    onStatus(row.uid, state, text)
  }

  private fun run() {
    Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
    var track: AudioTrack? = null
    // What the phone was playing on when this device could not be used next to it.
    var failedNextTo: String? = ""
    var blocks = 0
    try {
      val master = RouterEngine.master
      while (running) {
        val source = queue.poll(100, TimeUnit.MILLISECONDS)
        if (source == null) {
          underruns++
          continue
        }
        val direct = RouterEngine.direct
        if (output.id == direct) {
          // The phone plays here by itself. A second, delayed copy would be an echo.
          track?.release()
          track = null
          rms = 0f
          peak = 0f
          latencyMs = 0
          report("live", "Direct")
          continue
        }
        if (track != null && ++blocks % 50 == 0 && !track.playsOn(output)) {
          // Another app that starts playing can pull this track over to its own device. Then a
          // different mixer may help, but not if this happens right after opening the track.
          track.release()
          track = null
          if (blocks <= 200) failedNextTo = direct
        }
        if (track == null && failedNextTo != direct) {
          track = openTrack(output, bufferMs)
          blocks = 0
          if (track == null) failedNextTo = direct
        }
        if (track == null) {
          rms = 0f
          peak = 0f
          latencyMs = 0
          report("error", CANNOT_SHARE)
          continue
        }
        when {
          !row.enabled -> report("idle", "Disabled")
          row.muted || master.muted -> report("muted", "Muted")
          else -> report("live", "Playing")
        }
        // Several workers share the captured block, so process a copy.
        val block = source.copyOf()
        val silent = !row.enabled || row.muted || master.muted
        process(block, if (silent) 0f else row.volume / 100f * master.volume / 100f)
        if (track.write(block, 0, block.size, AudioTrack.WRITE_BLOCKING) < 0) {
          return report("error", "Device stopped")
        }
        latencyMs = track.bufferSizeInFrames * 1000 / SAMPLE_RATE + row.delayMs
      }
    } catch (e: Exception) {
      report("error", "Could not open this device")
    } finally {
      running = false
      rms = 0f
      runCatching { track?.pause() }
      track?.release()
    }
  }

  /** Same delay, tone, channel and limiter steps as the desktop engine in `dsp.rs`. */
  private fun process(block: FloatArray, gain: Float) {
    val delay = row.delayMs.coerceIn(0, MAX_DELAY_MS) * SAMPLE_RATE / 1000 * 2
    val lowAlpha = (2 * PI * 160 / SAMPLE_RATE).toFloat()
    val highAlpha = (2 * PI * 4500 / SAMPLE_RATE).toFloat()
    val bass = 10f.pow(row.bassDb.coerceIn(-12f, 12f) / 20f) - 1f
    val treble = 10f.pow(row.trebleDb.coerceIn(-12f, 12f) / 20f) - 1f
    val mode = row.channelMode
    var sum = 0f
    var top = 0f
    for (i in block.indices step 2) {
      for (ch in 0..1) {
        delayLine[delayPos] = block[i + ch]
        val x = delayLine[(delayPos + delayLine.size - delay) % delayLine.size]
        delayPos = (delayPos + 1) % delayLine.size
        low[ch] += lowAlpha * (x - low[ch])
        high[ch] += highAlpha * (x - high[ch])
        block[i + ch] = x + low[ch] * bass + (x - high[ch]) * treble
      }
      val left = block[i]
      val right = block[i + 1]
      when (mode) {
        "mono" -> { block[i] = (left + right) / 2; block[i + 1] = block[i] }
        "left" -> block[i + 1] = left
        "right" -> block[i] = right
      }
      for (ch in 0..1) {
        val y = softClip(block[i + ch] * gain)
        block[i + ch] = y
        sum += y * y
        top = max(top, abs(y))
      }
    }
    rms = min(1f, sqrt(sum / block.size) * 3.5f)
    peak = min(1f, max(peak * 0.92f, top))
  }

  private fun softClip(x: Float): Float {
    val size = abs(x)
    if (size <= 0.85f) return x
    val over = size - 0.85f
    return (if (x < 0) -1 else 1) * (0.85f + 0.15f * (over / (over + 0.15f)))
  }

  fun meter(): JSObject = JSObject()
    .put("rowUid", row.uid)
    .put("rms", rms.toDouble())
    .put("peak", peak.toDouble())
    .put("underruns", underruns)
    .put("overruns", overruns)
    .put("queueFillPct", queue.size * 100 / 16)
    .put("latencyMs", latencyMs)
}

/** Captures what the phone plays and copies it to every selected device. */
object RouterEngine {
  class Master {
    @Volatile var volume = 100f
    @Volatile var muted = false
  }

  val master = Master()
  /** Id of the device the phone plays on by itself. It can change at any time. */
  @Volatile var direct: String? = null
    private set
  var emit: (String, Any) -> Unit = { _, _ -> }

  private val workers = ConcurrentHashMap<String, OutputWorker>()
  private var projection: MediaProjection? = null
  /** Turned off to end the current capture thread. `null` while nothing is captured. */
  @Volatile private var capturing: AtomicBoolean? = null

  val isRunning get() = capturing != null

  @RequiresApi(29)
  @SuppressLint("MissingPermission") // the plugin asks for it before it starts the service
  @Synchronized
  fun start(projection: MediaProjection, rows: List<OutputRow>, outputs: AudioOutputs, bufferMs: Int) {
    release()
    val sources = AudioPlaybackCaptureConfiguration.Builder(projection)
      .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
      .addMatchingUsage(AudioAttributes.USAGE_GAME)
      .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
      .excludeUid(Process.myUid())
      .build()
    val format = AudioFormat.Builder()
      .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
      .setSampleRate(SAMPLE_RATE)
      .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
      .build()
    val record = AudioRecord.Builder()
      .setAudioPlaybackCaptureConfig(sources)
      .setAudioFormat(format)
      .setBufferSizeInBytes(BLOCK * Short.SIZE_BYTES * 8)
      .build()
    this.projection = projection
    direct = outputs.current()?.id
    play(rows, outputs, bufferMs)
    record.startRecording()
    val active = AtomicBoolean(true)
    capturing = active
    thread(name = "syncall-capture") { captureLoop(record, outputs, active) }
  }

  /** Replace the devices being played to. Capturing goes on, so Android does not ask again. */
  @Synchronized
  fun play(rows: List<OutputRow>, outputs: AudioOutputs, bufferMs: Int) {
    for (worker in workers.values) worker.stop()
    workers.clear()
    for (row in rows) {
      val output = outputs.find(row.deviceId)
      if (output == null) {
        status(row.uid, "offline", "Offline")
        continue
      }
      workers[row.uid] = OutputWorker(row, output, bufferMs, ::status).also { it.start() }
    }
  }

  private fun captureLoop(record: AudioRecord, outputs: AudioOutputs, active: AtomicBoolean) {
    Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
    val samples = ShortArray(BLOCK)
    var lastMeter = 0L
    var lastCheck = 0L
    try {
      while (active.get()) {
        val count = record.read(samples, 0, BLOCK)
        if (count < 0) break
        val block = FloatArray(count) { samples[it] / 32768f }
        for (worker in workers.values) worker.offer(block)

        val now = System.currentTimeMillis()
        if (now - lastCheck >= DIRECT_INTERVAL_MS) {
          lastCheck = now
          val current = outputs.current()?.id
          if (current != direct) {
            direct = current
            emit("devices-changed", Unit)
          }
        }
        if (now - lastMeter >= METER_INTERVAL_MS && count > 0) {
          lastMeter = now
          var sum = 0f
          for (s in block) sum += s * s
          emit("audio-level", min(1f, sqrt(sum / count) * 3.5f).toDouble())
          val meters = JSArray()
          for (worker in workers.values) meters.put(worker.meter())
          emit("output-meters", meters)
        }
      }
    } finally {
      runCatching { record.stop() }
      record.release()
    }
  }

  private fun status(uid: String, state: String, text: String) =
    emit("row-status", JSObject().put("rowUid", uid).put("state", state).put("text", text))

  fun update(row: OutputRow) {
    workers[row.uid]?.row?.update(row)
  }

  /** Stop playing to devices that went away; Android would move their sound to the speaker. */
  fun dropMissing(present: Set<String>) {
    for ((uid, worker) in workers) {
      if (worker.deviceId in present) continue
      workers.remove(uid)
      worker.stop()
      status(uid, "offline", "Offline")
    }
  }

  @Synchronized
  fun release() {
    capturing?.set(false)
    capturing = null
    for (worker in workers.values) worker.stop()
    workers.clear()
    projection?.let { runCatching { it.stop() } }
    projection = null
  }

  /** Two short notes on one device, to check that it is the right one. Calls [done] with an error, if any. */
  fun test(output: Output, done: (String?) -> Unit) {
    thread(name = "syncall-test") {
      val notes = listOf(523.25 to 0.14, 659.25 to 0.20)
      val samples = notes.flatMap { (frequency, seconds) ->
        (0 until (SAMPLE_RATE * seconds).toInt()).flatMap { i ->
          val t = i.toDouble() / SAMPLE_RATE
          val envelope = min(1.0, t / 0.015) * min(1.0, (seconds - t) / 0.04)
          val s = (0.2 * sin(2 * PI * frequency * t) * envelope).toFloat()
          listOf(s, s)
        }
      }.toFloatArray()
      val error = runCatching {
        val track = openTrack(output, 100) ?: return@runCatching CANNOT_SHARE
        track.write(samples, 0, samples.size, AudioTrack.WRITE_BLOCKING)
        Thread.sleep(400)
        track.release()
        null
      }.getOrElse { "Could not open this device" }
      done(error)
    }
  }
}
