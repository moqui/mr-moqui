// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.webkit.ConsoleMessage
import android.webkit.ServiceWorkerClient
import android.webkit.ServiceWorkerController
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith

/** Device regression for the WebView storage boundary (SEC-CLI-81). Use a disposable app installation. */
@RunWith(AndroidJUnit4::class)
class PageStorageTest {
    private val runner = InstrumentationRegistry.getInstrumentation()
    private val context = runner.targetContext
    private val results = LinkedBlockingQueue<String>()
    private val origin = PageStorage.APP_ORIGIN

    @Test
    fun clearsAllAppOriginStorageBeforeAnotherDocumentOpens() {
        runner.runOnMainSync {
            // Chromium fetches the worker script through ServiceWorkerClient on some versions.
            ServiceWorkerController.getInstance().setServiceWorkerClient(object : ServiceWorkerClient() {
                override fun shouldInterceptRequest(request: WebResourceRequest): WebResourceResponse? =
                    fixtureWorker(request)
            })
        }
        try {
            runPage("seed", """
                localStorage.setItem("page-storage", "fixture");
                await caches.open("page-storage");
                await new Promise((resolve, reject) => {
                    const request = indexedDB.open("page-storage", 1);
                    request.onerror = () => reject(request.error);
                    request.onsuccess = () => { request.result.close(); resolve(); };
                });
                await navigator.serviceWorker.register("/page-storage/worker.js");
                await navigator.serviceWorker.ready;
                return JSON.stringify([localStorage.getItem("page-storage"),
                    (await indexedDB.databases()).length, (await caches.keys()).length,
                    (await navigator.serviceWorker.getRegistrations()).length]);
            """.trimIndent(), """["fixture",1,1,1]""")

            runner.runOnMainSync {
                PageStorage.clear(context) { results.add(it.toString()) }
            }
            assertEquals("storage clear completed", "true", result())

            runPage("verify", """
                return JSON.stringify([localStorage.getItem("page-storage"),
                    (await indexedDB.databases()).length, (await caches.keys()).length,
                    (await navigator.serviceWorker.getRegistrations()).length]);
            """.trimIndent(), "[null,0,0,0]")
        } finally {
            runner.runOnMainSync { ServiceWorkerController.getInstance().setServiceWorkerClient(null) }
        }
    }

    private fun fixtureWorker(request: WebResourceRequest): WebResourceResponse? =
        if (request.url.toString() == "$origin/page-storage/worker.js") {
            response("application/javascript", "self.addEventListener('install', () => self.skipWaiting());")
        } else {
            null
        }

    private fun response(type: String, body: String) =
        WebResourceResponse(type, "UTF-8", body.byteInputStream())

    private fun result(): String = results.poll(4, TimeUnit.SECONDS) ?: error("WebView did not answer")

    private fun runPage(name: String, script: String, expected: String) {
        val url = "$origin/page-storage/$name"
        lateinit var view: WebView
        runner.runOnMainSync {
            view = WebView(context)
            view.settings.javaScriptEnabled = true
            view.settings.domStorageEnabled = true
            view.webViewClient = object : WebViewClient() {
                override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                    if (request.url.toString() != url) return fixtureWorker(request)
                    return response("text/html", """
                        <!doctype html><script>
                        (async () => { $script })().then(
                            value => console.info("page-storage:" + value),
                            error => console.error("page-storage:" + error)
                        );
                        </script>
                    """.trimIndent())
                }
            }
            view.webChromeClient = object : WebChromeClient() {
                override fun onConsoleMessage(message: ConsoleMessage): Boolean {
                    val result = message.message()
                    if (!result.startsWith("page-storage:")) return false
                    results.add(result.removePrefix("page-storage:"))
                    return true
                }
            }
            view.loadUrl(url)
        }
        try {
            val actual = result()
            println("page-storage $name $actual")
            assertEquals(name, expected, actual)
        } finally {
            runner.runOnMainSync { view.destroy() }
        }
    }
}
