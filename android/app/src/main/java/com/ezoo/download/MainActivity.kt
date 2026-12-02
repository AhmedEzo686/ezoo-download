package com.ezoo.download

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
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
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.foundation.layout.heightIn
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.TextButton
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import com.ezoo.download.engine.Download
import com.ezoo.download.engine.Engine
import kotlinx.coroutines.delay

class MainActivity : ComponentActivity() {
    /** A link shared to the app (or opened with it): the add sheet shows it. */
    private var shared by mutableStateOf<String?>(null)

    private val askPermissions =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { got ->
            if (got[Manifest.permission.WRITE_EXTERNAL_STORAGE] == false) {
                Toast.makeText(this, L.t("storage_needed"), Toast.LENGTH_LONG).show()
            }
        }

    private var folderDone: ((android.net.Uri?) -> Unit)? = null
    private val pickFolder = registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        folderDone?.invoke(uri)
        folderDone = null
    }
    private var torrentDone: ((android.net.Uri?) -> Unit)? = null
    private val pickTorrent = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        torrentDone?.invoke(uri)
        torrentDone = null
    }

    /** The pickers point at this screen (the small share window may have taken them). */
    private fun hooks() {
        Torrents.launch = { done ->
            torrentDone = done
            try {
                // some files apps give torrent files no type of their own
                pickTorrent.launch(arrayOf("application/x-bittorrent", "application/octet-stream", "*/*"))
            } catch (_: Exception) {
                torrentDone = null
            }
        }
        Folders.launch = { done ->
            folderDone = done
            try {
                pickFolder.launch(null)
            } catch (_: Exception) {
                folderDone = null
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        hooks()
        // the look: light or dark (the settings, or the phone's)
        Ui.systemDark = (resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK) ==
            android.content.res.Configuration.UI_MODE_NIGHT_YES
        themedDark = Ui.dark
        if (themedDark) setTheme(R.style.Theme_Ezoo_Dark)
        val bar = if (themedDark) 0xFF1A1D33.toInt() else android.graphics.Color.WHITE
        enableEdgeToEdge(
            statusBarStyle = if (themedDark) SystemBarStyle.dark(bar) else SystemBarStyle.light(bar, bar),
            navigationBarStyle = if (themedDark) SystemBarStyle.dark(bar) else SystemBarStyle.light(bar, bar),
        )
        super.onCreate(savedInstanceState)
        askWhatIsNeeded()
        shared = linkOf(intent)
        setContent {
            EzooTheme {
                Shell(shared = shared, onSharedTaken = { shared = null })
            }
        }
    }

    override fun onResume() {
        super.onResume()
        hooks()
        // saving into the phone's folders: asked at the start; back with
        // it, what failed for want of it starts again
        Storage.check(this)
        Storage.retryDenied(this)
        visible = true
    }

    override fun onPause() {
        visible = false
        super.onPause()
    }

    companion object {
        /** The look the activity was made with (a change makes it again: the
         *  browser's pages follow the look only then). */
        var themedDark = false

        /** The app is on the screen (the updater may show Android's question). */
        @Volatile
        var visible = false
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        linkOf(intent)?.let { shared = it }
    }

    private fun linkOf(i: Intent?): String? {
        i?.getStringExtra(EXTRA_BROWSE)?.let { return BROWSE + it }
        val data = i?.data
        @Suppress("DEPRECATION")
        val stream = i?.getParcelableExtra<android.net.Uri>(Intent.EXTRA_STREAM)
        return when (i?.action) {
            // a torrent file shared from another app
            Intent.ACTION_SEND -> if (stream != null) Torrents.copy(this, stream) else Files.findLink(i.getStringExtra(Intent.EXTRA_TEXT))
            // a torrent file opened with the app, or a link
            Intent.ACTION_VIEW -> if (data != null && (data.scheme == "content" || data.scheme == "file")) Torrents.copy(this, data) else i.dataString
            else -> null
        }
    }

    private fun askWhatIsNeeded() {
        val want = mutableListOf<String>()
        if (Build.VERSION.SDK_INT <= 29) want += Manifest.permission.WRITE_EXTERNAL_STORAGE
        if (Build.VERSION.SDK_INT >= 33) want += Manifest.permission.POST_NOTIFICATIONS
        val missing = want.filter { ContextCompat.checkSelfPermission(this, it) != PackageManager.PERMISSION_GRANTED }
        if (missing.isNotEmpty()) askPermissions.launch(missing.toTypedArray())
    }
}

private enum class Page(val icon: String, val label: String) {
    Downloads("⬇️", "nav_downloads"), Browser("🌐", "nav_browser"), Torrent("🧲", "nav_torrent"), Settings("⚙️", "nav_settings")
}

/**
 * A link the add sheet opens with: whether it came from the clipboard, and
 * what the browser knows of it (the page it came from, its cookies, name,
 * size). [dialog]: a small window (a download the browser started);
 * [videoPage]: look for the video at once, with what the page played.
 */
data class Adding(
    val link: String,
    val fromClipboard: Boolean,
    val referer: String? = null,
    val cookies: String? = null,
    val userAgent: String? = null,
    val fileName: String? = null,
    val size: Long? = null,
    val dialog: Boolean = false,
    val videoPage: Boolean = false,
    /** Shared from another app or the browser: the link is shown, not edited. */
    val locked: Boolean = false,
    val media: List<Media> = emptyList(),
)

@Composable
private fun Shell(shared: String?, onSharedTaken: () -> Unit) {
    val ctx = LocalContext.current
    var page by remember { mutableStateOf(Page.Downloads) }
    var list by remember { mutableStateOf(emptyList<Download>()) }
    var adding by remember { mutableStateOf<Adding?>(null) }
    var shield by remember { mutableStateOf(false) }
    var about by remember { mutableStateOf(false) }
    var playlist by remember { mutableStateOf<PlaylistInfo?>(null) }
    val activity = LocalContext.current as ComponentActivity
    val browser = remember { Tabs(activity) { adding = it } }
    var visits by remember { mutableStateOf(false) }
    DisposableEffect(Unit) { onDispose { browser.destroy() } }
    // light <-> dark: the activity is made again in the new look
    LaunchedEffect(Ui.dark) { if (Ui.dark != MainActivity.themedDark) activity.recreate() }
    // updates: looked for by themselves (they can't be turned off)
    LaunchedEffect(Unit) { Updater.startAuto(ctx) }
    LaunchedEffect(page) { if (page == Page.Browser) browser.resume() else browser.pause() }

    // the list, fresh every half second while the screen shows
    LaunchedEffect(Unit) {
        while (true) {
            list = Download.parseList(Engine.list())
            delay(500)
        }
    }
    LaunchedEffect(shared) {
        if (shared != null) {
            if (shared.startsWith(BROWSE)) {
                // a web page: opened in the browser, where its files are
                adding = null
                page = Page.Browser
                browser.current.open(shared.removePrefix(BROWSE))
            } else {
                adding = Adding(shared, false, locked = true)
                page = Page.Downloads
            }
            onSharedTaken()
        }
    }
    EzooApp.engineError?.let { err ->
        LaunchedEffect(err) {
            Toast.makeText(ctx, L.t("engine_error", err), Toast.LENGTH_LONG).show()
        }
    }
    BackHandler(enabled = page != Page.Downloads && !shield && !about && !visits) { page = Page.Downloads }
    BackHandler(enabled = browser.fullscreen != null) { browser.exitFullscreen() }

    Box(Modifier.fillMaxSize()) {
    Column(Modifier.fillMaxSize().background(Ui.Page)) {
        UpdateBanner()
        Box(Modifier.weight(1f)) {
            when {
                shield -> ShieldSettings(onBack = { shield = false })
                about -> AboutScreen(onBack = { about = false })
                visits -> VisitsScreen(bookmarks = false, onBack = { visits = false }) {
                    visits = false
                    page = Page.Browser
                    browser.current.open(it)
                }
                page == Page.Downloads -> DownloadsScreen(list, torrentsOnly = false, onSettings = { page = Page.Settings })
                page == Page.Torrent -> DownloadsScreen(list, torrentsOnly = true, onSettings = { page = Page.Settings })
                page == Page.Browser -> BrowserScreen(browser, onShieldSettings = { shield = true }, onAdd = { adding = it })
                else -> SettingsScreen(onShield = { shield = true }, onAbout = { about = true }, onHistory = { visits = true })
            }
            if (!shield && !about && !visits && (page == Page.Downloads || page == Page.Torrent)) {
                Box(
                    Modifier
                        .align(Alignment.BottomEnd)
                        .padding(22.dp)
                        .size(64.dp)
                        .shadow(10.dp, RoundedCornerShape(20.dp), ambientColor = Ui.Violet, spotColor = Ui.Violet)
                        .clip(RoundedCornerShape(20.dp))
                        .background(Ui.Gradient)
                        .clickable { adding = Adding(clipboardLink(ctx) ?: "", clipboardLink(ctx) != null) },
                    contentAlignment = Alignment.Center,
                ) { Text("+", color = Color.White, fontSize = 34.sp, fontWeight = FontWeight.Bold) }
            }
        }
        if (browser.fullscreen == null) BottomBar(page) { shield = false; about = false; visits = false; page = it }
    }

    // a video of the page in full screen (its own player)
    browser.fullscreen?.let { v ->
        AndroidView(
            factory = {
                (v.parent as? android.view.ViewGroup)?.removeView(v)
                android.widget.FrameLayout(it).apply {
                    setBackgroundColor(android.graphics.Color.BLACK)
                    addView(v, android.widget.FrameLayout.LayoutParams(-1, -1))
                }
            },
            modifier = Modifier.fillMaxSize(),
        )
    }
    }
    // the system bars go away while a video is in full screen
    val view = androidx.compose.ui.platform.LocalView.current
    LaunchedEffect(browser.fullscreen) {
        val bars = androidx.core.view.WindowCompat.getInsetsController(activity.window, view)
        if (browser.fullscreen != null) {
            bars.systemBarsBehavior = androidx.core.view.WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            bars.hide(androidx.core.view.WindowInsetsCompat.Type.systemBars())
        } else {
            bars.show(androidx.core.view.WindowInsetsCompat.Type.systemBars())
        }
    }

    SupportDialog()
    WhatsNewDialog()
    StorageDialog(LocalContext.current)

    adding?.let { a ->
        AddSheet(
            first = a,
            onClose = { adding = null },
            onPlaylist = { playlist = it; page = Page.Downloads },
            onBrowse = { link -> adding = null; page = Page.Browser; browser.current.open(link) },
        )
    }
    // a playlist's videos and quality (full screen)
    playlist?.let { p -> PlaylistScreen(p, onClose = { playlist = null }) }
}

@Composable
private fun BottomBar(page: Page, onPick: (Page) -> Unit) {
    Column(Modifier.fillMaxWidth().background(Ui.Card)) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Ui.Line))
        Row(
            // in the browser: a slim bar (icons only), the page gets the room
            Modifier.fillMaxWidth().navigationBarsPadding().height(if (page == Page.Browser) 46.dp else 72.dp),
            horizontalArrangement = Arrangement.SpaceAround,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Page.entries.forEach { p ->
                val on = p == page
                Column(
                    Modifier.weight(1f).fillMaxHeight().clickable { onPick(p) },
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    if (page == Page.Browser) {
                        Text(p.icon, fontSize = 19.sp, modifier = Modifier.alpha(if (on) 1f else 0.55f))
                    } else {
                        Text(p.icon, fontSize = 22.sp)
                        Text(L.t(p.label), fontSize = 13.sp, fontWeight = FontWeight.Bold, color = if (on) Ui.Violet else Ui.Muted)
                    }
                }
            }
        }
    }
}

