# Lumen

A local-first photo and video album for Linux. Lumen indexes the photos and
videos that already live on your disk and gives you a fast timeline, albums,
folders, places, tags and search. There's no cloud, no account and no network
access, and **your original files are never modified**.

Built with Tauri 2, Rust and Svelte 5.

- **Timeline**: a chronological grid grouped by day, month or year, with a date
  scrubber. The grid is virtualized and stays smooth with 50k+ items.
- **Albums**: create, rename and delete albums. Add items with multi-select and
  "Add to album", or drag tiles onto an album in the sidebar.
- **Folders**: a tree that mirrors each library folder on disk.
- **Viewer**: full screen, with ←/→ to navigate, Esc to close, wheel or
  double-click to zoom, drag to pan, `I` for the info panel (EXIF summary, GPS,
  tags) and `F` to favorite. Videos play inline.
- **Search and filters**: search by filename or tag, filter by date range, tags,
  or photos/videos.
- **Organize**: multi-select (click, Ctrl-click, Shift-click a range,
  Ctrl+A), then favorite, tag, add to an album or export (copy to a folder).
- **Import**: copy from folders, SD cards or phones into a date-based folder
  structure (default `%Y/%m/%d`), or index folders in place. You can also drop
  folders onto the window.
- **Places**: GPS-tagged items grouped by location. No map tiles are fetched.
- **Duplicates**: lists sets of identical files. Lumen shows them but never
  deletes anything.
- **Live updates**: Lumen watches library folders and picks up added, changed,
  moved and deleted files while it runs.

## Install system dependencies

### Build tools (Debian/Ubuntu)

```sh
sudo apt install build-essential curl wget file pkg-config \
  libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libssl-dev
```

Fedora: `sudo dnf install webkit2gtk4.1-devel gtk3-devel libsoup3-devel librsvg2-devel openssl-devel`
Arch: `sudo pacman -S webkit2gtk-4.1 gtk3 libsoup3 librsvg base-devel`

