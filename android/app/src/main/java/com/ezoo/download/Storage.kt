package com.ezoo.download

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import com.ezoo.download.engine.Download
import com.ezoo.download.engine.Engine

/**
 * Saving into the phone's folders: Android 11 and newer refuse files and
 * folders an earlier install made (the "Permission denied (os error 13)"
 * failures) unless the app may reach all files. Asked at the start (not
 * again for a few days when put off), and whenever a download fails so.
 */
object Storage {
    /** The window asking for it shows. */
    var asking by mutableStateOf(false)

    fun granted(ctx: Context): Boolean = when {
        Build.VERSION.SDK_INT >= 30 -> Environment.isExternalStorageManager()
        else -> ContextCompat.checkSelfPermission(ctx, Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED
    }

    /** A download failed for want of it. */
    fun deniedError(d: Download): Boolean =
        d.failed && (d.error ?: "").let { it.contains("os error 13") || it.contains("Permission denied", true) || it.contains("EACCES") }

    /** At the start: ask, unless it was put off in the last 3 days. */
    fun check(ctx: Context) {
        if (Build.VERSION.SDK_INT < 30 || granted(ctx)) return
        val p = ctx.getSharedPreferences("storage", Context.MODE_PRIVATE)
        if (System.currentTimeMillis() - p.getLong("later", 0) < 3 * 24 * 3600 * 1000L) return
        asking = true
    }

    fun later(ctx: Context) {
        ctx.getSharedPreferences("storage", Context.MODE_PRIVATE).edit().putLong("later", System.currentTimeMillis()).apply()
        asking = false
    }

    /** Android's page for it. */
    fun open(ctx: Context) {
        asking = false
        if (Build.VERSION.SDK_INT < 30) return
        try {
            ctx.startActivity(
                Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${ctx.packageName}"))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            )
        } catch (_: Exception) {
            try {
                ctx.startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            } catch (_: Exception) {
            }
        }
    }

    /** Back with it: the downloads that failed for want of it start again. */
    fun retryDenied(ctx: Context) {
        if (!granted(ctx)) return
        try {
            Download.parseList(Engine.list()).filter { deniedError(it) }.forEach { Engine.restart(it.id) }
        } catch (_: Throwable) {
        }
    }
}

@Composable
fun StorageDialog(ctx: Context) {
    if (!Storage.asking) return
    AlertDialog(
        onDismissRequest = { Storage.later(ctx) },
        containerColor = Ui.Card,
        title = { Text("📁 " + L.t("storage_title"), color = Ui.Ink, fontWeight = FontWeight.ExtraBold) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(L.t("storage_text"), color = Ui.Label, fontSize = 14.sp)
                Text(L.t("storage_how"), color = Ui.Muted, fontSize = 13.sp)
            }
        },
        confirmButton = { TextButton(onClick = { Storage.open(ctx) }) { Text(L.t("storage_allow"), color = Ui.Violet, fontWeight = FontWeight.Bold) } },
        dismissButton = { TextButton(onClick = { Storage.later(ctx) }) { Text(L.t("later"), color = Ui.Muted) } },
    )
}
