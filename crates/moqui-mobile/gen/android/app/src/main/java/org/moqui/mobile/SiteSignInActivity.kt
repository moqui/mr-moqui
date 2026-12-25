// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Activity
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.view.Gravity
import android.view.ViewGroup
import android.view.WindowInsets
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

/**
 * The screen of a site's sign-in ([SiteSignIn.start]): the app's words on what the server gets, and once the user goes
 * on, the site's own sign-in page in a WebView of its own, with a bar to close it. It answers once, with the session
 * cookie or with none.
 */
class SiteSignInActivity : Activity() {
    companion object {
        const val SITE = "site"
        const val SERVER = "server"
        private const val AGREED = "agreed"
    }

    private var name = ""
    private var site: SiteSignIn.Site? = null
    private var answered = false
    /** The user went on from the app's words to the site's page. */
    private var agreed = false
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
        // Android ended the app meanwhile and made this screen again: the page that asked is gone
        if (savedInstanceState != null && SiteSignIn.asked != name) {
            answer("")
            return
        }
        agreed = savedInstanceState?.getBoolean(AGREED) == true
        val server = intent.getStringExtra(SERVER).orEmpty()

        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(Color.rgb(24, 24, 27))
            setPadding(dp(16), dp(8), dp(8), dp(8))
        }
        val title = TextView(this).apply {
            text = getString(R.string.site_sign_in_title, known.title, server)
            setTextColor(Color.WHITE)
            textSize = 17f
        }
        val close = Button(this).apply {
            text = getString(R.string.site_sign_in_close)
            setOnClickListener { answer("") }
        }
        bar.addView(title, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        bar.addView(close)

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
        setContentView(root)
        if (agreed) root.addView(page(known, savedInstanceState), rest())
        else explain(root, known, server)
    }

    /** What is under the bar. */
    private fun rest() = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)

    /** The app's own words before the site's page: who gets the session, and what it can do with it. */
    private fun explain(root: LinearLayout, known: SiteSignIn.Site, server: String) {
        val words = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(24), dp(24), dp(24), dp(24))
        }
        words.addView(TextView(this).apply {
            text = getString(R.string.site_sign_in_text, server, known.title)
            setTextColor(Color.WHITE)
            textSize = 16f
        })
        val scroll = ScrollView(this).apply { addView(words) }
        val go = Button(this).apply {
            text = getString(R.string.ask_continue)
            setOnClickListener {
                if (agreed || answered) return@setOnClickListener
                agreed = true
                // an old session of the site's would answer at once: the user signs in again
                SiteSignIn.forget(known) {
                    if (answered || isDestroyed) return@forget
                    root.removeView(scroll)
                    root.addView(page(known, null), rest())
                }
            }
        }
        words.addView(go, LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(24) })
        root.addView(scroll, rest())
    }

    /** The site's own page, from its start or as `saved` left it. */
    private fun page(known: SiteSignIn.Site, saved: Bundle?): WebView {
        val view = WebView(this)
        SiteSignIn.apart(view)
        web = view
        view.settings.javaScriptEnabled = true
        view.settings.domStorageEnabled = true
        view.settings.allowFileAccess = false
        view.settings.allowContentAccess = false
        SiteSignIn.cookies().setAcceptCookie(true)
        SiteSignIn.cookies().setAcceptThirdPartyCookies(view, true)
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

            // the app's WebViews share one renderer: its end, unhandled here, would end the app's whole process
            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                Log.w("SiteSignIn", "The renderer is gone: the ${known.title} sign-in closes")
                (view.parent as? ViewGroup)?.removeView(view)
                view.destroy()
                if (web === view) web = null
                answer("")
                return true
            }
        }
        // a screen made again before its page had begun has nothing to go back to
        if (saved == null || view.restoreState(saved) == null) view.loadUrl(known.start)
        return view
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(AGREED, agreed)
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
        if (SiteSignIn.asked == name) SiteSignIn.asked = null
        Native.siteSignInDoneSafe(name, cookie)
        web?.stopLoading()
        site?.let { SiteSignIn.forget(it) }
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
        // what the page set between the answer and its end
        if (isFinishing) site?.let { SiteSignIn.forget(it) }
        super.onDestroy()
    }
}
