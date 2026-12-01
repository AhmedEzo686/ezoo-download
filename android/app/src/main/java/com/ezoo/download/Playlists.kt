package com.ezoo.download

import android.content.Context
import android.content.SharedPreferences
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.ezoo.download.engine.Download
import com.ezoo.download.engine.Engine
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** One video of a playlist. */
data class PlEntry(val index: Int, val url: String, val title: String, val duration: Long)

/** A playlist as yt-dlp read it; [single]: the one video of the link, when it named one. */
data class PlaylistInfo(val title: String, val entries: List<PlEntry>, val single: String?)

/** A playlist being downloaded: its downloads, shown as one card. */
data class PlGroup(
    val id: String,
    val title: String,
    val total: Int,
    val ids: List<Long>,
    val preparing: Int = 0,
    val failed: Int = 0,
)

/**
 * The playlists the user downloads: each chosen video's qualities are read
 * in turn (yt-dlp) and the quality asked for is added to the downloads,
 * one after the other. The list remembers which downloads belong to which
 * playlist (the card in the downloads).
 */
object Playlists {
    /** 0: the best; 1080, 720, 480: at most that height; -1: sound (MP3). */
    val QUALITIES = listOf(0, 1080, 720, 480, -1)

    val groups = mutableStateListOf<PlGroup>()
    private var prefs: SharedPreferences? = null
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    fun init(ctx: Context) {
        if (prefs != null) return
        val p = ctx.getSharedPreferences("playlists", Context.MODE_PRIVATE)
        prefs = p
        try {
            val a = JSONArray(p.getString("groups", "[]"))
            for (i in 0 until a.length()) {
                val o = a.getJSONObject(i)
                val ids = o.getJSONArray("ids")
                groups += PlGroup(
                    o.getString("id"), o.optString("title"), o.optInt("total"),
                    List(ids.length()) { ids.getLong(it) }, 0, o.optInt("failed"),
                )
            }
        } catch (_: Exception) {
        }
    }

    private fun save() {
        val a = JSONArray()
        groups.forEach { g ->
            a.put(JSONObject().put("id", g.id).put("title", g.title).put("total", g.total).put("failed", g.failed).put("ids", JSONArray(g.ids)))
        }
        prefs?.edit()?.putString("groups", a.toString())?.apply()
    }

    private fun update(id: String, f: (PlGroup) -> PlGroup) {
        val i = groups.indexOfFirst { it.id == id }
        if (i >= 0) groups[i] = f(groups[i])
        save()
    }

    /** The folder of a playlist: its title inside the videos' folder. */
    fun defaultFolder(title: String): String =
        File(Engine.folderFor("video.mp4"), safe(title).ifEmpty { "playlist" }).path

    private fun safe(s: String) = s.replace(Regex("""[\\/:*?"<>|\u0000-\u001f]"""), "_").replace(Regex("""\s+"""), " ").trim().take(80)

    /** Download these videos of [info] in [quality] into [folder]. */
    fun start(ctx: Context, info: PlaylistInfo, chosen: List<PlEntry>, quality: Int, folder: String) {
        if (chosen.isEmpty()) return
        val app = ctx.applicationContext
        val id = "pl" + System.currentTimeMillis()
        groups.add(0, PlGroup(id, info.title, chosen.size, emptyList(), preparing = chosen.size))
        save()
        File(folder).mkdirs()
        DownloadService.start(app)
        scope.launch {
            var failed = 0
            chosen.forEachIndexed { n, e ->
                update(id) { it.copy(preparing = chosen.size - n) }
                val added = withContext(Dispatchers.IO) {
                    val page = Video.look(app, e.url).getOrNull() ?: return@withContext 0L
                    val q = pick(page.qualities, quality) ?: return@withContext 0L
                    val name = "${e.index} · " + safe(e.title.ifBlank { page.title }).ifEmpty { "video" }
                    Engine.addVideo(page.page, q.key, name, folder, true, -1.0, -1.0)
                }
                if (added == 0L) failed++ else update(id) { it.copy(ids = it.ids + added) }
                DownloadService.start(app)
            }
            update(id) { it.copy(preparing = 0, failed = failed) }
        }
    }

    /** The quality asked for, or the nearest one below it. */
    private fun pick(all: List<Quality>, quality: Int): Quality? {
        if (quality == -1) return all.firstOrNull { it.audio && it.ext == "mp3" } ?: all.firstOrNull { it.audio }
        val videos = all.filter { !it.audio }
        if (quality == 0) return videos.firstOrNull() ?: all.firstOrNull()
        fun height(q: Quality) = Regex("""(\d{3,4})p""").find(q.label)?.groupValues?.get(1)?.toIntOrNull() ?: 0
        return videos.firstOrNull { height(it) in 1..quality } ?: videos.lastOrNull() ?: all.firstOrNull()
    }

