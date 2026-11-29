package com.ezoo.download

import android.content.Context
import android.content.Intent
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import java.io.File

object Files {
    /** An intent that opens the file in the app the user picks (null: no file). */
    fun openIntent(ctx: Context, path: String): Intent? {
        val f = File(path)
        if (!f.isFile) return null
        val uri = try {
            FileProvider.getUriForFile(ctx, "${ctx.packageName}.files", f)
        } catch (_: IllegalArgumentException) {
            return null
        }
        val ext = f.extension.lowercase()
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "*/*"
        return Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, mime)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
    }

    private val LINK = Regex("""(?i)\b(?:https?|ftp)://[^\s<>"']+|\bmagnet:\?[^\s<>"']+""")

    /** The first link in a shared text ("Look at this: https://..."). */
    fun findLink(text: String?): String? =
        text?.let { LINK.find(it)?.value?.trimEnd('.', ',', ')', ']', '»', '"') }

    fun isLink(text: String): Boolean = LINK.matchEntire(text.trim()) != null
}

/** Sharing a finished file, and opening its folder. */
object FileActions {
    /** The phone's share menu with the file (WhatsApp, Facebook, Bluetooth...). */
    fun share(ctx: android.content.Context, path: String): Boolean {
        val f = File(path)
        if (!f.isFile) return false
        val uri = try {
            FileProvider.getUriForFile(ctx, "${ctx.packageName}.files", f)
        } catch (_: IllegalArgumentException) {
            return false
        }
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(f.extension.lowercase()) ?: "application/octet-stream"
        val send = Intent(Intent.ACTION_SEND)
            .setType(mime)
            .putExtra(Intent.EXTRA_STREAM, uri)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        send.clipData = android.content.ClipData.newRawUri(f.name, uri)
        ctx.startActivity(Intent.createChooser(send, L.t("share_with")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        return true
    }

    /**
     * The folder of the file in the phone's files app. Android has no one
     * way for it: the system's files app on the folder, else a file manager
     * that opens folders.
     */
    @Suppress("DEPRECATION")
    fun openFolder(ctx: android.content.Context, path: String): Boolean {
        val dir = File(path).parentFile ?: return false
        val main = android.os.Environment.getExternalStorageDirectory().path
        val docId = when {
            dir.path == main -> "primary:"
            dir.path.startsWith("$main/") -> "primary:" + dir.path.removePrefix("$main/")
            dir.path.startsWith("/storage/") -> dir.path.removePrefix("/storage/").let { it.substringBefore('/') + ":" + it.substringAfter('/', "") }
            else -> null
        }
        if (docId != null) {
            val uri = android.provider.DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", docId)
            val tries = listOf(
                Intent(Intent.ACTION_VIEW).setDataAndType(uri, android.provider.DocumentsContract.Document.MIME_TYPE_DIR),
                Intent(Intent.ACTION_VIEW).setDataAndType(uri, "resource/folder"),
            )
            for (i in tries) {
                i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
                try {
                    ctx.startActivity(i)
                    return true
                } catch (_: Exception) {
                }
            }
        }
        return false
    }
}
