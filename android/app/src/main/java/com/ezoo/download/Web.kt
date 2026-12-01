package com.ezoo.download

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Executors

/** A page visited (or kept): its address, title, when. */
data class Visit(val url: String, val title: String, val at: Long)

/**
 * What the browser keeps: the pages visited (not the private ones), the
 * pages kept (bookmarks), how each site is shown (phone / computer), the
 * text size; and "the floating icon when a link is shared".
 */
object Web {
    private lateinit var prefs: SharedPreferences
    private lateinit var historyFile: File
    private lateinit var bookmarksFile: File
    private val disk = Executors.newSingleThreadExecutor()

    val history = mutableStateListOf<Visit>()
    val bookmarks = mutableStateListOf<Visit>()

    /** Sites shown as on a computer by default. */
    var desktopDefault by mutableStateOf(false)
        private set

    /** The pages' text size (percent). */
    var textZoom by mutableIntStateOf(100)
        private set

    /** A shared link: a small window over the other app, and a floating icon. */
    var floating by mutableStateOf(true)
        private set

    private val sites = HashMap<String, Boolean>()

    fun init(ctx: Context) {
        prefs = ctx.getSharedPreferences("web", Context.MODE_PRIVATE)
        historyFile = File(ctx.filesDir, "history.json")
        bookmarksFile = File(ctx.filesDir, "bookmarks.json")
        desktopDefault = prefs.getBoolean("desktop", false)
        textZoom = prefs.getInt("zoom", 100)
        floating = prefs.getBoolean("floating", true)
        try {
            val o = JSONObject(prefs.getString("sites", "{}")!!)
            o.keys().forEach { sites[it] = o.getBoolean(it) }
        } catch (_: Exception) {
        }
        load(historyFile, history)
        load(bookmarksFile, bookmarks)
    }

    private fun load(f: File, into: MutableList<Visit>) {
        try {
            if (!f.isFile) return
            val a = JSONArray(f.readText())
            for (i in 0 until a.length()) {
                val o = a.getJSONObject(i)
                into += Visit(o.getString("u"), o.optString("t"), o.optLong("a"))
            }
        } catch (_: Exception) {
        }
    }

    private fun save(f: File, list: List<Visit>) {
        val copy = list.toList()
        disk.execute {
            try {
                val a = JSONArray()
                copy.forEach { a.put(JSONObject().put("u", it.url).put("t", it.title).put("a", it.at)) }
                val tmp = File(f.path + ".tmp")
                tmp.writeText(a.toString())
                tmp.renameTo(f)
            } catch (_: Exception) {
            }
        }
    }

    // ------------------------------------------------------------ history

    /** A page seen (the newest first; the same page again moves to the top). */
    fun visited(url: String, title: String) {
        if (!url.startsWith("http")) return
        val now = System.currentTimeMillis()
        val top = history.firstOrNull()
        if (top != null && top.url == url) {
            history[0] = Visit(url, title.ifBlank { top.title }, now)
        } else {
            history.removeAll { it.url == url && now - it.at < DAY }
            history.add(0, Visit(url, title, now))
            while (history.size > MAX_HISTORY) history.removeAt(history.size - 1)
        }
        save(historyFile, history)
    }

    /** The title came after the page was saved. */
    fun titled(url: String, title: String) {
        if (title.isBlank()) return
        val i = history.indexOfFirst { it.url == url }
        if (i >= 0 && history[i].title != title) {
            history[i] = history[i].copy(title = title)
            save(historyFile, history)
        }
    }

    fun forget(v: Visit) {
        history.remove(v)
        save(historyFile, history)
    }

    fun clearHistory() {
        history.clear()
        save(historyFile, history)
    }

    // ------------------------------------------------------------ bookmarks

    fun isKept(url: String): Boolean = bookmarks.any { it.url == url }

    /** Keep the page (or let it go). */
    fun keep(url: String, title: String) {
        if (!url.startsWith("http")) return
        if (!bookmarks.removeAll { it.url == url }) bookmarks.add(0, Visit(url, title.ifBlank { url }, System.currentTimeMillis()))
        save(bookmarksFile, bookmarks)
    }

    fun unkeep(v: Visit) {
        bookmarks.remove(v)
        save(bookmarksFile, bookmarks)
    }

    // ------------------------------------------------------------ phone / computer

    /** This site is shown as on a computer. */
    fun desktopFor(host: String?): Boolean {
        val h = Browser.siteOf(host) ?: return desktopDefault
        return sites[h] ?: desktopDefault
    }

    fun setDesktop(host: String?, desktop: Boolean) {
        val h = Browser.siteOf(host) ?: return
        if (desktop == desktopDefault) sites.remove(h) else sites[h] = desktop
        prefs.edit().putString("sites", JSONObject(sites as Map<*, *>).toString()).apply()
    }

    fun pickDesktopDefault(v: Boolean) {
        desktopDefault = v
        prefs.edit().putBoolean("desktop", v).apply()
    }

    fun pickTextZoom(v: Int) {
        textZoom = v.coerceIn(50, 200)
        prefs.edit().putInt("zoom", textZoom).apply()
    }

    fun pickFloating(v: Boolean) {
        floating = v
        prefs.edit().putBoolean("floating", v).apply()
    }

    private const val DAY = 24 * 3600 * 1000L
    private const val MAX_HISTORY = 3000
}