@Composable
fun TopBar(title: String, actions: @Composable () -> Unit = {}) {
    Column(Modifier.fillMaxWidth().background(Ui.Card).statusBarsPadding()) {
        Row(
            Modifier.fillMaxWidth().height(62.dp).padding(horizontal = 18.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(title, fontWeight = FontWeight.ExtraBold, fontSize = 22.sp, color = Ui.Ink, modifier = Modifier.weight(1f))
            actions()
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(Ui.Line))
    }
}

@Composable
fun SquareButton(onClick: () -> Unit, content: @Composable () -> Unit) {
    Box(
        Modifier.size(38.dp).clip(RoundedCornerShape(12.dp)).background(Ui.Soft).clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { content() }
}

private enum class Tab(val label: String) { All("tab_all"), Running("tab_running"), Done("tab_done"), Video("video"), Torrent("nav_torrent") }

@Composable
private fun DownloadsScreen(list: List<Download>, torrentsOnly: Boolean, onSettings: () -> Unit) {
    var tab by remember { mutableStateOf(Tab.All) }
    var searching by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var menu by remember { mutableStateOf(false) }
    // the finished ones off the list at once: 1 = the list only, 2 = with their files
    var clearDone by remember { mutableStateOf(0) }
    val ctx = LocalContext.current
    BackHandler(enabled = searching) { searching = false; query = "" }

    Column(Modifier.fillMaxSize()) {
        TopBar(if (torrentsOnly) L.t("nav_torrent") else L.t("nav_downloads")) {
            // "Wi-Fi only": one tap on, one tap off
            Text(
                "📶 " + L.t("wifi_short"),
                color = if (WifiOnly.on) Color.White else Ui.Label, fontWeight = FontWeight.ExtraBold, fontSize = 13.sp,
                modifier = Modifier
                    .clip(RoundedCornerShape(19.dp))
                    .background(if (WifiOnly.on) Ui.Violet else Ui.Soft)
                    .clickable {
                        WifiOnly.set(!WifiOnly.on)
                        Toast.makeText(ctx, if (WifiOnly.on) L.t("wifi_on_toast") else L.t("wifi_off_toast"), Toast.LENGTH_SHORT).show()
                    }
                    .padding(horizontal = 12.dp, vertical = 9.dp),
            )
            SquareButton({ searching = !searching; if (!searching) query = "" }) { Text("🔍", fontSize = 18.sp) }
            Box {
                SquareButton({ menu = true }) { Text("⚙️", fontSize = 18.sp) }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, containerColor = Ui.Card) {
                    DropdownMenuItem(text = { Text(L.t("resume_all")) }, onClick = {
                        menu = false
                        Engine.startAll()
                        DownloadService.start(ctx)
                    })
                    DropdownMenuItem(text = { Text(L.t("pause_all")) }, onClick = { menu = false; Engine.pauseAll() })
                    DropdownMenuItem(text = { Text(L.t("clear_done")) }, onClick = { menu = false; clearDone = 1 })
                    DropdownMenuItem(text = { Text(L.t("clear_done_files"), color = Ui.Red) }, onClick = { menu = false; clearDone = 2 })
                    DropdownMenuItem(text = { Text(L.t("nav_settings")) }, onClick = { menu = false; onSettings() })
                }
            }
        }
        if (clearDone != 0) {
            val done = list.filter { it.completed && (!torrentsOnly || it.torrent) }
            val files = clearDone == 2
            AlertDialog(
                onDismissRequest = { clearDone = 0 },
                containerColor = Ui.Card,
                title = { Text(if (files) L.t("clear_done_files") else L.t("clear_done"), color = Ui.Ink, fontWeight = FontWeight.ExtraBold) },
                text = {
                    Text(
                        if (done.isEmpty()) L.t("clear_done_none") else L.t(if (files) "clear_done_files_q" else "clear_done_q", done.size),
                        color = Ui.Label,
                    )
                },
                confirmButton = {
                    if (done.isNotEmpty()) TextButton(onClick = {
                        done.forEach { Engine.remove(it.id, files) }
                        clearDone = 0
                    }) { Text(L.t("clear"), color = Ui.Red, fontWeight = FontWeight.Bold) }
                },
                dismissButton = { TextButton(onClick = { clearDone = 0 }) { Text(L.t("cancel"), color = Ui.Muted) } },
            )
        }
        if (WifiOnly.blocked) {
            Text(
                "⏸ " + L.t("wifi_banner"),
                color = Color(0xFF8A5A00), fontWeight = FontWeight.Bold, fontSize = 14.sp,
                modifier = Modifier
                    .padding(start = 12.dp, end = 12.dp, top = 10.dp)
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .background(Color(0xFFFFF4E0))
                    .padding(horizontal = 12.dp, vertical = 10.dp),
            )
        }
        if (searching) {
            Field(query, { query = it }, placeholder = L.t("search_name"), ltr = false, modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp))
        }
        if (!torrentsOnly) {
            Row(
                Modifier.horizontalScroll(rememberScrollState()).padding(start = 14.dp, end = 14.dp, top = 12.dp, bottom = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Tab.entries.forEach { t ->
                    val on = t == tab
                    Text(
                        L.t(t.label),
                        modifier = Modifier
                            .clip(RoundedCornerShape(20.dp))
                            .background(if (on) Ui.Violet else Ui.Chip)
                            .clickable { tab = t }
                            .padding(horizontal = 16.dp, vertical = 5.dp),
                        color = if (on) Color.White else Ui.Label,
                        fontWeight = FontWeight.Bold,
                        fontSize = 15.sp,
                    )
                }
            }
        }
        // playlists: one card each (their videos are inside, not in the list)
        val grouped = Playlists.grouped()
        val byId = list.associateBy { it.id }
        val cards = if (torrentsOnly || tab == Tab.Done || tab == Tab.Torrent || query.isNotBlank()) emptyList()
        else Playlists.groups.filter { g ->
            tab != Tab.Running || g.preparing > 0 || g.ids.any { byId[it]?.let { d -> d.running || d.queued } == true }
        }
        val shown = list.filter { it.id !in grouped || tab == Tab.Done || query.isNotBlank() }.filter {
            val inTab = if (torrentsOnly) it.torrent else when (tab) {
                Tab.All -> true
                Tab.Running -> it.running || it.queued
                Tab.Done -> it.completed
                Tab.Video -> it.category == "Video"
                Tab.Torrent -> it.torrent
            }
            inTab && (query.isBlank() || it.name.contains(query.trim(), ignoreCase = true))
        }
        if (shown.isEmpty() && cards.isEmpty()) {
            Box(Modifier.fillMaxSize().padding(32.dp), contentAlignment = Alignment.Center) {
                Text(
                    if (torrentsOnly) L.t("empty_torrent")
                    else L.t("empty"),
                    color = Ui.Muted, textAlign = TextAlign.Center, fontSize = 15.sp,
                )
            }
        } else {
            LazyColumn(contentPadding = PaddingValues(top = 4.dp, bottom = 100.dp)) {
                items(cards, key = { it.id }) { g -> PlaylistCard(g, byId) }
                items(shown, key = { it.id }) { d -> DownloadRow(d) }
            }
        }
    }
}

fun clipboardLink(ctx: Context): String? {
    val cm = ctx.getSystemService(ClipboardManager::class.java) ?: return null
    val clip = try { cm.primaryClip } catch (_: Exception) { null } ?: return null
    if (clip.itemCount == 0) return null
    return Files.findLink(clip.getItemAt(0).coerceToText(ctx)?.toString())
}

fun kindIcon(category: String, torrent: Boolean = false): Pair<String, Color> = when {
    torrent -> "🧲" to Color(0xFFECFDF3)
    category == "Video" -> "🎬" to Color(0xFFFDE7E7)
    category == "Music" -> "🎵" to Color(0xFFFFF4E0)
    category == "Compressed" -> "📦" to Color(0xFFE6F0FF)
    category == "Programs" -> "💿" to Color(0xFFECFDF3)
    category == "Documents" -> "📄" to Color(0xFFE6F0FF)
    category == "Images" -> "🖼️" to Color(0xFFF2ECFF)
    else -> "📁" to Color(0xFFF0F1F8)
}

fun kindName(category: String): String = L.t("cat_" + category).let { if (it.startsWith("cat_")) L.t("cat_General") else it }

private fun statusText(d: Download): String = d.clip?.let { "✂ $it · " }.orEmpty() + when {
    WifiOnly.waits(d) -> "📶 " + L.t("wifi_waiting") + if (d.done > 0) " · " + Format.progressLine(d.done, d.total, 0, null) else ""
    d.waiting -> L.t("st_waiting_net")
    d.completed -> "${L.t("st_done")} · ${Format.size(d.total ?: d.done)} · ${kindName(d.category)}"
    Storage.deniedError(d) -> "📁 " + L.t("storage_failed")
    d.failed -> L.t("st_failed") + " · " + (d.error ?: "")
    d.status == "Downloading" && d.torrent ->
        listOfNotNull(L.t("nav_torrent"), L.t("sources", d.connections).takeIf { d.connections > 0 }, Format.speed(d.speed).takeIf { d.speed > 0 })
            .joinToString(" · ")
    // a part of a video: its size is not known before, but how far it is
    d.status == "Downloading" && d.clip != null && (d.total ?: 0L) <= 0L ->
        "${(d.fraction * 100).toInt()}% · " + Format.progressLine(d.done, null, d.speed, null)
    d.status == "Downloading" -> Format.progressLine(d.done, d.total, d.speed, d.eta)
    d.status == "Connecting" -> L.t("st_connecting")
    d.status == "Queued" -> L.t("st_queued")
    d.status == "Assembling" -> L.t("st_assembling")
    else -> L.t("st_paused") + if (d.done > 0) " · " + Format.progressLine(d.done, d.total, 0, null) else ""
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun DownloadRow(d: Download) {
    val ctx = LocalContext.current
    var menu by remember { mutableStateOf(false) }
    // a torrent's files: which ones to get
    var files by remember { mutableStateOf(false) }
    if (files) TorrentFilesDialog(d.id) { files = false }
    fun open() {
        val i = Files.openIntent(ctx, d.path)
        if (i == null) {
            Toast.makeText(ctx, L.t("file_missing"), Toast.LENGTH_SHORT).show()
            return
        }
        try {
            ctx.startActivity(Intent.createChooser(i, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        } catch (_: Exception) {
            Toast.makeText(ctx, L.t("no_app"), Toast.LENGTH_SHORT).show()
        }
    }
    fun resume() {
        // failed for want of the permission to save: ask for it first
        if (Storage.deniedError(d) && !Storage.granted(ctx)) {
            Storage.asking = true
            return
        }
        if (WifiOnly.blocked) {
            Toast.makeText(ctx, L.t("wifi_banner"), Toast.LENGTH_SHORT).show()
            WifiOnly.hold(d.id)
            return
        }
        if (d.failed) Engine.restart(d.id) else Engine.start(d.id)
        DownloadService.start(ctx)
    }
    Box(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 6.dp)
            .shadow(1.dp, RoundedCornerShape(18.dp))
            .clip(RoundedCornerShape(18.dp))
            .background(Ui.Card)
            .combinedClickable(onClick = { if (d.completed) open() else { menu = true } }, onLongClick = { menu = true }),
    ) {
        Row(Modifier.padding(horizontal = 14.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            val (emoji, bg0) = kindIcon(d.category, d.torrent)
            val bg = Ui.tint(bg0)
            Box(Modifier.size(46.dp).clip(RoundedCornerShape(13.dp)).background(bg), contentAlignment = Alignment.Center) {
                Text(emoji, fontSize = 22.sp)
            }
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(
                    d.shownName,
                    fontWeight = FontWeight.Bold,
                    fontSize = 16.sp,
                    color = Ui.Ink,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    style = TextStyle(textDirection = TextDirection.Content),
                )
                Text(
                    statusText(d),
                    color = if (d.failed) Ui.Red else Ui.Muted,
                    fontSize = 13.sp,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                if (!d.completed) {
                    Spacer(Modifier.height(7.dp))
                    ProgressBar(d)
                }
            }
            Spacer(Modifier.width(12.dp))
            SquareButton({
                when {
                    d.running || d.queued -> Engine.pause(d.id)
                    d.completed -> open()
                    else -> resume()
                }
            }) {
                when {
                    d.running || d.queued -> PauseGlyph()
                    d.completed -> Text("↗", fontSize = 18.sp, color = Ui.Ink, fontWeight = FontWeight.Bold)
                    d.failed -> Icon(Icons.Filled.Refresh, L.t("retry"), tint = Ui.Ink)
                    else -> Icon(Icons.Filled.PlayArrow, L.t("resume"), tint = Ui.Ink)
                }
            }
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, containerColor = Ui.Card) {
            if (d.completed) DropdownMenuItem(text = { Text(L.t("open")) }, onClick = { menu = false; open() })
            if (d.running || d.queued) DropdownMenuItem(text = { Text(L.t("pause")) }, onClick = { menu = false; Engine.pause(d.id) })
            if (d.paused) DropdownMenuItem(text = { Text(L.t("resume")) }, onClick = { menu = false; resume() })
            if (d.failed || d.completed) DropdownMenuItem(text = { Text(L.t("download_again")) }, onClick = {
                menu = false
                Engine.restart(d.id)
                DownloadService.start(ctx)
            })
            if (d.failed && d.error != null) DropdownMenuItem(text = { Text(L.t("reason", d.error), fontSize = 13.sp, color = Ui.Muted) }, onClick = { menu = false })
            if (d.completed) DropdownMenuItem(text = { Text(L.t("share")) }, onClick = {
                menu = false
                if (!FileActions.share(ctx, d.path)) Toast.makeText(ctx, L.t("file_missing"), Toast.LENGTH_SHORT).show()
            })
            if (d.torrent && !d.completed) DropdownMenuItem(text = { Text(L.t("torrent_files")) }, onClick = { menu = false; files = true })
            DropdownMenuItem(text = { Text(L.t("remove")) }, onClick = { menu = false; Engine.remove(d.id, false) })
            DropdownMenuItem(text = { Text(L.t("remove_file"), color = Ui.Red) }, onClick = { menu = false; Engine.remove(d.id, true) })
        }
    }
}

@Composable
private fun ProgressBar(d: Download) {
    val unknown = (d.running && (d.total == null || d.total == 0L) && d.fraction <= 0f) || d.status == "Connecting"
    Box(Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(4.dp)).background(Ui.Track)) {
        val frac = if (unknown) 0.15f else d.progress
        if (frac > 0f) {
            Box(
                Modifier
                    .fillMaxWidth(frac)
                    .fillMaxHeight()
                    .clip(RoundedCornerShape(4.dp))
                    .then(if (d.running || d.queued) Modifier.background(Ui.Bar) else Modifier.background(Color(0xFFA9ADC9))),
            )
        }
    }
}

@Composable
private fun PauseGlyph() {
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        Box(Modifier.size(width = 4.dp, height = 14.dp).background(Ui.Ink, RoundedCornerShape(1.dp)))
        Box(Modifier.size(width = 4.dp, height = 14.dp).background(Ui.Ink, RoundedCornerShape(1.dp)))
    }
}

/** A text box like the sketches': light, rounded, a thin line around. */
@Composable
fun Field(
    value: String,
    onChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    placeholder: String = "",
    ltr: Boolean = true,
    readOnly: Boolean = false,
    trailing: @Composable (() -> Unit)? = null,
) {
    Row(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(if (readOnly) Ui.Soft else Ui.Field)
            .border(1.dp, Ui.FieldLine, RoundedCornerShape(12.dp))
            .padding(start = 12.dp, end = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.weight(1f).padding(vertical = 11.dp)) {
            if (value.isEmpty() && placeholder.isNotEmpty()) Text(placeholder, color = Ui.Muted, fontSize = 15.sp)
            BasicTextField(
                value = value,
                onValueChange = onChange,
                singleLine = true,
                readOnly = readOnly,
                enabled = !readOnly,
                textStyle = TextStyle(
                    fontSize = 15.sp, color = if (readOnly) Ui.Muted else Ui.Ink, fontFamily = Ui.Cairo,
                    textDirection = if (ltr) TextDirection.Ltr else TextDirection.Content,
                ),
                modifier = Modifier.fillMaxWidth(),
            )
        }
        trailing?.invoke()
    }
}

@Composable
private fun SettingsScreen(onShield: () -> Unit, onAbout: () -> Unit, onHistory: () -> Unit) {
    val ctx = LocalContext.current
    var ytdlp by remember { mutableStateOf("…") }
    LaunchedEffect(Unit) {
        ytdlp = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Video.ytdlpVersion() }
    }
    val version = try {
        ctx.packageManager.getPackageInfo(ctx.packageName, 0).versionName ?: ""
    } catch (_: Exception) {
        ""
    }
    var st by remember { mutableStateOf(Folders.settings()) }
    fun save(dir: String? = null, cat: Boolean = st.optBoolean("categoryFolders", true), conn: Int = st.optInt("connections", 8), max: Int = st.optInt("maxActive", 0)) {
        val err = Engine.setSettings(dir, cat, conn, max)
        if (err != null) Toast.makeText(ctx, L.t("not_saved", err), Toast.LENGTH_LONG).show()
        st = Folders.settings()
    }
    Column(Modifier.fillMaxSize()) {
        TopBar(L.t("nav_settings"))
        Column(Modifier.verticalScroll(rememberScrollState()).padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.clickable(onClick = onShield)) {
                SettingCard("🛡", L.t("adblock_browser"), L.t("adblock_browser_sub", "%,d".format(Shield.adsBlocked)))
            }
            LanguageCard()
            AppearanceCard()
            Box(Modifier.clickable { Folders.pick(ctx) { save(dir = it) } }) {
                SettingCard("📁", L.t("save_folder_tap"), Folders.show(st.optString("dir")))
            }
            val default = EzooApp.downloadRoot().path
            if (st.optString("dir") != default) {
                Text(
                    L.t("default_folder"),
                    color = Ui.Violet, fontWeight = FontWeight.Bold, fontSize = 14.sp,
                    modifier = Modifier.clip(RoundedCornerShape(8.dp)).clickable { save(dir = default) }.padding(horizontal = 8.dp, vertical = 4.dp),
                )
            }
            OptionCard("🗂", L.t("cat_folders"), L.t("cat_folders_sub")) {
                androidx.compose.material3.Switch(
                    checked = st.optBoolean("categoryFolders", true),
                    onCheckedChange = { save(cat = it) },
                    colors = androidx.compose.material3.SwitchDefaults.colors(checkedTrackColor = Ui.Violet, checkedThumbColor = Color.White),
                )
            }
            OptionCard("📶", L.t("wifi_only"), L.t("wifi_only_sub")) {
                androidx.compose.material3.Switch(
                    checked = WifiOnly.on,
                    onCheckedChange = { WifiOnly.set(it) },
                    colors = androidx.compose.material3.SwitchDefaults.colors(checkedTrackColor = Ui.Violet, checkedThumbColor = Color.White),
                )
            }
            FloatingCard()
            Choices("⚡", L.t("conn_per_file"), listOf(1, 2, 4, 8, 16, 32), st.optInt("connections", 8), { "$it" }) { save(conn = it) }
            // 1: one after the other, each starting when the one before is done
            Choices("⬇️", L.t("at_once"), listOf(1, 2, 3, 5, 0), st.optInt("maxActive", 0), {
                when (it) { 0 -> L.t("no_limit"); 1 -> L.t("one_by_one"); else -> "$it" }
            }) { save(max = it) }
            // all downloads together, at most this fast (KB/s)
            Choices("🐢", L.t("speed_limit"), listOf(0, 128, 256, 512, 1024, 2048, 5120), st.optInt("speedLimit", 0), {
                when {
                    it == 0 -> L.t("no_limit")
                    it >= 1024 -> L.t("per_second", "${it / 1024} MB")
                    else -> L.t("per_second", "$it KB")
                }
            }) {
                val err = Engine.setSpeedLimit(it)
                if (err != null) Toast.makeText(ctx, L.t("not_saved", err), Toast.LENGTH_LONG).show()
                st = Folders.settings()
            }
            Box(Modifier.clickable(onClick = onHistory)) {
                SettingCard("🕘", L.t("history"), L.t("history_sub", Web.history.size) + if (L.rtl) " ‹" else " ›")
            }
            OptionCard("🖥", L.t("desktop_default"), L.t("desktop_default_sub")) {
                androidx.compose.material3.Switch(
                    checked = Web.desktopDefault,
                    onCheckedChange = { Web.pickDesktopDefault(it) },
                    colors = androidx.compose.material3.SwitchDefaults.colors(checkedTrackColor = Ui.Violet, checkedThumbColor = Color.White),
                )
            }
            UpdateCard()
            SettingCard("🎬", L.t("videos"), "yt-dlp $ytdlp")
            Box(Modifier.clickable(onClick = onAbout)) {
                SettingCard("ℹ️", L.t("about"), L.t("about_sub") + if (L.rtl) " ‹" else " ›")
            }
            Spacer(Modifier.height(90.dp))
        }
    }
}

