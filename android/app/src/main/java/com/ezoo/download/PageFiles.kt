package com.ezoo.download

import android.annotation.SuppressLint
import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.webkit.WebView
import android.webkit.WebViewClient
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray
import kotlin.coroutines.resume

/** A file a web page links to. */
data class PageFile(val url: String, val name: String, val kind: String)

/**
 * The files a shared web page links to: the page is opened unseen (with the
 * browser's cookies, so pages that need a sign-in work too), and its links
 * to files are listed, to download one straight away.
 */
object PageFiles {
    private val KINDS = setOf(
        "apk", "xapk", "apks", "apkm", "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst",
        "exe", "msi", "dmg", "pkg", "deb", "rpm", "appimage", "iso", "img", "bin", "xpi", "crx",
        "pdf", "epub", "mobi", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "csv", "srt",
        "mp4", "mkv", "avi", "mov", "webm", "m4v", "3gp", "mp3", "m4a", "aac", "flac", "wav", "ogg", "opus",
        "jpg", "jpeg", "png", "gif", "webp", "torrent", "json",
    )

    private const val COLLECT = """(function(){var out=[],seen={};
document.querySelectorAll('a[href]').forEach(function(a){var h=a.href;
if(!h||seen[h]||h.indexOf('http')!==0)return;seen[h]=1;
out.push([h,(a.getAttribute('download')||'')]);});return JSON.stringify(out);})()"""

    /** The file links on the page (none: not found, or not in time). */
    suspend fun find(ctx: Context, url: String): List<PageFile> = withContext(Dispatchers.Main) {
        withTimeoutOrNull(25_000) { collect(ctx, url) } ?: emptyList()
    }

    @SuppressLint("SetJavaScriptEnabled")
    private suspend fun collect(ctx: Context, url: String): List<PageFile> = suspendCancellableCoroutine { cont ->
        val main = Handler(Looper.getMainLooper())
        val web = WebView(ctx)
        var done = false
        fun finish(list: List<PageFile>) {
            if (done) return
            done = true
            main.removeCallbacksAndMessages(null)
            try {
                web.stopLoading()
                web.destroy()
            } catch (_: Exception) {
            }
            if (cont.isActive) cont.resume(list)
        }
        cont.invokeOnCancellation { main.post { finish(emptyList()) } }
        web.settings.javaScriptEnabled = true
        web.settings.domStorageEnabled = true
        web.settings.userAgentString = web.settings.userAgentString.replace("; wv)", ")").replace(Regex(""" Version/\d+(\.\d+)*"""), "")
        android.webkit.CookieManager.getInstance().setAcceptThirdPartyCookies(web, true)
        var last = -1
        var tries = 0
        // pages that fill in their lists after loading: asked again until it settles
        fun look() {
            if (done) return
            web.evaluateJavascript(COLLECT) { r ->
                val files = parse(r)
                tries++
                if ((files.size == last && files.isNotEmpty()) || tries >= 8) finish(files)
                else {
                    last = files.size
                    main.postDelayed({ look() }, 1200)
                }
            }
        }
        web.webViewClient = object : WebViewClient() {
            private var started = false
            override fun onPageFinished(view: WebView, u: String) {
                if (started) return
                started = true
                main.postDelayed({ look() }, 1500)
            }
        }
        web.loadUrl(url)
    }

    private fun parse(json: String?): List<PageFile> {
        val out = ArrayList<PageFile>()
        try {
            // evaluateJavascript gives the string quoted
            val a = JSONArray(JSONArray("[$json]").getString(0))
            for (i in 0 until a.length()) {
                val e = a.getJSONArray(i)
                val href = e.getString(0)
                val u = Uri.parse(href)
                val path = u.path ?: continue
                val last = Uri.decode(path.substringAfterLast('/'))
                val named = e.optString(1).ifBlank { last }
                val ext = named.substringAfterLast('.', "").lowercase()
                val release = path.contains("/releases/download/")
                if (ext !in KINDS && !release) continue
                if (out.any { it.url == href }) continue
                out += PageFile(href, named, ext)
            }
        } catch (_: Exception) {
        }
        return out.take(60)
    }
}
