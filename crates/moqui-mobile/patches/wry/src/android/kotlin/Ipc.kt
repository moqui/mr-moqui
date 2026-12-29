// Copyright 2020-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

@file:Suppress("unused")

package {{package}}

import android.net.Uri
import android.webkit.*
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.util.concurrent.Executors

// MR Moqui patch (crates/moqui-mobile/patches/README.md): the IPC object is a web message listener for the main frame
// of the app's own origins only (RustWebView.PAGE_ORIGINS), not a JavaScript interface, which Android gives every
// frame, a cross-origin iframe of a server page too. A message from another frame or origin is dropped. A WebView
// without web message listeners (before about Chromium 84) gets no IPC at all.
class Ipc(val webView: RustWebView, val webViewClient: RustWebViewClient) {
    fun attach() {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
            Logger.error("This WebView has no web message listeners: the app's pages have no IPC; update the WebView")
            return
        }
        WebViewCompat.addWebMessageListener(webView, "ipc", RustWebView.PAGE_ORIGINS) { _, message, sourceOrigin, isMainFrame, _ ->
            // ArrayBuffer messages have no string data.
            val data = try { message.data } catch (_: IllegalStateException) { null } ?: return@addWebMessageListener
            val origin = sourceOrigin.toString().trimEnd('/')
            if (!isMainFrame || !RustWebView.PAGE_ORIGINS.contains(origin)) {
                Logger.warn("IPC refused from a frame of $origin (main frame: $isMainFrame)")
                return@addWebMessageListener
            }
            // Keep the UI thread available to handlers waiting on the main pipe.
            val url = requestUrl(sourceOrigin)
            dispatcher.execute { Rust.ipc(webView.id, url, data) }
        }
    }

    private fun requestUrl(origin: Uri): String {
        // webView.url is Chromium's visible URL, which can already name a pending loadUrl target while
        // the previous page still sends, so it is used only when it matches the sender's origin.
        // https://chromium.googlesource.com/chromium/src/+/00e1412eb97d2149f4b63ff16154065f4c0eced2/content/public/browser/web_contents.h#510
        val page = webView.url?.let(Uri::parse)
        if (page != null && page.scheme == origin.scheme && page.host == origin.host && page.port == origin.port) {
            return page.toString()
        }
        return origin.buildUpon().path("/").build().toString()
    }

    companion object {
        private val dispatcher = Executors.newSingleThreadExecutor()
    }

    {{class-extension}}
}
