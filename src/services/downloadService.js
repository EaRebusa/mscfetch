import ytDlp from 'yt-dlp-exec';
import fs from 'node:fs';
import path from 'node:path';
import { getDownloadDir } from '../config/paths.js';
import { resolveYtDlpBinary } from '../utils/envCheck.js';
import { runTrackedCommand, parseYtDlpProgressLine } from '../utils/processManager.js';
import {
  convertMp4ToXvid,
  findNextFileNumber,
  findExistingNumberedFile,
} from './converterService.js';

const WINDOWS_RESERVED_NAMES = /^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\..*)?$/i;
const MAX_FILENAME_LENGTH = 180;
const WINDOWS_SAFE_PATH_BUDGET = 240;
const VIDEO_MEDIA_EXT_REGEX = /\.(mp4|mkv|webm|mov|m4v|flv|ts|avi)$/i;
let xvidTempSeq = 0;

export function computeMaxBaseLength(downloadDir, ext = 'mp3', reservedSuffix = 24) {
  if (process.platform !== 'win32' || !downloadDir) {
    return MAX_FILENAME_LENGTH;
  }
  const dirLen = String(downloadDir).length + 1; // + path separator
  const extLen = String(ext).length + 1; // + dot
  const available = WINDOWS_SAFE_PATH_BUDGET - dirLen - extLen - reservedSuffix;
  return Math.max(24, Math.min(MAX_FILENAME_LENGTH, available));
}

export function isYtDlpTempArtifact(filename, baseName) {
  if (!filename || !baseName) return false;
  const prefix = `${baseName}.`;
  if (!filename.startsWith(prefix)) return false;
  const suffix = filename.slice(prefix.length);
  return (
    /(?:^|\.)(?:part|ytdl|aria2)(?:-Frag\d+)?$/i.test(suffix) ||
    /^temp\.[^.]+$/i.test(suffix) ||
    /\.temp\.[^.]+$/i.test(suffix) ||
    /^f\d+\.[^.]+$/i.test(suffix)
  );
}