    fun remove(id: String) {
        groups.removeAll { it.id == id }
        save()
    }

    /** The ids of every download that is in a playlist's card. */
    fun grouped(): Set<Long> = groups.flatMap { it.ids }.toSet()
}

/** Choosing the videos and the quality (the second step). */
@Composable
fun PlaylistScreen(info: PlaylistInfo, onClose: () -> Unit) {
    val ctx = LocalContext.current
    BackHandler { onClose() }
    val chosen = remember(info) { mutableStateListOf<Boolean>().apply { repeat(info.entries.size) { add(true) } } }
    var quality by remember { mutableStateOf(0) }
    var folder by remember(info) { mutableStateOf(Playlists.defaultFolder(info.title)) }
    val count = chosen.count { it }
    Column(Modifier.fillMaxSize().background(Ui.Page)) {
        TopBar(info.title) {
            SquareButton(onClose) { Text(if (L.rtl) "→" else "←", fontSize = 18.sp, color = Ui.Ink, fontWeight = FontWeight.Bold) }
        }
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Chip(L.t("select_all"), count == chosen.size) { for (i in chosen.indices) chosen[i] = true }
            Chip(L.t("select_none"), count == 0) { for (i in chosen.indices) chosen[i] = false }
            Spacer(Modifier.weight(1f))
            Text(L.t("pl_selected", count, chosen.size), color = Ui.Muted, fontSize = 13.sp)
        }
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 8.dp)) {
            itemsIndexed(info.entries) { i, e ->
                val on = chosen[i]
                Row(
                    Modifier
                        .padding(horizontal = 12.dp, vertical = 4.dp)
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(14.dp))
                        .background(Ui.Card)
                        .clickable { chosen[i] = !on }
                        .padding(horizontal = 10.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Box(
                        Modifier
                            .size(24.dp)
                            .clip(RoundedCornerShape(7.dp))
                            .background(if (on) Ui.Violet else Ui.Card)
                            .border(2.dp, if (on) Ui.Violet else Ui.FieldLine, RoundedCornerShape(7.dp)),
                        contentAlignment = Alignment.Center,
                    ) { if (on) Text("✓", color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 14.sp) }
                    Box(Modifier.size(width = 70.dp, height = 42.dp).clip(RoundedCornerShape(9.dp)).background(Ui.Gradient)) {
                        Text("${e.index}", color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 15.sp, modifier = Modifier.align(Alignment.Center))
                        if (e.duration > 0) {
                            Text(
                                Format.time(e.duration), color = Color.White, fontSize = 10.sp,
                                modifier = Modifier.align(Alignment.BottomStart).padding(3.dp).clip(RoundedCornerShape(4.dp))
                                    .background(Color(0x88000000)).padding(horizontal = 3.dp),
                            )
                        }
                    }
                    Text(
                        e.title.ifBlank { "#${e.index}" }, color = Ui.Ink, fontWeight = FontWeight.Bold, fontSize = 14.sp,
                        maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f),
                        style = TextStyle(textDirection = TextDirection.Content),
                    )
                }
            }
        }
        Column(
            Modifier.fillMaxWidth().background(Ui.Card).navigationBarsPadding().padding(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(L.t("quality_all"), color = Ui.Muted, fontWeight = FontWeight.Bold, fontSize = 13.sp)
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Playlists.QUALITIES.forEach { q ->
                    val label = when (q) { 0 -> L.t("best"); -1 -> L.t("audio_mp3"); else -> "${q}p" }
                    Chip(label, quality == q) { quality = q }
                }
            }
            Text(L.t("save_to"), color = Ui.Muted, fontWeight = FontWeight.Bold, fontSize = 13.sp)
            Row(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(Ui.Field)
                    .border(1.dp, Ui.FieldLine, RoundedCornerShape(12.dp))
                    .clickable { Folders.pick(ctx) { folder = it } }
                    .padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("📁 " + Folders.show(folder), fontSize = 14.sp, color = Ui.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                Text(L.t("change"), color = Ui.Violet, fontWeight = FontWeight.Bold, fontSize = 14.sp)
            }
            Spacer(Modifier.height(4.dp))
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(50.dp)
                    .clip(RoundedCornerShape(14.dp))
                    .background(if (count > 0) Ui.Gradient else androidx.compose.ui.graphics.SolidColor(Ui.Disabled))
                    .clickable(enabled = count > 0) {
                        Playlists.start(ctx, info, info.entries.filterIndexed { i, _ -> chosen[i] }, quality, folder)
                        onClose()
                    },
                contentAlignment = Alignment.Center,
            ) { Text(L.t("dl_n", count), color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp) }
        }
    }
}

