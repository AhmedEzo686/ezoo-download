package com.ezoo.download

import android.content.Intent
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import com.ezoo.download.engine.Download
import com.ezoo.download.engine.Engine

/**
 * A link shared from another app: a small window over that app (qualities,
 * download), and the floating icon while it downloads. The app itself
 * opens only when asked (or for a playlist, which needs the full screen).
 */
class QuickActivity : ComponentActivity() {
    private var folderDone: ((android.net.Uri?) -> Unit)? = null
    private val pickFolder = registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        folderDone?.invoke(uri)
        folderDone = null
    }

    /** The downloads there were before (the new ones get the icon). */
    private var before = emptySet<Long>()
    private var link: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        Ui.systemDark = (resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK) ==
            android.content.res.Configuration.UI_MODE_NIGHT_YES
        super.onCreate(savedInstanceState)
        val l = linkOf(intent)
        link = l
        // the option is off, or the link needs the app: the app, as before
        if (l == null || !Web.floating || EzooApp.engineError != null || l.startsWith("magnet:", ignoreCase = true) || Video.isPlaylistUrl(l)) {
            openApp()
            return
        }
        before = ids()
        // the floating icon at once (turning while the link is read)
        Bubble.wait(this)
        setContent {
            EzooTheme {
                AddSheet(
                    first = Adding(l, false, dialog = true, locked = true),
                    onClose = { done() },
                    onPlaylist = { openApp() },
                    onOpenApp = { openApp() },
                    onBrowse = { link ->
                        startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK).putExtra(EXTRA_BROWSE, link))
                        finish()
                    },
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        Folders.launch = { done ->
            folderDone = done
            try {
                pickFolder.launch(null)
            } catch (_: Exception) {
                folderDone = null
            }
        }
    }

    private fun ids(): Set<Long> = try {
        Download.parseList(Engine.list()).map { it.id }.toSet()
    } catch (_: Throwable) {
        emptySet()
    }

    /** The window closed: the new downloads get the floating icon. */
    private fun done() {
        val added = ids() - before
        if (added.isNotEmpty()) {
            if (Bubble.allowed(this)) Bubble.show(this, added)
            else Toast.makeText(this, L.t("dl_started"), Toast.LENGTH_SHORT).show()
        } else {
            Bubble.cancelWait()
        }
        finish()
    }

    private fun openApp() {
        Bubble.cancelWait()
        val l = link
        val i = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (l != null) i.setAction(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, l)
        startActivity(i)
        finish()
    }

    private fun linkOf(i: Intent?): String? = when (i?.action) {
        Intent.ACTION_SEND -> Files.findLink(i.getStringExtra(Intent.EXTRA_TEXT))
        Intent.ACTION_VIEW -> i.dataString
        else -> null
    }
}
