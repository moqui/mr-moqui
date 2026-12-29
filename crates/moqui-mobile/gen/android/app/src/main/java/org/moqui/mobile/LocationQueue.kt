// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Log
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.EOFException
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.security.KeyStore
import java.security.MessageDigest
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * The fixes of each share sent from this phone that its server has not taken yet ([LocationShareService]): trail fixes
 * (otherwise just the newest) wait here with no network, a process Android ended or a phone restart, and sent from here
 * in the order it was taken. At most [LocationRules.QUEUE_MAX] fixes and [LocationRules.QUEUE_KEEP_MS] a share; past
 * either the oldest go first. Encrypted at rest: each record is sealed with AES-GCM by a data key that is itself sealed
 * by a key of the Android Keystore, which never leaves it. A share's file is one record per fix, appended; the time up
 * to which its server took the fixes is kept beside it, and the file is written again only once most of it was sent.
 * No position is logged.
 */
internal object LocationQueue {
    private const val TAG = LocationShare.TAG
    private const val ALIAS = "moqui-location-queue"
    private const val GCM_BITS = 128
    private const val IV_BYTES = 12

    /** One fix kept: its time (epoch ms, the device's) and its JSON as the reporter takes it. */
    class Kept(val time: Long, val json: String)

    private class Queue(val file: File, val mark: File) {
        val fixes = ArrayDeque<Kept>()
        /** Records in the file, sent ones included: the file is written again once most of them were sent. */
        var records = 0
    }

    // Only the storage executor opens files. Rendering the notification reads a snapshot.
    private val counts = java.util.concurrent.ConcurrentHashMap<String, Int>()
    private val storage = java.util.concurrent.Executors.newSingleThreadExecutor { Thread(it, "moqui-location-queue") }

    fun submit(task: () -> Unit) {
        storage.execute {
            try { task() } catch (err: Exception) {
                Log.w(TAG, "Location storage failed: ${err.javaClass.simpleName}")
            }
        }
    }

    private var current: Store? = null

    /** Only accessed on the storage thread. */
    fun store(context: Context): Store =
        current ?: Store(dir(context), { key(context.applicationContext) }, counts).also { current = it }

    fun count(share: String): Int = counts[share] ?: 0

    fun drop(context: Context, share: String) {
        counts.remove(share)
        submit { store(context).drop(share) }
    }

    @Volatile private var dataKey: SecretKey? = null

    private fun dir(context: Context) = File(context.filesDir, "location-queue").apply { mkdirs() }

    private fun nameOf(key: String): String =
        MessageDigest.getInstance("SHA-256").digest(key.toByteArray()).joinToString("") { "%02x".format(it) }.take(32)

