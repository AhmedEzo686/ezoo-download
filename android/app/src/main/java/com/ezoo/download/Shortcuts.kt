package com.ezoo.download

import android.content.Context
import android.graphics.BitmapFactory
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL

/** A site on the start page: its name and address. */
data class Shortcut(val name: String, val url: String)

/**
 * The start page's sites: three always there, and up to three the user
 * adds (the +). Each shows the site's own icon, fetched from the site.
 */
object Shortcuts {
    val fixed = listOf(
        Shortcut("Google", "https://www.google.com"),
        Shortcut("YouTube", "https://www.youtube.com"),
        Shortcut("Facebook", "https://www.facebook.com"),
    )
    const val MAX_OWN = 3

    val own = mutableStateListOf<Shortcut>()
    private val icons = mutableStateMapOf<String, ImageBitmap?>()
    private val asked = HashSet<String>()
    private lateinit var dir: File
    private lateinit var file: File

    fun init(ctx: Context) {
        dir = File(ctx.filesDir, "icons").apply { mkdirs() }
        file = File(ctx.filesDir, "shortcuts.json")
        try {
            if (file.isFile) {
                val a = JSONArray(file.readText())
                for (i in 0 until a.length()) {
                    val o = a.getJSONObject(i)
                    own += Shortcut(o.getString("n"), o.getString("u"))
                }
            }
        } catch (_: Exception) {
        }
    }

    private fun save() {
        try {
            val a = JSONArray()
            own.forEach { a.put(JSONObject().put("n", it.name).put("u", it.url)) }
            file.writeText(a.toString())
        } catch (_: Exception) {
        }
    }

    fun add(name: String, link: String) {
        if (own.size >= MAX_OWN) return
        val l = link.trim()
        val url = if (l.contains("://")) l else "https://$l"
        val host = Browser.hostOf(url) ?: return
        own += Shortcut(name.trim().ifBlank { host.removePrefix("www.") }, url)
        save()
    }

    fun remove(s: Shortcut) {
        own.remove(s)
        save()
    }

    fun icon(host: String): ImageBitmap? = icons[host]

    /** The site's own icon: kept on the phone once fetched. */
    suspend fun load(host: String) {
        if (!::dir.isInitialized || !asked.add(host)) return
        val got = withContext(Dispatchers.IO) {
            val f = File(dir, "$host.png")
            if (f.isFile) {
                BitmapFactory.decodeFile(f.path)?.let { return@withContext it }
            }
            for (path in listOf("/apple-touch-icon.png", "/favicon.ico")) {
                try {
                    val c = URL("https://$host$path").openConnection() as HttpURLConnection
                    c.connectTimeout = 8000
                    c.readTimeout = 8000
                    c.instanceFollowRedirects = true
                    c.setRequestProperty("User-Agent", "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36")
                    if (c.responseCode != 200) continue
                    val bytes = c.inputStream.use { it.readBytes() }
                    val bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: continue
                    if (bmp.width < 16) continue
                    try {
                        f.outputStream().use { bmp.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }
                    } catch (_: Exception) {
                    }
                    return@withContext bmp
                } catch (_: Exception) {
                }
            }
            null
        }
        icons[host] = got?.asImageBitmap()
        if (got == null) asked.remove(host)
    }
}

/** The sites on the start page: 3 fixed, then the user's (and a + while room). */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ShortcutGrid(onOpen: (String) -> Unit) {
    var adding by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf<Shortcut?>(null) }
    val cells: List<Shortcut?> = Shortcuts.fixed + Shortcuts.own + (if (Shortcuts.own.size < Shortcuts.MAX_OWN) listOf(null) else emptyList())
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        cells.chunked(3).forEach { row ->
            Row(Modifier.fillMaxWidth()) {
                row.forEach { s ->
                    Column(
                        Modifier
                            .weight(1f)
                            .clip(RoundedCornerShape(14.dp))
                            .combinedClickable(
                                onClick = { if (s == null) adding = true else onOpen(s.url) },
                                onLongClick = { if (s != null && s in Shortcuts.own) removing = s },
                            )
                            .padding(vertical = 6.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Box(
                            Modifier.size(56.dp).clip(RoundedCornerShape(18.dp)).background(Ui.Card),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (s == null) {
                                Text("+", color = Ui.Violet, fontSize = 28.sp, fontWeight = FontWeight.Bold)
                            } else {
                                val host = Browser.hostOf(s.url) ?: ""
                                LaunchedEffect(host) { Shortcuts.load(host) }
                                val img = Shortcuts.icon(host)
                                if (img != null) {
                                    Image(img, s.name, Modifier.size(34.dp).clip(RoundedCornerShape(8.dp)))
                                } else {
                                    Text(s.name.take(1).uppercase(), color = Ui.Violet, fontSize = 22.sp, fontWeight = FontWeight.ExtraBold)
                                }
                            }
                        }
                        Text(
                            s?.name ?: L.t("add_site"),
                            color = Ui.Label, fontSize = 13.sp, fontWeight = FontWeight.Bold, maxLines = 1,
                            overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center,
                            modifier = Modifier.padding(top = 6.dp, start = 4.dp, end = 4.dp),
                        )
                    }
                }
                repeat(3 - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }

    if (adding) {
        var name by remember { mutableStateOf("") }
        var link by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { adding = false },
            containerColor = Ui.Card,
            title = { Text(L.t("add_site"), color = Ui.Ink, fontWeight = FontWeight.ExtraBold) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Field(name, { name = it }, placeholder = L.t("site_name"), ltr = false)
                    Field(link, { link = it }, placeholder = "example.com")
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    if (link.isNotBlank()) Shortcuts.add(name, link)
                    adding = false
                }) { Text(L.t("add_short"), color = Ui.Violet, fontWeight = FontWeight.Bold) }
            },
            dismissButton = { TextButton(onClick = { adding = false }) { Text(L.t("cancel"), color = Ui.Muted) } },
        )
    }
    removing?.let { s ->
        AlertDialog(
            onDismissRequest = { removing = null },
            containerColor = Ui.Card,
            title = { Text(s.name, color = Ui.Ink, fontWeight = FontWeight.ExtraBold) },
            text = { Text(L.t("remove_site_q"), color = Ui.Label) },
            confirmButton = {
                TextButton(onClick = { Shortcuts.remove(s); removing = null }) { Text(L.t("remove_short"), color = Ui.Red, fontWeight = FontWeight.Bold) }
            },
            dismissButton = { TextButton(onClick = { removing = null }) { Text(L.t("cancel"), color = Ui.Muted) } },
        )
    }
}
