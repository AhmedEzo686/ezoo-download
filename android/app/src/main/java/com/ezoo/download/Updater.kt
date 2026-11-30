package com.ezoo.download

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import com.ezoo.download.engine.Engine
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File

/**
 * The app updates itself, like the Windows program (updates can't be
 * turned off): it looks for a newer version when it starts and every few
 * hours, downloads it (signed by Ezoo Download, checked by its SHA-256) and
 * installs it. Android asks the user to allow it the first time; on Android
 * 12 and newer the later updates install by themselves.
 */
object Updater {
    sealed class State {
        data object Idle : State()
        data object Checking : State()
        data class Latest(val version: String) : State()
        data class Downloading(val version: String, val permille: Int) : State()
        data class Ready(val version: String, val apk: String) : State()
        data object Installing : State()
        data class Failed(val why: String) : State()
    }

    var state by mutableStateOf<State>(State.Idle)
        private set

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var started = false
    private var busy = false

    /** "arm64" or "arm32": which APK fits this phone. */
    private fun abi(): String = if (Build.SUPPORTED_ABIS.any { it == "arm64-v8a" }) "arm64" else "arm32"

    fun current(ctx: Context): String = try {
        ctx.packageManager.getPackageInfo(ctx.packageName, 0).versionName ?: ""
    } catch (_: Exception) {
        ""
    }

    /** Looks now and then every six hours, as long as the app runs. */
    fun startAuto(ctx: Context) {
        if (started) return
        started = true
        val app = ctx.applicationContext
        scope.launch {
            delay(8_000)
            while (isActive) {
                check(app, quiet = true)
                delay(6 * 3600_000L)
            }
        }
    }

    /** Look for a newer version; download and install it when there is one. */
    fun check(ctx: Context, quiet: Boolean = false) {
        if (busy) return
        val ready = state
        if (ready is State.Ready && File(ready.apk).isFile) {
            install(ctx, ready.apk, ready.version)
            return
        }
        busy = true
        val app = ctx.applicationContext
        scope.launch {
            try {
                if (!quiet) state = State.Checking
                val found = withContext(Dispatchers.IO) { JSONObject(Engine.updateCheck(abi())) }
                if (found.has("error")) {
                    state = if (quiet) State.Idle else State.Failed(found.getString("error"))
                    return@launch
                }
                val version = found.optString("version")
                if (version.isEmpty()) {
                    state = State.Latest(current(app))
                    return@launch
                }
                state = State.Downloading(version, -1)
                val watch = launch {
                    while (isActive) {
                        state = State.Downloading(version, Engine.updateProgress())
                        delay(400)
                    }
                }
                val dir = File(app.cacheDir, "update")
                val path = withContext(Dispatchers.IO) { Engine.updateDownload(found.toString(), dir.path) }
                watch.cancel()
                if (path.startsWith("!")) {
                    state = State.Failed(path.removePrefix("!"))
                    return@launch
                }
                state = State.Ready(version, path)
                install(app, path, version)
            } catch (e: Exception) {
                state = State.Failed(e.message ?: e.toString())
            } finally {
                busy = false
            }
        }
    }

    /** Hand the APK to Android's installer (an update of this very app). */
    fun install(ctx: Context, apk: String, version: String) {
        val app = ctx.applicationContext
        state = State.Installing
        scope.launch {
            try {
                withContext(Dispatchers.IO) {
                    val pi = app.packageManager.packageInstaller
                    val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
                    params.setAppPackageName(app.packageName)
                    // Android 12 and newer: no question when this app
                    // installed the version that is there
                    if (Build.VERSION.SDK_INT >= 31) params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
                    if (Build.VERSION.SDK_INT >= 33) params.setPackageSource(PackageInstaller.PACKAGE_SOURCE_DOWNLOADED_FILE)
                    val f = File(apk)
                    params.setSize(f.length())
                    val id = pi.createSession(params)
                    pi.openSession(id).use { s ->
                        s.openWrite("ezoo.apk", 0, f.length()).use { out ->
                            f.inputStream().use { it.copyTo(out, 1 shl 16) }
                            s.fsync(out)
                        }
                        val flags = PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
                        val done = PendingIntent.getBroadcast(
                            app, 7, Intent(app, UpdateReceiver::class.java).putExtra("version", version), flags,
                        )
                        s.commit(done.intentSender)
                    }
                }
            } catch (e: Exception) {
                state = State.Failed(e.message ?: e.toString())
            }
        }
    }

    /** The installer answered (UpdateReceiver). */
    internal fun answered(ctx: Context, status: Int, message: String?, confirm: Intent?, version: String) {
        when (status) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                val ready = state
                state = if (ready is State.Installing || ready is State.Ready) {
                    State.Ready(version, (ready as? State.Ready)?.apk ?: File(ctx.cacheDir, "update").listFiles()?.firstOrNull()?.path ?: "")
                } else ready
                if (confirm == null) return
                confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                if (MainActivity.visible) {
                    try {
                        ctx.startActivity(confirm)
                        return
                    } catch (_: Exception) {
                    }
                }
                // the app is not on the screen: a notification asks
                val tap = PendingIntent.getActivity(
                    ctx, 8, confirm,
                    PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0),
                )
                val n = NotificationCompat.Builder(ctx, EzooApp.CH_DONE)
                    .setSmallIcon(R.drawable.ic_notify)
                    .setContentTitle(L.t("n_upd_title"))
                    .setContentText(L.t("n_upd_text", version))
                    .setContentIntent(tap)
                    .setAutoCancel(true)
                    .build()
                try {
                    NotificationManagerCompat.from(ctx).notify(999, n)
                } catch (_: SecurityException) {
                }
            }
            PackageInstaller.STATUS_SUCCESS -> state = State.Latest(version)
            PackageInstaller.STATUS_FAILURE_ABORTED -> {
                // the user said no: the update waits (it can't be skipped)
                val apk = File(ctx.cacheDir, "update").listFiles()?.firstOrNull()?.path
                state = if (apk != null) State.Ready(version, apk) else State.Idle
            }
            else -> state = State.Failed(message ?: "status $status")
        }
    }
}

/** Android's installer tells how the update went. */
class UpdateReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        val message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
        @Suppress("DEPRECATION")
        val confirm = if (Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
        else intent.getParcelableExtra(Intent.EXTRA_INTENT)
        Updater.answered(context, status, message, confirm, intent.getStringExtra("version") ?: "")
    }
}
