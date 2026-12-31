import ytDlp from 'yt-dlp-exec';
import fs from 'node:fs';
import path from 'node:path';
import { getDownloadDir } from '../config/paths.js';
import {
  convertMp4ToXvid,
  findNextFileNumber,
  findExistingNumberedFile,
} from './converterService.js';

const WINDOWS_RESERVED_NAMES = /^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\..*)?$/i;
const MAX_FILENAME_LENGTH = 180;

export function sanitizeFilename(title) {
  if (!title || typeof title !== 'string') {
    return 'untitled_track';
  }
  let stripped = title
    .replace(/[\x00-\x1f\x7f]/g, '')
    .replace(/[<>:"/\\|?*]/g, '')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/^[. ]+/, '')
    .replace(/[. ]+$/, '');

  if (!stripped) {
    return 'untitled_track';
  }

  if (WINDOWS_RESERVED_NAMES.test(stripped)) {
    stripped = `_${stripped}`;
  }

  if (stripped.length > MAX_FILENAME_LENGTH) {
    stripped = stripped.slice(0, MAX_FILENAME_LENGTH).replace(/[. ]+$/, '');
  }

  return stripped.length > 0 ? stripped : 'untitled_track';
}

function extractCleanError(error) {
  const raw = error?.stderr || error?.message || String(error);
  const lines = String(raw).split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
  const errorLine = lines.find((l) => /^ERROR:/i.test(l));
  return errorLine || lines[lines.length - 1] || 'Unknown download error';
}

export function buildVideoFormatStr(quality) {
  if (quality === '1080p') {
    return 'bestvideo[height<=1080][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=1080]+bestaudio/best[height<=1080]/best';
  }
  if (quality === '720p') {
    return 'bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=720]+bestaudio/best[height<=720]/best';
  }
  if (quality === '480p') {
    return 'bestvideo[height<=480][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=480]+bestaudio/best[height<=480]/best';
  }
  if (quality === '360p') {
    return 'bestvideo[height<=360][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=360]+bestaudio/best[height<=360]/best';
  }
  return 'bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo+bestaudio/best[ext=mp4]/best';
}

export function isHttp403Error(error) {
  const raw = String(error?.stderr || error?.message || error || '');
  return /HTTP Error 403|403:\s*Forbidden/i.test(raw);
}

function delay(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export function buildYtDlpOptions({
  isVideo,
  isXvid,
  videoFormatStr,
  audioQuality,
  outputTemplate,
  overwrite,
  extractorArgs,
  rmCacheDir = false,
}) {
  const overwriteFlags =
    isXvid || overwrite ? { forceOverwrites: true } : { noOverwrites: true };
  const extraFlags = {
    retries: 3,
    fragmentRetries: 3,
    ...(extractorArgs ? { extractorArgs } : {}),
    ...(rmCacheDir ? { rmCacheDir: true } : {}),
  };

  if (isVideo) {
    return {
      format: videoFormatStr,
      mergeOutputFormat: 'mp4',
      ...(isXvid ? {} : { remuxVideo: 'mp4' }),
      output: outputTemplate,
      embedMetadata: true,
      noWarnings: true,
      noPlaylist: true,
      ...overwriteFlags,
      ...extraFlags,
      jsRuntimes: 'node',
    };
  }

  return {
    extractAudio: true,
    audioFormat: 'mp3',
    audioQuality,
    output: outputTemplate,
    embedMetadata: true,
    noWarnings: true,
    noPlaylist: true,
    ...overwriteFlags,
    ...extraFlags,
    format: 'bestaudio/best',
    jsRuntimes: 'node',
  };
}

export async function downloadTrack(track, options = {}) {
  if (!track || !track.url) {
    return {
      success: false,
      title: track?.title || 'Unknown Track',
      error: 'Missing track URL',
    };
  }

  const format = options.format === 'mp4' ? 'mp4' : options.format === 'avi' ? 'avi' : 'mp3';
  const quality = options.quality || (format === 'mp4' ? 'best' : format === 'avi' ? '360p' : '320k');
  const isVideo = format === 'mp4' || format === 'avi';
  const isXvid = format === 'avi';
  const downloadDir = getDownloadDir(options.outputDir);
  const sanitizedTitle = options.filenameOverride || sanitizeFilename(track.title);
  const expectedPath = path.join(downloadDir, `${sanitizedTitle}.${format}`);

  if (!options.overwrite && fs.existsSync(expectedPath)) {
    return {
      success: true,
      skipped: true,
      title: track.title,
      format,
      quality,
      path: expectedPath,
    };
  }

  const downloadBaseName = isXvid ? `${sanitizedTitle}.__tmp_xvid` : sanitizedTitle;
  const safeDir = downloadDir.replace(/%/g, '%%');
  const safeTemplateName = downloadBaseName.replace(/%/g, '%%');
  const outputTemplate = path.join(safeDir, `${safeTemplateName}.%(ext)s`);
  const videoFormatStr = buildVideoFormatStr(quality);

  const audioQualityMap = {
    '320k': '0',
    '256k': '2',
    '192k': '4',
    '128k': '5',
  };
  const audioQuality = audioQualityMap[quality] || '0';

  const findTempMediaFile = () => {
    const prefix = `${downloadBaseName}.`;
    const candidates = fs
      .readdirSync(downloadDir)
      .filter((f) => f.startsWith(prefix) && !/\.(part|ytdl|aria2)$/i.test(f));
    const mp4Match = candidates.find((f) => /\.mp4$/i.test(f));
    const chosen = mp4Match || candidates[0];
    return chosen ? path.join(downloadDir, chosen) : null;
  };

  const cleanupTempFiles = () => {
    if (!isXvid || !fs.existsSync(downloadDir)) return;
    const prefix = `${downloadBaseName}.`;
    for (const f of fs.readdirSync(downloadDir)) {
      if (f.startsWith(prefix)) {
        try {
          fs.unlinkSync(path.join(downloadDir, f));
        } catch {
          // ignore temp cleanup failure
        }
      }
    }
  };

  try {
    const attempts = [
      { extractorArgs: undefined, rmCacheDir: false, waitMs: 0 },
      { extractorArgs: 'youtube:player_client=android,web', rmCacheDir: true, waitMs: 1500 },
      { extractorArgs: 'youtube:player_client=tv,web', rmCacheDir: false, waitMs: 2000 },
    ];

    let lastError;
    for (let i = 0; i < attempts.length; i++) {
      const attempt = attempts[i];
      if (attempt.waitMs > 0) {
        await delay(attempt.waitMs);
      }

      const ytdlpOptions = buildYtDlpOptions({
        isVideo,
        isXvid,
        videoFormatStr,
        audioQuality,
        outputTemplate,
        overwrite: Boolean(options.overwrite),
        extractorArgs: attempt.extractorArgs,
        rmCacheDir: attempt.rmCacheDir,
      });

      try {
        await ytDlp.exec(track.url, ytdlpOptions);
        lastError = null;
        break;
      } catch (err) {
        lastError = err;
        if (!isHttp403Error(err) || i === attempts.length - 1) {
          throw err;
        }
      }
    }

    if (lastError) {
      throw lastError;
    }

    if (isXvid) {
      const actualTempPath = findTempMediaFile();
      if (!actualTempPath) {
        return {
          success: false,
          skipped: false,
          title: track.title,
          format,
          quality,
          error: 'Temporary video file was not created by yt-dlp',
        };
      }
      const convRes = await convertMp4ToXvid(actualTempPath, expectedPath, {
        overwrite: options.overwrite,
      });
      if (!convRes.success) {
        return {
          success: false,
          skipped: false,
          title: track.title,
          format,
          quality,
          error: convRes.error,
        };
      }
    } else if (!fs.existsSync(expectedPath)) {
      return {
        success: false,
        skipped: false,
        title: track.title,
        format,
        quality,
        error: `Download finished but expected output file was not found: ${path.basename(expectedPath)}`,
      };
    }

    return {
      success: true,
      skipped: false,
      title: track.title,
      format,
      quality,
      path: expectedPath,
    };
  } catch (error) {
    return {
      success: false,
      skipped: false,
      title: track.title,
      format,
      quality,
      error: extractCleanError(error),
    };
  } finally {
    cleanupTempFiles();
  }
}

export function resolveUniqueFilenames(tracks) {
  const counts = new Map();
  return tracks.map((track) => {
    const base = sanitizeFilename(track?.title);
    const key = base.toLowerCase();
    const seen = counts.get(key) || 0;
    counts.set(key, seen + 1);
    return seen === 0 ? base : `${base} (${seen + 1})`;
  });
}

export async function downloadBatch(tracks, onUpdate, options = {}) {
  if (!tracks || !Array.isArray(tracks) || tracks.length === 0) {
    return [];
  }

  const baseNames = resolveUniqueFilenames(tracks);
  let uniqueNames = baseNames;
  if (options.format === 'avi' && options.numbered) {
    const targetDir = getDownloadDir(options.outputDir);
    let nextNum = findNextFileNumber(targetDir);
    uniqueNames = baseNames.map((name) => {
      if (!options.overwrite) {
        const existing = findExistingNumberedFile(targetDir, name, 'avi');
        if (existing) {
          return path.basename(existing, path.extname(existing));
        }
      }
      return `${nextNum++}-${name}`;
    });
  }

  const concurrency = 2;
  const results = new Array(tracks.length);
  let currentIndex = 0;

  async function worker() {
    while (currentIndex < tracks.length) {
      const idx = currentIndex++;
      const track = tracks[idx];
      if (typeof onUpdate === 'function') {
        onUpdate({ status: 'started', track, index: idx });
      }
      const res = await downloadTrack(track, {
        ...options,
        filenameOverride: uniqueNames[idx],
      });
      results[idx] = res;
      if (typeof onUpdate === 'function') {
        onUpdate({ status: 'completed', track, result: res, index: idx });
      }
    }
  }

  const workerCount = Math.min(concurrency, tracks.length);
  const workers = Array.from({ length: workerCount }, () => worker());
  await Promise.all(workers);
  return results;
}