@Composable
private fun Chip(text: String, on: Boolean, onClick: () -> Unit) {
    Text(
        text,
        modifier = Modifier
            .clip(RoundedCornerShape(18.dp))
            .background(if (on) Ui.Violet else Ui.Chip)
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 4.dp),
        color = if (on) Color.White else Ui.Label,
        fontWeight = FontWeight.Bold,
        fontSize = 14.sp,
    )
}

/** A playlist in the downloads: one card, its videos inside. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun PlaylistCard(g: PlGroup, all: Map<Long, Download>) {
    val ctx = LocalContext.current
    var open by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    val items = g.ids.mapNotNull { all[it] }
    val done = items.count { it.completed }
    val running = items.count { it.running }
    val doneBytes = items.sumOf { if (it.completed) (it.total ?: it.done) else it.done }
    val totalBytes = items.sumOf { it.total ?: it.done }
    val anyActive = items.any { it.running || it.queued }
    Box(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 6.dp)
            .shadow(1.dp, RoundedCornerShape(18.dp))
            .clip(RoundedCornerShape(18.dp))
            .background(Ui.Card)
            .border(2.dp, Ui.Violet.copy(alpha = 0.15f), RoundedCornerShape(18.dp))
            .combinedClickable(onClick = { open = !open }, onLongClick = { menu = true }),
    ) {
        Column(Modifier.padding(14.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(46.dp).clip(RoundedCornerShape(13.dp)).background(Ui.Gradient), contentAlignment = Alignment.Center) {
                    Text("📃", fontSize = 22.sp)
                }
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    Text(
                        g.title, color = Ui.Ink, fontWeight = FontWeight.Bold, fontSize = 16.sp, maxLines = 1,
                        overflow = TextOverflow.Ellipsis, style = TextStyle(textDirection = TextDirection.Content),
                    )
                    val parts = mutableListOf(L.t("pl_status", done, g.total, running))
                    if (totalBytes > 0) parts += Format.of(doneBytes, totalBytes)
                    Text(parts.joinToString(" · "), color = Ui.Muted, fontSize = 13.sp)
                    if (g.preparing > 0) Text(L.t("pl_preparing", g.total - g.preparing + 1, g.total), color = Ui.Violet, fontSize = 12.sp)
                    if (g.failed > 0) Text(L.t("pl_failed", g.failed), color = Ui.Red, fontSize = 12.sp)
                }
                Spacer(Modifier.width(10.dp))
                SquareButton({
                    if (anyActive) items.filter { it.running || it.queued }.forEach { Engine.pause(it.id) }
                    else {
                        items.filter { !it.completed }.forEach { if (it.failed) Engine.restart(it.id) else Engine.start(it.id) }
                        DownloadService.start(ctx)
                    }
                }) { Text(if (anyActive) "⏸" else "▶", fontSize = 16.sp, color = Ui.Ink) }
            }
            Spacer(Modifier.height(8.dp))
            Box(Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(4.dp)).background(Ui.Track)) {
                val frac = if (g.total > 0) (done.toFloat() + items.filter { !it.completed }.sumOf { it.progress.toDouble() }.toFloat()) / g.total else 0f
                if (frac > 0f) Box(Modifier.fillMaxWidth(frac.coerceIn(0f, 1f)).fillMaxHeight().background(Ui.Bar))
            }
            val shown = if (open) items else items.filter { !it.completed }.take(3).ifEmpty { items.take(3) }
            shown.forEach { d ->
                Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        when {
                            d.completed -> "✓"
                            d.failed -> "!"
                            d.running -> "⬇"
                            d.paused -> "⏸"
                            else -> "⏳"
                        },
                        fontSize = 13.sp, color = if (d.failed) Ui.Red else Ui.Muted, modifier = Modifier.width(22.dp),
                    )
                    Text(
                        d.name, color = Ui.Ink, fontWeight = FontWeight.Bold, fontSize = 13.sp, maxLines = 1,
                        overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f),
                        style = TextStyle(textDirection = TextDirection.Content),
                    )
                    Text(
                        when {
                            d.completed -> L.t("st_done")
                            d.running && d.total != null && d.total > 0 -> "${(d.progress * 100).toInt()}%" + if (d.speed > 0) " · " + Format.speed(d.speed) else ""
                            d.failed -> L.t("st_failed")
                            d.paused -> L.t("st_paused")
                            else -> L.t("st_queued")
                        },
                        color = Ui.Muted, fontSize = 11.sp,
                    )
                }
            }
            if (items.size > 3) {
                Text(
                    if (open) L.t("show_less") else L.t("show_all", items.size),
                    color = Ui.Violet, fontWeight = FontWeight.ExtraBold, fontSize = 13.sp,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp).clickable { open = !open },
                    textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                )
            }
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, containerColor = Ui.Card) {
            DropdownMenuItem(text = { Text(L.t("remove_group")) }, onClick = {
                menu = false
                Playlists.remove(g.id)
            })
        }
    }
}
