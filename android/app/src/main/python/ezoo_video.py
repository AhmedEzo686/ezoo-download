"""Video pages for Ezoo Download on Android: yt-dlp finds the video and its
qualities; the app's engine (crates/android) makes the choices of them and
downloads, as the Windows program does with yt-dlp's -J answer."""

import json
import os
import sys

# ------------------------------------------------------------ a newer yt-dlp
# Sites change often and yt-dlp follows them: the app keeps the newest one
# (from yt-dlp's own releases, checked against their SHA2-256SUMS) in its
# files, and it is used before the one the app came with.

def _fresh_name(tag):
    # a new name for each version: the one in use is never written over
    return "yt-dlp-" + tag + ".zip"


def use_fresh(folder):
    """Put the newer yt-dlp (when there is one) first: before any import.
    Older copies (not in use: this runs at the start) are removed."""
    try:
        tag = open(os.path.join(folder, "yt-dlp.version")).read().strip()
    except Exception:
        return
    name = _fresh_name(tag)
    for f in os.listdir(folder):
        if f.startswith("yt-dlp-") and f != name:
            try:
                os.remove(os.path.join(folder, f))
            except Exception:
                pass
    p = os.path.join(folder, name)
    if os.path.isfile(p) and p not in sys.path:
        sys.path.insert(0, p)


def _builtin_version():
    try:
        from importlib.metadata import version as v

        return v("yt-dlp")
    except Exception:
        return ""


def update_ytdlp(folder):
    """Fetch yt-dlp's newest release into `folder` when it is newer than
    what the app has. Returns the version fetched, "" when nothing new."""
    import hashlib
    import ssl
    import urllib.error
    import urllib.request

    import certifi

    ctx = ssl.create_default_context(cafile=certifi.where())

    def get(u):
        req = urllib.request.Request(u, headers={"User-Agent": "Ezoo-Download"})
        with urllib.request.urlopen(req, timeout=60, context=ctx) as r:
            return r.read(), r.geturl()

    os.makedirs(folder, exist_ok=True)
    vfile = os.path.join(folder, "yt-dlp.version")
    have = ""
    if os.path.isfile(vfile):
        have = open(vfile).read().strip()
        if not os.path.isfile(os.path.join(folder, _fresh_name(have))):
            have = ""
    # the latest release: where its address goes names its version
    class _Stay(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *a, **k):
            return None

    stay = urllib.request.build_opener(urllib.request.HTTPSHandler(context=ctx), _Stay)
    try:
        r = stay.open(urllib.request.Request("https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS",
                                             headers={"User-Agent": "Ezoo-Download"}), timeout=60)
        where = r.geturl()
    except urllib.error.HTTPError as e:
        where = e.headers.get("Location", "")
    # .../releases/download/2026.11.23/SHA2-256SUMS
    parts = where.split("/")
    tag = parts[-2] if len(parts) >= 2 else ""
    # versions are dates (2026.11.30): compared as numbers
    def key(x):
        try:
            return tuple(int(n) for n in x.split("."))
        except Exception:
            return (0,)
    if key(tag) == (0,) or key(tag) <= max(key(have), key(_builtin_version())):
        return ""
    base = "https://github.com/yt-dlp/yt-dlp/releases/download/" + tag + "/"
    sums, _ = get(base + "SHA2-256SUMS")
    want = ""
    for line in sums.decode().splitlines():
        parts = line.split()
        if len(parts) == 2 and parts[1].lstrip("*") == "yt-dlp":
            want = parts[0].lower()
    if not want:
        return ""
    data, _ = get(base + "yt-dlp")
    if hashlib.sha256(data).hexdigest() != want:
        return ""
    # used from the next start (the one in use stays as it is)
    tmp = os.path.join(folder, _fresh_name(tag) + ".part")
    with open(tmp, "wb") as f:
        f.write(data)
    os.replace(tmp, os.path.join(folder, _fresh_name(tag)))
    with open(vfile + ".part", "w") as f:
        f.write(tag)
    os.replace(vfile + ".part", vfile)
    return tag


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


def embed_cover(path, url):
    """Put the video's picture into its MP3 (the cover players show).
    Returns "" when done, else why not."""
    import ssl
    import urllib.request

    import certifi
    from mutagen.id3 import APIC, ID3, ID3NoHeaderError

    ctx = ssl.create_default_context(cafile=certifi.where())
    req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
    with urllib.request.urlopen(req, timeout=30, context=ctx) as r:
        data = r.read(8 << 20)
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        mime = "image/png"
    elif data[:3] == b"\xff\xd8\xff":
        mime = "image/jpeg"
    else:
        return "not a JPEG or PNG picture"
    try:
        tags = ID3(path)
    except ID3NoHeaderError:
        tags = ID3()
    tags.delall("APIC")
    tags.add(APIC(encoding=3, mime=mime, type=3, desc="Cover", data=data))
    tags.save(path, v2_version=3)
    return ""
