package com.ezoo.download

import android.content.Context
import android.content.SharedPreferences
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.ezoo.download.engine.Download
import com.ezoo.download.engine.Engine

/**
 * "Download over Wi-Fi only": on mobile data the downloads stop and wait;
 * on Wi-Fi again, the ones it stopped go on by themselves.
 */
object WifiOnly {
    private lateinit var app: Context
    private lateinit var prefs: SharedPreferences
    private val main = Handler(Looper.getMainLooper())

    var on by mutableStateOf(false)
        private set

    /** The phone is on Wi-Fi (or a cable) now. */
    var onWifi by mutableStateOf(true)
        private set

    /** Downloads this stopped (they go on on Wi-Fi). */
    val waiting = mutableStateListOf<Long>()

    /** Downloads wait now: the option is on and the phone is not on Wi-Fi. */
    val blocked: Boolean get() = on && !onWifi

    fun init(ctx: Context) {
        app = ctx.applicationContext
        prefs = app.getSharedPreferences("wifi_only", Context.MODE_PRIVATE)
        on = prefs.getBoolean("on", false)
        waiting.clear()
        prefs.getString("waiting", "")!!.split(',').mapNotNullTo(waiting) { it.toLongOrNull() }
        val cm = app.getSystemService(ConnectivityManager::class.java) ?: return
        onWifi = wifiNow(cm)
        try {
            cm.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
                override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) = changed(cm)
                override fun onLost(network: Network) = changed(cm)
                override fun onAvailable(network: Network) = changed(cm)
            })
        } catch (_: Exception) {
        }
    }

    private fun changed(cm: ConnectivityManager) {
        main.postDelayed({
            val now = wifiNow(cm)
            if (now != onWifi) {
                onWifi = now
                check()
            }
        }, 300)
    }

    private fun wifiNow(cm: ConnectivityManager): Boolean {
        val caps = try {
            cm.getNetworkCapabilities(cm.activeNetwork)
        } catch (_: Exception) {
            null
        } ?: return false
        return caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
    }

    fun set(value: Boolean) {
        on = value
        prefs.edit().putBoolean("on", value).apply()
        check()
    }

    /** Stops what runs on mobile data; goes on with what waited, on Wi-Fi. */
    fun check(all: List<Download>? = null) {
        if (!::prefs.isInitialized) return
        if (blocked) {
            val list = all ?: Download.parseList(Engine.list())
            var changed = false
            for (d in list) {
                if (d.running || d.queued) {
                    Engine.pause(d.id)
                    if (d.id !in waiting) {
                        waiting.add(d.id)
                        changed = true
                    }
                }
            }
            if (changed) save()
        } else if (waiting.isNotEmpty()) {
            val ids = waiting.toList()
            waiting.clear()
            save()
            val list = Download.parseList(Engine.list()).associateBy { it.id }
            ids.forEach { id -> if (list[id]?.paused == true) Engine.start(id) }
            DownloadService.start(app)
        }
    }

    /** The user asked for it on mobile data: it goes on on Wi-Fi. */
    fun hold(id: Long) {
        if (id !in waiting) {
            waiting.add(id)
            save()
        }
    }

    /** This download waits for Wi-Fi. */
    fun waits(d: Download): Boolean = blocked && d.id in waiting && !d.completed

    private fun save() = prefs.edit().putString("waiting", waiting.joinToString(",")).apply()
}
