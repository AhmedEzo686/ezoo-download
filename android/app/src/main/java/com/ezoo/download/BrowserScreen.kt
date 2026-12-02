package com.ezoo.download

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import android.view.ViewGroup
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.TextButton
import androidx.compose.runtime.key
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

private enum class Panel { None, Menu, Tabs, History, Bookmarks }

private val PrivateBar = Color(0xFF221D40)
private val PrivateSoft = Color(0xFF2F2A55)
private val PrivateText = Color(0xFFB9B3E6)

@Composable
fun BrowserScreen(tabs: Tabs, onShieldSettings: () -> Unit, onAdd: (Adding) -> Unit) {
    val ctx = LocalContext.current
    val b = tabs.current
    var editing by remember { mutableStateOf(false) }
    var typed by remember { mutableStateOf("") }
    var shieldMenu by remember { mutableStateOf(false) }
    var panel by remember { mutableStateOf(Panel.None) }
    var finding by remember { mutableStateOf(false) }
    var findText by remember { mutableStateOf("") }
    var textSize by remember { mutableStateOf(false) }
    val focus = LocalFocusManager.current
    val priv = b.incognito
    val barBg = if (priv) PrivateBar else Ui.Card
    val fieldBg = if (priv) PrivateSoft else Ui.Soft
    val ink = if (priv) Color.White else Ui.Ink

    BackHandler(enabled = finding) { finding = false; b.findClear() }
    BackHandler(enabled = !finding && panel == Panel.None && b.canGoBack && b.fullscreen == null) { b.back() }

    Column(Modifier.fillMaxSize()) {
        // the address bar (or "find in the page")
        Column(Modifier.fillMaxWidth().background(barBg).statusBarsPadding()) {
            Row(
                Modifier.fillMaxWidth().height(62.dp).padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (finding) {
                    Row(
                        Modifier.weight(1f).height(42.dp).clip(RoundedCornerShape(12.dp)).background(fieldBg).padding(horizontal = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("🔍 ", fontSize = 13.sp)
                        BasicTextField(
                            value = findText,
                            onValueChange = { findText = it; b.find(it) },
                            singleLine = true,
                            textStyle = TextStyle(fontSize = 15.sp, color = ink, fontFamily = Ui.Cairo, textDirection = TextDirection.Content),
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                            keyboardActions = KeyboardActions(onSearch = { b.findNext(true) }),
                            modifier = Modifier.weight(1f),
                            decorationBox = { inner ->
                                Box(contentAlignment = Alignment.CenterStart) {
                                    if (findText.isEmpty()) Text(L.t("find_hint"), color = Ui.Muted, fontSize = 15.sp)
                                    inner()
                                }
                            },
                        )
                        if (findText.isNotEmpty()) Text("${b.found.first}/${b.found.second}", color = Ui.Muted, fontSize = 13.sp)
                    }
                    SquareButton({ b.findNext(false) }) { Text("▲", fontSize = 14.sp, color = Ui.Ink) }
                    SquareButton({ b.findNext(true) }) { Text("▼", fontSize = 14.sp, color = Ui.Ink) }
                    SquareButton({ finding = false; b.findClear() }) { Text("✕", fontSize = 16.sp, color = Ui.Ink) }
                    return@Row
                }
                val off = Shield.isAllowed(b.site) || !Shield.ready
                Box {
                    Row(
                        Modifier
                            .clip(RoundedCornerShape(12.dp))
                            .background(if (off) fieldBg else Ui.ShieldBg)
                            .clickable { shieldMenu = true }
                            .padding(horizontal = 10.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            if (off) "🛡" else "${b.blockedHere} 🛡",
                            color = if (off) Ui.Muted else Ui.Green, fontWeight = FontWeight.ExtraBold, fontSize = 15.sp,
                        )
                    }
                    DropdownMenu(expanded = shieldMenu, onDismissRequest = { shieldMenu = false }, containerColor = Ui.Card) {
                        Text(
                            when {
                                !Shield.ready -> L.t("lists_preparing")
                                b.site == null -> L.t("adblock_on")
                                Shield.isAllowed(b.site) -> L.t("adblock_off_site", b.site)
                                else -> L.t("blocked_here", b.blockedHere)
                            },
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp), color = Ui.Label, fontSize = 14.sp,
                        )
                        if (b.site != null) {
                            DropdownMenuItem(
                                text = { Text(if (Shield.isAllowed(b.site)) L.t("site_on") else L.t("site_off")) },
                                onClick = { shieldMenu = false; b.toggleSite() },
                            )
                        }
                        DropdownMenuItem(text = { Text(L.t("adblock_settings")) }, onClick = { shieldMenu = false; onShieldSettings() })
                    }
                }
                val shownUrl = if (b.home) "" else b.url
                Row(
                    Modifier
                        .weight(1f)
                        .height(42.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .background(fieldBg)
                        .padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (priv) Text("🕶 ", fontSize = 13.sp)
                    if (!editing && shownUrl.startsWith("https")) Text("🔒 ", fontSize = 13.sp)
                    BasicTextField(
                        value = if (editing) typed else shownUrl.removePrefix("https://").removePrefix("http://").removeSuffix("/"),
                        onValueChange = { typed = it },
                        singleLine = true,
                        textStyle = TextStyle(fontSize = 15.sp, color = ink, fontFamily = Ui.Cairo, textDirection = TextDirection.Ltr),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
                        keyboardActions = KeyboardActions(onGo = {
                            b.open(typed)
                            editing = false
                            focus.clearFocus()
                        }),
                        modifier = Modifier.weight(1f).onFocusChanged {
                            if (it.isFocused && !editing) {
                                editing = true
                                typed = shownUrl
                            } else if (!it.isFocused) {
                                editing = false
                            }
                        },
                        decorationBox = { inner ->
                            Box(contentAlignment = Alignment.CenterStart) {
                                if (!editing && shownUrl.isEmpty()) {
                                    Text(if (priv) L.t("private_hint") else L.t("search_hint"), color = if (priv) PrivateText else Ui.Muted, fontSize = 15.sp)
                                }
                                inner()
                            }
                        },
                    )
                }
            }
            // how far the page is
            Box(Modifier.fillMaxWidth().height(2.dp).background(if (priv) PrivateSoft else Ui.Line)) {
                if (b.progress in 0.01f..0.99f && !b.home) {
                    Box(Modifier.fillMaxWidth(b.progress).fillMaxHeight().background(Ui.Bar))
                }
            }
        }

        Box(Modifier.weight(1f).fillMaxWidth()) {
            key(b) {
                AndroidView(
                    factory = {
                        (b.web.parent as? ViewGroup)?.removeView(b.web)
                        b.web
                    },
                    modifier = Modifier.fillMaxSize(),
                )
            }
            if (b.url.isEmpty() || b.home) {
                if (priv) PrivateStart(b, tabs.privates.size) { tabs.closeAll(true) } else StartPage(b)
            }

            // what the page has to download: a small round button, only when
            // there is something (a video page, or files the page loaded)
            val files = b.media.size
            if (b.url.isNotEmpty() && !b.home && (files > 0 || b.isVideoPage())) {
                Box(
                    Modifier
                        .align(Alignment.BottomEnd)
                        .padding(14.dp)
                        .size(52.dp)
                        .shadow(8.dp, RoundedCornerShape(26.dp), ambientColor = Ui.Violet, spotColor = Ui.Violet)
                        .clip(RoundedCornerShape(26.dp))
                        .background(Ui.Gradient)
                        .clickable { onAdd(b.videoSheet()) },
                    contentAlignment = Alignment.Center,
                ) {
                    Text("⬇", color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 22.sp)
                    if (files > 0 && !b.isVideoPage()) {
                        Text(
                            "$files", color = Ui.Violet, fontWeight = FontWeight.ExtraBold, fontSize = 11.sp,
                            modifier = Modifier.align(Alignment.TopEnd).clip(RoundedCornerShape(9.dp)).background(Color.White)
                                .padding(horizontal = 5.dp),
                        )
                    }
                }
            }

            // something the browser stopped
            b.notice?.let { n ->
                Row(
                    Modifier
                        .align(Alignment.BottomCenter)
                        .padding(start = 12.dp, end = 12.dp, bottom = 84.dp)
                        .fillMaxWidth()
                        .shadow(6.dp, RoundedCornerShape(14.dp))
                        .clip(RoundedCornerShape(14.dp))
                        .background(Ui.Ink)
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("🛡 " + n.text, color = Ui.Page, fontSize = 14.sp, modifier = Modifier.weight(1f), maxLines = 2, overflow = TextOverflow.Ellipsis)
                    if (n.url != null) {
                        Text(L.t("open"), color = Color(0xFFB9A8FF), fontWeight = FontWeight.ExtraBold, modifier = Modifier.clickable { b.openNotice() }.padding(8.dp))
                    }
                    Text("✕", color = Ui.Page, modifier = Modifier.clickable { b.notice = null }.padding(8.dp))
                }
            }
        }

        // moving around: back, forward, the start page, the pages, the menu
        Box(Modifier.fillMaxWidth().height(1.dp).background(if (priv) PrivateSoft else Ui.Line))
        Row(
            Modifier.fillMaxWidth().height(54.dp).background(barBg),
            horizontalArrangement = Arrangement.SpaceAround,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val back = if (L.rtl) "→" else "←"
            val fwd = if (L.rtl) "←" else "→"
            ToolButton(back, b.canGoBack, ink) { b.back() }
            ToolButton(fwd, b.canForward && !b.home, ink) { b.forward() }
            ToolButton("⌂", true, ink) { b.goHome() }
            Box(
                Modifier.size(48.dp).clip(RoundedCornerShape(12.dp)).clickable { panel = Panel.Tabs },
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    Modifier.size(26.dp).border(2.dp, ink, RoundedCornerShape(7.dp)),
                    contentAlignment = Alignment.Center,
                ) { Text("${tabs.all.size}", color = ink, fontWeight = FontWeight.ExtraBold, fontSize = 13.sp) }
            }
            ToolButton("⋮", true, ink) { panel = Panel.Menu }
        }
    }

    when (panel) {
        Panel.Menu -> BrowserMenu(
            b = b,
            onClose = { panel = Panel.None },
            onNewTab = { panel = Panel.None; tabs.add(false) },
            onPrivateTab = { panel = Panel.None; tabs.add(true) },
            onHistory = { panel = Panel.History },
            onBookmarks = { panel = Panel.Bookmarks },
            onFind = { panel = Panel.None; findText = ""; finding = true },
            onTextSize = { panel = Panel.None; textSize = true },
            onShieldSettings = { panel = Panel.None; onShieldSettings() },
            onAdd = { panel = Panel.None; onAdd(b.videoSheet()) },
        )
        Panel.Tabs -> TabsScreen(tabs, onClose = { panel = Panel.None })
        Panel.History -> VisitsScreen(bookmarks = false, onBack = { panel = Panel.None }) { panel = Panel.None; b.open(it) }
        Panel.Bookmarks -> VisitsScreen(bookmarks = true, onBack = { panel = Panel.None }) { panel = Panel.None; b.open(it) }
        Panel.None -> {}
    }
    if (textSize) TextSizeDialog(onDone = { textSize = false }) { tabs.applyTextZoom() }
}

