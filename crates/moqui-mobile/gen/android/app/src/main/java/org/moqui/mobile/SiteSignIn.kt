// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.view.Gravity
import android.view.ViewGroup
import android.view.WindowInsets
import android.webkit.CookieManager
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

/**
 * The sign-in to a known web site (src/signin.rs, `moquiDesktop.siteSignIn`): the site's own sign-in page in a WebView
 * of this screen's own, apart from the app's pages. Once the site sets its session cookie, the screen closes and the
 * page that asked gets the cookie ([Native.siteSignInDone]); when the user closes it, the page gets none.
 */
object SiteSignIn {
    private const val TAG = "SiteSignIn"

    /** A site: where its sign-in starts, the https pages its session cookie is for, and that cookie's name. */
    data class Site(val title: String, val start: String, val cookieUrl: String, val cookie: String, val hosts: List<String>)

    val SITES: Map<String, Site> = mapOf(
        "spotify" to Site(
            title = "Spotify",
            start = "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F",
            cookieUrl = "https://open.spotify.com",
            cookie = "sp_dc",
            hosts = listOf("spotify.com", "spotifycdn.com", "scdn.co", "google.com", "gstatic.com", "recaptcha.net",
                "facebook.com", "apple.com", "appleid.apple.com"),
        ),
    )

    @JvmStatic
    fun start(context: Context, site: String) {
        if (SITES[site] == null) {
            Native.siteSignInDoneSafe(site, "")
            return
        }
        val intent = Intent(context, SiteSignInActivity::class.java)
            .putExtra(SiteSignInActivity.SITE, site)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        try {
            context.startActivity(intent)
        } catch (err: Throwable) {
            Log.w(TAG, "The $site sign-in did not open", err)
            Native.siteSignInDoneSafe(site, "")
        }
    }

    /** The session cookie's value, if the site has set it. */
    fun cookieOf(site: Site): String? = CookieManager.getInstance().getCookie(site.cookieUrl)
        ?.split(";")?.map { it.trim() }
        ?.firstOrNull { it.startsWith(site.cookie + "=") }
        ?.substringAfter("=")?.takeIf { it.isNotEmpty() }

    /** Forget the site's session cookie here, so each sign-in is a new one (the app keeps none of the site's). */
    fun forget(site: Site) {
        val manager = CookieManager.getInstance()
        for (domain in listOf("", "; Domain=." + site.hosts.first())) {
            manager.setCookie(site.cookieUrl, site.cookie + "=; Max-Age=0; Path=/" + domain)
        }
        manager.flush()
    }
}

class SiteSignInActivity : Activity() {
    companion object {
        const val SITE = "site"
    }

    private var name = ""
    private var site: SiteSignIn.Site? = null
    private var answered = false
    private var web: WebView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        ObscuredTouches.refuse(window.decorView)
        name = intent.getStringExtra(SITE).orEmpty()
        val known = SiteSignIn.SITES[name]
        if (known == null) {
            answer("")
            return
        }
        site = known
        // an old session of the site's would answer at once: the user signs in again
        if (savedInstanceState == null) SiteSignIn.forget(known)

        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(Color.rgb(24, 24, 27))
            setPadding(dp(16), dp(8), dp(8), dp(8))
        }
        val title = TextView(this).apply {
            text = "Sign in to " + known.title
            setTextColor(Color.WHITE)
            textSize = 17f
        }
        val close = Button(this).apply {
            text = "Close"
            setOnClickListener { answer("") }
        }
        bar.addView(title, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        bar.addView(close)

        val view = WebView(this)
        web = view
        view.settings.javaScriptEnabled = true
        view.settings.domStorageEnabled = true
        view.settings.allowFileAccess = false
        view.settings.allowContentAccess = false
        CookieManager.getInstance().setAcceptCookie(true)
        CookieManager.getInstance().setAcceptThirdPartyCookies(view, true)
        view.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                val url = request.url
                // https on the site's hosts (and its sign-in providers') only; nothing else opens here
                val host = url.host.orEmpty()
                val ok = url.scheme == "https" && known.hosts.any { host == it || host.endsWith(".$it") }
                if (!ok) Log.i("SiteSignIn", "Not opened in the ${known.title} sign-in: $host")
                return !ok
            }

            override fun onPageFinished(view: WebView, url: String?) = check()
            override fun doUpdateVisitedHistory(view: WebView, url: String?, isReload: Boolean) = check()
        }

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.rgb(24, 24, 27))
        }
        // edge to edge (Android 15+): keep the bar and the page clear of the system bars and the keyboard
        root.setOnApplyWindowInsetsListener { v, insets ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val i = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
                v.setPadding(i.left, i.top, i.right, i.bottom)
            } else {
                @Suppress("DEPRECATION")
                v.setPadding(insets.systemWindowInsetLeft, insets.systemWindowInsetTop, insets.systemWindowInsetRight, insets.systemWindowInsetBottom)
            }
            insets
        }
        root.addView(bar, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        root.addView(view, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        setContentView(root)
        if (savedInstanceState == null) view.loadUrl(known.start) else view.restoreState(savedInstanceState)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        web?.saveState(outState)
    }

    private fun dp(n: Int): Int = (n * resources.displayMetrics.density).toInt()

    private fun check() {
        val known = site ?: return
        SiteSignIn.cookieOf(known)?.let { answer(it) }
    }

    private fun answer(cookie: String) {
        if (answered) return
        answered = true
        Native.siteSignInDoneSafe(name, cookie)
        finish()
    }

    @Deprecated("The back key goes back in the site's pages, then closes")
    override fun onBackPressed() {
        val view = web
        if (view != null && view.canGoBack()) view.goBack() else answer("")
    }

    override fun onDestroy() {
        // closed any other way (the task removed): the page hears none
        if (!answered && isFinishing) answer("")
        web?.destroy()
        web = null
        super.onDestroy()
    }
}
