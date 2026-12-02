package com.ezoo.download

import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.RangeSlider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.LayoutDirection
import kotlin.math.roundToInt
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.ezoo.download.engine.Engine
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** What the link turned out to be. */
private sealed class Found {
    data object Empty : Found()
    data object Checking : Found()
    data object LookingVideo : Found()
    data class File(val name: String, val size: Long?, val category: String) : Found()
    data class Video(val page: VideoPage) : Found()
    data object LookingPlaylist : Found()
    data class Playlist(val info: PlaylistInfo) : Found()
    data class Problem(val text: String) : Found()

    /** A web page (no file, no video): its files are tapped in the browser. */
    data class WebPage(val url: String) : Found()

    /** Looking for the files a web page links to. */
    data object LookingFiles : Found()

    /** The files a web page links to: one tap downloads one. */
    data class PageList(val url: String, val files: List<PageFile>) : Found()
}

private val CONNECTIONS = listOf(1, 2, 4, 8, 16, 32)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AddSheet(
    first: Adding,
    onClose: () -> Unit,
    onPlaylist: (PlaylistInfo) -> Unit = {},
    onOpenApp: (() -> Unit)? = null,
    onBrowse: ((String) -> Unit)? = null,
) {
    // a playlist link: the whole list (true) or its one video
    var whole by remember(first) { mutableStateOf(true) }
    val ctx = LocalContext.current
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var link by remember(first) { mutableStateOf(first.link) }
    var fromClipboard by remember(first) { mutableStateOf(first.fromClipboard) }
    var name by remember { mutableStateOf("") }
    var nameEdited by remember { mutableStateOf(false) }
    var found by remember { mutableStateOf<Found>(Found.Empty) }
    var connections by remember { mutableStateOf(Folders.settings().optInt("connections", 8).coerceIn(1, 32)) }
    // a folder for this download only (null: the settings' folder)
    var folder by remember { mutableStateOf<String?>(null) }
    var connMenu by remember { mutableStateOf(false) }
    var picked by remember { mutableStateOf<String?>(null) }
    // "Download a part": on, and from / to (seconds)
    var clipOn by remember { mutableStateOf(false) }
    var clipFrom by remember { mutableStateOf(0f) }
    var clipTo by remember { mutableStateOf(0f) }

    // the link is looked at once it stops changing: a file (name, size,
    // folder) or a video page (its qualities, from yt-dlp)
    LaunchedEffect(link) {
        val url = link.trim()
        // a torrent file of the phone: its name; the engine reads the rest
        if (Torrents.isFile(url)) {
            val n = java.io.File(url).name.removeSuffix(".torrent").removeSuffix(".TORRENT")
            if (!nameEdited) name = ""
            found = Found.File(n, null, "General")
            return@LaunchedEffect
        }
        if (!Files.isLink(url)) {
            found = if (url.isEmpty()) Found.Empty else Found.Problem(L.t("not_link"))
            return@LaunchedEffect
        }
        val same = url == first.link.trim()
        // the browser knows this download already (name, size): no need
        // to ask the server again (its link may work only once)
        if (same && first.fileName != null) {
            if (!nameEdited) name = first.fileName
            found = Found.File(first.fileName, first.size, Engine.categoryOf(first.fileName))
            return@LaunchedEffect
        }
        delay(500)
        if (url.startsWith("magnet:", ignoreCase = true)) {
            found = Found.File("", null, "General")
            return@LaunchedEffect
        }
        suspend fun asVideo(page: Boolean = false) {
            found = Found.LookingVideo
            val r = withContext(Dispatchers.IO) { Video.look(ctx, url) }
            // a web page, not a video: the files it links to
            if (r.isFailure && page && !(same && first.media.isNotEmpty())) {
                found = Found.LookingFiles
                val files = PageFiles.find(ctx, url)
                found = when {
                    files.isNotEmpty() -> Found.PageList(url, files)
                    onBrowse != null -> Found.WebPage(url)
                    else -> Found.Problem(L.t("no_files_page"))
                }
                return
            }
            found = r.fold(
                onSuccess = { p ->
                    picked = p.qualities.firstOrNull()?.key
                    clipOn = false
                    clipFrom = 0f
                    clipTo = p.duration.coerceAtMost(60).toFloat()
                    // the name: the video's title, which the user may change
                    if (!nameEdited) name = p.title.replace(Regex("""\s+"""), " ").trim().take(80)
                    Found.Video(p)
                },
                onFailure = {
                    if (same && first.media.isNotEmpty()) {
                        picked = "media:0"
                        Found.Problem(L.t("no_qualities_media"))
                    } else if (page && onBrowse != null) {
                        Found.WebPage(url)
                    } else {
                        Found.Problem(L.t("no_video", it.message))
                    }
                },
            )
        }
        // a playlist: its videos (titles only), then the next step
        if (Video.isPlaylistUrl(url)) {
            found = Found.LookingPlaylist
            val r = withContext(Dispatchers.IO) { Video.playlist(ctx, url) }
            val info = r.getOrNull()
            if (info != null && info.entries.isNotEmpty()) {
                whole = true
                found = Found.Playlist(info)
                return@LaunchedEffect
            }
        }
        if (Video.isVideoSite(url) || (same && first.videoPage)) {
            asVideo()
            return@LaunchedEffect
        }
        found = Found.Checking
        val o = withContext(Dispatchers.IO) { JSONObject(Engine.probe(url)) }
        when {
            o.has("error") -> found = Found.Problem(o.getString("error"))
            o.optBoolean("page") -> asVideo(page = true)
            else -> {
                val n = o.optString("name")
                if (!nameEdited) name = n
                found = Found.File(n, if (o.isNull("size")) null else o.optLong("size"), o.optString("category", "General"))
            }
        }
    }

    fun add(start: Boolean) {
        val url = link.trim()
        val f = found
        val same = url == first.link.trim()
        val pickedMedia = picked?.takeIf { it.startsWith("media:") }?.removePrefix("media:")?.toIntOrNull()?.let { first.media.getOrNull(it) }
        val id = when {
            pickedMedia != null -> {
                // the name the user wrote, with the file's kind when it has none
                val n = name.trim().ifEmpty { null }?.let { if (it.contains('.')) it else "$it.${if (pickedMedia.kind in setOf("m3u8", "mpd")) "mp4" else pickedMedia.kind}" }
                Engine.add(pickedMedia.url, n, pickedMedia.referer, first.cookies, first.userAgent, connections, folder, start)
            }
            Torrents.isFile(url) -> Engine.add(url, name.trim().ifEmpty { null }, null, null, null, connections, folder, start)
            !Files.isLink(url) -> 0L
            // a photo post: each picture (and its music) is a download
            f is Found.Video && f.page.photos.isNotEmpty() -> {
                val key = picked ?: return
                val title = name.ifBlank { f.page.title }.replace(Regex("""\s+"""), " ").take(60).trim().ifEmpty { "photos" }
                val ref = "https://www.tiktok.com/"
                if (key == "music" && f.page.music != null) {
                    Engine.add(f.page.music, "$title.mp3", ref, null, null, connections, folder, start)
                } else {
                    var last = 0L
                    f.page.photos.forEachIndexed { i, u ->
                        val path = u.substringBefore('?').lowercase()
                        val ext = listOf("webp", "png", "jpeg", "jpg").firstOrNull { path.endsWith(".$it") || path.contains(".$it~") } ?: "jpg"
                        val id = Engine.add(u, "${title}_${i + 1}.$ext", ref, null, null, connections, folder, start)
                        if (id != 0L) last = id
                    }
                    last
                }
            }
            f is Found.Video -> {
                val key = picked ?: return
                val part = clipOn && f.page.duration > 0 && clipTo - clipFrom >= 1f
                Engine.addVideo(
                    f.page.page, key, name.trim().ifEmpty { null }, folder, start,
                    if (part) clipFrom.toDouble() else -1.0, if (part) clipTo.toDouble() else -1.0,
                )
            }
            f is Found.LookingVideo || f is Found.Checking -> return
            else -> {
                if (Engine.find(url) != 0L) {
                    Toast.makeText(ctx, L.t("in_list"), Toast.LENGTH_SHORT).show()
                    return
                }
                Engine.add(
                    url, name.trim().ifEmpty { null },
                    if (same) first.referer else null, if (same) first.cookies else null, if (same) first.userAgent else null,
                    connections, folder, start,
                )
            }
        }
        if (id == 0L) {
            Toast.makeText(ctx, L.t("cant_add"), Toast.LENGTH_SHORT).show()
            return
        }
        if (start) DownloadService.start(ctx)
        Toast.makeText(ctx, if (start) L.t("started") else L.t("added_later"), Toast.LENGTH_SHORT).show()
        onClose()
    }

    val body: @Composable () -> Unit = {
        Column(
            Modifier
                .padding(horizontal = 18.dp)
                .padding(bottom = 18.dp, top = if (first.dialog) 18.dp else 0.dp)
                .then(if (first.dialog) Modifier else Modifier.navigationBarsPadding())
                .imePadding()
                .verticalScroll(rememberScrollState()),
        ) {
            Text(if (first.dialog) L.t("dl_details") else L.t("new_dl"), fontWeight = FontWeight.ExtraBold, fontSize = 21.sp, color = Ui.Ink)

            Label(if (Torrents.isFile(link.trim())) L.t("torrent_file") else if (fromClipboard) L.t("link_clip") else L.t("link"))
            // a link shared from another app (or the browser): as it came
            Field(link, { link = it; fromClipboard = false }, placeholder = "https://…", readOnly = first.locked, trailing = {
                if (!first.locked) Text(
                    L.t("paste"),
                    color = Ui.Violet,
                    fontWeight = FontWeight.Bold,
                    fontSize = 14.sp,
                    modifier = Modifier.clip(RoundedCornerShape(8.dp)).clickable {
                        clipboardLink(ctx)?.let { link = it; fromClipboard = true }
                    }.padding(horizontal = 10.dp, vertical = 6.dp),
                )
            })

            if (!first.locked) {
                Text(
                    L.t("pick_torrent"),
                    color = Ui.Violet, fontWeight = FontWeight.Bold, fontSize = 14.sp,
                    modifier = Modifier.padding(top = 8.dp).clip(RoundedCornerShape(10.dp)).background(Ui.Chip)
                        .clickable { Torrents.pick(ctx) { link = it; fromClipboard = false } }
                        .padding(horizontal = 12.dp, vertical = 7.dp),
                )
            }

            when (val f = found) {
                Found.Empty -> {}
                Found.Checking -> Waiting(L.t("checking"))
                Found.LookingVideo -> Waiting(L.t("looking_video"))
                Found.LookingPlaylist -> Waiting(L.t("pl_looking"))
                is Found.Playlist -> {
                    val dur = f.info.entries.sumOf { it.duration }
                    Spacer(Modifier.height(12.dp))
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(18.dp))
                            .border(2.dp, Ui.Violet.copy(alpha = 0.2f), RoundedCornerShape(18.dp))
                            .padding(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Box(Modifier.size(46.dp).clip(RoundedCornerShape(13.dp)).background(Ui.Gradient), contentAlignment = Alignment.Center) {
                            Text("📃", fontSize = 22.sp)
                        }
                        Spacer(Modifier.width(12.dp))
                        Column(Modifier.weight(1f)) {
                            Text(
                                f.info.title, fontWeight = FontWeight.ExtraBold, fontSize = 15.sp, color = Ui.Ink, maxLines = 2,
                                overflow = TextOverflow.Ellipsis, style = TextStyle(textDirection = TextDirection.Content),
                            )
                            Text(
                                L.t("pl_found", f.info.entries.size) + if (dur > 0) " · " + Format.time(dur) else "",
                                color = Ui.Muted, fontSize = 13.sp,
                            )
                        }
                    }
                    if (f.info.single != null) {
                        PlOption(L.t("pl_whole"), L.t("pl_whole_sub"), whole) { whole = true }
                        PlOption(L.t("pl_one"), "", !whole) { whole = false }
                    }
                }
                is Found.Problem -> Text(f.text, color = Ui.Red, fontSize = 14.sp, modifier = Modifier.padding(top = 10.dp))
                Found.LookingFiles -> Waiting(L.t("looking_files"))
                is Found.PageList -> {
                    Text("📄 " + L.t("page_files", f.files.size), color = Ui.Ink, fontWeight = FontWeight.ExtraBold, fontSize = 15.sp, modifier = Modifier.padding(top = 12.dp))
                    Text(L.t("page_files_sub"), color = Ui.Muted, fontSize = 13.sp, modifier = Modifier.padding(top = 2.dp))
                    Column(Modifier.padding(top = 6.dp).heightIn(max = 320.dp).verticalScroll(rememberScrollState())) {
                        f.files.forEach { pf ->
                            Row(
                                Modifier
                                    .padding(top = 6.dp)
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(14.dp))
                                    .background(Ui.Card)
                                    .border(1.dp, Ui.Line, RoundedCornerShape(14.dp))
                                    .clickable { link = pf.url; fromClipboard = false }
                                    .padding(horizontal = 12.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Text("⬇", fontSize = 16.sp, color = Ui.Violet, fontWeight = FontWeight.ExtraBold)
                                Text(
                                    pf.name, fontWeight = FontWeight.Bold, fontSize = 14.sp, color = Ui.Ink, maxLines = 2,
                                    overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f),
                                    style = TextStyle(textDirection = TextDirection.Ltr),
                                )
                                if (pf.kind.isNotEmpty()) {
                                    Text(
                                        pf.kind.uppercase(), fontSize = 11.sp, fontWeight = FontWeight.ExtraBold, color = Ui.Label,
                                        modifier = Modifier.clip(RoundedCornerShape(8.dp)).background(Ui.Chip).padding(horizontal = 7.dp, vertical = 2.dp),
                                    )
                                }
                            }
                        }
                    }
                    if (onBrowse != null) {
                        Text(
                            L.t("open_in_browser"), color = Ui.Violet, fontWeight = FontWeight.Bold, fontSize = 14.sp, textAlign = TextAlign.Center,
                            modifier = Modifier.fillMaxWidth().padding(top = 8.dp).clip(RoundedCornerShape(10.dp)).clickable { onBrowse(f.url) }.padding(8.dp),
                        )
                    }
                }
                is Found.WebPage -> {
                    Text("🌐 " + L.t("web_page"), color = Ui.Ink, fontWeight = FontWeight.ExtraBold, fontSize = 15.sp, modifier = Modifier.padding(top = 12.dp))
                    Text(L.t("web_page_sub"), color = Ui.Muted, fontSize = 13.sp, modifier = Modifier.padding(top = 4.dp))
                    Box(
                        Modifier.padding(top = 12.dp).fillMaxWidth().height(50.dp).clip(RoundedCornerShape(14.dp)).background(Ui.Gradient)
                            .clickable { onBrowse?.invoke(f.url) },
                        contentAlignment = Alignment.Center,
                    ) { Text(L.t("open_in_browser"), color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp) }
                }
                is Found.Video -> {
                    VideoChoices(f.page, picked) { picked = it }
                    if (f.page.photos.isEmpty() && f.page.duration > 1) {
                        val q = f.page.qualities.firstOrNull { it.key == picked }
                        ClipBox(
                            duration = f.page.duration, on = clipOn, from = clipFrom, to = clipTo, fullSize = q?.size ?: 0L,
                            onToggle = { clipOn = it },
                            onRange = { a, b -> clipFrom = a; clipTo = b },
                        )
                    }
                }
                is Found.File -> {
                    Label(L.t("file_name"))
                    Field(name, { name = it; nameEdited = true }, placeholder = L.t("from_server"))
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Column(Modifier.weight(1f)) {
                            Label(L.t("size"))
                            Box_(f.size?.let { Format.size(it) } ?: L.t("unknown"))
                        }
                        Column(Modifier.weight(1f)) {
                            Label(L.t("connections"))
                            Box {
                                Box_("$connections ▾", Modifier.clickable { connMenu = true })
                                DropdownMenu(expanded = connMenu, onDismissRequest = { connMenu = false }, containerColor = Ui.Card) {
                                    CONNECTIONS.forEach { n ->
                                        DropdownMenuItem(text = { Text("$n") }, onClick = { connections = n; connMenu = false })
                                    }
                                }
                            }
                        }
                    }
                    Label(L.t("save_to_tap"))
                    FolderBox(folder ?: Engine.folderFor(name.ifBlank { f.name })) { Folders.pick(ctx) { folder = it } }
                }
            }

            if (first.media.isNotEmpty() && link.trim() == first.link.trim()) {
                Label(L.t("other_files"))
                first.media.forEachIndexed { i, m ->
                    val key = "media:$i"
                    val on = picked == key
                    Row(
                        Modifier
                            .padding(top = 6.dp)
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(14.dp))
                            .background(if (on) Ui.Violet.copy(alpha = 0.07f) else Ui.Card)
                            .border(if (on) 2.dp else 1.dp, if (on) Ui.Violet else Ui.Line, RoundedCornerShape(14.dp))
                            .clickable { picked = key }
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Text(if (m.kind in setOf("m3u8", "mpd")) "📡" else if (m.kind in setOf("mp3", "m4a", "aac", "flac", "ogg", "opus", "wav")) "🎵" else "🎬", fontSize = 18.sp)
                        Text(
                            m.url.substringBefore('?').substringAfterLast('/').ifBlank { m.url },
                            fontWeight = FontWeight.Bold, fontSize = 14.sp, color = Ui.Ink, maxLines = 1,
                            overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f),
                            style = TextStyle(textDirection = TextDirection.Ltr),
                        )
                        Text(
                            if (m.kind in setOf("m3u8", "mpd")) L.t("stream") else m.kind.uppercase(),
                            fontSize = 12.sp, fontWeight = FontWeight.ExtraBold, color = Ui.Label,
                            modifier = Modifier.clip(RoundedCornerShape(8.dp)).background(Ui.Chip).padding(horizontal = 8.dp, vertical = 2.dp),
                        )
                    }
                }
            }

            val f2 = found
            val mediaPick = picked?.takeIf { it.startsWith("media:") }?.removePrefix("media:")?.toIntOrNull()?.let { first.media.getOrNull(it) }
            if (f2 is Found.Video || mediaPick != null) {
                val ext = mediaPick?.kind ?: (f2 as? Found.Video)?.page?.qualities?.firstOrNull { it.key == picked }?.ext ?: "mp4"
                // the file's name (the extension is added by itself)
                Label(L.t("file_name"))
                Field(name, { name = it; nameEdited = true }, placeholder = L.t("from_server"), ltr = false)
                Label(L.t("save_to_tap"))
                FolderBox(folder ?: Engine.folderFor("video.$ext")) { Folders.pick(ctx) { folder = it } }
            }

            Spacer(Modifier.height(16.dp))
            val pl = found as? Found.Playlist
            if (pl != null) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(
                        Modifier
                            .weight(2f)
                            .height(50.dp)
                            .clip(RoundedCornerShape(14.dp))
                            .background(Ui.Gradient)
                            .clickable {
                                val one = pl.info.single
                                if (whole || one == null) {
                                    onPlaylist(pl.info)
                                    onClose()
                                } else {
                                    // the one video: the usual way
                                    link = one
                                }
                            },
                        contentAlignment = Alignment.Center,
                    ) { Text(L.t("next") + if (L.rtl) " ←" else " →", color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp) }
                    Box(
                        Modifier.weight(1f).height(50.dp).clip(RoundedCornerShape(14.dp)).background(Ui.Chip).clickable { onClose() },
                        contentAlignment = Alignment.Center,
                    ) { Text(L.t("cancel"), color = Ui.Label, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp) }
                }
                return@Column
            }
            val ready = found is Found.File || (found is Found.Video && picked != null) || picked?.startsWith("media:") == true
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(
                    Modifier
                        .weight(2f)
                        .height(50.dp)
                        .clip(RoundedCornerShape(14.dp))
                        .background(if (ready) Ui.Gradient else androidx.compose.ui.graphics.SolidColor(Ui.Disabled))
                        .clickable(enabled = ready) { add(true) },
                    contentAlignment = Alignment.Center,
                ) {
                    val part = clipOn && found is Found.Video && picked?.startsWith("media:") != true
                    Text(if (part) L.t("clip_dl") else L.t("start_dl"), color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp)
                }
                Box(
                    Modifier
                        .weight(1f)
                        .height(50.dp)
                        .clip(RoundedCornerShape(14.dp))
                        .background(Ui.Chip)
                        .clickable(enabled = ready) { add(false) },
                    contentAlignment = Alignment.Center,
                ) { Text(L.t("later"), color = Ui.Label, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp) }
            }
            // the small window over another app: the whole app, for more
            if (onOpenApp != null) {
                Text(
                    L.t("open_in_app"),
                    color = Ui.Violet, fontWeight = FontWeight.Bold, fontSize = 14.sp, textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth().padding(top = 10.dp).clip(RoundedCornerShape(10.dp)).clickable { onOpenApp() }.padding(8.dp),
                )
            }
        }
    }

    if (first.dialog) {
        // a small window, like the computer's "download file info"
        Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Box(
                Modifier
                    .padding(horizontal = 20.dp)
                    .fillMaxWidth()
                    .heightIn(max = 640.dp)
                    .clip(RoundedCornerShape(24.dp))
                    .background(Ui.Card),
            ) { body() }
        }
    } else {
        ModalBottomSheet(
            onDismissRequest = onClose,
            sheetState = state,
            containerColor = Ui.Card,
            shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
            dragHandle = {
                Box(Modifier.padding(top = 14.dp, bottom = 6.dp).size(46.dp, 5.dp).clip(RoundedCornerShape(3.dp)).background(Ui.Handle))
            },
        ) { body() }
    }
}