export function sanitizeFilename(title, maxLength = MAX_FILENAME_LENGTH) {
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

  const effectiveMax = Math.max(1, Number.isInteger(maxLength) ? maxLength : MAX_FILENAME_LENGTH);
  if (stripped.length > effectiveMax) {
    stripped = stripped.slice(0, effectiveMax).replace(/[. ]+$/, '');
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

export function isAuthRequiredError(error) {
  const raw = String(error?.stderr || error?.message || error || '');
  return /Sign in to confirm you'?re not a bot|Use --cookies-from-browser or --cookies|Login required/i.test(
    raw
  );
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
  newline = false,
  cookies,
  cookiesFromBrowser,
}) {
  const overwriteFlags =
    isXvid || overwrite ? { forceOverwrites: true } : { noOverwrites: true };
  const extraFlags = {
    retries: 3,
    fragmentRetries: 3,
    sleepRequests: 1,
    ...(extractorArgs ? { extractorArgs } : {}),
    ...(rmCacheDir ? { rmCacheDir: true } : {}),
    ...(newline ? { newline: true } : {}),
    ...(cookies ? { cookies } : {}),
    ...(cookiesFromBrowser ? { cookiesFromBrowser } : {}),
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

async function execYtDlpDownload(url, ytdlpOptions, { timeoutMs = 0, onProgress } = {}) {
  const binPath = resolveYtDlpBinary();
  if (binPath && typeof ytDlp.args === 'function') {
    const handleLine =
      typeof onProgress === 'function'
        ? (line) => {
            const parsed = parseYtDlpProgressLine(line);
            if (parsed) onProgress(parsed);
          }
        : undefined;
    return await runTrackedCommand(binPath, ytDlp.args(url, ytdlpOptions), {
      timeoutMs,
      onStdoutLine: handleLine,
      onStderrLine: handleLine,
    });
  }
  return await ytDlp.exec(url, ytdlpOptions);
}

export async function downloadTrack(track, options = {}) {
  const format = options.format === 'mp4' ? 'mp4' : options.format === 'avi' ? 'avi' : 'mp3';
  const quality = options.quality || (format === 'mp4' ? 'best' : format === 'avi' ? '360p' : '320k');

  if (!track || !track.url) {
    return {
      success: false,
      skipped: false,
      title: track?.title || 'Unknown Track',
      format,
      quality,
      path: null,
      error: 'Missing track URL',
      errorCode: 'MISSING_URL',
    };
  }

  const isVideo = format === 'mp4' || format === 'avi';
  const isXvid = format === 'avi';
  const downloadDir = getDownloadDir(options.outputDir);
  const maxBaseLen = computeMaxBaseLength(downloadDir, format, isXvid ? 32 : 20);
  const sanitizedTitle = options.filenameOverride || sanitizeFilename(track.title, maxBaseLen);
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

  const tempTag = `${process.pid}_${++xvidTempSeq}`;
  const downloadBaseName = isXvid ? `${sanitizedTitle}.__tmp_xvid_${tempTag}` : sanitizedTitle;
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
      .filter((f) => f.startsWith(prefix) && VIDEO_MEDIA_EXT_REGEX.test(f));
    const mp4Match = candidates.find((f) => /\.mp4$/i.test(f));
    const chosen = mp4Match || candidates[0];
    return chosen ? path.join(downloadDir, chosen) : null;
  };

  const cleanupTempFiles = () => {
    if (!fs.existsSync(downloadDir)) return;
    let entries;
    try {
      entries = fs.readdirSync(downloadDir);
    } catch {
      return;
    }

    if (isXvid) {
      const prefix = `${downloadBaseName}.`;
      for (const f of entries) {
        if (f.startsWith(prefix)) {
          try {
            fs.unlinkSync(path.join(downloadDir, f));
          } catch {
            // ignore temp cleanup failure
          }
        }
      }
      return;
    }

    for (const f of entries) {
      const fullPath = path.join(downloadDir, f);
      if (fullPath === expectedPath) continue;
      if (isYtDlpTempArtifact(f, sanitizedTitle)) {
        try {
          fs.unlinkSync(fullPath);
        } catch {
          // ignore temp cleanup failure
        }
      }
    }
  };

  const timeoutMs = Number.isFinite(options.timeoutMs) && options.timeoutMs > 0 ? options.timeoutMs : 0;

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
        newline: typeof options.onProgress === 'function',
        cookies: options.cookies,
        cookiesFromBrowser: options.cookiesFromBrowser,
      });

      try {
        await execYtDlpDownload(track.url, ytdlpOptions, {
          timeoutMs,
          onProgress: options.onProgress,
        });
        lastError = null;
        break;
      } catch (err) {
        lastError = err;
        cleanupTempFiles();
        if (
          err.timedOut ||
          err.aborted ||
          isAuthRequiredError(err) ||
          !isHttp403Error(err) ||
          i === attempts.length - 1
        ) {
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
          path: null,
          error: 'Temporary video file was not created by yt-dlp',
          errorCode: 'DOWNLOAD_FAILED',
        };
      }
      const convRes = await convertMp4ToXvid(actualTempPath, expectedPath, {
        overwrite: options.overwrite,
        timeoutMs,
      });
      if (!convRes.success) {
        return {
          success: false,
          skipped: false,
          title: track.title,
          format,
          quality,
          path: null,
          error: convRes.error,
          errorCode: convRes.errorCode || 'CONVERSION_FAILED',
        };
      }
    } else if (!fs.existsSync(expectedPath)) {
      return {
        success: false,
        skipped: false,
        title: track.title,
        format,
        quality,
        path: null,
        error: `Download finished but expected output file was not found: ${path.basename(expectedPath)}`,
        errorCode: 'DOWNLOAD_FAILED',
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
    const isAuth = isAuthRequiredError(error);
    const errorCode = error?.timedOut
      ? 'TIMEOUT'
      : error?.aborted
        ? 'CANCELED'
        : isAuth
          ? 'AUTH_REQUIRED'
          : isHttp403Error(error)
            ? 'HTTP_403'
            : 'DOWNLOAD_FAILED';
    const message = isAuth
      ? 'YouTube requested sign-in verification (temporary IP/rate limit). Wait a minute and retry, or pass --cookies / --cookies-from-browser.'
      : extractCleanError(error);
    return {
      success: false,
      skipped: false,
      title: track.title,
      format,
      quality,
      path: null,
      error: message,
      errorCode,
    };
  } finally {
    cleanupTempFiles();
  }
}