@Composable
private fun ToolButton(glyph: String, enabled: Boolean, ink: Color, onClick: () -> Unit) {
    Box(
        Modifier.size(48.dp).clip(RoundedCornerShape(12.dp)).clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(glyph, color = if (enabled) ink else ink.copy(alpha = 0.3f), fontSize = 22.sp, fontWeight = FontWeight.Bold)
    }
}

/** The browser's menu: a sheet from the bottom. */
@Composable
private fun BrowserMenu(
    b: Browser,
    onClose: () -> Unit,
    onNewTab: () -> Unit,
    onPrivateTab: () -> Unit,
    onHistory: () -> Unit,
    onBookmarks: () -> Unit,
    onFind: () -> Unit,
    onTextSize: () -> Unit,
    onShieldSettings: () -> Unit,
    onAdd: () -> Unit,
) {
    val ctx = LocalContext.current
    val page = b.url.isNotEmpty() && !b.home
    BackHandler { onClose() }
    Box(Modifier.fillMaxSize().background(Color(0x66000000)).clickable(onClick = onClose)) {
        Column(
            Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .clip(RoundedCornerShape(topStart = 26.dp, topEnd = 26.dp))
                .background(Ui.Card)
                .pointerInput(Unit) { detectTapGestures { } }
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp, vertical = 12.dp),
        ) {
            Box(Modifier.align(Alignment.CenterHorizontally).size(46.dp, 5.dp).clip(RoundedCornerShape(3.dp)).background(Ui.Handle))
            Spacer(Modifier.height(12.dp))
            val items = listOf(
                Triple("＋", L.t("new_tab"), true) to onNewTab,
                Triple("🕶", L.t("private_tab"), true) to onPrivateTab,
                Triple("🕘", L.t("history"), true) to onHistory,
                Triple("⭐", L.t("bookmarks"), true) to onBookmarks,
                Triple("↻", L.t("reload"), page) to { onClose(); b.reload() },
                Triple("🔗", L.t("copy_link"), page) to {
                    onClose()
                    ctx.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(ClipData.newPlainText("link", b.url))
                    Toast.makeText(ctx, L.t("copied"), Toast.LENGTH_SHORT).show()
                },
                Triple("📤", L.t("share"), page) to {
                    onClose()
                    try {
                        ctx.startActivity(
                            Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, b.url), null)
                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                        )
                    } catch (_: Exception) {
                    }
                },
                Triple("⬇", L.t("dl_from_page"), page) to onAdd,
            )
            items.chunked(4).forEach { row ->
                Row(Modifier.fillMaxWidth().padding(vertical = 4.dp)) {
                    row.forEach { (t, act) ->
                        val (icon, label, on) = t
                        Column(
                            Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).clickable(enabled = on, onClick = act).padding(vertical = 4.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Box(
                                Modifier.size(50.dp).clip(RoundedCornerShape(16.dp)).background(Ui.Soft),
                                contentAlignment = Alignment.Center,
                            ) { Text(icon, fontSize = 21.sp, color = if (on) Ui.Ink else Ui.Muted) }
                            Text(
                                label, fontSize = 12.sp, fontWeight = FontWeight.Bold, color = if (on) Ui.Label else Ui.Muted,
                                textAlign = TextAlign.Center, maxLines = 2, modifier = Modifier.padding(top = 4.dp),
                            )
                        }
                    }
                }
            }
            if (page) {
                MenuRow(if (Web.isKept(b.url)) "★" else "☆", if (Web.isKept(b.url)) L.t("unkeep_page") else L.t("keep_page")) {
                    Web.keep(b.url, b.title)
                    Toast.makeText(ctx, if (Web.isKept(b.url)) L.t("kept") else L.t("unkept"), Toast.LENGTH_SHORT).show()
                }
                // this site: as on a phone, or as on a computer
                Row(
                    Modifier.fillMaxWidth().padding(vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("🖥", fontSize = 19.sp, modifier = Modifier.width(34.dp), textAlign = TextAlign.Center)
                    Column(Modifier.weight(1f)) {
                        Text(L.t("site_view"), fontWeight = FontWeight.ExtraBold, fontSize = 16.sp, color = Ui.Ink)
                        Text(L.t("site_view_sub"), fontSize = 12.sp, color = Ui.Muted)
                    }
                    Row(Modifier.clip(RoundedCornerShape(12.dp)).background(Ui.Soft).padding(3.dp)) {
                        listOf(false to "📱 " + L.t("view_phone"), true to "🖥 " + L.t("view_computer")).forEach { (v, label) ->
                            val on = b.desktop == v
                            Text(
                                label,
                                color = if (on) Color.White else Ui.Label, fontWeight = FontWeight.ExtraBold, fontSize = 13.sp,
                                modifier = Modifier
                                    .clip(RoundedCornerShape(9.dp))
                                    .background(if (on) Ui.Violet else Color.Transparent)
                                    .clickable { if (!on) { onClose(); b.pickDesktop(v) } }
                                    .padding(horizontal = 10.dp, vertical = 6.dp),
                            )
                        }
                    }
                }
                MenuRow("🔍", L.t("find_in_page"), onClick = onFind)
            }
            MenuRow("A", L.t("text_size"), "${Web.textZoom}%", onClick = onTextSize)
            if (page) {
                // sites that refuse this page view (some sign-ins): the phone's own browser, inside the app
                MenuRow("🌐", L.t("open_chrome"), L.t("open_chrome_sub")) {
                    onClose()
                    ChromeTab.open(ctx, b.url)
                }
                MenuRow("↗", L.t("open_other")) {
                    onClose()
                    try {
                        ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(b.url)))
                    } catch (_: Exception) {
                    }
                }
            }
            MenuRow("🛡", L.t("adblock_settings"), onClick = onShieldSettings)
        }
    }
}

