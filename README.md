# 🎵 mscfetch

[![npm version](https://img.shields.io/npm/v/mscfetch.svg?color=cb3837)](https://www.npmjs.com/package/mscfetch)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
[![Node.js Version](https://img.shields.io/badge/node-%3E%3D18.0.0-brightgreen.svg)](https://nodejs.org/)

An interactive terminal CLI that searches YouTube, imports direct URLs or playlists, accumulates media into a batch queue, and downloads as high-fidelity MP3 audio or MP4 video with custom quality tiers.

---

## ⚡ Quick Start

Run directly with zero installation via `npx`:

```bash
npx mscfetch
```

Or install globally on your system:

```bash
npm install -g mscfetch
mscfetch
```

### Non-Interactive (Headless) Mode

Pass a search query or URL directly to skip the interactive TUI:

```bash
mscfetch "never gonna give you up" -o "./music" -f mp3 -Q 320k --json
```

Download directly as Xvid AVI (360p default, auto-numbered `1-title.avi`):

```bash
mscfetch "never gonna give you up" -f avi -Q 360p --numbered -o "./car-usb"
```

Batch-convert an existing folder of `.mp4` files into sequentially numbered Xvid `.avi` files:

```bash
mscfetch --convert "./mp4-folder" -o "./xvid-folder"
```

Flags: `-q/--query`, `-o/--output <dir>`, `-f/--format <mp3|mp4|avi>`, `-Q/--quality <tier>`, `-n/--limit <count>`, `-c/--convert <dir>`, `--numbered`, `--no-numbered`, `--search-only`, `--overwrite`, `--json`, `-y/--yes`, `-h/--help`, `-v/--version`.

---

## 📋 Prerequisites

1. **[Node.js](https://nodejs.org/)** (v18 or higher)
2. **[FFmpeg](https://ffmpeg.org/download.html)** in your system PATH (required for audio conversion, video merging, and metadata embedding)

### Installing FFmpeg

If FFmpeg is not detected, `mscfetch` will automatically offer to install it for you on supported platforms. You can also install it manually:

- **Windows**:
  ```powershell
  winget install Gyan.FFmpeg
  ```
  *(or via Chocolatey: `choco install ffmpeg`)*

- **macOS**:
  ```bash
  brew install ffmpeg
  ```

- **Linux (Ubuntu/Debian)**:
  ```bash
  sudo apt-get update && sudo apt-get install -y ffmpeg
  ```

---

## 🚀 Features

- **🔍 Robust Keyword Search**: Strips unwanted quotes, cleans HTML entities, safely parses multiline responses, and filters unplayable upcoming/live streams.
- **🔗 Direct Link & Playlist Batching**: Paste single or multiple URLs (space, comma, or newline separated) or full YouTube playlists directly into the CLI.
- **⚡ Smart Search Bar**: Pasting a direct URL into the regular search prompt automatically routes to direct media fetching rather than querying for the URL string.
- **📦 Dual Format Support (MP3 & MP4)**:
  - **🎵 MP3 Audio**: Extract audio with embedded ID3 metadata.
  - **🎬 MP4 Video**: Download full video streams merged with high-quality audio.
- **🎛️ Quality Preset Tiers**:
  - **Audio (MP3)**: `Best Available (~320kbps VBR 0)` *(Default)*, `256 kbps`, `192 kbps`, `128 kbps`.
  - **Video (MP4)**: `Best Available (Source Max / 4K / 1080p)` *(Default)*, `1080p (FHD)`, `720p (HD)`, `480p (SD)`, `360p (Data Saver)`.
- **📋 Multi-Search Batch Queue**: Search tracks, paste links, and assemble a batch before downloading everything in one run.
- **⚡ 2-Worker Concurrency Pool**: Parallelizes downloads with rate-limit protection.
- **🛡️ Windows/Unix Filename Sanitizer**: Automatically cleans illegal characters (`<>:"/\|?*`) and protects against path traversal.
- **📂 Cross-Platform Downloads**: Automatically resolves and saves output directly to `~/Downloads/MusicDownloads`.

---

## 💻 Workflow Example

```
🎵 Music Fetcher CLI 🎵

? 🔍 Search YouTube (Esc to exit): Green Day Wake Me Up When September Ends
✔ Found tracks

? 🎵 Select Tracks (mark with Space or d):
  [ ] 1.  Green Day - Wake Me Up When September Ends          Green Day               4:45
  [x] 2.  Green Day - Wake Me Up When September Ends (Video)   Green Day               4:45

✔ Added 1 track(s) to queue. Total queued: 1

? ⚡ Action Menu (Esc to search):
❯ 🔍 Search & add more songs
  🔗 Paste link(s) / playlist
  ⬇️  Download queue [1 track]
  🗑️  Clear queue
  ❌ Exit

? 📦 Select Download Format:
❯ 🎵 MP3 Audio (Best Available) • default high fidelity
  🎬 MP4 Video (Best Available) • default highest resolution

? 🔊 Select Audio Quality:
❯ 🌟 Best Available (~320 kbps) • highest fidelity VBR 0 (Default)
  🎵 256 kbps • high quality VBR 2
  🎵 192 kbps • standard audio quality VBR 4
  🎵 128 kbps • compact / small file size

⬇️  Starting batch MP3 (Best / 320kbps) download of 1 track(s)...
✔ [1/1] Downloaded (MP3 Best / 320kbps): Green Day - Wake Me Up When September Ends (Video)
✔ Completed! All files saved to: C:\Users\...\Downloads\MusicDownloads
```

---

## 🏗️ Architecture

Built using native ES Modules (`"type": "module"`) following a clean Model-View-Controller (MVC) pattern:

```
├── bin/
│   └── index.js              # Executable entrypoint (#!/usr/bin/env node)
├── src/
│   ├── config/
│   │   └── paths.js          # Cross-platform ~/Downloads/MusicDownloads resolution
│   ├── controllers/
│   │   └── appController.js  # Main application event & queue loop
│   ├── models/
│   │   └── track.js          # Track data structure & duration formatting
│   ├── services/
│   │   ├── searchService.js  # yt-dlp metadata query & URL playlist resolution
│   │   └── downloadService.js# yt-dlp MP3/MP4 extraction & quality concurrency queue
│   ├── utils/
│   │   └── envCheck.js       # FFmpeg presence verification & auto-installer
│   └── views/
│       ├── customPrompts.js  # Non-destructive Esc navigation & selection controls
│       └── terminalView.js   # Formatted tables, quality prompts, spinners, & menus
├── package.json
└── README.md
```

---

## 📄 License

MIT © [EaRebusa](https://github.com/EaRebusa)
