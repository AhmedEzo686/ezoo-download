package com.ezoo.download

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.net.Uri
import androidx.browser.customtabs.CustomTabColorSchemeParams
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.ui.graphics.toArgb

/**
 * A page in the phone's own browser, shown inside the app: for the sites
 * that refuse or break in an app's page view (some sign-ins). Its ⬇ button
 * sends the page shown to the small download window.
 */
object ChromeTab {
    /** The phone has a browser that can show a page inside an app. */
    fun available(ctx: Context): Boolean = CustomTabsClient.getPackageName(ctx, emptyList()) != null

    fun open(ctx: Context, url: String) {
        val pkg = CustomTabsClient.getPackageName(ctx, emptyList())
        if (pkg == null) {
            try {
                ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            } catch (_: Exception) {
            }
            return
        }
        // the browser puts the page's address in this intent's data
        val send = PendingIntent.getActivity(
            ctx, 7,
            Intent(ctx, QuickActivity::class.java).setAction(Intent.ACTION_VIEW),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
        )
        val tab = CustomTabsIntent.Builder()
            .setShowTitle(true)
            .setDefaultColorSchemeParams(CustomTabColorSchemeParams.Builder().setToolbarColor(Ui.Violet.toArgb()).build())
            .setActionButton(arrow(ctx), L.t("dl_with_ezoo"), send, true)
            .addMenuItem(L.t("dl_with_ezoo"), send)
            .setShareState(CustomTabsIntent.SHARE_STATE_ON)
            .build()
        tab.intent.setPackage(pkg)
        if (ctx !is android.app.Activity) tab.intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        try {
            tab.launchUrl(ctx, Uri.parse(url))
        } catch (_: Exception) {
        }
    }

    /** A white ⬇ for the browser's bar. */
    private fun arrow(ctx: Context): Bitmap {
        val d = ctx.resources.displayMetrics.density
        val s = (24 * d).toInt()
        val bmp = Bitmap.createBitmap(s, s, Bitmap.Config.ARGB_8888)
        val c = Canvas(bmp)
        val p = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = 0xFFFFFFFF.toInt(); strokeWidth = 2.6f * d; style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND; strokeJoin = Paint.Join.ROUND
        }
        val m = s / 2f
        c.drawLine(m, 4 * d, m, 15 * d, p)
        c.drawLine(m - 5 * d, 10 * d, m, 15 * d, p)
        c.drawLine(m + 5 * d, 10 * d, m, 15 * d, p)
        c.drawLine(5 * d, 20 * d, s - 5 * d, 20 * d, p)
        return bmp
    }
}
