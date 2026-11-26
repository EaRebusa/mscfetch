import ytDlp from 'yt-dlp-exec';
import path from 'path';
import { getDownloadDir } from '../config/paths.js';

export function sanitizeFilename(title) {
  if (!title || typeof title !== 'string') {
    return 'untitled_track';
  }
  const stripped = title
    .replace(/[<>:"/\\|?*]/g, '')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/[. ]+$/, '');

  return stripped.length > 0 ? stripped : 'untitled_track';
}

export async function downloadTrack(track, options = {}) {
  if (!track || !track.url) {
    return {
      success: false,
      title: track?.title || 'Unknown Track',
      error: 'Missing track URL',
    };
  }

  const format = options.format === 'mp4' ? 'mp4' : 'mp3';
  const quality = options.quality || (format === 'mp4' ? 'best' : '320k');
  const isVideo = format === 'mp4';
  const downloadDir = getDownloadDir(options.outputDir);
  const sanitizedTitle = sanitizeFilename(track.title);
  const safeTemplateName = sanitizedTitle.replace(/%/g, '%%');
  const outputTemplate = path.join(downloadDir, `${safeTemplateName}.%(ext)s`);

  let videoFormatStr = 'bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo+bestaudio/best[ext=mp4]/best';
  if (quality === '1080p') {
    videoFormatStr = 'bestvideo[height<=1080][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=1080]+bestaudio/best[height<=1080]/best';
  } else if (quality === '720p') {
    videoFormatStr = 'bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=720]+bestaudio/best[height<=720]/best';
  } else if (quality === '480p') {
    videoFormatStr = 'bestvideo[height<=480][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=480]+bestaudio/best[height<=480]/best';
  } else if (quality === '360p') {
    videoFormatStr = 'bestvideo[height<=360][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=360]+bestaudio/best[height<=360]/best';
  }

  const audioQualityMap = {
    '320k': '0',
    '256k': '2',
    '192k': '4',
    '128k': '5',
  };
  const audioQuality = audioQualityMap[quality] || '0';

  try {
    const ytdlpOptions = isVideo
      ? {
          format: videoFormatStr,
          mergeOutputFormat: 'mp4',
          output: outputTemplate,
          embedMetadata: true,
          noWarnings: true,
          noOverwrites: !options.overwrite,
          jsRuntimes: 'node',
        }
      : {
          extractAudio: true,
          audioFormat: 'mp3',
          audioQuality,
          output: outputTemplate,
          embedMetadata: true,
          noWarnings: true,
          noOverwrites: !options.overwrite,
          format: 'bestaudio/best',
          jsRuntimes: 'node',
        };

    await ytDlp.exec(track.url, ytdlpOptions);

    return {
      success: true,
      title: track.title,
      format,
      quality,
      path: path.join(downloadDir, `${sanitizedTitle}.${format}`),
    };
  } catch (error) {
    return {
      success: false,
      title: track.title,
      format,
      quality,
      error: error.message,
    };
  }
}

export async function downloadBatch(tracks, onUpdate, options = {}) {
  if (!tracks || !Array.isArray(tracks) || tracks.length === 0) {
    return [];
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
      const res = await downloadTrack(track, options);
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
