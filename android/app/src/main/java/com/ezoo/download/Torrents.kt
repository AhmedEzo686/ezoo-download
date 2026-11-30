package com.ezoo.download

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import java.io.File

/** Torrent files (.torrent) picked on the phone or opened with the app. */
object Torrents {
    /** Set by MainActivity: opens the system's file picker. */
    var launch: ((Uri?) -> Unit) -> Unit = {}

    /** The user picks a .torrent file; [done] gets the app's copy of it. */
    fun pick(ctx: Context, done: (String) -> Unit) {
        launch { uri ->
            if (uri == null) return@launch
            val path = copy(ctx, uri)
            if (path == null) {
                android.widget.Toast.makeText(ctx, L.t("bad_torrent"), android.widget.Toast.LENGTH_LONG).show()
            } else {
                done(path)
            }
        }
    }

    /** A torrent file the app may read: its own copy (the engine keeps one
     *  more of it), or null when it is not a torrent file. */
    fun copy(ctx: Context, uri: Uri): String? = read(ctx, uri)

    private fun read(ctx: Context, uri: Uri): String? {
        try {
        var name = "download.torrent"
        ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0)?.let { name = it }
        }
        val bytes = ctx.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return null
        // a torrent file is a bencoded dictionary with "info" in it
        if (bytes.size < 20 || bytes.size > 20 * 1024 * 1024 || bytes[0] != 'd'.code.toByte() ||
            !String(bytes, 0, minOf(bytes.size, 1 shl 20), Charsets.ISO_8859_1).contains("4:info")
        ) return null
        val safe = name.replace(Regex("""[\\/:*?"<>|\u0000-\u001f]"""), "_").let { if (it.endsWith(".torrent", true)) it else "$it.torrent" }
        val dir = File(ctx.cacheDir, "torrents").apply { mkdirs() }
        val f = File(dir, safe)
        f.writeBytes(bytes)
        return f.path
        } catch (_: Exception) {
            return null
        }
    }

    /** A path to a torrent file of the app (not a link). */
    fun isFile(s: String): Boolean = s.endsWith(".torrent", ignoreCase = true) && !s.contains("://") && File(s).isFile
}
