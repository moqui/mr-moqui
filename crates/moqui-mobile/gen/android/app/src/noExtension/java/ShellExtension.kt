package org.moqui.mobile

/** Default builds add no native features to the bundled shell (README "A native extension", MOQUI_ANDROID_EXTENSION). */
internal class ShellExtension(activity: MainActivity) {
    fun attach(view: android.webkit.WebView) = Unit
}
