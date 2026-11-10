import ytDlp from 'yt-dlp-exec';
import { Track } from '../models/track.js';

const URL_REGEX = /^(https?:\/\/|(www\.)|([a-zA-Z0-9-]+\.(com|org|net|be|io|fm|tv|me))\b)/i;

export function isDirectUrl(text) {
  if (!text || typeof text !== 'string') return false;
  const trimmed = text.trim();
  return URL_REGEX.test(trimmed) || trimmed.includes('youtube.com/') || trimmed.includes('youtu.be/');
}

export function extractUrls(input) {
  if (!input || typeof input !== 'string') return [];
  const tokens = input.trim().split(/[\s,]+/);
  return tokens.filter((token) => isDirectUrl(token));
}

function cleanHtmlEntities(str) {
  if (!str || typeof str !== 'string') return str;
  return str
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'");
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
        if (obj && (obj.entries || obj.id || obj.url)) return obj;
      } catch {
        // continue trying next line
      }
    }
  }
  return null;
}

function mapEntryToTrack(item) {
  if (!item || (!item.id && !item.url)) return null;

  // Filter out pending/upcoming unplayable streams
  if (item.live_status === 'is_upcoming') return null;

  const title = cleanHtmlEntities(item.title) || 'Unknown Title';
  const channel = cleanHtmlEntities(item.uploader || item.channel || item.artist || 'Unknown Artist');
  const url = item.url || (item.id ? `https://www.youtube.com/watch?v=${item.id}` : null);

  return new Track({
    id: item.id || url,
    title,
    channel,
    duration: item.duration ?? 0,
    url,
    thumbnail: item.thumbnails?.[0]?.url || item.thumbnail || null,
  });
}

export async function fetchTracksFromUrls(urls) {
  const urlList = Array.isArray(urls) ? urls : extractUrls(urls);
  if (urlList.length === 0) {
    throw new Error('No valid URL provided');
  }

  const collectedTracks = [];
  const seenIds = new Set();

  for (const url of urlList) {
    try {
      const rawOutput = await ytDlp.exec(url, {
        dumpSingleJson: true,
        flatPlaylist: true,
        noWarnings: true,
        jsRuntimes: 'node',
      });

      const parsed = parseYtDlpOutput(rawOutput.stdout);
      if (!parsed) continue;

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
      throw new Error(`Failed to fetch media from URL "${url}": ${err.message}`);
    }
  }

  return collectedTracks;
}

export async function searchTracks(query, maxResults = 25) {
  if (!query || typeof query !== 'string' || query.trim().length === 0) {
    throw new Error('Valid search query required');
  }

  const sanitizedQuery = query.trim().replace(/^["']+|["']+$/g, '').trim();

  // If query is one or multiple direct URLs, fetch directly
  if (isDirectUrl(sanitizedQuery)) {
    return await fetchTracksFromUrls(sanitizedQuery);
  }

  try {
    const rawOutput = await ytDlp.exec(`ytsearch${maxResults}:${sanitizedQuery}`, {
      dumpSingleJson: true,
      flatPlaylist: true,
      noWarnings: true,
      jsRuntimes: 'node',
    });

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
    throw new Error(`Search operation failed: ${error.message}`);
  }
}
