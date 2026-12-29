// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Activity
import android.app.Application
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Choreographer
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.ViewTreeObserver
import android.view.WindowManager
import android.webkit.WebView
import android.widget.AbsListView
import android.widget.AbsSeekBar
import android.widget.EditText
import io.opentelemetry.android.OpenTelemetryRum
import io.opentelemetry.android.OpenTelemetryRumBuilder
import io.opentelemetry.android.config.OtelRumConfig
import io.opentelemetry.api.common.Attributes
import io.opentelemetry.exporter.otlp.http.logs.OtlpHttpLogRecordExporter
import io.opentelemetry.exporter.otlp.http.trace.OtlpHttpSpanExporter
import io.opentelemetry.sdk.common.CompletableResultCode
import io.opentelemetry.sdk.logs.data.LogRecordData
import io.opentelemetry.sdk.logs.export.LogRecordExporter
import io.opentelemetry.sdk.resources.Resource
import io.opentelemetry.sdk.trace.data.SpanData
import io.opentelemetry.sdk.trace.export.SpanExporter
import java.net.HttpURLConnection
import java.net.URL
import java.security.SecureRandom
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import org.json.JSONObject

/**
 * The shell's own telemetry (docs/ui/Mobile-Client.md "Telemetry", docs/tools/Monitoring.md "Client events"): crashes,
 * ANRs and slow frames from opentelemetry-android, and for the native views attempts, rage and dead taps and undo, at
 * the level the server gives (`Native.telemetrySettings`, from get#BrowserSettings) and never above it. The pages in
 * the WebView measure themselves (WebrootRum.js). Nothing is created with the level `off`, without the build's ingest
 * key, or before the first frame; the level is read off the main thread, and the SDK starts on it. When the level
 * becomes `off` the SDK is shut down (its instrumentations uninstalled) and what it still holds is dropped, not sent;
 * another level or another account's server does the same and builds it again. No session id, no screen attributes, no
 * device model, no text of a view.
 *
 * The records carry a random token of the account on this phone (`moqui.deletion.id`). When the user turned collection off
 * themselves (`optedOut`; not when an administrator lowered it) the server is asked to delete the token's records, again each
 * time the app comes to the front until it took the request, and collecting later starts with a new token.
 */
object Measure {
    private const val TAG = "MoquiMeasure"
    private const val ON_MAIN_SECONDS = 10L

    @Volatile
    private var level = MeasureRules.Level.OFF

    @Volatile
    private var rum: OpenTelemetryRum? = null

    /** What [rum] was built with. */
    private var builtWith: MeasureRules.Running? = null

    /** Whether the exporters of [rum] send: closed, what that SDK still holds is dropped. Each SDK has its own. */
    private var sending = AtomicBoolean(false)
    private val main = Handler(Looper.getMainLooper())
    private val dead = MeasureRules.DeadTaps()
    private var rage: MeasureRules.RageTaps? = null
    private var attempt: MeasureRules.Attempt? = null
    private var watched: View? = null
    private val drawn = ViewTreeObserver.OnDrawListener { dead.changed(now(), draw = true) }
    private val focused = ViewTreeObserver.OnWindowFocusChangeListener { dead.changed(now(), draw = false) }

    private fun now() = System.currentTimeMillis()

    /** After the activity's first frame, the level is read and the SDK started or stopped off the main thread. */
    fun start(activity: Activity) {
        val app = activity.application
        activity.window.decorView.post {
            Choreographer.getInstance().postFrameCallback { Native.work { refresh(app) } }
        }
    }

    /** Read the level again (the app came to the front; the user or the server may have changed it). Not on main. */
    fun refresh(app: Application) {
        if (!Native.ensure(app)) return
        val settings = try {
            JSONObject(Native.telemetrySettings(Native.dataDir(app)) ?: "{}")
        } catch (err: Throwable) {
            JSONObject()
        }
        val server = BuildConfig.TELEMETRY_ENDPOINT.ifEmpty { settings.optString("server") }
        val account = settings.optString("account")
        apply(app, MeasureRules.Level.of(settings.optString("level")), server, BuildConfig.TELEMETRY_KEY, account)
        if (settings.optBoolean("optedOut")) forget(app, account)
        askDeletions(app, BuildConfig.TELEMETRY_KEY)
    }

