package com.ezoo.download.engine

/**
 * The download engine of Ezoo Download (the same one as the Windows
 * program), in libezoo.so: crates/android.
 */
object Engine {
    init {
        System.loadLibrary("ezoo")
    }

    /** Starts it once. Null when it runs, else what went wrong. */
    external fun init(dataDir: String, downloadDir: String, nativeDir: String): String?

    /** A new download (started at once when [start]): its number (0 = not added). */
    external fun add(
        url: String, fileName: String?, referer: String?, cookies: String?, userAgent: String?,
        connections: Int, saveDir: String?, start: Boolean,
    ): Long

    /** What the link gives (JSON: page, name, size, category / error). Waits for the server. */
    external fun probe(url: String): String

    /** The folder (kind) of a file name: Video, Music, Programs ... */
    external fun categoryOf(name: String): String

    /** yt-dlp's JSON for a page made into the qualities (JSON: title, site, options / error). */
    external fun videoOptions(page: String, info: String): String

    /**
     * Download a quality given by [videoOptions]: its number (0 = not added).
     * [clipFrom] / [clipTo]: only this part (seconds); -1 = the whole video.
     */
    external fun addVideo(page: String, key: String, title: String?, saveDir: String?, start: Boolean, clipFrom: Double, clipTo: Double): Long

    /** The settings (JSON: dir, categoryFolders, connections, maxActive). */
    external fun settings(): String

    /** Change them (null dir: as it is). Null when saved, else why not. */
    external fun setSettings(dir: String?, categoryFolders: Boolean, connections: Int, maxActive: Int): String?

    /** The speed limit for all downloads (KB/s; 0: none). Null when saved. */
    external fun setSpeedLimit(kb: Int): String?

    /** A torrent's files: JSON [{index, path, size, done, selected}] ([] until known). */
    external fun torrentFiles(id: Long): String

    /** The torrent's files to get ("1,3"; empty: all). */
    external fun torrentSelect(id: Long, select: String)

    /** The folder a file of this name goes to with the settings now. */
    external fun folderFor(name: String): String

    /** The number of the download of this link already in the list, else 0. */
    external fun find(url: String): Long

    external fun start(id: Long)
    external fun pause(id: Long)
    external fun restart(id: Long)
    external fun remove(id: Long, deleteFile: Boolean)
    external fun startAll()
    external fun pauseAll()

    /** Something downloads or waits its turn. */
    external fun busy(): Boolean

    /** Every download, newest first (JSON). */
    external fun list(): String

    /** The downloads finished since the last call. */
    external fun takeCompleted(): LongArray

    /** Everything stops and the list is saved. */
    external fun shutdown()

    /** A newer version for this phone ("arm64" / "arm32"): JSON, {} = none, {error}. */
    external fun updateCheck(abi: String): String

    /** Download that version's APK into [dir]: its path, or "!" + why not. */
    external fun updateDownload(release: String, dir: String): String

    /** How far that download is (0..1000, -1 = size unknown). */
    external fun updateProgress(): Int
}
