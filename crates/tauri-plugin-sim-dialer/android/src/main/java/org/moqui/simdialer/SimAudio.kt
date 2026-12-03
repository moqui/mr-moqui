// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.os.Build
import android.os.OutcomeReceiver
import android.telecom.CallAudioState
import android.telecom.CallEndpoint
import android.telecom.CallEndpointException
import android.util.Log
import androidx.annotation.RequiresApi
import java.util.concurrent.Executors

/**
 * A carrier call's audio through Telecom ([SimInCallService]): the routes there are (earpiece, speaker, wired headset,
 * Bluetooth), the one in use, and mute. Android 14+ uses `CallEndpoint` (`onAvailableCallEndpointsChanged`,
 * `requestCallEndpointChange`); below, `CallAudioState` and `setAudioRoute`, deprecated at 34, as the app's own
 * `CallAudio.kt` splits. Read and changed on the main thread.
 */
object SimAudio {
    private const val TAG = "moqui-phone"
    const val EARPIECE = "earpiece"
    const val SPEAKER = "speaker"
    const val WIRED = "wired"
    const val BLUETOOTH = "bluetooth"

    /** The routes in the order the screen lists them. */
    val ROUTES = listOf(EARPIECE, SPEAKER, WIRED, BLUETOOTH)

    private val executor = Executors.newSingleThreadExecutor()
    private val endpoints = HashMap<String, Any>()

    var routes: List<String> = emptyList()
        private set
    var route: String? = null
        private set
    var muted = false
        private set

    private fun typeOf(type: Int): String? = when (type) {
        CallEndpoint.TYPE_EARPIECE -> EARPIECE
        CallEndpoint.TYPE_SPEAKER -> SPEAKER
        CallEndpoint.TYPE_BLUETOOTH -> BLUETOOTH
        CallEndpoint.TYPE_WIRED_HEADSET -> WIRED
        else -> null
    }

    @Suppress("DEPRECATION")
    private fun routesOf(mask: Int): List<String> = buildList {
        if (mask and CallAudioState.ROUTE_EARPIECE != 0) add(EARPIECE)
        if (mask and CallAudioState.ROUTE_SPEAKER != 0) add(SPEAKER)
        if (mask and CallAudioState.ROUTE_WIRED_HEADSET != 0) add(WIRED)
        if (mask and CallAudioState.ROUTE_BLUETOOTH != 0) add(BLUETOOTH)
    }

    @Suppress("DEPRECATION")
    private fun maskOf(route: String): Int = when (route) {
        SPEAKER -> CallAudioState.ROUTE_SPEAKER
        WIRED -> CallAudioState.ROUTE_WIRED_HEADSET
        BLUETOOTH -> CallAudioState.ROUTE_BLUETOOTH
        else -> CallAudioState.ROUTE_EARPIECE
    }

    /** Android 14+: the endpoints there are. */
    @RequiresApi(34)
    fun endpointsChanged(list: List<CallEndpoint>) {
        endpoints.clear()
        for (endpoint in list) typeOf(endpoint.endpointType)?.let { endpoints[it] = endpoint }
        routes = ROUTES.filter { it in endpoints }
        SimCallStore.audioChanged()
    }

    /** Android 14+: the endpoint in use. */
    @RequiresApi(34)
    fun endpointChanged(endpoint: CallEndpoint) {
        route = typeOf(endpoint.endpointType)
        SimCallStore.audioChanged()
    }

    /** Android 14+: Telecom's mute. */
    fun muteChanged(isMuted: Boolean) {
        muted = isMuted
        SimCallStore.audioChanged()
    }

    /** Before Android 14: Telecom's audio state. */
    @Suppress("DEPRECATION")
    fun audioStateChanged(state: CallAudioState?) {
        if (state == null) return
        routes = routesOf(state.supportedRouteMask)
        route = routesOf(state.route).firstOrNull()
        muted = state.isMuted
        SimCallStore.audioChanged()
    }

    /** The user chose [wanted] on the call screen. */
    fun request(service: SimInCallService, wanted: String) {
        if (Build.VERSION.SDK_INT >= 34) {
            requestEndpoint(service, wanted)
        } else {
            @Suppress("DEPRECATION")
            service.setAudioRoute(maskOf(wanted))
        }
    }

    @RequiresApi(34)
    private fun requestEndpoint(service: SimInCallService, wanted: String) {
        val endpoint = endpoints[wanted] as? CallEndpoint ?: return
        service.requestCallEndpointChange(endpoint, executor, object : OutcomeReceiver<Void, CallEndpointException> {
            override fun onResult(result: Void?) {}

            override fun onError(error: CallEndpointException) {
                Log.w(TAG, "The call's audio did not move to $wanted: ${error.message}")
            }
        })
    }

    /** The route after [route] in the screen's list (the speaker button's next), among those there are. */
    fun next(): String? {
        if (routes.isEmpty()) return null
        val at = routes.indexOf(route)
        return routes[(at + 1) % routes.size]
    }

    /** Mute on or off (`InCallService.setMuted`). */
    fun setMuted(service: SimInCallService, on: Boolean) {
        service.setMuted(on)
        muted = on
        SimCallStore.audioChanged()
    }

    /** No call left: the state goes. */
    fun reset() {
        endpoints.clear()
        routes = emptyList()
        route = null
        muted = false
    }
}
