// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
package org.moqui.telemetry

import java.util.ArrayDeque
import java.util.LinkedHashMap
import java.util.concurrent.ConcurrentHashMap

/**
 * Shared off-by-default client telemetry emitter matching framework telemetry/client.rs.
 * Emits moqui.attempt spans and moqui.search, moqui.undo, app.widget.click events.
 * Records counts, timings, and coded identifiers only; never free-form user values or PII.
 */
object AttemptEmitter {
    enum class Level {
        OFF, CRASH, ERROR, INTERACTION;

        companion object {
            fun of(text: String?): Level = when (text?.trim()?.lowercase()) {
                "crash" -> CRASH
                "error" -> ERROR
                "interaction" -> INTERACTION
                else -> OFF
            }
        }
    }

    const val MAX_QUEUE = 512
    const val MAX_STRING = 64

    const val SPAN_ATTEMPT = "moqui.attempt"
    const val EVENT_UNDO = "moqui.undo"
    const val EVENT_SEARCH = "moqui.search"
    const val EVENT_WIDGET_CLICK = "app.widget.click"

    const val OUTCOME_OK = "ok"
    const val OUTCOME_FAILED = "failed"
    const val OUTCOME_CANCELLED = "cancelled"
    const val OUTCOME_ABANDONED = "abandoned"
    const val OUTCOME_TIMEOUT = "timeout"
    const val OUTCOME_UNKNOWN = "unknown"

    private val VALID_OUTCOMES = setOf(
        OUTCOME_OK, OUTCOME_FAILED, OUTCOME_CANCELLED, OUTCOME_ABANDONED, OUTCOME_TIMEOUT, OUTCOME_UNKNOWN,
    )

    data class Record(
        val kind: String,
        val name: String,
        val startMs: Long,
        val endMs: Long,
        val attributes: Map<String, Any>,
    )

    private class ActiveAttempt(val task: String, val startMs: Long) {
        var steps = 0
        var backtracks = 0
        var inputs = 0
        var keys = 0
        var pointer = 0
        var waitMs = 0L
        var waitFrom = -1L

        @Synchronized
        fun waitStart(at: Long) {
            if (waitFrom < 0L) waitFrom = at
        }

        @Synchronized
        fun waitEnd(at: Long) {
            if (waitFrom >= 0L) {
                waitMs += maxOf(0L, at - waitFrom)
                waitFrom = -1L
            }
        }

        @Synchronized
        fun toAttributes(endMs: Long, outcome: String, reason: String?): Map<String, Any> {
            waitEnd(endMs)
            val elapsed = maxOf(0L, endMs - startMs)
            val out = LinkedHashMap<String, Any>()
            out["moqui.attempt.task"] = task
            out["moqui.attempt.outcome"] = outcome
            if (!reason.isNullOrEmpty()) out["moqui.attempt.reason"] = reason
            out["moqui.attempt.steps"] = steps.toLong()
            out["moqui.attempt.backtracks"] = backtracks.toLong()
            out["moqui.input.count"] = inputs.toLong()
            out["moqui.input.keys"] = keys.toLong()
            out["moqui.input.pointer"] = pointer.toLong()
            out["moqui.wait.ms"] = waitMs
            out["moqui.active.ms"] = maxOf(0L, elapsed - waitMs)
            return out
        }
    }

    @Volatile
    private var level: Level = Level.OFF

    @Volatile
    private var clock: () -> Long = { System.currentTimeMillis() }

    private val active = ConcurrentHashMap<String, ActiveAttempt>()
    private val queue = ArrayDeque<Record>()

    fun getLevel(): Level = level

    fun setLevel(next: Level) {
        level = next
        if (next == Level.OFF || next == Level.CRASH) clear()
    }

    fun setLevel(text: String?) = setLevel(Level.of(text))

    fun setClock(next: () -> Long) {
        clock = next
    }

    fun reset() {
        level = Level.OFF
        clock = { System.currentTimeMillis() }
        clear()
    }

    fun clear() {
        active.clear()
        synchronized(queue) { queue.clear() }
    }

    fun snapshot(): List<Record> = synchronized(queue) { ArrayList(queue) }

    fun drain(): List<Record> = synchronized(queue) {
        val out = ArrayList(queue)
        queue.clear()
        out
    }

    fun allowsAttempt(current: Level, outcome: String): Boolean {
        if (current == Level.OFF || current == Level.CRASH) return false
        return if (outcome == OUTCOME_FAILED || outcome == OUTCOME_TIMEOUT) {
            current >= Level.ERROR
        } else {
            current >= Level.INTERACTION
        }
    }

