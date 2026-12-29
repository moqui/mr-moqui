// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

/**
 * The shell's own telemetry rules (`Measure`, docs/tools/Monitoring.md "Client events"), apart from Android so the JVM
 * tests check them: the consent level and what it allows, rage and dead taps, the views and windows never measured,
 * and an attempt's attributes. Nothing here reads a value, a key or a text: only counts, times and a view's place.
 */
object MeasureRules {
    /** The consent levels of `<telemetry><client level>`, in order: each allows what the ones below it do. */
    enum class Level { OFF, CRASH, ERROR, INTERACTION;

        companion object {
            /** The level named by `text` (`off`, `crash`, `error`, `interaction`); [OFF] for anything else. */
            fun of(text: String?): Level = when (text?.trim()) {
                "crash" -> CRASH
                "error" -> ERROR
                "interaction" -> INTERACTION
                else -> OFF
            }
        }
    }

    /** Each event the shell writes, at the level the conf's registry declares it (MoquiDefaultConf.xml). */
    val EVENT_LEVELS = mapOf(
        "app.crash" to Level.CRASH,
        "device.anr" to Level.CRASH,
        "app.jank" to Level.ERROR,
        "moqui.user_action.frustration" to Level.INTERACTION,
        "moqui.undo" to Level.INTERACTION,
        "app.widget.click" to Level.INTERACTION,
    )

    /** Whether `event` is written at `level`; an event the registry does not declare never is. */
    fun allows(level: Level, event: String): Boolean {
        val needs = EVENT_LEVELS[event] ?: return false
        return level >= needs
    }

    /** Whether an attempt that ended with `outcome` is written at `level`: a failed or timed-out one is an error. */
    fun allowsAttempt(level: Level, outcome: String): Boolean =
        level >= (if (outcome == "failed" || outcome == "timeout") Level.ERROR else Level.INTERACTION)

    /** Whether the SDK runs at all: from `crash` up, with somewhere to send to and a key to send with. */
    fun collects(level: Level, endpoint: String, key: String): Boolean =
        level >= Level.CRASH && endpoint.startsWith("https://") && key.isNotEmpty()

    /**
     * What the running SDK was built with: the level it collects at, the server it sends to and the deletion token its
     * records carry, which is another account's own.
     */
    data class Running(val level: Level, val server: String, val token: String = "")

    /** The records of one deletion token: the token (`moqui.deletion.id`) and the server they were sent to. */
    data class Sent(val token: String, val server: String) {
        /** As it is kept on the phone; [of] reads it. */
        override fun toString() = "$token $server"

        companion object {
            fun of(kept: String?): Sent? {
                val (token, server) = (kept ?: return null).split(' ', limit = 2).takeIf { it.size == 2 } ?: return null
                return if (TOKEN.matches(token) && server.startsWith("https://")) Sent(token, server) else null
            }
        }
    }

    private val TOKEN = Regex("[0-9a-f]{32}")

    /**
     * The OTLP/JSON log record that has the server delete what was sent with `token` and refuse it from then on
     * (docs/tools/Monitoring.md "Client events").
     */
    fun deletionRequest(token: String, service: String, atMs: Long): String {
        val text = { key: String, value: String -> """{"key":"$key","value":{"stringValue":"$value"}}""" }
        return """{"resourceLogs":[{"resource":{"attributes":[${text("service.name", service)}]},"scopeLogs":[{"logRecords":[""" +
            """{"timeUnixNano":"${atMs}000000","severityNumber":9,"eventName":"moqui.telemetry.deletion_request",""" +
            """"attributes":[${text("moqui.deletion.id", token)}]}]}]}]}"""
    }

    /** Whether the server's answer to [deletionRequest] says it took it: else it is asked again later. */
    fun deletionTaken(status: Int, body: String): Boolean =
        status in 200..299 && !Regex(""""rejectedLogRecords"\s*:\s*"?[1-9]""").containsMatchIn(body)

    /** What to do with the SDK when the settings are read again. */
    enum class Change { NONE, STOP, START, RESTART }

    /**
     * [Change] from what is `running` (null: nothing) to `wanted` (null: nothing is collected). Another level or another
     * account's server builds it again: the level is on its resource and decides its instrumentations, and what it still
     * holds is the other server's.
     */
    fun change(running: Running?, wanted: Running?): Change = when {
        running == wanted -> Change.NONE
        wanted == null -> Change.STOP
        running == null -> Change.START
        else -> Change.RESTART
    }

    /** The instrumentations of opentelemetry-android left out at `level`: slow frames below `error`, the others always. */
    fun suppressed(level: Level): List<String> =
        listOf("activity", "fragment", "network", "startup", "session", "screen_orientation") +
            (if (allows(level, "app.jank")) emptyList() else listOf("slowrendering"))

