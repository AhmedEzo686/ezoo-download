package com.ezoo.download

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.Settings
import android.widget.Toast
import com.ezoo.download.engine.Engine
import org.json.JSONObject
import java.io.File

/** Picking a folder of the phone for the files (the settings, or one download). */
object Folders {
    /** Set by MainActivity: opens the system's folder picker. */
    var launch: ((Uri?) -> Unit) -> Unit = {}

    /** The user picks a folder; [done] gets its path once the app may write there. */
    fun pick(ctx: Context, done: (String) -> Unit) {
        launch { uri ->
            if (uri == null) return@launch
            val path = pathOf(uri)
            if (path == null) {
                Toast.makeText(ctx, "الفولدر ده مينفعش، اختار فولدر من ذاكرة الموبايل أو الكارت", Toast.LENGTH_LONG).show()
                return@launch
            }
            if (writable(path)) {
                done(path)
                return@launch
            }
            if (Build.VERSION.SDK_INT >= 30 && !Environment.isExternalStorageManager()) {
                Toast.makeText(ctx, "اسمح لـ Ezoo Download بالوصول لكل الملفات، وبعدين اختار الفولدر تاني", Toast.LENGTH_LONG).show()
                try {
                    ctx.startActivity(
                        Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${ctx.packageName}"))
                            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    )
                } catch (_: Exception) {
                    ctx.startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                }
            } else {
                Toast.makeText(ctx, "البرنامج مش قادر يكتب في الفولدر ده", Toast.LENGTH_LONG).show()
            }
        }
    }

    /** A folder of the picker as a path: "primary:Movies/X" -> /storage/emulated/0/Movies/X. */
    @Suppress("DEPRECATION")
    fun pathOf(tree: Uri): String? {
        val id = try {
            DocumentsContract.getTreeDocumentId(tree)
        } catch (_: Exception) {
            return null
        }
        if (id.startsWith("raw:")) return id.removePrefix("raw:")
        val volume = id.substringBefore(':')
        val rest = id.substringAfter(':', "")
        val root = when {
            volume.equals("primary", ignoreCase = true) -> Environment.getExternalStorageDirectory().path
            volume.equals("downloads", ignoreCase = true) ->
                return Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS).path
            volume.isNotEmpty() && volume.all { it.isLetterOrDigit() || it == '-' } -> "/storage/$volume"
            else -> return null
        }
        return if (rest.isEmpty()) root else "$root/$rest"
    }

    private fun writable(path: String): Boolean = try {
        val dir = File(path)
        dir.mkdirs()
        val test = File(dir, ".ezoo-${System.nanoTime()}")
        val ok = test.createNewFile()
        test.delete()
        ok
    } catch (_: Exception) {
        false
    }

    /** A path as the user reads it: "الذاكرة / Download / Ezoo". */
    @Suppress("DEPRECATION")
    fun show(path: String): String {
        val main = Environment.getExternalStorageDirectory().path
        val p = when {
            path.startsWith(main) -> "الذاكرة" + path.removePrefix(main)
            path.startsWith("/storage/") -> "الكارت" + path.removePrefix("/storage/").let { "/" + it.substringAfter('/', "") }
            else -> path
        }
        return p.trimEnd('/').split('/').filter { it.isNotEmpty() }.joinToString(" / ")
    }

    fun settings(): JSONObject = try {
        JSONObject(Engine.settings())
    } catch (_: Exception) {
        JSONObject()
    }
}