@Composable
private fun MenuRow(icon: String, title: String, sub: String? = null, onClick: () -> Unit) {
    Column {
        HorizontalDivider(color = Ui.Line)
        Row(
            Modifier.fillMaxWidth().clickable(onClick = onClick).padding(vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(icon, fontSize = 19.sp, modifier = Modifier.width(34.dp), textAlign = TextAlign.Center, color = Ui.Ink, fontWeight = FontWeight.Bold)
            Column(Modifier.weight(1f)) {
                Text(title, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp, color = Ui.Ink)
                if (sub != null) Text(sub, fontSize = 12.sp, color = Ui.Muted)
            }
        }
    }
}

@Composable
private fun TextSizeDialog(onDone: () -> Unit, onChange: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDone,
        containerColor = Ui.Card,
        title = { Text(L.t("text_size"), color = Ui.Ink, fontWeight = FontWeight.ExtraBold) },
        text = {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
                SquareButton({ Web.pickTextZoom(Web.textZoom - 10); onChange() }) { Text("−", fontSize = 20.sp, color = Ui.Ink, fontWeight = FontWeight.Bold) }
                Text("${Web.textZoom}%", fontSize = 22.sp, fontWeight = FontWeight.ExtraBold, color = Ui.Ink, modifier = Modifier.padding(horizontal = 24.dp))
                SquareButton({ Web.pickTextZoom(Web.textZoom + 10); onChange() }) { Text("+", fontSize = 20.sp, color = Ui.Ink, fontWeight = FontWeight.Bold) }
            }
        },
        confirmButton = { TextButton(onClick = onDone) { Text(L.t("done"), color = Ui.Violet, fontWeight = FontWeight.Bold) } },
        dismissButton = {
            TextButton(onClick = { Web.pickTextZoom(100); onChange() }) { Text(L.t("reset"), color = Ui.Muted) }
        },
    )
}

