package com.ezoo.download

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.util.Locale

/**
 * The app's language: the phone's when the app has it (else English), or
 * the one picked in the settings - whatever the phone's language is. The
 * texts: Strings.kt (android/tools/strings.py).
 */
object L {
    /** The languages, each in its own words (as in the Windows program). */
    val NAMES = linkedMapOf(
        "en" to "English", "ar" to "العربية", "fr" to "Français", "es" to "Español",
        "de" to "Deutsch", "pt" to "Português", "tr" to "Türkçe", "ru" to "Русский",
    )

    var lang by mutableStateOf("en")
        private set

    /** Right to left (Arabic). */
    val rtl: Boolean get() = lang == "ar"

    fun init(ctx: Context) {
        val saved = ctx.getSharedPreferences("app", Context.MODE_PRIVATE).getString("lang", null)
        val phone = Locale.getDefault().language.lowercase(Locale.ROOT)
        lang = saved?.takeIf { it in LANGS } ?: if (phone in LANGS) phone else "en"
    }

    fun set(ctx: Context, l: String) {
        if (l !in LANGS) return
        lang = l
        ctx.getSharedPreferences("app", Context.MODE_PRIVATE).edit().putString("lang", l).apply()
    }

    /** The text [key] in the language now, {0}, {1}... replaced by [args]. */
    fun t(key: String, vararg args: Any?): String {
        val all = TEXTS[key] ?: return key
        var s = all.getOrNull(LANGS.indexOf(lang)) ?: all[0]
        args.forEachIndexed { i, v -> s = s.replace("{$i}", v.toString()) }
        return s
    }
}