/** A new version waits: it stays on top until it is installed. */
@Composable
private fun UpdateBanner() {
    val ctx = LocalContext.current
    val s = Updater.state
    if (s !is Updater.State.Ready) return
    Row(
        Modifier
            .fillMaxWidth()
            .background(Ui.Gradient)
            .statusBarsPadding()
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("⬆ " + L.t("upd_ready", s.version), color = Color.White, fontWeight = FontWeight.Bold, fontSize = 14.sp, modifier = Modifier.weight(1f))
        Text(
            L.t("upd_install"),
            color = Ui.Violet, fontWeight = FontWeight.ExtraBold, fontSize = 14.sp,
            modifier = Modifier.clip(RoundedCornerShape(10.dp)).background(Color.White).clickable { Updater.install(ctx, s.apk, s.version) }
                .padding(horizontal = 12.dp, vertical = 6.dp),
        )
    }
}

@Composable
private fun UpdateCard() {
    val ctx = LocalContext.current
    val s = Updater.state
    val line = when (s) {
        Updater.State.Idle -> L.t("version", Updater.current(ctx))
        Updater.State.Checking -> L.t("upd_checking")
        is Updater.State.Latest -> L.t("upd_latest", s.version)
        is Updater.State.Downloading -> L.t("upd_downloading", s.version, if (s.permille >= 0) "${s.permille / 10}%" else "")
        is Updater.State.Ready -> L.t("upd_ready", s.version)
        Updater.State.Installing -> L.t("upd_installing")
        is Updater.State.Failed -> L.t("upd_failed", s.why)
    }
    OptionCard("⬆️", L.t("upd_title"), line) {
        val busy = s is Updater.State.Checking || s is Updater.State.Downloading || s is Updater.State.Installing
        Text(
            if (s is Updater.State.Ready) L.t("upd_install") else L.t("upd_check"),
            color = if (busy) Ui.Muted else Ui.Violet, fontWeight = FontWeight.ExtraBold, fontSize = 14.sp,
            modifier = Modifier.clip(RoundedCornerShape(8.dp)).clickable(enabled = !busy) { Updater.check(ctx) }.padding(8.dp),
        )
    }
}

