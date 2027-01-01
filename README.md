# 🎵 mscfetch v2 (Rust + Ratatui)

[![npm version](https://img.shields.io/npm/v/mscfetch.svg?color=cb3837)](https://www.npmjs.com/package/mscfetch)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
[![Rust](https://img.shields.io/badge/Rust-Ratatui_TUI-f97316)](https://www.rust-lang.org/)

A fast, dependable terminal music & video fetcher written in **Rust** with a **3-tab Ratatui TUI**, streaming headless `--json` / `--ndjson` API, Xvid AVI batch converter, and zero-install `npx` delivery.

---

## ⚡ Quick Start

Run directly with zero installation via `npx` (downloads the prebuilt native binary for your OS):

```bash
npx mscfetch
```

Or install globally:

```bash
npm install -g mscfetch
mscfetch
```

Or build from source with Cargo:

```bash
cargo build --release
./target/release/mscfetch
```

---

## 🖥️ 3-Tab Ratatui TUI

Launch `mscfetch` with no arguments (or `mscfetch -o <dir>`) to open the interactive cockpit:

- **`[1] Search & Queue`:** Smart search/URL bar (auto-detects pasted YouTube links & playlists), 60/40 split pane with live `/` filtering, `Space`/`d` queue toggling, `a` select-all, `x`/`c` queue management, and `D` for the Download Options modal (`MP3` / `MP4` / `AVI Xvid`, quality tier, auto-numbering, overwrite).
- **`[2] Downloads`:** Live per-track `%` gauge, speed, ETA, status badges (`Queued` / `Downloading` / `Converting` / `Done` / `Skipped` / `Failed`), `r` retry failed, and clean `Esc` / `Ctrl+C` process-tree cancellation.
- **`[3] Xvid Converter`:** Batch-convert local `.mp4` folders to sequentially numbered Xvid `.avi` files (`1-song.avi`) with quality scaling and live conversion logs.
- **Controls:** Keyboard-first (`1/2/3`, `Tab`, `↑↓`/`jk`, `/`, `s`, `D`, `?`, `Esc`) + mouse click & scroll, with `NO_COLOR` fallback.

---

## 🤖 Non-Interactive (Headless) Mode

Pass a query, URL, or `--convert <dir>` to run headlessly (ideal for scripts and companion apps):

```bash
# Search-only with structured JSON (schemaVersion: 2)
mscfetch -q "never gonna give you up" --search-only -n 5 --json

# Download MP3 (320k) with real-time NDJSON progress & clean timeout
mscfetch -q "https://youtu.be/dQw4w9WgXcQ" -o "./music" -f mp3 -Q 320k --timeout 170 --ndjson

# Download directly as auto-numbered Xvid AVI (360p default)
mscfetch "never gonna give you up" -f avi -Q 360p --numbered -o "./car-usb"

# Batch-convert an existing folder of .mp4 files to Xvid .avi
mscfetch --convert "./mp4-folder" -o "./xvid-folder" -Q 480p --json
```

### CLI Options

| Flag | Description |
| :--- | :--- |
| `-q, --query <text>` | Search query or direct URL(s) (or pass positionally) |
| `-o, --output <dir>` | Output directory (default: `~/Downloads/MusicDownloads`) |
| `-f, --format <fmt>` | Output format: `mp3` \| `mp4` \| `avi` (default: `mp3`) |
| `-Q, --quality <tier>` | Audio: `320k`, `256k`, `192k`, `128k` · Video/Xvid: `best`, `1080p`, `720p`, `480p`, `360p` |
| `-n, --limit <count>` | Max tracks to download/return (default: `1` download, `5` search-only, all URLs) |
| `-c, --convert <dir>` | Batch-convert all `.mp4` files in `<dir>` to Xvid `.avi` |
| `--numbered` / `--no-numbered` | Enable auto-numbering on AVI downloads / disable on `--convert` |
| `--search-only` | Return search results without downloading |
| `--overwrite` | Overwrite existing files (default: skip existing) |
| `--timeout <sec>` | Per-operation timeout with full child-tree termination |
| `--concurrency <n>` | Max parallel downloads (default: `2`) |
| `--cookies <file>` | Netscape `cookies.txt` path (or env `MSCFETCH_COOKIES`) |
| `--cookies-from-browser <name>` | Browser profile for cookies (or env `MSCFETCH_COOKIES_FROM_BROWSER`) |
| `--json` | Emit a single `schemaVersion: 2` JSON object to `stdout` |
| `--ndjson` | Stream newline-delimited JSON progress & summary events to `stdout` |
| `-y, --yes` | Force non-interactive mode |
| `-h, --help` / `-v, --version` | Show help or version |

---

## 📋 Prerequisites & Dependency Handling

- **`yt-dlp` (Automatic 3-tier resolution):** Uses system `PATH` -> managed cache (`~/.cache/mscfetch/bin/yt-dlp`) -> automatic first-run download with SHA-256 verification and 24h update check.
- **`FFmpeg` (Required for conversion/merging):** In TUI mode, `mscfetch` offers to run your OS install command automatically (`winget`, `brew`, `apt-get`, `dnf`, `pacman`, `apk`, `zypper`). In headless `--json`/`--ndjson` mode, missing FFmpeg emits `errorCode: "FFMPEG_NOT_FOUND"`.

---

## 🏗️ Architecture

```text
├── Cargo.toml                  # Rust workspace manifest
├── crates/
│   ├── mscfetch-core/          # Search, URL extraction, 3-tier yt-dlp, download pool, Xvid converter, process tree manager
│   └── mscfetch-cli/           # Clap CLI, headless --json/--ndjson runner, Ratatui 3-tab TUI
├── bin/
│   └── index.js                # Thin zero-dependency npx launcher
├── npm/                        # Platform optionalDependencies (@madbabushka/mscfetch-win32-x64, darwin-arm64, darwin-x64, linux-x64)
└── .github/workflows/          # Cross-compile, GitHub Releases, and npm publish workflow
```

---

## 📄 License

MIT © [EaRebusa](https://github.com/EaRebusa)