    fun resultsBucket(total: Int): String = when {
        total <= 0 -> "0"
        total == 1 -> "1"
        total <= 10 -> "2-10"
        total <= 100 -> "11-100"
        else -> ">100"
    }

    /** Validates a coded identifier; rejects whitespace, emails, symbols, >=7 digits, and >64 chars. */
    fun safeCode(value: String?): String? {
        if (value == null) return null
        val trimmed = value.trim()
        if (trimmed.isEmpty() || trimmed.length > MAX_STRING) return null
        var digits = 0
        for (c in trimmed) {
            val ok = (c in 'a'..'z') || (c in 'A'..'Z') || (c in '0'..'9') ||
                c == '_' || c == '.' || c == ':' || c == '/' || c == '-'
            if (!ok) return null
            if (c in '0'..'9') {
                if (++digits >= 7) return null
            } else {
                digits = 0
            }
        }
        return trimmed
    }

    private fun enqueue(record: Record) {
        synchronized(queue) {
            while (queue.size >= MAX_QUEUE) queue.pollFirst()
            queue.addLast(record)
        }
    }

    fun isActive(task: String): Boolean = safeCode(task)?.let { active.containsKey(it) } == true

    fun start(task: String) {
        if (level < Level.ERROR) return
        val code = safeCode(task) ?: return
        if (active.containsKey(code)) end(code, OUTCOME_CANCELLED, null)
        active[code] = ActiveAttempt(code, clock())
    }

    fun ensureStarted(task: String) {
        if (level < Level.ERROR) return
        val code = safeCode(task) ?: return
        active.computeIfAbsent(code) { ActiveAttempt(it, clock()) }
    }

    fun step(task: String) {
        if (level < Level.ERROR) return
        active[task]?.let { synchronized(it) { it.steps++ } }
    }

    fun backtrack(task: String) {
        if (level < Level.ERROR) return
        active[task]?.let { synchronized(it) { it.backtracks++ } }
    }

    fun input(task: String) {
        if (level < Level.ERROR) return
        active[task]?.let { synchronized(it) { it.inputs++ } }
    }

    fun key(task: String) {
        if (level < Level.ERROR) return
        active[task]?.let { synchronized(it) { it.keys++; it.inputs++ } }
    }

    fun pointer(task: String) {
        if (level < Level.ERROR) return
        active[task]?.let { synchronized(it) { it.pointer++; it.inputs++ } }
    }

    fun waitStart(task: String) {
        if (level < Level.ERROR) return
        active[task]?.waitStart(clock())
    }

    fun waitEnd(task: String) {
        if (level < Level.ERROR) return
        active[task]?.waitEnd(clock())
    }

    fun end(task: String, outcome: String, reason: String? = null) {
        val done = active.remove(task) ?: return
        val resolved = if (outcome in VALID_OUTCOMES) outcome else OUTCOME_UNKNOWN
        if (!allowsAttempt(level, resolved)) return
        var safeReason = safeCode(reason)
        if (resolved == OUTCOME_FAILED && safeReason == null) safeReason = "unknown"
        val endMs = clock()
        enqueue(Record("span", SPAN_ATTEMPT, done.startMs, endMs, done.toAttributes(endMs, resolved, safeReason)))
    }

    fun search(scope: String, resultCount: Int, partial: Boolean = false) {
        if (level < Level.INTERACTION) return
        val safeScope = safeCode(scope) ?: return
        val at = clock()
        val attrs = LinkedHashMap<String, Any>()
        attrs["moqui.search.scope"] = safeScope
        attrs["moqui.search.results"] = resultsBucket(resultCount)
        attrs["moqui.search.partial"] = partial
        attrs["otel.event.name"] = EVENT_SEARCH
        enqueue(Record("event", EVENT_SEARCH, at, at, attrs))
    }

    fun undo(actionOf: String) {
        if (level < Level.INTERACTION) return
        val code = safeCode(actionOf) ?: return
        val at = clock()
        val attrs = LinkedHashMap<String, Any>()
        attrs["moqui.undo.of"] = code
        attrs["otel.event.name"] = EVENT_UNDO
        enqueue(Record("event", EVENT_UNDO, at, at, attrs))
    }

    fun widgetClick(widgetId: String, screenName: String? = null) {
        if (level < Level.INTERACTION) return
        val safeWidget = safeCode(widgetId) ?: return
        val at = clock()
        val attrs = LinkedHashMap<String, Any>()
        attrs["app.widget.id"] = safeWidget
        safeCode(screenName)?.let { attrs["app.screen.name"] = it }
        attrs["otel.event.name"] = EVENT_WIDGET_CLICK
        enqueue(Record("event", EVENT_WIDGET_CLICK, at, at, attrs))
    }
}