    /** The data key, made once and kept sealed by the Keystore's key; null when the Keystore cannot be used. */
    @Synchronized
    private fun key(context: Context): SecretKey? {
        dataKey?.let { return it }
        return try {
            val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            val wrap = (store.getKey(ALIAS, null) as? SecretKey) ?: KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
                .apply {
                    init(
                        KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                            .setKeySize(256)
                            .build()
                    )
                }.generateKey()
            val sealed = File(dir(context), "key")
            val bytes = if (sealed.exists()) {
                val all = sealed.readBytes()
                Cipher.getInstance("AES/GCM/NoPadding").run {
                    init(Cipher.DECRYPT_MODE, wrap, GCMParameterSpec(GCM_BITS, all, 0, IV_BYTES))
                    doFinal(all, IV_BYTES, all.size - IV_BYTES)
                }
            } else {
                val fresh = ByteArray(32).also { SecureRandom().nextBytes(it) }
                val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, wrap) }
                val out = cipher.iv + cipher.doFinal(fresh)
                val temp = File(sealed.path + ".new")
                temp.writeBytes(out)
                check(temp.renameTo(sealed))
                fresh
            }
            SecretKeySpec(bytes, "AES").also { dataKey = it }
        } catch (err: Exception) {
            // a Keystore that fails, or a sealed key that no longer opens (the app's data restored elsewhere): the
            // fixes are kept in memory only, never written in the clear
            Log.w(TAG, "The location queue's key is not available: ${err.javaClass.simpleName}")
            null
        }
    }

    private fun seal(key: SecretKey, plain: ByteArray): ByteArray {
        val iv = ByteArray(IV_BYTES).also { SecureRandom().nextBytes(it) }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key, GCMParameterSpec(GCM_BITS, iv)) }
        return iv + cipher.doFinal(plain)
    }

    private fun open(key: SecretKey, sealed: ByteArray): ByteArray =
        Cipher.getInstance("AES/GCM/NoPadding").run {
            init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(GCM_BITS, sealed, 0, IV_BYTES))
            doFinal(sealed, IV_BYTES, sealed.size - IV_BYTES)
        }

    /** File-backed store. A new instance opens the queue left by a previous process. */
    class Store(
        private val directory: File,
        private val dataKey: () -> SecretKey?,
        private val counts: MutableMap<String, Int> = mutableMapOf(),
        private val clock: () -> Long = System::currentTimeMillis
    ) {
        private val queues = HashMap<String, Queue>()

        /** The queue of `share` (`account/shareId`), read from its file the first time. */
        private fun queue(share: String): Queue {
            queues[share]?.let { return it }
            val name = nameOf(share)
            val q = Queue(File(directory, "$name.q"), File(directory, "$name.sent"))
            val sentThrough = runCatching { q.mark.readText().trim().toLong() }.getOrDefault(Long.MIN_VALUE)
            val key = if (q.file.exists()) dataKey() else null
            if (key != null) {
                try {
                    DataInputStream(FileInputStream(q.file).buffered()).use { input ->
                        while (true) {
                            val size = try { input.readInt() } catch (_: EOFException) { break }
                            if (size <= 0 || size > 64 * 1024) break
                            val sealed = ByteArray(size)
                            try { input.readFully(sealed) } catch (_: EOFException) { break }
                            q.records++
                            val text = runCatching { String(open(key, sealed)) }.getOrNull() ?: continue
                            val at = text.indexOf('\n')
                            if (at <= 0) continue
                            val time = text.substring(0, at).toLongOrNull() ?: continue
                            if (time > sentThrough) q.fixes.addLast(Kept(time, text.substring(at + 1)))
                        }
                    }
                } catch (err: Exception) {
                    Log.w(TAG, "A location queue was not read whole: ${err.javaClass.simpleName}")
                }
            }
            queues[share] = q
            return q
        }

        private fun prune(share: String, q: Queue, trail: Boolean) {
            val now = clock()
            val expired = LocationRules.queueDrop(q.fixes.size, q.fixes.firstOrNull()?.time ?: now, now) { q.fixes[it].time }
            val drop = if (trail) expired else maxOf(expired, q.fixes.size - 1)
            if (drop > 0) {
                taken(share, q.fixes[drop - 1].time)
                if (q.records > q.fixes.size) rewrite(q)
            }
            counts[share] = q.fixes.size
        }

        fun add(share: String, fix: Kept, trail: Boolean) {
            val q = queue(share)
            if (q.fixes.lastOrNull()?.let { fix.time <= it.time } == true) return
            if (!trail) q.fixes.clear()
            q.fixes.addLast(fix)
            counts[share] = q.fixes.size
            // A share without a trail must never append to a history. Compact a full offline file in
            // chunks so staying offline cannot grow it forever or require a rewrite for every point.
            if (!trail || q.records >= LocationRules.QUEUE_MAX) {
                if (trail && q.fixes.size >= LocationRules.QUEUE_MAX) repeat(500) { q.fixes.removeFirst() }
                rewrite(q)
            } else {
                val key = dataKey()
                if (key != null) {
                    try {
                        DataOutputStream(FileOutputStream(q.file, true).buffered()).use { out ->
                            val sealed = seal(key, "${fix.time}\n${fix.json}".toByteArray())
                            out.writeInt(sealed.size)
                            out.write(sealed)
                        }
                        q.records++
                    } catch (err: Exception) {
                        Log.w(TAG, "A fix was kept in memory only: ${err.javaClass.simpleName}")
                    }
                }
            }
            prune(share, q, trail)
        }

        fun peek(share: String, max: Int, trail: Boolean): List<Kept> {
            val q = queue(share)
            prune(share, q, trail)
            return q.fixes.take(max)
        }

        /**
         * The server took the fixes of `share` up to `through` (its time, epoch ms): they go, and the file is written again
         * with what is left once most of it was sent, or removed when none is left.
         */
        fun taken(share: String, through: Long) {
            val q = queue(share)
            var gone = 0
            while (q.fixes.firstOrNull()?.let { it.time <= through } == true) {
                q.fixes.removeFirst()
                gone++
            }
            if (gone == 0) return
            counts[share] = q.fixes.size
            if (q.fixes.isEmpty()) {
                q.file.delete()
                q.mark.delete()
                q.records = 0
                return
            }
            mark(q, through)
            if (q.records > 2 * q.fixes.size + 500) rewrite(q)
        }

        /** Every fix of `share` dropped: it is no longer sent (stopped, ended, signed out). */
        fun drop(share: String) {
            counts.remove(share)
            queues.remove(share)
            val name = nameOf(share)
            for (suffix in listOf(".q", ".sent", ".q.new", ".sent.new")) {
                val file = File(directory, name + suffix)
                if (file.exists() && !file.delete()) Log.w(TAG, "A location queue file could not be removed")
            }
        }

        private fun mark(q: Queue, through: Long) {
            runCatching {
                val temp = File(q.mark.path + ".new")
                temp.writeText(through.toString())
                temp.renameTo(q.mark)
            }
        }

        private fun rewrite(q: Queue) {
            val key = dataKey() ?: return
            val temp = File(q.file.path + ".new")
            try {
                DataOutputStream(FileOutputStream(temp).buffered()).use { out ->
                    for (fix in q.fixes) {
                        val sealed = seal(key, "${fix.time}\n${fix.json}".toByteArray())
                        out.writeInt(sealed.size)
                        out.write(sealed)
                    }
                }
                check(temp.renameTo(q.file))
                q.records = q.fixes.size
                q.mark.delete()
            } catch (err: Exception) {
                temp.delete()
                Log.w(TAG, "A location queue was not written again: ${err.javaClass.simpleName}")
            }
        }
    }
}