export function resolveUniqueFilenames(tracks, maxLength = MAX_FILENAME_LENGTH) {
  const used = new Set();
  const effectiveMax = Math.max(12, Number.isInteger(maxLength) ? maxLength : MAX_FILENAME_LENGTH);

  return tracks.map((track) => {
    const base = sanitizeFilename(track?.title, effectiveMax);
    if (!used.has(base.toLowerCase())) {
      used.add(base.toLowerCase());
      return base;
    }

    let suffixNum = 2;
    while (true) {
      const suffix = ` (${suffixNum})`;
      const truncatedBase = base
        .slice(0, Math.max(1, effectiveMax - suffix.length))
        .replace(/[. ]+$/, '');
      const candidate = `${truncatedBase || 'untitled_track'}${suffix}`;
      if (!used.has(candidate.toLowerCase())) {
        used.add(candidate.toLowerCase());
        return candidate;
      }
      suffixNum++;
    }
  });
}

export async function downloadBatch(tracks, onUpdate, options = {}) {
  if (!tracks || !Array.isArray(tracks) || tracks.length === 0) {
    return [];
  }

  const format = options.format === 'mp4' ? 'mp4' : options.format === 'avi' ? 'avi' : 'mp3';
  const targetDir = getDownloadDir(options.outputDir);
  const maxBaseLen = computeMaxBaseLength(targetDir, format, format === 'avi' ? 32 : 20);
  const baseNames = resolveUniqueFilenames(tracks, maxBaseLen);
  let uniqueNames = baseNames;
  if (format === 'avi' && options.numbered) {
    let nextNum = findNextFileNumber(targetDir);
    uniqueNames = baseNames.map((name) => {
      const existing = findExistingNumberedFile(targetDir, name, 'avi');
      if (existing) {
        return path.basename(existing, path.extname(existing));
      }
      return `${nextNum++}-${name}`;
    });
  }

  const concurrency = Math.max(1, Number.isInteger(options.concurrency) ? options.concurrency : 2);
  const batchDelayMs =
    Number.isFinite(options.batchDelayMs) && options.batchDelayMs >= 0
      ? options.batchDelayMs
      : tracks.length > 1
        ? 800
        : 0;
  const results = new Array(tracks.length);
  let currentIndex = 0;
  let batchCanceled = false;

  async function worker() {
    while (!batchCanceled && currentIndex < tracks.length) {
      const idx = currentIndex++;
      if (idx > 0 && batchDelayMs > 0) {
        await delay(batchDelayMs);
      }
      if (batchCanceled) break;
      const track = tracks[idx];
      if (typeof onUpdate === 'function') {
        onUpdate({ status: 'started', track, index: idx });
      }
      const res = await downloadTrack(track, {
        ...options,
        filenameOverride: uniqueNames[idx],
        onProgress:
          typeof onUpdate === 'function'
            ? (progress) => onUpdate({ status: 'progress', track, index: idx, progress })
            : undefined,
      });
      results[idx] = res;
      if (res?.errorCode === 'CANCELED') {
        batchCanceled = true;
      }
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
