import ytDlp from 'yt-dlp-exec';
import { Track } from '../models/track.js';
import { resolveYtDlpBinary } from '../utils/envCheck.js';
import { runTrackedCommand } from '../utils/processManager.js';

const DEFAULT_SEARCH_TIMEOUT_MS = 45000;

const PROTOCOL_URL_REGEX = /^https?:\/\/[^\s/$.?#].\S*$/i;
const WWW_URL_REGEX = /^www\.[a-zA-Z0-9-]+\.[a-zA-Z]{2,}(\/\S*)?$/i;
const KNOWN_MEDIA_URL_REGEX =
  /^(?:(?:m|music)\.)?(?:youtube\.com|youtu\.be|soundcloud\.com|bandcamp\.com|vimeo\.com|twitch\.tv|dailymotion\.com|bilibili\.com|nicovideo\.jp)\/\S+$/i;

const UNAVAILABLE_TITLES = new Set([
  '[Deleted video]',
  '[Private video]',
  '[Unavailable video]',
]);

function stripWrappingPunctuation(token) {
  return token
    .trim()
    .replace(/^[<(["'`]+/, '')
    .replace(/[>)\]"'.,;]+$/, '');
}

function isSingleUrl(token) {
  const cleaned = stripWrappingPunctuation(token);
  if (!cleaned || /\s/.test(cleaned)) return false;
  return (
    PROTOCOL_URL_REGEX.test(cleaned) ||
    WWW_URL_REGEX.test(cleaned) ||
    KNOWN_MEDIA_URL_REGEX.test(cleaned)
  );
}

function normalizeUrl(token) {
  const cleaned = stripWrappingPunctuation(token);
  if (/^https?:\/\//i.test(cleaned)) return cleaned;
  return `https://${cleaned}`;
}

export function isDirectUrl(text) {
  if (!text || typeof text !== 'string') return false;
  const tokens = text.trim().split(/[\s,]+/).filter(Boolean);
  if (tokens.length === 0) return false;
  return tokens.every((token) => isSingleUrl(token));
}

export function extractUrls(input) {
  if (!input || typeof input !== 'string') return [];
  const tokens = input.trim().split(/[\s,]+/).filter(Boolean);
  const seen = new Set();
  const urls = [];
  for (const token of tokens) {
    if (!isSingleUrl(token)) continue;
    const normalized = normalizeUrl(token);
    if (!seen.has(normalized)) {
      seen.add(normalized);
      urls.push(normalized);
    }
  }
  return urls;
}

function safeFromCodePoint(cp, fallback) {
  if (!Number.isInteger(cp) || cp < 0 || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) {
    return fallback;
  }
  return String.fromCodePoint(cp);
}

export function cleanHtmlEntities(str) {
  if (!str || typeof str !== 'string') return str;
  return str
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&#x([0-9a-fA-F]+);/g, (match, hex) => safeFromCodePoint(parseInt(hex, 16), match))
    .replace(/&#(\d+);/g, (match, dec) => safeFromCodePoint(parseInt(dec, 10), match));
}

async function execYtDlpQuery(target, flags, { timeoutMs = DEFAULT_SEARCH_TIMEOUT_MS } = {}) {
  const binPath = resolveYtDlpBinary();
  if (binPath && typeof ytDlp.args === 'function') {
    return await runTrackedCommand(binPath, ytDlp.args(target, flags), { timeoutMs });
  }
  return await ytDlp.exec(target, flags);
}

function parseYtDlpOutput(stdout) {
  if (!stdout || typeof stdout !== 'string') return null;
  const trimmed = stdout.trim();
  try {
    return JSON.parse(trimmed);
  } catch {
    // If multiple lines of JSON or extra output, parse line-by-line
    const lines = trimmed.split('\n').map((l) => l.trim()).filter(Boolean);
    for (const line of lines) {
      try {
        const obj = JSON.parse(line);
        if (obj && (obj.entries || obj.id || obj.url || obj.webpage_url)) return obj;
      } catch {
        // continue trying next line
      }
    }
  }
  return null;
}

function mapEntryToTrack(item) {
  if (!item || (!item.id && !item.url && !item.webpage_url)) return null;

  // Filter out pending/upcoming and active livestreams
  if (item.live_status === 'is_upcoming' || item.live_status === 'is_live') return null;

  // Filter out private / deleted / unavailable playlist placeholders
  if (item.availability === 'private') return null;
  const rawTitle = typeof item.title === 'string' ? item.title.trim() : '';
  if (UNAVAILABLE_TITLES.has(rawTitle)) return null;

  const title = cleanHtmlEntities(rawTitle) || 'Unknown Title';
  const channel = cleanHtmlEntities(item.uploader || item.channel || item.artist || 'Unknown Artist');
  const url =
    item.webpage_url ||
    item.original_url ||
    item.url ||
    (item.id ? `https://www.youtube.com/watch?v=${item.id}` : null);

  return new Track({
    id: item.id || url,
    title,
    channel,
    duration: item.duration ?? 0,
    url,
    thumbnail: item.thumbnails?.[0]?.url || item.thumbnail || null,
  });
}

export async function fetchTracksFromUrls(urls, options = {}) {
  const urlList = Array.isArray(urls)
    ? urls.map((u) => (typeof u === 'string' ? normalizeUrl(u) : '')).filter(Boolean)
    : extractUrls(urls);
  if (urlList.length === 0) {
    throw new Error('No valid URL provided');
  }

  const collectedTracks = [];
  const seenIds = new Set();
  const failedUrls = [];

  for (const url of urlList) {
    try {
      const ytdlpOpts = {
        dumpSingleJson: true,
        flatPlaylist: true,
        noWarnings: true,
        jsRuntimes: 'node',
        ...(options.cookies ? { cookies: options.cookies } : {}),
        ...(options.cookiesFromBrowser ? { cookiesFromBrowser: options.cookiesFromBrowser } : {}),
      };
      if (Number.isInteger(options.maxResults) && options.maxResults > 0) {
        ytdlpOpts.playlistEnd = options.maxResults;
      }

      const rawOutput = await execYtDlpQuery(url, ytdlpOpts, {
        timeoutMs: options.timeoutMs ?? DEFAULT_SEARCH_TIMEOUT_MS,
      });
      const parsed = parseYtDlpOutput(rawOutput.stdout);
      if (!parsed) {
        failedUrls.push({ url, error: 'Unable to parse metadata response' });
        continue;
      }

      if (parsed.entries && Array.isArray(parsed.entries)) {
        for (const entry of parsed.entries) {
          const track = mapEntryToTrack(entry);
          if (track && track.url && !seenIds.has(track.id || track.url)) {
            seenIds.add(track.id || track.url);
            collectedTracks.push(track);
          }
        }
      } else {
        const track = mapEntryToTrack(parsed);
        if (track && track.url && !seenIds.has(track.id || track.url)) {
          seenIds.add(track.id || track.url);
          collectedTracks.push(track);
        }
      }
    } catch (err) {
      failedUrls.push({ url, error: err.message });
    }
  }

  if (collectedTracks.length === 0 && failedUrls.length > 0) {
    const summary = failedUrls.map((f) => `"${f.url}": ${f.error}`).join('; ');
    const err = new Error(`Failed to fetch media from URL(s): ${summary}`);
    if (failedUrls.every((f) => /timed out/i.test(f.error))) {
      err.code = 'ETIMEDOUT';
      err.timedOut = true;
    }
    err.failedUrls = failedUrls;
    throw err;
  }

  Object.defineProperty(collectedTracks, 'failedUrls', {
    value: failedUrls,
    enumerable: false,
  });

  return collectedTracks;
}

export async function searchTracks(query, maxResults = 50, options = {}) {
  if (!query || typeof query !== 'string' || query.trim().length === 0) {
    throw new Error('Valid search query required');
  }

  const sanitizedQuery = query.trim().replace(/^["']+|["']+$/g, '').trim();
  const timeoutMs = options.timeoutMs ?? DEFAULT_SEARCH_TIMEOUT_MS;

  // If query is one or multiple direct URLs, fetch directly
  if (isDirectUrl(sanitizedQuery)) {
    return await fetchTracksFromUrls(sanitizedQuery, {
      maxResults,
      timeoutMs,
      cookies: options.cookies,
      cookiesFromBrowser: options.cookiesFromBrowser,
    });
  }

  try {
    const rawOutput = await execYtDlpQuery(
      `ytsearch${maxResults}:${sanitizedQuery}`,
      {
        dumpSingleJson: true,
        flatPlaylist: true,
        noWarnings: true,
        jsRuntimes: 'node',
        ...(options.cookies ? { cookies: options.cookies } : {}),
        ...(options.cookiesFromBrowser ? { cookiesFromBrowser: options.cookiesFromBrowser } : {}),
      },
      { timeoutMs }
    );

    const parsed = parseYtDlpOutput(rawOutput.stdout);
    if (!parsed?.entries || !Array.isArray(parsed.entries)) {
      return [];
    }

    const seenIds = new Set();
    const tracks = [];

    for (const item of parsed.entries) {
      const track = mapEntryToTrack(item);
      if (!track || !track.url) continue;

      const trackKey = track.id || track.url;
      if (!seenIds.has(trackKey)) {
        seenIds.add(trackKey);
        tracks.push(track);
      }
    }

    return tracks;
  } catch (error) {
    const wrapped = new Error(`Search operation failed: ${error.message}`);
    if (error.timedOut || error.code === 'ETIMEDOUT') {
      wrapped.code = 'ETIMEDOUT';
      wrapped.timedOut = true;
    }
    throw wrapped;
  }
}