@Composable
private fun AppearanceCard() {
    Column(
        Modifier
            .fillMaxWidth()
            .shadow(1.dp, RoundedCornerShape(18.dp))
            .clip(RoundedCornerShape(18.dp))
            .background(Ui.Card)
            .padding(14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(46.dp).clip(RoundedCornerShape(13.dp)).background(Ui.Soft), contentAlignment = Alignment.Center) {
                Text("🎨", fontSize = 22.sp)
            }
            Spacer(Modifier.width(12.dp))
            Text(L.t("appearance"), fontWeight = FontWeight.Bold, fontSize = 16.sp, color = Ui.Ink)
        }
        Spacer(Modifier.height(10.dp))
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf("theme_system", "theme_light", "theme_dark").forEachIndexed { i, key ->
                val on = Ui.mode == i
                Text(
                    L.t(key),
                    modifier = Modifier
                        .clip(RoundedCornerShape(20.dp))
                        .background(if (on) Ui.Violet else Ui.Chip)
                        .clickable { Ui.pickMode(i) }
                        .padding(horizontal = 16.dp, vertical = 5.dp),
                    color = if (on) Color.White else Ui.Label,
                    fontWeight = FontWeight.Bold,
                    fontSize = 15.sp,
                )
            }
        }
        Spacer(Modifier.height(12.dp))
        Text(L.t("accent"), color = Ui.Label, fontWeight = FontWeight.Bold, fontSize = 14.sp)
        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Ui.ACCENTS.forEachIndexed { i, (a, b) ->
                val on = Ui.accent == i
                Box(
                    Modifier
                        .size(40.dp)
                        .clip(RoundedCornerShape(20.dp))
                        .background(androidx.compose.ui.graphics.Brush.linearGradient(listOf(Color(a), Color(b))))
                        .clickable { Ui.pickAccent(i) },
                    contentAlignment = Alignment.Center,
                ) { if (on) Text("✓", color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 18.sp) }
            }
        }
    }
}

