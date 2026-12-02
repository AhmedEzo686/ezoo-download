package com.ezoo.download

import android.content.Context
import com.chaquo.python.PyException
import com.chaquo.python.Python
import com.ezoo.download.engine.Engine
import org.json.JSONObject
import java.io.File

/** One quality of a video page. */
data class Quality(val key: String, val label: String, val sub: String, val ext: String, val size: Long, val audio: Boolean)

/** A subtitle of a video: its language, a file of it, made by the site (auto) or by people. */
data class Subtitle(val lang: String, val name: String, val url: String, val ext: String, val auto: Boolean)

data class VideoPage(
    val page: String,
    val title: String,
    val site: String,
    val qualities: List<Quality>,
    /** A photo post (pictures with music): its pictures and music. */
    val photos: List<String> = emptyList(),
    val music: String? = null,
    /** How long it plays (seconds; 0 = not known). */
    val duration: Long = 0,
    /** Its subtitles (none: an empty list). */
    val subs: List<Subtitle> = emptyList(),
    /** Its picture (a JPEG or PNG; for an MP3's cover). */
    val thumb: String? = null,
)

/** Video pages: yt-dlp (Python, inside the app) finds the video, the engine its qualities. */
object Video {
    /** Sites that are always video pages (no need to ask the server first). */
    private val SITES = listOf(
        "youtube.com", "youtu.be", "youtube-nocookie.com", "facebook.com", "fb.watch", "instagram.com",
        "tiktok.com", "twitter.com", "x.com", "vimeo.com", "dailymotion.com", "dai.ly", "twitch.tv",
        "reddit.com", "soundcloud.com", "pinterest.com", "pin.it", "threads.net", "snapchat.com",
        "linkedin.com", "bilibili.com", "rumble.com", "ok.ru", "vk.com", "streamable.com",
    )

    fun isVideoSite(url: String): Boolean {
        val host = try {
            java.net.URI(url.trim()).host?.lowercase() ?: return false
        } catch (_: Exception) {
            return false
        }
        return SITES.any { host == it || host.endsWith(".$it") }
    }

    /**
     * The address is of one video or post (not a site's home page, a
     * profile, a search…): where a page's "download" button makes sense.
     */
    fun looksLikeVideo(url: String): Boolean {
        val u = try {
            java.net.URI(url.trim())
        } catch (_: Exception) {
            return false
        }
        val host = u.host?.lowercase() ?: return false
        val path = (u.path ?: "").lowercase()
        val query = u.rawQuery ?: ""
        fun on(site: String) = host == site || host.endsWith(".$site")
        return when {
            on("youtube.com") -> path.startsWith("/watch") && query.contains("v=") || path.startsWith("/shorts/") || path.startsWith("/live/")
            on("youtu.be") -> path.length > 1
            on("tiktok.com") -> path.contains("/video/") || path.contains("/photo/") || host.startsWith("vm.") || host.startsWith("vt.")
            on("facebook.com") || on("fb.watch") -> path.contains("/videos/") || path.contains("/reel") || path.startsWith("/watch") && query.contains("v=") || on("fb.watch") || path.contains("/share/")
            on("instagram.com") -> path.startsWith("/reel") || path.startsWith("/p/") || path.startsWith("/tv/")
            on("x.com") || on("twitter.com") -> path.contains("/status/")
            else -> path.trim('/').isNotEmpty()
        }
    }

