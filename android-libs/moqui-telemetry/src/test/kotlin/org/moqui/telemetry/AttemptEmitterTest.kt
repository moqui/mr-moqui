// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
package org.moqui.telemetry

import fake.AndroidKeyStoreFake
import java.nio.file.Files
import java.security.KeyStore
import java.security.Security

object AttemptEmitterTest {
    private fun check(ok: Boolean, msg: String) {
        if (!ok) throw AssertionError(msg)
    }

    @JvmStatic
    fun main(args: Array<String>) {
        // 1. Off by default
        AttemptEmitter.reset()
        check(AttemptEmitter.getLevel() == AttemptEmitter.Level.OFF, "must default to OFF")
        AttemptEmitter.start("example:OpenItem/a1")
        AttemptEmitter.end("example:OpenItem/a1", AttemptEmitter.OUTCOME_OK)
        AttemptEmitter.search("items", 5)
        check(AttemptEmitter.snapshot().isEmpty(), "OFF must record nothing")

        // 2. Error level admits failed/timeout only, never ok
        var now = 1000L
        AttemptEmitter.setClock { now }
        AttemptEmitter.setLevel(AttemptEmitter.Level.ERROR)
        AttemptEmitter.start("example:OpenItem/a1")
        now += 100
        AttemptEmitter.end("example:OpenItem/a1", AttemptEmitter.OUTCOME_OK)
        check(AttemptEmitter.snapshot().isEmpty(), "ERROR level must drop ok attempts")

        AttemptEmitter.start("example:OpenItem/a1")
        AttemptEmitter.step("example:OpenItem/a1")
        AttemptEmitter.waitStart("example:OpenItem/a1")
        now += 250
        AttemptEmitter.waitEnd("example:OpenItem/a1")
        now += 50
        AttemptEmitter.end("example:OpenItem/a1", AttemptEmitter.OUTCOME_FAILED, "network_timeout")
        val errRecs = AttemptEmitter.snapshot()
        check(errRecs.size == 1, "ERROR level records failed attempt")
        check(errRecs[0].attributes["moqui.attempt.reason"] == "network_timeout", "coded reason preserved")
        check(errRecs[0].attributes["moqui.wait.ms"] == 250L, "wait time recorded")
        check(errRecs[0].attributes["moqui.active.ms"] == 50L, "active time recorded")

        // 3. Opt-out MUST immediately clear pending queue and active attempts
        AttemptEmitter.start("example:OpenItem/a2")
        check(AttemptEmitter.isActive("example:OpenItem/a2"), "attempt active before opt-out")
        AttemptEmitter.setLevel(AttemptEmitter.Level.OFF)
        check(AttemptEmitter.snapshot().isEmpty(), "opt-out must clear pending queue")
        check(!AttemptEmitter.isActive("example:OpenItem/a2"), "opt-out must clear active attempts")

        // 4. Interaction level + zero PII / coded reasons only
        AttemptEmitter.setLevel(AttemptEmitter.Level.INTERACTION)
        check(AttemptEmitter.safeCode("alice@example.com") == null, "reject email")
        check(AttemptEmitter.safeCode("5551234567") == null, "reject >=7 digits")
        check(AttemptEmitter.safeCode("free form text") == null, "reject whitespace")
        check(AttemptEmitter.safeCode("$12.34") == null, "reject currency symbol")
        check(AttemptEmitter.safeCode("a".repeat(65)) == null, "reject >64 chars")
        check(AttemptEmitter.safeCode("network.timeout") == "network.timeout", "accept valid code")

        AttemptEmitter.start("example:SaveItem/a3")
        AttemptEmitter.end("example:SaveItem/a3", AttemptEmitter.OUTCOME_FAILED, "alice@example.com")
        val piiCheck = AttemptEmitter.drain()
        check(piiCheck.size == 1, "one record")
        check(piiCheck[0].attributes["moqui.attempt.reason"] == "unknown", "PII reason replaced with unknown")

        // 5. Bounded queue <= 512
        for (i in 1..600) {
            AttemptEmitter.widgetClick("btn_$i", "main")
        }
        val bounded = AttemptEmitter.snapshot()
        check(bounded.size == AttemptEmitter.MAX_QUEUE, "queue bounded to 512, got ${bounded.size}")
        check(bounded.first().attributes["app.widget.id"] == "btn_89", "oldest evicted")
        check(bounded.last().attributes["app.widget.id"] == "btn_600", "newest retained")

        // 6. Verify AndroidKeyStoreFake installs and exposes AndroidKeyStore provider
        val dir = Files.createTempDirectory("ks-test").toFile()
        System.setProperty("journey.device", dir.absolutePath)
        Security.removeProvider("AndroidKeyStore")
        Security.insertProviderAt(AndroidKeyStoreFake(), 1)
        val ks = KeyStore.getInstance("AndroidKeyStore")
        ks.load(null)
        check(ks.size() == 0, "empty fake keystore")

        AttemptEmitter.reset()
        println("PASS AttemptEmitterTest (off-by-default, opt-out clear, bounded 512, coded-only, KeyStore fake)")
    }
}