@Composable
private fun FolderBox(path: String, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(Ui.Field)
            .border(1.dp, Ui.FieldLine, RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("📁 " + Folders.show(path), fontSize = 15.sp, color = Ui.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        Text(L.t("change"), color = Ui.Violet, fontWeight = FontWeight.Bold, fontSize = 14.sp)
    }
}

@Composable
private fun PlOption(title: String, sub: String, on: Boolean, onClick: () -> Unit) {
    Row(
        Modifier
            .padding(top = 8.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(if (on) Ui.Violet.copy(alpha = 0.07f) else Ui.Card)
            .border(if (on) 2.dp else 1.dp, if (on) Ui.Violet else Ui.Line, RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(20.dp).clip(RoundedCornerShape(10.dp)).border(if (on) 6.dp else 2.dp, if (on) Ui.Violet else Ui.FieldLine, RoundedCornerShape(10.dp)),
        )
        Spacer(Modifier.width(10.dp))
        Column {
            Text(title, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp, color = Ui.Ink)
            if (sub.isNotEmpty()) Text(sub, fontSize = 12.sp, color = Ui.Muted)
        }
    }
}

@Composable
private fun Label(text: String) {
    Text(text, fontSize = 13.sp, color = Ui.Muted, fontWeight = FontWeight.Bold, modifier = Modifier.padding(top = 10.dp, bottom = 6.dp))
}

/** A read-only box like the text boxes. */
@Composable
private fun Box_(text: String, modifier: Modifier = Modifier) {
    Box(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(Ui.Field)
            .border(1.dp, Ui.FieldLine, RoundedCornerShape(12.dp))
            .then(modifier)
            .padding(horizontal = 12.dp, vertical = 11.dp),
    ) { Text(text, fontSize = 15.sp, color = Ui.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}

@Composable
private fun Waiting(text: String) {
    Row(Modifier.padding(top = 14.dp), verticalAlignment = Alignment.CenterVertically) {
        CircularProgressIndicator(Modifier.size(18.dp), color = Ui.Violet, strokeWidth = 2.dp)
        Spacer(Modifier.width(10.dp))
        Text(text, color = Ui.Label, fontSize = 14.sp, fontWeight = FontWeight.Bold)
    }
}

@Composable
private fun VideoChoices(page: VideoPage, picked: String?, onPick: (String) -> Unit) {
    Spacer(Modifier.height(12.dp))
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .border(2.dp, Ui.Violet.copy(alpha = 0.2f), RoundedCornerShape(18.dp))
            .padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(46.dp).clip(RoundedCornerShape(13.dp)).background(Ui.Gradient), contentAlignment = Alignment.Center) {
            Text("🎬", fontSize = 22.sp)
        }
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(
                page.title.ifBlank { L.t("video") },
                fontWeight = FontWeight.ExtraBold, fontSize = 15.sp, color = Ui.Ink, maxLines = 2,
                overflow = TextOverflow.Ellipsis, style = TextStyle(textDirection = TextDirection.Content),
            )
            Text(if (page.photos.isNotEmpty()) L.t("photo_post") else L.t("found_video"), color = Ui.Muted, fontSize = 13.sp)
        }
    }
    Column(Modifier.heightIn(max = 330.dp).verticalScroll(rememberScrollState())) {
        page.qualities.forEach { q ->
            val on = q.key == picked
            Row(
                Modifier
                    .padding(top = 8.dp)
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .background(if (on) Ui.Violet.copy(alpha = 0.07f) else Ui.Card)
                    .border(if (on) 2.dp else 1.dp, if (on) Ui.Violet else Ui.Line, RoundedCornerShape(14.dp))
                    .clickable { onPick(q.key) }
                    .padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Column(Modifier.weight(1f)) {
                    Text(if (q.audio) L.t("audio_only") else q.label, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp, color = Ui.Ink)
                    if (q.sub.isNotBlank()) Text(q.sub, fontSize = 12.sp, color = Ui.Muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                Text(
                    q.ext.uppercase(),
                    fontSize = 12.sp, fontWeight = FontWeight.ExtraBold, color = Ui.Label,
                    modifier = Modifier.clip(RoundedCornerShape(8.dp)).background(Ui.Chip).padding(horizontal = 8.dp, vertical = 2.dp),
                )
                if (q.size > 0) Text(Format.size(q.size), fontSize = 14.sp, color = Ui.Muted)
            }
        }
    }
}

/** "1:02:05" / "05:12" / "312" -> seconds, or null. */
private fun parseClock(text: String): Float? {
    val t = text.trim().map { c -> if (c in '٠'..'٩') '0' + (c - '٠') else c }.joinToString("")
    if (!Regex("""^\d+(:\d{2}){1,2}$""").matches(t)) return null
    return t.split(':').fold(0L) { acc, p -> acc * 60 + p.toLong() }.toFloat()
}

/** "Download a part": on / off, and where it starts and ends. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ClipBox(
    duration: Long,
    on: Boolean,
    from: Float,
    to: Float,
    fullSize: Long,
    onToggle: (Boolean) -> Unit,
    onRange: (Float, Float) -> Unit,
) {
    val max = duration.toFloat()
    val len = (to - from).coerceAtLeast(0f)
    fun put(a: Float, b: Float) {
        val s = a.coerceIn(0f, (max - 1f).coerceAtLeast(0f))
        val e = b.coerceIn(s + 1f, max)
        onRange(s, e)
    }
    Column(
        Modifier
            .padding(top = 10.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(if (on) Ui.Violet.copy(alpha = 0.07f) else Ui.Card)
            .border(if (on) 2.dp else 1.dp, if (on) Ui.Violet else Ui.Line, RoundedCornerShape(14.dp))
            .padding(horizontal = 12.dp, vertical = 10.dp),
    ) {
        Row(Modifier.fillMaxWidth().clickable { onToggle(!on) }, verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(L.t("clip_part"), fontWeight = FontWeight.ExtraBold, fontSize = 16.sp, color = Ui.Ink)
                Text(
                    if (on) L.t("clip_sub", Format.time(from.toLong()), Format.time(to.toLong()), Format.time(len.toLong())) else L.t("clip_off_sub"),
                    fontSize = 12.sp, color = Ui.Muted,
                )
            }
            Switch(
                checked = on,
                onCheckedChange = onToggle,
                colors = SwitchDefaults.colors(checkedTrackColor = Ui.Violet, checkedThumbColor = Color.White),
            )
        }
        if (!on) return@Column
        // time runs left to right, whatever the language
        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
            Column {
                RangeSlider(
                    value = from..to,
                    onValueChange = { r -> put(r.start.roundToInt().toFloat(), r.endInclusive.roundToInt().toFloat()) },
                    valueRange = 0f..max,
                    colors = SliderDefaults.colors(thumbColor = Ui.Violet, activeTrackColor = Ui.Violet, inactiveTrackColor = Ui.Track),
                    modifier = Modifier.padding(top = 6.dp),
                )
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    listOf(0L, duration / 2, duration).forEach { Text(Format.time(it), fontSize = 11.sp, color = Ui.Muted) }
                }
            }
        }
        Row(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            TimeBox(L.t("clip_start"), from, Modifier.weight(1f), onMinus = { put(from - 1f, to) }, onPlus = { put(from + 1f, to.coerceAtLeast(from + 2f)) }) {
                put(it, to.coerceAtLeast(it + 1f))
            }
            TimeBox(L.t("clip_end"), to, Modifier.weight(1f), onMinus = { put(from.coerceAtMost(to - 2f), to - 1f) }, onPlus = { put(from, to + 1f) }) {
                put(from.coerceAtMost(it - 1f), it)
            }
        }
        val about = if (fullSize > 0 && max > 0) " · " + L.t("clip_about", Format.size((fullSize * (len / max)).toLong())) else ""
        Text(
            L.t("clip_len", Format.time(len.toLong())) + about,
            fontWeight = FontWeight.ExtraBold, fontSize = 15.sp, color = Ui.Ink,
            modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
            textAlign = TextAlign.Center,
        )
        Text(L.t("clip_hint"), fontSize = 12.sp, color = Ui.Muted, modifier = Modifier.padding(top = 4.dp))
        Text(L.t("clip_note"), fontSize = 12.sp, color = Ui.Muted, modifier = Modifier.padding(top = 2.dp))
    }
}

@Composable
private fun TimeBox(label: String, secs: Float, modifier: Modifier, onMinus: () -> Unit, onPlus: () -> Unit, onTyped: (Float) -> Unit) {
    val shown = Format.time(secs.toLong())
    var text by remember(shown) { mutableStateOf(shown) }
    Column(
        modifier
            .clip(RoundedCornerShape(12.dp))
            .background(Ui.Card)
            .border(1.dp, Ui.Line, RoundedCornerShape(12.dp))
            .padding(8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(label, fontSize = 12.sp, color = Ui.Muted, fontWeight = FontWeight.Bold)
        BasicTextField(
            value = text,
            onValueChange = { t ->
                text = t
                parseClock(t)?.let(onTyped)
            },
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            textStyle = TextStyle(
                fontSize = 20.sp, fontWeight = FontWeight.ExtraBold, color = Ui.Ink, fontFamily = Ui.Cairo,
                textAlign = TextAlign.Center, textDirection = TextDirection.Ltr,
            ),
            modifier = Modifier.fillMaxWidth().padding(vertical = 2.dp),
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf("−" to onMinus, "+" to onPlus).forEach { (s, act) ->
                Box(
                    Modifier.size(36.dp, 30.dp).clip(RoundedCornerShape(8.dp)).background(Ui.Chip).clickable { act() },
                    contentAlignment = Alignment.Center,
                ) { Text(s, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp, color = Ui.Ink) }
            }
        }
    }
}