@Composable
private fun LanguageCard() {
    val ctx = LocalContext.current
    Column(
        Modifier
            .fillMaxWidth()
            .shadow(1.dp, RoundedCornerShape(18.dp))
            .clip(RoundedCornerShape(18.dp))
            .background(Ui.Card)
            .padding(14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(46.dp).clip(RoundedCornerShape(13.dp)).background(Ui.Soft), contentAlignment = Alignment.Center) {
                Text("🌍", fontSize = 22.sp)
            }
            Spacer(Modifier.width(12.dp))
            Text(L.t("language"), fontWeight = FontWeight.Bold, fontSize = 16.sp, color = Ui.Ink)
        }
        Spacer(Modifier.height(10.dp))
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            L.NAMES.forEach { (code, name) ->
                val on = code == L.lang
                Text(
                    name,
                    modifier = Modifier
                        .clip(RoundedCornerShape(20.dp))
                        .background(if (on) Ui.Violet else Ui.Chip)
                        .clickable { L.set(ctx, code) }
                        .padding(horizontal = 16.dp, vertical = 5.dp),
                    color = if (on) Color.White else Ui.Label,
                    fontWeight = FontWeight.Bold,
                    fontSize = 15.sp,
                )
            }
        }
    }
}

@Composable
private fun OptionCard(icon: String, title: String, sub: String, end: @Composable () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .shadow(1.dp, RoundedCornerShape(18.dp))
            .clip(RoundedCornerShape(18.dp))
            .background(Ui.Card)
            .padding(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(46.dp).clip(RoundedCornerShape(13.dp)).background(Ui.Soft), contentAlignment = Alignment.Center) {
            Text(icon, fontSize = 22.sp)
        }
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(title, fontWeight = FontWeight.Bold, fontSize = 16.sp, color = Ui.Ink)
            Text(sub, color = Ui.Muted, fontSize = 13.sp)
        }
        end()
    }
}