    /** The qualities of a page. Slow (seconds): never on the main thread. */
    fun look(ctx: Context, page: String): Result<VideoPage> = try {
        val cache = File(ctx.cacheDir, "yt-dlp").apply { mkdirs() }
        photoPost(page, cache)?.let { return Result.success(it) }
        val json = Python.getInstance().getModule("ezoo_video").callAttr("info", page, cache.absolutePath).toString()
        val o = JSONObject(Engine.videoOptions(page, json))
        if (o.has("error")) {
            Result.failure(Exception(o.getString("error")))
        } else {
            val a = o.getJSONArray("options")
            val list = List(a.length()) { i ->
                val q = a.getJSONObject(i)
                Quality(
                    q.getString("key"), q.optString("label"), q.optString("sub"), q.optString("ext"),
                    q.optLong("size"), q.optBoolean("audio"),
                )
            }
            val full = try { JSONObject(json) } catch (_: Exception) { null }
            Result.success(
                VideoPage(
                    page, o.optString("title"), o.optString("site"), list, duration = o.optLong("duration"),
                    subs = subtitlesOf(full), thumb = coverOf(full),
                )
            )
        }
    } catch (e: PyException) {
        // yt-dlp's own words, without its "ERROR: [youtube] id:" start
        val msg = (e.message ?: "").substringAfterLast("ERROR: ").substringAfter("]: ").substringAfter(": ").trim()
        Result.failure(Exception(msg.ifEmpty { "the video was not found on this page" }))
    } catch (e: Exception) {
        Result.failure(e)
    }

    /**
     * The subtitles yt-dlp found: the ones people made, and of the site's
     * own (automatic) ones only the video's language, Arabic and English
     * (there are dozens of machine translations).
     */
    private fun subtitlesOf(full: JSONObject?): List<Subtitle> {
        if (full == null) return emptyList()
        val out = ArrayList<Subtitle>()
        val lang = full.optString("language").substringBefore('-')
        fun take(o: JSONObject?, auto: Boolean) {
            o ?: return
            for (code in o.keys()) {
                if (code == "live_chat" || code.startsWith("rechat")) continue
                if (auto && !(code.endsWith("-orig") || code == lang || code == "ar" || code == "en")) continue
                val forms = o.optJSONArray(code) ?: continue
                var pick: JSONObject? = null
                for (ext in listOf("srt", "vtt")) {
                    for (i in 0 until forms.length()) {
                        val f = forms.optJSONObject(i) ?: continue
                        if (f.optString("ext") == ext && f.optString("url").startsWith("http")) { pick = f; break }
                    }
                    if (pick != null) break
                }
                val f = pick ?: continue
                val clean = code.removeSuffix("-orig")
                if (out.any { it.lang == clean && it.auto == auto }) continue
                out += Subtitle(clean, f.optString("name").ifBlank { clean }, f.getString("url"), f.getString("ext"), auto)
            }
        }
        take(full.optJSONObject("subtitles"), false)
        take(full.optJSONObject("automatic_captions"), true)
        // people's first, then the site's; Arabic and English up front
        return out.sortedWith(compareBy({ it.auto }, { when (it.lang.substringBefore('-')) { "ar" -> 0; "en" -> 1; else -> 2 } })).take(12)
    }

    /** A picture of the video that an MP3 can carry (JPEG / PNG, not WebP). */
    private fun coverOf(full: JSONObject?): String? {
        full ?: return null
        val list = full.optJSONArray("thumbnails")
        if (list != null) {
            for (i in list.length() - 1 downTo 0) {
                val u = list.optJSONObject(i)?.optString("url") ?: continue
                val path = u.substringBefore('?').lowercase()
                if (u.startsWith("http") && (path.endsWith(".jpg") || path.endsWith(".jpeg") || path.endsWith(".png"))) return u
            }
        }
        val t = full.optString("thumbnail")
        val path = t.substringBefore('?').lowercase()
        return if (t.startsWith("http") && !path.endsWith(".webp")) t else null
    }