/** The open pages: ordinary and private, close one or all. */
@Composable
private fun TabsScreen(tabs: Tabs, onClose: () -> Unit) {
    var showPrivate by remember { mutableStateOf(tabs.current.incognito) }
    BackHandler { onClose() }
    val list = if (showPrivate) tabs.privates else tabs.ordinary
    Column(Modifier.fillMaxSize().background(Ui.Page)) {
        TopBar(L.t("open_tabs", tabs.all.size)) {
            Text(
                "＋ " + L.t("new_short"),
                color = Ui.Violet, fontWeight = FontWeight.ExtraBold, fontSize = 14.sp,
                modifier = Modifier.clip(RoundedCornerShape(12.dp)).background(Ui.Soft)
                    .clickable { tabs.add(showPrivate); onClose() }.padding(horizontal = 12.dp, vertical = 9.dp),
            )
            SquareButton(onClose) { Text("✕", fontSize = 16.sp, color = Ui.Ink) }
        }
        Row(Modifier.padding(horizontal = 14.dp, vertical = 10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf(false to L.t("tabs_ordinary", tabs.ordinary.size), true to "🕶 " + L.t("tabs_private", tabs.privates.size)).forEach { (v, label) ->
                val on = showPrivate == v
                Text(
                    label,
                    modifier = Modifier.clip(RoundedCornerShape(20.dp)).background(if (on) Ui.Violet else Ui.Chip)
                        .clickable { showPrivate = v }.padding(horizontal = 16.dp, vertical = 5.dp),
                    color = if (on) Color.White else Ui.Label, fontWeight = FontWeight.Bold, fontSize = 15.sp,
                )
            }
        }
        LazyVerticalGrid(
            columns = GridCells.Fixed(2),
            modifier = Modifier.weight(1f),
            contentPadding = PaddingValues(12.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            items(list, key = { System.identityHashCode(it) }) { t ->
                val cur = t === tabs.current
                val bg = if (t.incognito) PrivateBar else Ui.Card
                val fg = if (t.incognito) Color.White else Ui.Ink
                Column(
                    Modifier
                        .fillMaxWidth()
                        .height(150.dp)
                        .shadow(2.dp, RoundedCornerShape(16.dp))
                        .clip(RoundedCornerShape(16.dp))
                        .background(bg)
                        .border(2.dp, if (cur) Ui.Violet else Color.Transparent, RoundedCornerShape(16.dp))
                        .clickable { tabs.select(t); onClose() }
                        .padding(10.dp),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        val host = Browser.hostOf(t.url)?.removePrefix("www.")
                        Box(
                            Modifier.size(26.dp).clip(RoundedCornerShape(7.dp)).background(if (t.incognito) PrivateSoft else Ui.Soft),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(host?.firstOrNull()?.uppercase() ?: if (t.incognito) "🕶" else "⌂", fontSize = 13.sp, fontWeight = FontWeight.ExtraBold, color = Ui.Violet)
                        }
                        Spacer(Modifier.width(6.dp))
                        Text(
                            t.title.ifBlank { host ?: L.t("start_page") },
                            color = fg, fontWeight = FontWeight.Bold, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Text("✕", color = fg, fontSize = 15.sp, modifier = Modifier.clip(RoundedCornerShape(8.dp)).clickable { tabs.close(t) }.padding(6.dp))
                    }
                    Spacer(Modifier.height(8.dp))
                    Box(
                        Modifier.fillMaxSize().clip(RoundedCornerShape(10.dp)).background(if (t.incognito) PrivateSoft else Ui.Soft).padding(8.dp),
                    ) {
                        Text(
                            Browser.hostOf(t.url) ?: "",
                            color = if (t.incognito) PrivateText else Ui.Muted, fontSize = 12.sp, maxLines = 3,
                            style = TextStyle(textDirection = TextDirection.Ltr),
                        )
                    }
                }
            }
        }
        if (list.isNotEmpty()) {
            Text(
                if (showPrivate) L.t("close_private") else L.t("close_all_tabs"),
                color = Ui.Red, fontWeight = FontWeight.ExtraBold, fontSize = 15.sp, textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth().padding(12.dp).clip(RoundedCornerShape(14.dp)).background(Ui.Soft)
                    .clickable { tabs.closeAll(showPrivate); onClose() }.padding(12.dp),
            )
        }
    }
}

/** The history (or the kept pages): search, open, remove. */
@Composable
fun VisitsScreen(bookmarks: Boolean, onBack: () -> Unit, onOpen: (String) -> Unit) {
    var q by remember { mutableStateOf("") }
    var askClear by remember { mutableStateOf(false) }
    BackHandler { onBack() }
    val all = if (bookmarks) Web.bookmarks else Web.history
    val shown = all.filter { q.isBlank() || it.title.contains(q.trim(), true) || it.url.contains(q.trim(), true) }
    Column(Modifier.fillMaxSize().background(Ui.Page)) {
        TopBar(if (bookmarks) L.t("bookmarks") else L.t("history")) {
            if (!bookmarks && all.isNotEmpty()) SquareButton({ askClear = true }) { Text("🗑", fontSize = 17.sp) }
            SquareButton(onBack) { Text(if (L.rtl) "→" else "←", fontSize = 18.sp, color = Ui.Ink, fontWeight = FontWeight.Bold) }
        }
        Field(q, { q = it }, placeholder = if (bookmarks) L.t("search_bookmarks") else L.t("search_history"), ltr = false, modifier = Modifier.padding(12.dp))
        if (shown.isEmpty()) {
            Text(
                if (bookmarks) L.t("no_bookmarks") else L.t("no_history"),
                color = Ui.Muted, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(32.dp),
            )
            return@Column
        }
        val days = shown.groupBy { dayLabel(it.at) }
        LazyColumn(contentPadding = PaddingValues(bottom = 24.dp)) {
            days.forEach { (day, visits) ->
                if (!bookmarks) item(key = "d$day") {
                    Text(day, color = Ui.Muted, fontWeight = FontWeight.ExtraBold, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
                }
                items(visits, key = { "${it.url}|${it.at}" }) { v ->
                    Row(
                        Modifier.fillMaxWidth().background(Ui.Card).clickable { onOpen(v.url) }.padding(horizontal = 14.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        val host = Browser.hostOf(v.url)?.removePrefix("www.") ?: ""
                        Box(Modifier.size(36.dp).clip(RoundedCornerShape(10.dp)).background(Ui.Soft), contentAlignment = Alignment.Center) {
                            Text(host.firstOrNull()?.uppercase() ?: "•", color = Ui.Violet, fontWeight = FontWeight.ExtraBold)
                        }
                        Spacer(Modifier.width(12.dp))
                        Column(Modifier.weight(1f)) {
                            Text(
                                v.title.ifBlank { host }, color = Ui.Ink, fontWeight = FontWeight.Bold, fontSize = 15.sp,
                                maxLines = 1, overflow = TextOverflow.Ellipsis, style = TextStyle(textDirection = TextDirection.Content),
                            )
                            Text(host, color = Ui.Muted, fontSize = 12.sp, maxLines = 1, style = TextStyle(textDirection = TextDirection.Ltr))
                        }
                        if (!bookmarks) Text(SimpleDateFormat("HH:mm", Locale.US).format(Date(v.at)), color = Ui.Muted, fontSize = 12.sp)
                        Text(
                            "✕", color = Ui.Muted, fontSize = 15.sp,
                            modifier = Modifier.clip(RoundedCornerShape(8.dp)).clickable { if (bookmarks) Web.unkeep(v) else Web.forget(v) }.padding(8.dp),
                        )
                    }
                    HorizontalDivider(color = Ui.Line)
                }
            }
        }
    }
    if (askClear) {
        AlertDialog(
            onDismissRequest = { askClear = false },
            containerColor = Ui.Card,
            title = { Text(L.t("clear_history"), color = Ui.Ink, fontWeight = FontWeight.ExtraBold) },
            text = { Text(L.t("clear_history_q"), color = Ui.Label) },
            confirmButton = { TextButton(onClick = { Web.clearHistory(); askClear = false }) { Text(L.t("clear"), color = Ui.Red, fontWeight = FontWeight.Bold) } },
            dismissButton = { TextButton(onClick = { askClear = false }) { Text(L.t("cancel"), color = Ui.Muted) } },
        )
    }
}

private fun dayLabel(at: Long): String {
    val c = java.util.Calendar.getInstance()
    fun key(t: Long): Int {
        c.timeInMillis = t
        return c.get(java.util.Calendar.YEAR) * 1000 + c.get(java.util.Calendar.DAY_OF_YEAR)
    }
    val today = key(System.currentTimeMillis())
    val yesterday = key(System.currentTimeMillis() - 24 * 3600 * 1000L)
    return when (key(at)) {
        today -> L.t("today")
        yesterday -> L.t("yesterday")
        else -> SimpleDateFormat("d/M/yyyy", Locale.US).format(Date(at))
    }
}

/** The start page of a private page. */
@Composable
private fun PrivateStart(b: Browser, count: Int, onCloseAll: () -> Unit) {
    var q by remember { mutableStateOf("") }
    Column(
        Modifier.fillMaxSize().background(Color(0xFF15122B)).verticalScroll(rememberScrollState()).padding(22.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Spacer(Modifier.height(24.dp))
        Box(Modifier.size(88.dp).clip(RoundedCornerShape(44.dp)).background(PrivateSoft), contentAlignment = Alignment.Center) {
            Text("🕶", fontSize = 42.sp)
        }
        Text(L.t("private_title"), color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 24.sp)
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            listOf("private_1", "private_2", "private_3").forEach { Text("✓ " + L.t(it), color = PrivateText, fontSize = 14.sp) }
            Text("• " + L.t("private_4"), color = Color(0xFF8A84B8), fontSize = 13.sp)
            if (!Tabs.privateApart) Text("• " + L.t("private_shared"), color = Color(0xFFFFB86B), fontSize = 13.sp)
        }
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(PrivateSoft).padding(start = 12.dp, end = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BasicTextField(
                value = q,
                onValueChange = { q = it },
                singleLine = true,
                textStyle = TextStyle(fontSize = 15.sp, color = Color.White, fontFamily = Ui.Cairo, textDirection = TextDirection.Content),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go),
                keyboardActions = KeyboardActions(onGo = { b.open(q) }),
                modifier = Modifier.weight(1f).padding(vertical = 12.dp),
                decorationBox = { inner ->
                    Box { if (q.isEmpty()) Text(L.t("private_hint"), color = PrivateText, fontSize = 15.sp); inner() }
                },
            )
            Text(
                L.t("go"), color = Color(0xFFB9A8FF), fontWeight = FontWeight.Bold, fontSize = 14.sp,
                modifier = Modifier.clip(RoundedCornerShape(8.dp)).clickable { b.open(q) }.padding(horizontal = 10.dp, vertical = 6.dp),
            )
        }
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(PrivateBar).padding(14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(L.t("private_open", count), color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 15.sp)
                Text(L.t("private_close_sub"), color = PrivateText, fontSize = 13.sp)
            }
            Text(
                L.t("close_short"), color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 14.sp,
                modifier = Modifier.clip(RoundedCornerShape(10.dp)).background(Color(0xFFE11D48)).clickable(onClick = onCloseAll)
                    .padding(horizontal = 14.dp, vertical = 7.dp),
            )
        }
    }
}

@Composable
private fun StartPage(b: Browser) {
    var q by remember { mutableStateOf("") }
    Column(
        Modifier.fillMaxSize().background(Ui.Page).verticalScroll(rememberScrollState()).padding(22.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Spacer(Modifier.height(30.dp))
        Box(Modifier.size(72.dp).clip(RoundedCornerShape(20.dp)).background(Ui.Gradient), contentAlignment = Alignment.Center) {
            Text("E", color = Color.White, fontWeight = FontWeight.ExtraBold, fontSize = 36.sp)
        }
        Text(L.t("ezoo_browser"), fontWeight = FontWeight.ExtraBold, fontSize = 22.sp, color = Ui.Ink)
        Text(L.t("browser_tagline"), color = Ui.Muted, fontSize = 14.sp, textAlign = TextAlign.Center)
        Field(q, { q = it }, placeholder = L.t("search_hint"), trailing = {
            Text(
                L.t("go"),
                color = Ui.Violet, fontWeight = FontWeight.Bold, fontSize = 14.sp,
                modifier = Modifier.clip(RoundedCornerShape(8.dp)).clickable { b.open(q) }.padding(horizontal = 10.dp, vertical = 6.dp),
            )
        })
        // the sites: three always there, and the user's own (the +)
        ShortcutGrid { b.open(it) }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Stat("${Shield.adsBlocked}", L.t("stat_ads"), Modifier.weight(1f))
            Stat("${Shield.popupsBlocked}", L.t("stat_popups"), Modifier.weight(1f))
        }
        // the pages the user kept
        if (Web.bookmarks.isNotEmpty()) {
            Text(L.t("bookmarks"), color = Ui.Violet, fontWeight = FontWeight.ExtraBold, fontSize = 15.sp, modifier = Modifier.fillMaxWidth())
            Web.bookmarks.take(8).forEach { v ->
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(Ui.Card).clickable { b.open(v.url) }.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("⭐", fontSize = 16.sp)
                    Spacer(Modifier.width(10.dp))
                    Text(v.title, color = Ui.Ink, fontWeight = FontWeight.Bold, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

@Composable
private fun Stat(n: String, label: String, modifier: Modifier = Modifier) {
    Column(
        modifier
            .shadow(1.dp, RoundedCornerShape(18.dp))
            .clip(RoundedCornerShape(18.dp))
            .background(Ui.Card)
            .padding(vertical = 16.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(n, color = Ui.Violet, fontWeight = FontWeight.ExtraBold, fontSize = 26.sp)
        Text(label, color = Ui.Muted, fontSize = 13.sp)
    }
}

/** The protection's settings (as in the sketches). */
@Composable
fun ShieldSettings(onBack: () -> Unit) {
    val ctx = LocalContext.current
    var sites by remember { mutableStateOf(false) }
    BackHandler { if (sites) sites = false else onBack() }
    Column(Modifier.fillMaxSize()) {
        TopBar(if (sites) L.t("allowed_sites") else L.t("adblock")) {
            SquareButton({ if (sites) sites = false else onBack() }) { Text(if (L.rtl) "→" else "←", fontSize = 18.sp, color = Ui.Ink, fontWeight = FontWeight.Bold) }
        }
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (sites) {
                if (Shield.allowed.isEmpty()) {
                    Text(
                        L.t("no_allowed"),
                        color = Ui.Muted, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(24.dp),
                    )
                }
                Shield.allowed.sorted().forEach { s ->
                    Card {
                        Text(s, fontWeight = FontWeight.Bold, color = Ui.Ink, modifier = Modifier.weight(1f), style = TextStyle(textDirection = TextDirection.Ltr))
                        Text(L.t("remove_short"), color = Ui.Red, fontWeight = FontWeight.Bold, modifier = Modifier.clickable { Shield.allow(s, false) }.padding(8.dp))
                    }
                }
                return@Column
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Stat("%,d".format(Shield.adsBlocked), L.t("stat_ads_short"), Modifier.weight(1f))
                Stat("%,d".format(Shield.popupsBlocked), L.t("stat_popups_short"), Modifier.weight(1f))
            }
            Toggle(L.t("t_ads"), L.t("t_ads_sub"), Shield.ads) { Shield.set("ads", it) }
            Toggle(L.t("t_popups"), L.t("t_popups_sub"), Shield.popups) { Shield.set("popups", it) }
            Toggle(L.t("t_trackers"), L.t("t_trackers_sub"), Shield.trackers) { Shield.set("trackers", it) }
            Toggle(L.t("t_cookies"), L.t("t_cookies_sub"), Shield.cookies) { Shield.set("cookies", it) }
            Toggle(L.t("t_annoy"), L.t("t_annoy_sub"), Shield.annoyances) { Shield.set("annoyances", it) }
            Card(Modifier.clickable { sites = true }) {
                Column(Modifier.weight(1f)) {
                    Text(L.t("allowed_sites"), fontWeight = FontWeight.Bold, fontSize = 16.sp, color = Ui.Ink)
                    Text(L.t("allowed_sub"), color = Ui.Muted, fontSize = 13.sp)
                }
                Text((if (L.rtl) "‹ " else "› ") + Shield.allowed.size, color = Ui.Violet, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp)
            }
            Card {
                Column(Modifier.weight(1f)) {
                    Text(L.t("lists"), fontWeight = FontWeight.Bold, fontSize = 16.sp, color = Ui.Ink)
                    val t = Shield.listsTime
                    Text(
                        Shield.status.let { if (it.isEmpty()) "" else L.t(it) }.ifEmpty {
                            if (t == 0L) L.t("never_loaded") else L.t("last_update", SimpleDateFormat("d/M · HH:mm", Locale.US).format(Date(t * 1000)))
                        },
                        color = Ui.Muted, fontSize = 13.sp,
                    )
                }
                Text(
                    L.t("update"),
                    color = Ui.Violet, fontWeight = FontWeight.ExtraBold, fontSize = 16.sp,
                    modifier = Modifier.clip(RoundedCornerShape(8.dp)).clickable { Shield.updateNow(ctx) }.padding(8.dp),
                )
            }
            Text(
                L.t("lists_note"),
                color = Ui.Muted, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 6.dp),
            )
        }
    }
}

@Composable
private fun Card(modifier: Modifier = Modifier, content: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .shadow(1.dp, RoundedCornerShape(18.dp))
            .clip(RoundedCornerShape(18.dp))
            .background(Ui.Card)
            .then(modifier)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        content = content,
    )
}

@Composable
private fun Toggle(title: String, sub: String, on: Boolean, onChange: (Boolean) -> Unit) {
    Card {
        Column(Modifier.weight(1f)) {
            Text(title, fontWeight = FontWeight.Bold, fontSize = 16.sp, color = Ui.Ink)
            Text(sub, color = Ui.Muted, fontSize = 13.sp)
        }
        Switch(
            checked = on,
            onCheckedChange = onChange,
            colors = SwitchDefaults.colors(checkedTrackColor = Ui.Violet, checkedThumbColor = Color.White),
        )
    }
}
