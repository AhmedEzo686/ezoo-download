"""Video pages for Ezoo Download on Android: yt-dlp finds the video and its
qualities; the app's engine (crates/android) makes the choices of them and
downloads, as the Windows program does with yt-dlp's -J answer."""

import json


def info(url, cache_dir):
    """yt-dlp's full answer for a page, as JSON (the same as `yt-dlp -J`)."""
    import yt_dlp

    opts = {
        "quiet": True,
        "no_warnings": True,
        "noprogress": True,
        "noplaylist": True,
        "socket_timeout": 20,
        "cachedir": cache_dir or False,
    }
    with yt_dlp.YoutubeDL(opts) as ydl:
        found = ydl.extract_info(url, download=False)
        return json.dumps(ydl.sanitize_info(found))


def version():
    from yt_dlp.version import __version__

    return __version__


# TikTok's photo posts (a few pictures with music): yt-dlp has no
# extractor for them, so their pictures and music are read here with
# yt-dlp's own TikTok page reader.
import re as _re

_PHOTO = _re.compile(r"https?://(?:www\.|m\.)?tiktok\.com/@([\w.-]+)/photo/(\d+)")
_SHORT = _re.compile(r"https?://(?:(?:vm|vt)\.tiktok\.com|(?:www\.)?tiktok\.com/t)/")


def photos(url, cache_dir):
    """A TikTok photo post: JSON {title, images, music, page}; "" when the
    link is not one (a video, another site)."""
    import yt_dlp

    if not (_PHOTO.match(url) or _SHORT.match(url)):
        return ""
    opts = {"quiet": True, "no_warnings": True, "socket_timeout": 20, "cachedir": cache_dir or False}
    with yt_dlp.YoutubeDL(opts) as ydl:
        final = url
        if _SHORT.match(url):
            # where the short link goes
            try:
                final = ydl.urlopen(url).url
            except Exception:
                return ""
        m = _PHOTO.match(final)
        if not m:
            return ""
        user, post = m.groups()
        ie = ydl.get_info_extractor("TikTok")
        data, status = ie._extract_web_data_and_status(f"https://www.tiktok.com/@{user}/video/{post}", post)
        data = data or {}
        images = []
        for im in (data.get("imagePost") or {}).get("images") or []:
            urls = (im.get("imageURL") or {}).get("urlList") or []
            if urls:
                images.append(urls[0])
        if not images:
            raise Exception("no pictures were found in this post")
        music = (data.get("music") or {}).get("playUrl") or ""
        title = (data.get("desc") or "").strip() or f"tiktok-{post}"
        return json.dumps({"title": title, "images": images, "music": music, "page": final})


def playlist(url, cache_dir):
    """A playlist: JSON {title, entries: [{url, title, duration}]}; "" when
    the link is not one. Only the list is read (fast): each video's
    qualities are read when it is downloaded."""
    import yt_dlp

    opts = {
        "quiet": True,
        "no_warnings": True,
        "extract_flat": "in_playlist",
        "noplaylist": False,
        "playlistend": 500,
        "socket_timeout": 20,
        "cachedir": cache_dir or False,
    }
    with yt_dlp.YoutubeDL(opts) as ydl:
        info = ydl.extract_info(url, download=False)
    if not info or info.get("_type") not in ("playlist", "multi_video"):
        return ""
    entries = []
    for e in info.get("entries") or []:
        if not e:
            continue
        u = e.get("url") or e.get("webpage_url") or ""
        if not u.startswith("http") and e.get("id"):
            u = "https://www.youtube.com/watch?v=" + e["id"]
        if not u:
            continue
        entries.append({"url": u, "title": e.get("title") or "", "duration": e.get("duration") or 0})
    return json.dumps({"title": info.get("title") or "playlist", "entries": entries})