    /** A TikTok photo post (yt-dlp has no reader for them), else null. */
    private fun photoPost(page: String, cache: File): VideoPage? {
        val host = try { java.net.URI(page.trim()).host?.lowercase() ?: "" } catch (_: Exception) { "" }
        if (!(host == "tiktok.com" || host.endsWith(".tiktok.com"))) return null
        val json = try {
            Python.getInstance().getModule("ezoo_video").callAttr("photos", page, cache.absolutePath).toString()
        } catch (_: Exception) {
            return null
        }
        if (json.isBlank()) return null
        val o = JSONObject(json)
        val a = o.getJSONArray("images")
        val pics = List(a.length()) { a.getString(it) }
        val music = o.optString("music").ifBlank { null }
        val qualities = buildList {
            add(Quality("photos", L.t("photos_all", pics.size), "", "jpg", 0, false))
            if (music != null) add(Quality("music", L.t("music_only"), "", "mp3", 0, true))
        }
        return VideoPage(o.optString("page", page), o.optString("title"), "TikTok", qualities, pics, music)
    }

    /** A playlist link of YouTube (a list, or a video in a list). */
    fun isPlaylistUrl(url: String): Boolean {
        val u = try { java.net.URI(url.trim()) } catch (_: Exception) { return false }
        val host = u.host?.lowercase() ?: return false
        if (!(host == "youtu.be" || host == "youtube.com" || host.endsWith(".youtube.com"))) return false
        return u.path == "/playlist" || Regex("""(^|&)list=[\w-]+""").containsMatchIn(u.rawQuery ?: "")
    }

    /** The same link without its list (the one video). */
    fun withoutList(url: String): String? {
        val u = try { java.net.URI(url.trim()) } catch (_: Exception) { return null }
        val q = (u.rawQuery ?: "").split('&').filter { it.isNotEmpty() && !it.startsWith("list=") && !it.startsWith("index=") }
        val hasVideo = q.any { it.startsWith("v=") } || (u.host ?: "").endsWith("youtu.be")
        if (!hasVideo || u.path == "/playlist") return null
        return java.net.URI(u.scheme, u.rawAuthority, u.rawPath, null, null).toString() + if (q.isEmpty()) "" else "?" + q.joinToString("&")
    }

    /** The videos of a playlist (titles and lengths only: fast). */
    fun playlist(ctx: Context, url: String): Result<PlaylistInfo> = try {
        val cache = File(ctx.cacheDir, "yt-dlp").apply { mkdirs() }
        val json = Python.getInstance().getModule("ezoo_video").callAttr("playlist", url, cache.absolutePath).toString()
        if (json.isBlank()) {
            Result.failure(Exception("not a playlist"))
        } else {
            val o = JSONObject(json)
            val a = o.getJSONArray("entries")
            val list = List(a.length()) { i ->
                val e = a.getJSONObject(i)
                PlEntry(i + 1, e.getString("url"), e.optString("title"), e.optLong("duration"))
            }
            Result.success(PlaylistInfo(o.optString("title"), list, withoutList(url)))
        }
    } catch (e: PyException) {
        val msg = (e.message ?: "").substringAfterLast("ERROR: ").substringAfter("]: ").trim()
        Result.failure(Exception(msg.ifEmpty { "the playlist could not be read" }))
    } catch (e: Exception) {
        Result.failure(e)
    }

    /**
     * The newer yt-dlp the app fetched (sites change often and yt-dlp
     * follows them) is used first; once a day, a newer one is looked for.
     */
    fun freshTool(ctx: Context) {
        val dir = File(ctx.filesDir, "yt-dlp")
        try {
            Python.getInstance().getModule("ezoo_video").callAttr("use_fresh", dir.absolutePath)
        } catch (_: Throwable) {
            return
        }
        val prefs = ctx.getSharedPreferences("yt_dlp", Context.MODE_PRIVATE)
        if (System.currentTimeMillis() - prefs.getLong("checked", 0) < 20 * 3600 * 1000L) return
        Thread {
            try {
                Python.getInstance().getModule("ezoo_video").callAttr("update_ytdlp", dir.absolutePath)
                prefs.edit().putLong("checked", System.currentTimeMillis()).apply()
            } catch (_: Throwable) {
                // no network now: tried again on the next start
            }
        }.start()
    }

    fun ytdlpVersion(): String = try {
        Python.getInstance().getModule("ezoo_video").callAttr("version").toString()
    } catch (_: Exception) {
        "?"
    }
}