    private fun kept(app: Application) = app.getSharedPreferences("measure", Context.MODE_PRIVATE)

    /** The deletion token of `account` at `server`, made on the first call. */
    private fun tokenOf(app: Application, account: String, server: String): String {
        val kept = kept(app)
        val now = MeasureRules.Sent.of(kept.getString("sent.$account", null))
        if (now != null && now.server == server) return now.token
        val bytes = ByteArray(16).also { SecureRandom().nextBytes(it) }
        val made = MeasureRules.Sent(bytes.joinToString("") { "%02x".format(it) }, server)
        kept.edit().putString("sent.$account", made.toString()).commit()
        return made.token
    }

    /** The user of `account` turned collection off: its token's records are to be deleted, and it is not used again. */
    @Synchronized
    private fun forget(app: Application, account: String) {
        val kept = kept(app)
        val sent = kept.getString("sent.$account", null) ?: return
        kept.edit().putStringSet("ask", kept.getStringSet("ask", emptySet()).orEmpty() + sent).remove("sent.$account").commit()
    }

    /** Ask for each deletion the server has not taken yet; one that fails is asked again at the next [refresh]. */
    @Synchronized
    private fun askDeletions(app: Application, key: String) {
        val kept = kept(app)
        val asked = kept.getStringSet("ask", emptySet()).orEmpty()
        if (asked.isEmpty() || key.isEmpty()) return
        val left = asked.filterTo(HashSet()) { text ->
            val sent = MeasureRules.Sent.of(text)
            sent != null && !askDeletion(sent, key)
        }
        if (left != asked) kept.edit().putStringSet("ask", left).apply()
    }

    private fun askDeletion(sent: MeasureRules.Sent, key: String): Boolean {
        var connection: HttpURLConnection? = null
        return try {
            connection = URL(MeasureRules.endpoints(sent.server).first).openConnection() as HttpURLConnection
            connection.connectTimeout = 15_000
            connection.readTimeout = 15_000
            connection.instanceFollowRedirects = false
            connection.requestMethod = "POST"
            connection.doOutput = true
            connection.setRequestProperty("Content-Type", "application/json")
            connection.setRequestProperty("Authorization", "Bearer $key")
            val body = MeasureRules.deletionRequest(sent.token, BuildConfig.APPLICATION_ID, now())
            connection.outputStream.use { it.write(body.toByteArray()) }
            val status = connection.responseCode
            val answer = if (status in 200..299) connection.inputStream.use { it.readBytes().decodeToString() } else ""
            MeasureRules.deletionTaken(status, answer)
        } catch (err: Exception) {
            Log.w(TAG, "Deletion of the telemetry sent before is asked for again later", err)
            false
        } finally {
            connection?.disconnect()
        }
    }

    @Synchronized
    private fun apply(app: Application, newLevel: MeasureRules.Level, server: String, key: String, account: String) {
        level = newLevel
        val wanted = if (MeasureRules.collects(newLevel, server, key))
            MeasureRules.Running(newLevel, server, tokenOf(app, account, server)) else null
        val change = MeasureRules.change(builtWith, wanted)
        if (change == MeasureRules.Change.NONE) return
        stop()
        if (wanted == null) return
        val gate = AtomicBoolean(true)
        try {
            rum = onMain { build(app, wanted, key, gate) }
            sending = gate
            builtWith = wanted
        } catch (err: Throwable) {
            gate.set(false)
            Log.w(TAG, "Telemetry did not start", err)
        }
    }

    /** Collection off: nothing more is sent, what is queued is dropped, the instrumentations are uninstalled. */
    private fun stop() {
        sending.set(false)
        builtWith = null
        main.post { attempt = null }
        val old = rum ?: return
        rum = null
        // on the main thread as the start is: the library takes its lifecycle observer out there alone. Not waited for: the
        // next start is posted after it. The library ends its queues on their own threads and waits for none.
        main.post {
            try {
                old.shutdown()
            } catch (err: Throwable) {
                Log.w(TAG, "Telemetry did not stop cleanly", err)
            }
        }
    }

    /** `work` done on the main thread, waited for: the ANR instrumentation watches the app's lifecycle, which takes an
     * observer there alone, and the library only logs that it did not. Never called on the main thread. */
    private fun <T> onMain(work: () -> T): T {
        val task = FutureTask(work)
        main.post(task)
        try {
            return task.get(ON_MAIN_SECONDS, TimeUnit.SECONDS)
        } finally {
            task.cancel(false)
        }
    }

