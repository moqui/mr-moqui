// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.webkit.ConsoleMessage
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.WebStorageCompat
import androidx.webkit.WebViewFeature
import java.util.UUID

/** Clear the server pages' shared WebView origin after the outgoing document leaves (SEC-CLI-81). */
object PageStorage {
    internal const val APP_ORIGIN = "http://moqui-app.localhost"
    private const val TAG = "moqui-storage"
    private const val OWNER = "owner"
    private val main = Handler(Looper.getMainLooper())

    @JvmStatic
    fun prepare(context: Context, account: String, force: Boolean, generation: Long) {
        main.post {
            val prefs = context.getSharedPreferences("moqui-page-storage", Context.MODE_PRIVATE)
            if (!force && prefs.getString(OWNER, null) == account) {
                prepared(generation, true)
                return@post
            }
            try {
                clear(context) { cleared ->
                    // Record ownership only after deletion. A process death during a switch causes a retry.
                    prepared(generation, cleared && prefs.edit().putString(OWNER, account).commit())
                }
            } catch (error: RuntimeException) {
                Log.e(TAG, "The app origin could not be cleared", error)
                prepared(generation, false)
            }
        }
    }

    @JvmStatic private external fun prepared(generation: Long, cleared: Boolean)

    internal fun clear(context: Context, done: (Boolean) -> Unit) {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.DELETE_BROWSING_DATA)) {
            WebStorageCompat.deleteBrowsingDataForSite(WebStorage.getInstance(), APP_ORIGIN) { done(true) }
            return
        }

        // Legacy deleteOrigin/deleteAllData omit storage types. Use an isolated, native-supplied document on
        // the same origin. It needs a real URL: WebView 98 rejects service worker APIs in loadDataWithBaseURL.
        val url = "$APP_ORIGIN/__moqui-app/storage-reset"
        val token = UUID.randomUUID().toString()
        val view = WebView(context)
        var finished = false
        lateinit var timeout: Runnable
        fun finish(ok: Boolean) {
            if (finished) return
            finished = true
            main.removeCallbacks(timeout)
            view.destroy()
            done(ok)
        }
        timeout = Runnable { finish(false) }
        view.settings.javaScriptEnabled = true
        view.settings.domStorageEnabled = true
        // The network cache is shared by all WebViews in this app. Cache Storage is cleared below.
        view.clearCache(true)
        view.webViewClient = object : WebViewClient() {
            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse =
                if (request.isForMainFrame && request.url.toString() == url) {
                    WebResourceResponse("text/html", "UTF-8", clearPage(token).byteInputStream()).apply {
                        responseHeaders = mapOf("Cache-Control" to "no-store")
                    }
                } else {
                    WebResourceResponse("text/plain", "UTF-8", ByteArray(0).inputStream())
                }

            // the app's WebViews share one renderer: its end, unhandled here, would end the app's whole process
            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                Log.w(TAG, "The renderer is gone: the app origin was not cleared")
                finish(false)
                return true
            }
        }
        view.webChromeClient = object : WebChromeClient() {
            override fun onConsoleMessage(message: ConsoleMessage): Boolean {
                val result = message.message()
                // Only the native-supplied document knows this token.
                if (result == "$token:cleared") {
                    main.post { finish(true) }
                    return true
                }
                if (result.startsWith("$token:")) {
                    Log.w(TAG, "The app origin could not be cleared: " + result.removePrefix("$token:"))
                    main.post { finish(false) }
                    return true
                }
                return false
            }
        }
        main.postDelayed(timeout, 10_000)
        view.loadUrl(url)
    }

    private fun clearPage(token: String) = """
        <!doctype html><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'">
        <script>
        let stage = "origin";
        (async () => {
            if (window.origin !== "$APP_ORIGIN") throw new Error("Wrong storage origin");
            stage = "service workers";
            if (navigator.serviceWorker) {
                const workers = await navigator.serviceWorker.getRegistrations();
                await Promise.all(workers.map(worker => worker.unregister()));
            }
            stage = "localStorage";
            localStorage.clear();
            stage = "Cache Storage";
            if (window.caches) {
                const names = await caches.keys();
                await Promise.all(names.map(name => caches.delete(name)));
            }
            // All WebViews that support the app's IPC also support indexedDB.databases().
            stage = "IndexedDB";
            const databases = await indexedDB.databases();
            await Promise.all(databases.map(({name}) => new Promise((resolve, reject) => {
                const request = indexedDB.deleteDatabase(name);
                request.onsuccess = resolve;
                request.onerror = () => reject(request.error);
                request.onblocked = () => reject(new Error("IndexedDB deletion blocked"));
            })));
        })().then(() => console.info("$token:cleared"),
                  error => console.error("$token:" + stage + ": " + error.name));
        </script>
    """.trimIndent()
}
