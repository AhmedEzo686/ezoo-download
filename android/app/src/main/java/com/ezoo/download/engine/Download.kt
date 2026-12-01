package com.ezoo.download.engine

import org.json.JSONArray
import org.json.JSONObject

/** One download of the list (what [Engine.list] gives). */
data class Download(
    val id: Long,
    val name: String,
    val path: String,
    val category: String,
    val kind: String,
    val status: String,
    val error: String?,
    val total: Long?,
    val done: Long,
    val speed: Long,
    val eta: Long?,
    val url: String,
    val waiting: Boolean,
    val connections: Int,
    /** How far it is (0..1), as the engine counts it (parts too). */
    val fraction: Float = 0f,
) {
    /** "Download a part": "05:12 → 07:40" (from its name), else null. */
    val clip: String? get() = CLIP.find(name)?.let { m -> "${m.groupValues[1].replace('-', ':')} → ${m.groupValues[2].replace('-', ':')}" }

    /** The name without the part's times. */
    val shownName: String get() = if (clip != null) name.replace(CLIP, "").replace(Regex("""\s+\."""), ".").trim() else name

    val running get() = status == "Connecting" || status == "Downloading" || status == "Assembling"
    val queued get() = status == "Queued"
    val completed get() = status == "Completed"
    val failed get() = status == "Failed"
    val paused get() = status == "Paused"
    val torrent get() = kind == "Torrent"
    val progress: Float
        get() = when {
            completed -> 1f
            total != null && total > 0 -> (done.toFloat() / total).coerceIn(0f, 1f)
            else -> fraction.coerceIn(0f, 1f)
        }

    companion object {
        private val CLIP = Regex("""\s*\[(\d+(?:-\d\d)+) → (\d+(?:-\d\d)+)\]""")

        private fun JSONObject.optLongOrNull(k: String): Long? = if (isNull(k)) null else optLong(k)
        private fun JSONObject.optTextOrNull(k: String): String? = if (isNull(k)) null else optString(k)

        fun parseList(json: String): List<Download> = try {
            val a = JSONArray(json)
            List(a.length()) { i ->
                val o = a.getJSONObject(i)
                Download(
                    id = o.getLong("id"),
                    name = o.optString("name"),
                    path = o.optString("path"),
                    category = o.optString("category", "General"),
                    kind = o.optString("kind"),
                    status = o.optString("status"),
                    error = o.optTextOrNull("error"),
                    total = o.optLongOrNull("total"),
                    done = o.optLong("done"),
                    speed = o.optLong("speed"),
                    eta = o.optLongOrNull("eta"),
                    url = o.optString("url"),
                    waiting = o.optBoolean("waiting"),
                    connections = o.optInt("connections"),
                    fraction = o.optDouble("fraction", 0.0).toFloat(),
                )
            }
        } catch (e: Exception) {
            emptyList()
        }
    }
}