    private fun build(app: Application, wanted: MeasureRules.Running, key: String, gate: AtomicBoolean): OpenTelemetryRum {
        val config = OtelRumConfig()
            .disableSessionId()
            .disableScreenAttributes()
            .disableNetworkAttributes()
            .disableSdkInitializationEvents()
            .setMetricsDisabled()
        // crash and ANR, and slow rendering from its level up: no lifecycle, network, startup, session or orientation events
        for (name in MeasureRules.suppressed(wanted.level)) config.suppressInstrumentation(name)
        val (logs, traces) = MeasureRules.endpoints(wanted.server)
        val resource = Resource.empty().toBuilder()
            .put("service.name", BuildConfig.APPLICATION_ID)
            .put("service.version", BuildConfig.VERSION_NAME)
            .put("os.type", "linux")
            .put("os.name", "Android")
            .put("os.version", Build.VERSION.RELEASE.substringBefore('.'))
            .put("moqui.client.level", wanted.level.name.lowercase())
            .put("moqui.deletion.id", wanted.token)
            .build()
        return OpenTelemetryRumBuilder.create(app, config)
            .setResource(resource)
            .addLogRecordExporterCustomizer {
                GatedLogs(gate, OtlpHttpLogRecordExporter.builder().setEndpoint(logs).addHeader("Authorization", "Bearer $key").build())
            }
            .addSpanExporterCustomizer {
                GatedSpans(gate, OtlpHttpSpanExporter.builder().setEndpoint(traces).addHeader("Authorization", "Bearer $key").build())
            }
            .build()
    }

    /** An exporter's end, off the main thread, where Android lets no connection be closed. */
    private fun offMain(end: () -> CompletableResultCode): CompletableResultCode {
        if (Looper.myLooper() != Looper.getMainLooper()) return end()
        val done = CompletableResultCode()
        Native.work {
            val ended = try {
                end()
            } catch (err: Throwable) {
                Log.w(TAG, "A telemetry exporter did not end cleanly", err)
                CompletableResultCode.ofFailure()
            }
            ended.whenComplete { if (ended.isSuccess) done.succeed() else done.fail() }
        }
        return done
    }

    private class GatedLogs(private val sending: AtomicBoolean, private val delegate: LogRecordExporter) : LogRecordExporter {
        override fun export(logs: Collection<LogRecordData>): CompletableResultCode =
            if (sending.get()) delegate.export(logs) else CompletableResultCode.ofSuccess()

        override fun flush(): CompletableResultCode = if (sending.get()) delegate.flush() else CompletableResultCode.ofSuccess()
        override fun shutdown(): CompletableResultCode = offMain { delegate.shutdown() }
    }

    private class GatedSpans(private val sending: AtomicBoolean, private val delegate: SpanExporter) : SpanExporter {
        override fun export(spans: Collection<SpanData>): CompletableResultCode =
            if (sending.get()) delegate.export(spans) else CompletableResultCode.ofSuccess()

        override fun flush(): CompletableResultCode = if (sending.get()) delegate.flush() else CompletableResultCode.ofSuccess()
        override fun shutdown(): CompletableResultCode = offMain { delegate.shutdown() }
    }

    /** A declared event with its attributes, when the level allows it. */
    fun event(name: String, attributes: Map<String, Any>) {
        if (!MeasureRules.allows(level, name)) return
        val running = rum ?: return
        try {
            val builder = Attributes.builder()
            for ((key, value) in attributes) {
                when (value) {
                    is Long -> builder.put(key, value)
                    is Int -> builder.put(key, value.toLong())
                    is Boolean -> builder.put(key, value)
                    else -> builder.put(key, value.toString())
                }
            }
            builder.put("otel.event.name", name)
            running.emitEvent(name, "", builder.build())
        } catch (err: Throwable) {
            Log.w(TAG, "Telemetry event $name not written", err)
        }
    }

    // ---- attempts, on the main thread ----

    /** Start an attempt at `task` (a declared task name), ending one still open as cancelled. */
    fun attempt(task: String) {
        if (level < MeasureRules.Level.ERROR) return
        end("cancelled")
        attempt = MeasureRules.Attempt(task, now())
    }

    fun step() {
        attempt?.let { it.steps++ }
    }