You also need Rust (stable, via [rustup](https://rustup.rs)) and Node.js 20+.

### ffmpeg (optional, recommended)

```sh
sudo apt install ffmpeg          # Fedora: sudo dnf install ffmpeg   Arch: sudo pacman -S ffmpeg
```

Lumen calls `ffmpeg` and `ffprobe` from your `PATH` for:

- video poster thumbnails (taken around the 1 s mark, skipping black frames)
- playing videos the webview can't decode, by converting them while they play
- video capture date, duration, dimensions and GPS (`ffprobe`)
- thumbnails for still formats the built-in decoder can't read, such as
  **HEIC/HEIF** and AVIF

Without ffmpeg Lumen still works. Videos get a placeholder tile and dates fall
back to the file's modified time. The status bar and Settings → About show
whether ffmpeg was found.

### Video playback codecs

In-app video playback uses WebKitGTK, which uses GStreamer. For H.264/AAC
(most phone and camera video), install:

```sh
sudo apt install gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav
```

Videos the webview can't play are converted on the fly. The viewer first
plays the original directly. If that fails, Lumen asks the loopback media
server for `/stream/{id}?start=…`. The server runs ffmpeg to turn the file into
fragmented MP4 (H.264, at most 1920 px, plus AAC stereo) and streams it as it's
produced. Formats that fail in different ways are all caught:

- an error event (e.g. WMV without the codec),
- audio playing with no picture (e.g. Xvid AVI, ProRes),
- playback that stalls (e.g. MPEG-2).

For the rest of the session, that file type is converted straight away.

Converted playback has its own controls. Seeking restarts the conversion at the
new position, because a live stream has no byte ranges. Space/K play or pause,
and J/L skip 10 s. The header button (↻) forces conversion when a video plays
but looks wrong. Closing the viewer stops ffmpeg. Conversion needs ffmpeg built
with libx264 (standard in distro packages). HDR video is converted without tone
mapping, so it looks washed out. Without ffmpeg, the viewer offers to open the
video in your system player instead.

## Build and run

```sh
npm install
npm run tauri dev                  # development, with hot reload
npm run tauri build                # release build: .deb and AppImage in src-tauri/target/release/bundle/
npm run tauri build -- --no-bundle # release binary only: src-tauri/target/release/lumen
```

Tests:

```sh
cd src-tauri && cargo test   # unit tests + an end-to-end scan/move/import test
npm run check                # Svelte/TypeScript type-check
```

## Adding library folders

On first launch Lumen offers to use `~/Pictures` if it exists. One click and the
timeline starts filling in. You can also:

- Click **Settings → Library folders → Add folder…**, or
- Click **Import**, choose **Leave in place**, and pick one or more folders.

Folders are scanned recursively. Hidden folders (`.something`) and NAS metadata
folders (`@eaDir`, `#recycle`) are skipped. Library folders can't overlap: you
can't add a folder that's inside, or contains, an existing one.

Scans are incremental. Only new files, or files whose size or modified time
changed, are read again. Lumen rescans on every start to catch changes made
while it was closed. While it runs, it watches the folders with inotify. If a
library folder is unavailable (for example an unmounted drive), Lumen leaves its
index alone and doesn't wipe it.

If a file is moved or renamed within the library, Lumen matches it by its
content fingerprint, so its tags, favorites and album memberships stay with it.

**Removing** a library folder only removes it from Lumen's index. Nothing on
disk is touched.

## Importing and the directory structure template

**Import** copies photos and videos from a source (a folder, an SD card under
`/media/$USER` or `/run/media/$USER`, or a phone or camera mounted by GNOME/gvfs
over MTP/PTP) into one of your library folders. Detected cards and phones appear
as one-click chips in the Import dialog. The originals are only read, never
modified or deleted.

The destination path comes from a **template**. The default is:

```
%Y/%m/%d
```

So a photo taken on 10 March 2009 named `IMG_0001.JPG` is copied to:

```
<library>/2009/03/10/IMG_0001.JPG
```

| Placeholder | Meaning                      | Example        |
|-------------|------------------------------|----------------|
| `%Y`        | year                         | `2009`         |
| `%y`        | 2-digit year                 | `09`           |
| `%m`        | month (01–12)                | `03`           |
| `%B` / `%b` | month name / short name      | `March` / `Mar` |
| `%d`        | day (01–31)                  | `10`           |
| `%H`        | hour (00–23)                 | `14`           |
| `%M`        | minute                       | `05`           |
| `%S`        | second                       | `09`           |
| `%f`        | original filename, no extension | `IMG_0001`  |
| `%e`        | original extension           | `JPG`          |
| `%F`        | original filename with extension | `IMG_0001.JPG` |
| `%t`        | media type                   | `Photos` / `Videos` |
| `%%`        | a literal `%`                |                |

Rules:

- If the template has no `%f` or `%F`, it describes **folders only** and the
  original filename is kept. For example, `%Y/%m - %B` gives `2009/03 - March/IMG_0001.JPG`.
- If it uses `%f`, the last segment becomes the filename. The original extension
  is added if you didn't include it. For example, `%Y/%Y%m%d_%H%M%S_%f` gives
  `2009/20090310_140509_IMG_0001.JPG`.
- The date comes from EXIF `DateTimeOriginal` (or video metadata). If that's
  missing, Lumen uses a date in the filename (such as `IMG_20090310_140509.jpg`
  or `Screenshot 2009-03-10 at 14.05.09.png`), and failing that, the file's
  modified time.
- If a different file already has that name, Lumen appends ` (1)`, ` (2)`, and
  so on. If an identical file is already there, Lumen skips the copy.
- With **Skip files already in the library** turned on (the default), files whose
  content is already indexed anywhere in the library are not copied again, so
  re-importing the same card is safe.
- Copied files keep the source's modified time.

The Import dialog shows a live preview of where the first few files will go. Your
last-used template and destination are saved as defaults. You can also change
them in **Settings → Import**.

## Architecture

```
┌───────────────────────── Svelte 5 frontend (presentation only) ─────────────────────────┐
│ Sidebar · Toolbar · virtualized MediaGrid · Viewer · Import/Tag/Album dialogs · views    │
└──────────────┬─────────────────────────────┬──────────────────────────────┬──────────────┘
         invoke() commands          lumen:// protocol (images)       http://127.0.0.1 (video)
┌──────────────┴─────────────────────────────┴──────────────────────────────┴──────────────┐
│ Rust core (src-tauri/src)                                                                 │
│  commands.rs   all DB/filesystem operations the UI needs                                  │
│  scanner.rs    "indexer" thread: incremental walk → rayon metadata extraction → SQLite    │
│  metadata.rs   EXIF (kamadak-exif, pure Rust), ffprobe for video, filename dates, hash    │
│  thumbs.rs     background thumbnail workers + on-demand LIFO queue for visible tiles      │
│  importer.rs   template rendering, copy-with-dedupe, progress                             │
│  watcher.rs    notify/inotify watcher, debounced into indexer jobs                        │
│  protocol.rs   lumen://localhost/thumb/{s|l}/{id}, lumen://localhost/orig/{id}           │
│  media_server.rs  loopback server for <video>: originals (Range) + ffmpeg conversion      │
│  db.rs         schema + the Filter → SQL builder shared by every view                     │
└───────────────────────────────────────────────────────────────────────────────────────────┘
```

- **Frontend only presents.** Every filesystem and database operation is a Rust
  command. Images are served by id over the custom `lumen://` protocol, so the
  webview never sees raw file paths and needs no broad filesystem scope.
- **Nothing heavy runs on the UI thread.** Scanning runs on a dedicated
  `indexer` thread, with metadata extraction fanned out through rayon.
  Thumbnails are made by a separate worker pool, newest items first. Imports run
  on their own thread. Commands are async. Progress is pushed to the UI as
  events (`scan-progress`, `thumbs-progress`, `import-progress`,
  `library-changed`) and shown in the status bar.
- **Timeline virtualization.** The grid first loads only group sizes (`GROUP BY`
  day/month/year, about 20 ms for 60k items). From those it computes the full
  layout, then fetches items in pages of 240 as they scroll into view. Only
  tiles near the viewport exist in the DOM. A thumbnail that isn't cached yet is
  generated on demand by a LIFO queue, so whatever is on screen right now wins.
- **Video.** WebKitGTK's media pipeline can't read custom URI schemes, so
  `<video>` streams from a loopback HTTP server bound to `127.0.0.1` with a
  random per-session token in every URL. It serves indexed media by id only:
  `/orig/{id}` is the file itself (with Range support) and `/stream/{id}` is a
  live ffmpeg conversion for formats the webview can't decode (at most 3 at
  once).

### Where data lives

| What | Default location (Linux) |
|------|--------------------------|
| Settings | `~/.config/dev.lumen.desktop/config.json` |
| SQLite index | `~/.local/share/dev.lumen.desktop/lumen.db` |
| Thumbnail cache | `~/.local/share/dev.lumen.desktop/cache/thumbs/{s,l}/` |

The database file and thumbnail cache can be moved in **Settings → Storage**.
The change takes effect after a restart, and existing data isn't moved. Deleting
the cache folder is safe because thumbnails are regenerated. Deleting the
database resets the library, including albums, tags and favorites.

Thumbnails come in two sizes, stored as JPEG. `s` has a 360 px short side and
is used for the grid. `l` fits in 1920 px and is used for the viewer and for
formats the webview can't display. They're keyed by media id. When a file
changes, its thumbnails are deleted and regenerated.

### Index schema (SQLite)

- `media`: path, dir, filename, ext, size, mtime, capture date (`taken_at`) and
  its source (`exif` / `video` / `filename` / `mtime`), width, height,
  orientation, duration, GPS lat/lon, camera make/model, an EXIF summary (JSON),
  content hash, thumbnail path and state, favorite flag
- `roots`: library folders
- `tags`, `media_tags`: tags
- `albums`, `album_items`: user albums

`taken_at` stores the local wall-clock capture time as seconds since the epoch,
so a photo taken at 14:05 always groups under the day it was taken, whatever
time zone you browse from.

Every file gets a quick hash: BLAKE3 over the file size plus its first and
last 64 KiB. It's fast enough to compute during a scan, even for multi-GB
videos. Two files with the same quick hash are only *candidates*. After each
scan, Lumen computes a full BLAKE3 of the whole file (`full_hash`) for those
candidates only. Files count as duplicates, in the Duplicates view and when
import skips them, only when their full hashes match. Move detection (which
keeps tags and albums when a file is moved or renamed) also compares full
hashes when one has been stored.

## Formats and limitations

- **Photos:** JPEG, PNG, GIF, WebP, TIFF and BMP are decoded natively. **HEIC/HEIF
  and AVIF** are indexed (including their EXIF), and their thumbnails come from
  ffmpeg. Without ffmpeg they show a placeholder. The viewer shows HEIC/TIFF
  through the 1920 px preview, because the webview can't render the originals.
- **Videos:** MP4, MOV, M4V, MKV, WebM, AVI, 3GP, MTS/M2TS, WMV and MPEG are
  indexed. They play inline directly when your GStreamer codecs support them,
  and otherwise through ffmpeg conversion (see "Video playback codecs").
- **RAW** (CR2, NEF, ARW, DNG…) is not indexed in v1.
- **Orientation:** the EXIF orientation tag (all 8 values, including mirrored)
  is applied to thumbnails, and the viewer shows originals upright. Width and
  height in the index and the info panel are the upright size. Rotated phone
  videos (display-matrix rotation) play and get posters the right way up. HEIC
  rotation comes from ffmpeg.
- Rotate/flip and other edits are deliberately out of scope. Lumen never writes
  to your originals.
- **MTP:** phones are reached through the desktop's gvfs mount
  (`/run/user/$UID/gvfs/mtp:…`). Unlock the phone and choose "File transfer" so
  it appears. Large MTP transfers are slower than a card reader.
- Places shows coordinates and a simple world plot, with no reverse geocoding or
  map tiles, because Lumen makes no network requests.
- Dragging tiles onto sidebar albums uses HTML5 drag-and-drop. If your WebKitGTK
  build interferes with it, use **Add to album** in the selection bar.