@Composable
private fun Choices(icon: String, title: String, values: List<Int>, now: Int, label: (Int) -> String, onPick: (Int) -> Unit) {
    Column(
        Modifier
            .fillMaxWidth()
            .shadow(1.dp, RoundedCornerShape(18.dp))
            .clip(RoundedCornerShape(18.dp))
            .background(Ui.Card)
            .padding(14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(46.dp).clip(RoundedCornerShape(13.dp)).background(Ui.Soft), contentAlignment = Alignment.Center) {
                Text(icon, fontSize = 22.sp)
            }
            Spacer(Modifier.width(12.dp))
            Text(title, fontWeight = FontWeight.Bold, fontSize = 16.sp, color = Ui.Ink)
        }
        Spacer(Modifier.height(10.dp))
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            values.forEach { v ->
                val on = v == now
                Text(
                    label(v),
                    modifier = Modifier
                        .clip(RoundedCornerShape(20.dp))
                        .background(if (on) Ui.Violet else Ui.Chip)
                        .clickable { onPick(v) }
                        .padding(horizontal = 16.dp, vertical = 5.dp),
                    color = if (on) Color.White else Ui.Label,
                    fontWeight = FontWeight.Bold,
                    fontSize = 15.sp,
                )
            }
        }
    }
}

@Composable
private fun SettingCard(icon: String, title: String, sub: String) {
    Row(
        Modifier
            .fillMaxWidth()
            .shadow(1.dp, RoundedCornerShape(18.dp))
            .clip(RoundedCornerShape(18.dp))
            .background(Ui.Card)
            .padding(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(46.dp).clip(RoundedCornerShape(13.dp)).background(Ui.Soft), contentAlignment = Alignment.Center) {
            Text(icon, fontSize = 22.sp)
        }
        Spacer(Modifier.width(12.dp))
        Column {
            Text(title, fontWeight = FontWeight.Bold, fontSize = 16.sp, color = Ui.Ink)
            Text(sub, color = Ui.Muted, fontSize = 13.sp)
        }
    }
}