    fun input() {
        attempt?.let { it.inputs++ }
    }

    fun waitStart() {
        attempt?.waitStart(now())
    }

    fun waitEnd() {
        attempt?.waitEnd(now())
    }

    /** A request started for the app: a tap before it was not dead. */
    fun network() {
        main.post { dead.changed(now(), draw = false) }
    }

    /** End the open attempt with `outcome` (ok, failed, cancelled, abandoned, timeout) and a coded `reason`. */
    fun end(outcome: String, reason: String? = null) {
        val done = attempt ?: return
        attempt = null
        val running = rum ?: return
        if (!MeasureRules.allowsAttempt(level, outcome)) return
        try {
            val at = now()
            val span = running.openTelemetry.getTracer("moqui.shell").spanBuilder("moqui.attempt").setNoParent()
                .setStartTimestamp(done.start, TimeUnit.MILLISECONDS).startSpan()
            for ((key, value) in done.attributes(at, outcome, reason)) {
                when (value) {
                    is Long -> span.setAttribute(key, value)
                    else -> span.setAttribute(key, value.toString())
                }
            }
            span.end(at, TimeUnit.MILLISECONDS)
        } catch (err: Throwable) {
            Log.w(TAG, "Attempt not written", err)
        }
    }

    fun frustration(type: String, control: String) =
        event("moqui.user_action.frustration", mapOf("moqui.frustration.type" to type, "moqui.ui.control" to control))

    fun undo(of: String) = event("moqui.undo", mapOf("moqui.undo.of" to of))

    // ---- taps on native views ----

    /** A touch the activity dispatches (MainActivity.dispatchTouchEvent): rage and dead taps of its native views. */
    fun touched(activity: Activity, event: MotionEvent) {
        if (level < MeasureRules.Level.INTERACTION || event.actionMasked != MotionEvent.ACTION_UP) return
        try {
            val window = activity.window
            val secure = window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0
            val view = hit(window.decorView, event.rawX.toInt(), event.rawY.toInt()) ?: return
            val tapped = MeasureRules.Tapped(
                clickable = view.isClickable,
                textField = view is EditText,
                slider = view is AbsSeekBar,
                list = view is AbsListView || view.javaClass.name.endsWith("RecyclerView"),
                webView = view is WebView,
            )
            if (MeasureRules.skipped(tapped, secure)) return
            attempt?.let { it.pointer++ }
            val control = controlOf(activity, view)
            val taps = rage ?: MeasureRules.RageTaps(activity.resources.displayMetrics.density).also { rage = it }
            if (taps.tap(System.identityHashCode(view), now(), event.rawX, event.rawY)) frustration("rage", control)
            if (tapped.clickable) {
                watch(window.decorView)
                dead.tap(now(), control)
                main.postDelayed({ dead.due(now())?.let { frustration("dead", it) } }, MeasureRules.DEAD_WINDOW_MS)
            }
        } catch (err: Throwable) {
            Log.w(TAG, "Tap not measured", err)
        }
    }

    /** Draws and window changes of the activity's window end a pending dead tap. */
    private fun watch(decor: View) {
        if (watched === decor) return
        watched?.viewTreeObserver?.let {
            if (it.isAlive) {
                it.removeOnDrawListener(drawn)
                it.removeOnWindowFocusChangeListener(focused)
            }
        }
        decor.viewTreeObserver.addOnDrawListener(drawn)
        decor.viewTreeObserver.addOnWindowFocusChangeListener(focused)
        watched = decor
    }

    /** The innermost visible view under the screen point (`x`, `y`). */
    private fun hit(view: View, x: Int, y: Int): View? {
        if (view.visibility != View.VISIBLE) return null
        val place = IntArray(2)
        view.getLocationOnScreen(place)
        if (x < place[0] || y < place[1] || x >= place[0] + view.width || y >= place[1] + view.height) return null
        if (view is ViewGroup) {
            for (i in view.childCount - 1 downTo 0) hit(view.getChildAt(i), x, y)?.let { return it }
        }
        return view
    }

    /** A view's control id: its resource entry name, never its text. */
    private fun controlOf(activity: Activity, view: View): String {
        if (view.id == View.NO_ID) return ""
        return try {
            activity.resources.getResourceEntryName(view.id).take(64)
        } catch (err: Exception) {
            ""
        }
    }
}
