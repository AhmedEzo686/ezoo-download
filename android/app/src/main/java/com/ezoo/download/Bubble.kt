package com.ezoo.download

import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.Typeface
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import androidx.compose.ui.graphics.toArgb
import com.ezoo.download.engine.Download
import com.ezoo.download.engine.Engine
import kotlin.math.abs
import kotlin.math.hypot

/**
 * The floating icon: over any app, how far the downloads started from a
 * shared link are; a tap opens the file when it is done (or the app). It
 * moves with a finger; dropped on the ✕ at the bottom, it goes away (the
 * downloads go on).
 */
object Bubble {
    private val main = Handler(Looper.getMainLooper())
    private var icon: Icon? = null
    private var zone: Zone? = null
    private var params: WindowManager.LayoutParams? = null
    private val ids = LinkedHashSet<Long>()
    private var doneAt = 0L

    fun allowed(ctx: Context): Boolean = Build.VERSION.SDK_INT < 23 || Settings.canDrawOverlays(ctx)

    /** Android's page where the user lets the app show over other apps. */
    fun askPermission(ctx: Context) {
        try {
            ctx.startActivity(
                Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:" + ctx.packageName))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            )
        } catch (_: Exception) {
        }
    }

    private fun dp(ctx: Context, v: Int): Int = (v * ctx.resources.displayMetrics.density).toInt()

    private fun overlayType(): Int =
        if (Build.VERSION.SDK_INT >= 26) WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
        else @Suppress("DEPRECATION") WindowManager.LayoutParams.TYPE_PHONE

    /** A link was shared: the icon shows at once, turning while it is read. */
    private var waiting = false

    fun wait(ctx: Context) {
        if (!allowed(ctx.applicationContext)) return
        waiting = true
        place(ctx.applicationContext)
    }

    /** The small window closed with nothing downloaded. */
    fun cancelWait() {
        waiting = false
        if (ids.isEmpty()) hide()
    }

    /** Show (or add to) the icon for these downloads. */
    fun show(ctx: Context, newIds: Collection<Long>) {
        val app = ctx.applicationContext
        waiting = false
        if (newIds.isEmpty() || !allowed(app)) return
        ids += newIds
        doneAt = 0L
        place(app)
    }

    private fun place(app: Context) {
        if (icon == null) {
            val wm = app.getSystemService(WindowManager::class.java) ?: return
            val size = dp(app, 68)
            val m = app.resources.displayMetrics
            val p = WindowManager.LayoutParams(
                size, size, overlayType(),
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                PixelFormat.TRANSLUCENT,
            ).apply {
                gravity = Gravity.TOP or Gravity.START
                x = m.widthPixels - size - dp(app, 8)
                y = (m.heightPixels * 0.3).toInt()
            }
            val v = Icon(app)
            try {
                wm.addView(v, p)
            } catch (_: Exception) {
                return
            }
            icon = v
            params = p
            main.post(tick)
        }
    }

    fun hide() {
        main.removeCallbacks(tick)
        val v = icon ?: return
        val wm = v.context.getSystemService(WindowManager::class.java)
        try {
            wm?.removeView(v)
        } catch (_: Exception) {
        }
        hideZone()
        icon = null
        ids.clear()
        waiting = false
    }

    private val tick = object : Runnable {
        override fun run() {
            val v = icon ?: return
            if (ids.isEmpty() && waiting) {
                // the link is being read
                v.state = State.Running
                v.fraction = 0f
                v.invalidate()
                main.postDelayed(this, 700)
                return
            }
            val all = Download.parseList(Engine.list()).associateBy { it.id }
            val mine = ids.mapNotNull { all[it] }
            if (mine.isEmpty()) {
                hide()
                return
            }
            val running = mine.any { it.running || it.queued }
            v.state = when {
                mine.all { it.completed } -> State.Done
                !running && mine.any { it.failed } -> State.Failed
                WifiOnly.blocked -> State.Waiting
                !running -> State.Paused
                else -> State.Running
            }
            v.fraction = mine.map { if (it.completed) 1f else it.progress }.average().toFloat()
            v.invalidate()
            // done a minute ago: it goes away by itself
            if (v.state == State.Done) {
                if (doneAt == 0L) doneAt = System.currentTimeMillis()
                if (System.currentTimeMillis() - doneAt > 60_000) {
                    hide()
                    return
                }
            } else {
                doneAt = 0L
            }
            main.postDelayed(this, 700)
        }
    }

    private fun tapped(ctx: Context) {
        val all = Download.parseList(Engine.list()).associateBy { it.id }
        val mine = ids.mapNotNull { all[it] }
        val one = mine.singleOrNull()
        if (one != null && one.completed) {
            Files.openIntent(ctx, one.path)?.let {
                try {
                    ctx.startActivity(Intent.createChooser(it, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    hide()
                    return
                } catch (_: Exception) {
                }
            }
        }
        ctx.startActivity(Intent(ctx, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
        if (mine.all { it.completed }) hide()
    }

    // ------------------------------------------------------------ the ✕ to drop it on

    private fun showZone(ctx: Context) {
        if (zone != null) return
        val wm = ctx.getSystemService(WindowManager::class.java) ?: return
        val size = dp(ctx, 64)
        val p = WindowManager.LayoutParams(
            size, size, overlayType(),
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL
            y = dp(ctx, 70)
        }
        val z = Zone(ctx)
        try {
            wm.addView(z, p)
            zone = z
        } catch (_: Exception) {
        }
    }

    private fun hideZone() {
        val z = zone ?: return
        try {
            z.context.getSystemService(WindowManager::class.java)?.removeView(z)
        } catch (_: Exception) {
        }
        zone = null
    }

    /** The icon's middle is over the ✕. */
    private fun overZone(ctx: Context, p: WindowManager.LayoutParams): Boolean {
        val m = ctx.resources.displayMetrics
        val cx = p.x + p.width / 2f
        val cy = p.y + p.height / 2f
        val zx = m.widthPixels / 2f
        val zy = m.heightPixels - dp(ctx, 70) - dp(ctx, 32).toFloat()
        return hypot(cx - zx, cy - zy) < dp(ctx, 90)
    }

    private enum class State { Running, Paused, Waiting, Done, Failed }

    @SuppressLint("ViewConstructor")
    private class Icon(ctx: Context) : View(ctx) {
        var state = State.Running
        var fraction = 0f
        private val d = ctx.resources.displayMetrics.density
        private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
        private val ring = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeWidth = 5 * d; strokeCap = Paint.Cap.ROUND }
        private val text = Paint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER; typeface = Typeface.DEFAULT_BOLD }
        private val box = RectF()
        private val slop = ViewConfiguration.get(ctx).scaledTouchSlop
        private var downX = 0f
        private var downY = 0f
        private var startX = 0
        private var startY = 0
        private var dragging = false
        private var spin = 0f

        override fun onDraw(c: Canvas) {
            val w = width.toFloat()
            val r = w / 2f - 3 * d
            val cx = w / 2f
            val cy = height / 2f
            val violet = Ui.Violet.toArgb()
            val blue = Ui.Blue.toArgb()
            // a soft shadow
            fill.shader = null
            fill.color = 0x33000000
            c.drawCircle(cx, cy + 2 * d, r, fill)
            when (state) {
                State.Done -> {
                    fill.color = 0xFF22C55E.toInt()
                    c.drawCircle(cx, cy, r, fill)
                    text.color = 0xFFFFFFFF.toInt()
                    text.textSize = 30 * d
                    c.drawText("✓", cx, cy + 10 * d, text)
                }
                State.Failed -> {
                    fill.color = 0xFFD03A3A.toInt()
                    c.drawCircle(cx, cy, r, fill)
                    text.color = 0xFFFFFFFF.toInt()
                    text.textSize = 26 * d
                    c.drawText("!", cx, cy + 9 * d, text)
                }
                else -> {
                    fill.color = 0xFFFFFFFF.toInt()
                    c.drawCircle(cx, cy, r, fill)
                    box.set(cx - r + 4 * d, cy - r + 4 * d, cx + r - 4 * d, cy + r - 4 * d)
                    ring.shader = null
                    ring.color = 0xFFE2E4F0.toInt()
                    c.drawArc(box, 0f, 360f, false, ring)
                    ring.shader = LinearGradient(0f, 0f, w, w, violet, blue, Shader.TileMode.CLAMP)
                    if (fraction > 0.005f) {
                        c.drawArc(box, -90f, 360f * fraction.coerceIn(0f, 1f), false, ring)
                    } else if (state == State.Running) {
                        // not started yet: a turning piece
                        c.drawArc(box, spin, 70f, false, ring)
                        spin = (spin + 12f) % 360f
                    }
                    text.color = violet
                    when (state) {
                        State.Running -> {
                            text.textSize = 16 * d
                            c.drawText(if (fraction > 0.005f) "${(fraction * 100).toInt()}%" else "⬇", cx, cy + 6 * d, text)
                        }
                        State.Waiting -> {
                            text.textSize = 20 * d
                            c.drawText("📶", cx, cy + 7 * d, text)
                        }
                        else -> {
                            text.textSize = 18 * d
                            c.drawText("⏸", cx, cy + 6 * d, text)
                        }
                    }
                    if (state == State.Running && fraction <= 0.005f) postInvalidateDelayed(50)
                }
            }
        }

        @SuppressLint("ClickableViewAccessibility")
        override fun onTouchEvent(e: MotionEvent): Boolean {
            val p = params ?: return false
            val wm = context.getSystemService(WindowManager::class.java) ?: return false
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downX = e.rawX
                    downY = e.rawY
                    startX = p.x
                    startY = p.y
                    dragging = false
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = e.rawX - downX
                    val dy = e.rawY - downY
                    if (!dragging && (abs(dx) > slop || abs(dy) > slop)) {
                        dragging = true
                        showZone(context)
                    }
                    if (dragging) {
                        p.x = startX + dx.toInt()
                        p.y = startY + dy.toInt()
                        try {
                            wm.updateViewLayout(this, p)
                        } catch (_: Exception) {
                        }
                    }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (!dragging) {
                        if (e.actionMasked == MotionEvent.ACTION_UP) tapped(context)
                        return true
                    }
                    val drop = overZone(context, p)
                    hideZone()
                    if (drop) {
                        hide()
                        return true
                    }
                    // to the nearer side of the screen
                    val m = resources.displayMetrics
                    p.x = if (p.x + p.width / 2 < m.widthPixels / 2) (8 * d).toInt() else m.widthPixels - p.width - (8 * d).toInt()
                    p.y = p.y.coerceIn((24 * d).toInt(), m.heightPixels - p.height - (24 * d).toInt())
                    try {
                        wm.updateViewLayout(this, p)
                    } catch (_: Exception) {
                    }
                }
            }
            return true
        }
    }

    @SuppressLint("ViewConstructor")
    private class Zone(ctx: Context) : View(ctx) {
        private val d = ctx.resources.displayMetrics.density
        private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = 0x99000000.toInt() }
        private val line = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = 0xFFFFFFFF.toInt(); style = Paint.Style.STROKE; strokeWidth = 3 * d; strokeCap = Paint.Cap.ROUND
        }

        override fun onDraw(c: Canvas) {
            val cx = width / 2f
            val cy = height / 2f
            c.drawCircle(cx, cy, width / 2f - 2 * d, fill)
            val a = 10 * d
            c.drawLine(cx - a, cy - a, cx + a, cy + a, line)
            c.drawLine(cx - a, cy + a, cx + a, cy - a, line)
        }
    }
}