/** "The floating icon when a link is shared": on / off, and Android's permission. */
@Composable
private fun FloatingCard() {
    val ctx = LocalContext.current
    var allowed by remember { mutableStateOf(Bubble.allowed(ctx)) }
    // back from Android's settings: look again
    val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val obs = androidx.lifecycle.LifecycleEventObserver { _, e ->
            if (e == androidx.lifecycle.Lifecycle.Event.ON_RESUME) allowed = Bubble.allowed(ctx)
        }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
    val sub = when {
        !Web.floating -> L.t("floating_sub")
        allowed -> L.t("floating_sub")
        else -> L.t("floating_allow")
    }
    Box(Modifier.clickable(enabled = Web.floating && !allowed) { Bubble.askPermission(ctx) }) {
        OptionCard("🫧", L.t("floating"), sub) {
            androidx.compose.material3.Switch(
                checked = Web.floating,
                onCheckedChange = {
                    Web.pickFloating(it)
                    if (it && !Bubble.allowed(ctx)) Bubble.askPermission(ctx)
                },
                colors = androidx.compose.material3.SwitchDefaults.colors(checkedTrackColor = Ui.Violet, checkedThumbColor = Color.White),
            )
        }
    }
}

/** A shared link to open in the browser (a web page, not a file). */
const val EXTRA_BROWSE = "com.ezoo.download.BROWSE"
private const val BROWSE = "browse:"