    /** The OTLP logs and traces addresses of `server` (a local node or the server the shell is a client of). */
    fun endpoints(server: String): Pair<String, String> {
        val base = server.trimEnd('/')
        return Pair("$base/v1/logs", "$base/v1/traces")
    }

    /** What a tapped view is, as far as the rules need: never its text. */
    data class Tapped(
        val clickable: Boolean,
        val textField: Boolean = false,
        val slider: Boolean = false,
        val list: Boolean = false,
        /** The page's WebView, which measures itself (WebrootRum.js). */
        val webView: Boolean = false,
    )

    /** Whether a tap is not measured: in a `FLAG_SECURE` window, or on a text field, slider, list or the WebView. */
    fun skipped(view: Tapped, secureWindow: Boolean): Boolean =
        secureWindow || view.textField || view.slider || view.list || view.webView

    const val RAGE_TAPS = 4
    const val RAGE_WINDOW_MS = 1000L
    const val RAGE_RADIUS_DP = 50f
    const val DEAD_WINDOW_MS = 3000L

    /** Draws this soon after a tap are the press's own feedback (its ripple), not an answer. */
    const val PRESS_DRAW_MS = 400L

    /** Rage taps: [RAGE_TAPS] taps on one view within [RAGE_WINDOW_MS] and within [RAGE_RADIUS_DP] of each other. */
    class RageTaps(private val density: Float) {
        private data class Tap(val view: Int, val at: Long, val x: Float, val y: Float)
        private var taps = ArrayList<Tap>()

        /** A tap on view `view` at `at` ms, `x` and `y` in pixels: whether it makes a rage burst (once per burst). */
        fun tap(view: Int, at: Long, x: Float, y: Float): Boolean {
            val radius = RAGE_RADIUS_DP * density
            val kept = taps.filterTo(ArrayList()) {
                it.view == view && at - it.at <= RAGE_WINDOW_MS && Math.hypot((it.x - x).toDouble(), (it.y - y).toDouble()) <= radius
            }
            kept.add(Tap(view, at, x, y))
            if (kept.size >= RAGE_TAPS) {
                taps = ArrayList()
                return true
            }
            taps = kept
            return false
        }
    }

    /**
     * Dead taps: a tap on a clickable view after which nothing is drawn (past its press feedback), no window changes and
     * no request starts within [DEAD_WINDOW_MS].
     */
    class DeadTaps {
        private var pending: Long = -1
        private var control: String = ""

        /** A tap on a clickable view at `at` ms, named `control`. */
        fun tap(at: Long, control: String) {
            pending = at
            this.control = control
        }

        /**
         * Something changed at `at` ms (a draw, a window, a request): the tap was not dead. A draw within
         * [PRESS_DRAW_MS] of the tap is its press feedback and does not count.
         */
        fun changed(at: Long, draw: Boolean) {
            if (pending < 0 || (draw && at - pending < PRESS_DRAW_MS)) return
            pending = -1
        }

        /** At `now` ms: the control of a tap that has been dead for [DEAD_WINDOW_MS], once; else null. */
        fun due(now: Long): String? {
            if (pending < 0 || now - pending < DEAD_WINDOW_MS) return null
            pending = -1
            return control
        }
    }

    /** An attempt at a task (C3.3): its counts and wait, as the attempt span's attributes. */
    class Attempt(val task: String, val start: Long) {
        var steps = 0
        var backtracks = 0
        var inputs = 0
        var pointer = 0
        private var wait = 0L
        private var waitFrom = -1L

        fun waitStart(at: Long) {
            if (waitFrom < 0) waitFrom = at
        }

        fun waitEnd(at: Long) {
            if (waitFrom >= 0) {
                wait += maxOf(0L, at - waitFrom)
                waitFrom = -1
            }
        }

        /** The span's attributes at `end` with `outcome` and an optional coded `reason`. */
        fun attributes(end: Long, outcome: String, reason: String?): Map<String, Any> {
            waitEnd(end)
            val elapsed = maxOf(0L, end - start)
            val out = linkedMapOf<String, Any>(
                "moqui.attempt.task" to task.take(64),
                "moqui.attempt.outcome" to outcome,
                "moqui.attempt.steps" to steps.toLong(),
                "moqui.attempt.backtracks" to backtracks.toLong(),
                "moqui.input.count" to inputs.toLong(),
                "moqui.input.pointer" to pointer.toLong(),
                "moqui.wait.ms" to wait,
                "moqui.active.ms" to maxOf(0L, elapsed - wait),
            )
            if (!reason.isNullOrEmpty()) out["moqui.attempt.reason"] = reason.take(64)
            return out
        }
    }
}
