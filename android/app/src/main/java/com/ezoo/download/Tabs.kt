package com.ezoo.download

import android.app.Activity
import android.view.View
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewFeature

/**
 * The browser's open pages: ordinary and private ones, one shown at a time.
 * Closing the last private page wipes what the private pages kept.
 */
class Tabs(private val activity: Activity, private val onDownload: (Adding) -> Unit) {
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    val all = mutableStateListOf<Browser>()

    var current by mutableStateOf(make(false))
        private set

    /** The browser page shows on the screen. */
    private var shown = false

    init {
        all += current
        // private pages of a run that was cut short: nothing of them stays
        wipePrivate()
    }

    private fun make(incognito: Boolean): Browser = Browser(activity, incognito, onDownload).also { b ->
        b.onNewTab = { link -> open(link, b.incognito) }
        b.onPopup = { add(b.incognito) }
        b.onClosed = { main.post { close(b) } }
    }

    val ordinary: List<Browser> get() = all.filter { !it.incognito }
    val privates: List<Browser> get() = all.filter { it.incognito }

    /** A new page (empty: the start page), shown at once. */
    fun add(incognito: Boolean): Browser {
        val b = make(incognito)
        all += b
        select(b)
        return b
    }

    /** A link in a new page. */
    fun open(link: String, incognito: Boolean) {
        add(incognito).open(link)
    }

    fun select(b: Browser) {
        if (b === current) return
        current.findClear()
        current.pause()
        current = b
        if (shown) b.resume()
    }

    fun close(b: Browser) {
        val i = all.indexOf(b)
        if (i < 0) return
        all.removeAt(i)
        if (b === current) {
            // the page next to it, of the same kind if there is one
            val same = all.filter { it.incognito == b.incognito }
            current = same.getOrNull((same.size - 1).coerceAtMost(i)) ?: all.lastOrNull() ?: make(false).also { all += it }
            if (shown) current.resume()
        }
        b.destroy()
        if (all.none { it.incognito } && b.incognito) wipePrivate()
    }

    /** Close all the ordinary pages, or all the private ones. */
    fun closeAll(incognito: Boolean) {
        all.filter { it.incognito == incognito }.forEach { close(it) }
        // always one ordinary page ready
        if (!incognito && all.none { !it.incognito }) {
            val b = make(false)
            all.add(0, b)
            select(b)
        }
    }

    /** What the private pages kept: gone. */
    private fun wipePrivate() {
        if (!privateApart) return
        try {
            val store = ProfileStore.getInstance()
            if (PRIVATE in store.allProfileNames) {
                store.getProfile(PRIVATE)?.let { p ->
                    p.cookieManager.removeAllCookies(null)
                    p.webStorage.deleteAllData()
                }
                store.deleteProfile(PRIVATE)
            }
        } catch (_: Exception) {
            // still in use for a moment: its cookies and data are gone anyway
        }
    }

    val fullscreen: View? get() = current.fullscreen

    fun exitFullscreen() = current.exitFullscreen()

    fun pause() {
        shown = false
        current.pause()
    }

    fun resume() {
        shown = true
        current.resume()
    }

    fun applyTextZoom() = all.forEach { it.applyTextZoom() }

    fun destroy() {
        Shield.flush()
        all.forEach { it.destroy() }
        all.clear()
        wipePrivate()
    }

    companion object {
        const val PRIVATE = "ezoo-private"

        /** The phone's page view can keep private pages apart (their own cookies). */
        val privateApart: Boolean by lazy {
            try {
                WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)
            } catch (_: Throwable) {
                false
            }
        }
    }
}