/** A torrent's files: the ones to get (the others are not saved). */
@Composable
private fun TorrentFilesDialog(id: Long, onDone: () -> Unit) {
    data class TFile(val index: Int, val path: String, val size: Long, val done: Long)
    var list by remember { mutableStateOf<List<TFile>?>(null) }
    val chosen = remember { androidx.compose.runtime.mutableStateMapOf<Int, Boolean>() }
    LaunchedEffect(id) {
        // a magnet link: its file list comes a moment after it starts
        repeat(30) {
            val a = try { org.json.JSONArray(Engine.torrentFiles(id)) } catch (_: Exception) { org.json.JSONArray() }
            if (a.length() > 0) {
                list = List(a.length()) { i ->
                    val o = a.getJSONObject(i)
                    chosen[o.getInt("index")] = o.optBoolean("selected", true)
                    TFile(o.getInt("index"), o.optString("path"), o.optLong("size"), o.optLong("done"))
                }
                return@LaunchedEffect
            }
            kotlinx.coroutines.delay(1000)
        }
        list = emptyList()
    }
    AlertDialog(
        onDismissRequest = onDone,
        containerColor = Ui.Card,
        title = { Text(L.t("torrent_files"), color = Ui.Ink, fontWeight = FontWeight.ExtraBold) },
        text = {
            val l = list
            when {
                l == null -> Text(L.t("torrent_files_wait"), color = Ui.Muted)
                l.isEmpty() -> Text(L.t("torrent_files_none"), color = Ui.Muted)
                else -> Column {
                    Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                        Text(L.t("select_all"), color = Ui.Violet, fontWeight = FontWeight.Bold, modifier = Modifier.clickable { l.forEach { chosen[it.index] = true } })
                        Text(L.t("select_none"), color = Ui.Violet, fontWeight = FontWeight.Bold, modifier = Modifier.clickable { l.forEach { chosen[it.index] = false } })
                    }
                    LazyColumn(Modifier.heightIn(max = 380.dp).padding(top = 6.dp)) {
                        items(l, key = { it.index }) { f ->
                            Row(
                                Modifier.fillMaxWidth().clickable { chosen[f.index] = chosen[f.index] != true }.padding(vertical = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Checkbox(
                                    checked = chosen[f.index] == true,
                                    onCheckedChange = { chosen[f.index] = it },
                                    colors = CheckboxDefaults.colors(checkedColor = Ui.Violet),
                                )
                                Column(Modifier.weight(1f)) {
                                    Text(f.path.substringAfterLast('/'), color = Ui.Ink, fontSize = 14.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                                    Text(
                                        Format.size(f.size) + if (f.done > 0) " · ${(f.done * 100 / f.size.coerceAtLeast(1))}%" else "",
                                        color = Ui.Muted, fontSize = 12.sp,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            val l = list
            TextButton(onClick = {
                if (!l.isNullOrEmpty()) {
                    val on = l.filter { chosen[it.index] == true }.map { it.index }
                    // all of them: no choice kept (new files of it come too)
                    Engine.torrentSelect(id, if (on.size == l.size || on.isEmpty()) "" else on.joinToString(","))
                }
                onDone()
            }) { Text(L.t("done"), color = Ui.Violet, fontWeight = FontWeight.Bold) }
        },
        dismissButton = { TextButton(onClick = onDone) { Text(L.t("cancel"), color = Ui.Muted) } },
    )
}
