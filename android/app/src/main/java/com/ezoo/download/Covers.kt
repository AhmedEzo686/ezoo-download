package com.ezoo.download

import android.content.Context
import com.chaquo.python.Python
import com.ezoo.download.engine.Download

/**
 * MP3s of a video get the video's picture as their cover once they are
 * done (players and car radios show it).
 */
object Covers {
    private fun prefs(ctx: Context) = ctx.getSharedPreferences("covers", Context.MODE_PRIVATE)

    fun remember(ctx: Context, id: Long, picture: String) {
        if (id != 0L) prefs(ctx).edit().putString(id.toString(), picture).apply()
    }

    /** A download finished: its cover, when it has one waiting (off the main thread). */
    fun done(ctx: Context, d: Download) {
        val p = prefs(ctx)
        val url = p.getString(d.id.toString(), null) ?: return
        p.edit().remove(d.id.toString()).apply()
        if (!d.path.endsWith(".mp3", ignoreCase = true)) return
        Thread {
            try {
                Python.getInstance().getModule("ezoo_video").callAttr("embed_cover", d.path, url)
            } catch (_: Throwable) {
                // no cover: the MP3 is fine as it is
            }
        }.start()
    }
}
