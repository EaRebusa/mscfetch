import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

import { Track } from '../src/models/track.js';
import { isDirectUrl, extractUrls, cleanHtmlEntities } from '../src/services/searchService.js';
import {
  sanitizeFilename,
  resolveUniqueFilenames,
  buildYtDlpOptions,
  isHttp403Error,
} from '../src/services/downloadService.js';
import {
  findNextFileNumber,
  findExistingNumberedFile,
  buildXvidFFmpegArgs,
} from '../src/services/converterService.js';
import { stripAnsiAndSymbols } from '../src/views/customPrompts.js';
import { getDisplayWidth, truncateDisplay, padEndDisplay } from '../src/views/terminalView.js';

describe('Track.getFormattedDuration', () => {
  it('formats minutes and seconds under 1 hour', () => {
    const t = new Track({ id: '1', title: 'Song', duration: 285, url: 'https://youtu.be/1' });
    assert.equal(t.getFormattedDuration(), '4:45');
  });

  it('formats hours, minutes, and seconds for >= 1 hour', () => {
    const t = new Track({ id: '2', title: 'Mix', duration: 3665, url: 'https://youtu.be/2' });
    assert.equal(t.getFormattedDuration(), '1:01:05');
  });

  it('does not mutate numeric string duration', () => {
    const t = new Track({ id: '3', title: 'Str', duration: '125', url: 'https://youtu.be/3' });
    assert.equal(t.getFormattedDuration(), '2:05');
    assert.equal(typeof t.duration, 'string');
  });

  it('returns Unknown for missing or zero duration', () => {
    const t = new Track({ id: '4', title: 'None', duration: 0, url: 'https://youtu.be/4' });
    assert.equal(t.getFormattedDuration(), 'Unknown');
  });
});

describe('sanitizeFilename & resolveUniqueFilenames', () => {
  it('strips illegal characters and control chars', () => {
    assert.equal(sanitizeFilename('Song: "Live" <2026>?\x07  '), 'Song Live 2026');
  });

  it('guards Windows reserved device names', () => {
    assert.equal(sanitizeFilename('CON'), '_CON');
    assert.equal(sanitizeFilename('nul.txt'), '_nul.txt');
    assert.equal(sanitizeFilename('COM1'), '_COM1');
  });

  it('caps overly long filenames to 180 chars', () => {
    const longTitle = 'A'.repeat(250);
    assert.equal(sanitizeFilename(longTitle).length, 180);
  });

  it('deduplicates colliding track titles in a batch', () => {
    const names = resolveUniqueFilenames([
      { title: 'My Song?' },
      { title: 'My Song!' },
      { title: 'My Song:' },
    ]);
    assert.deepEqual(names, ['My Song', 'My Song!', 'My Song (2)']);
  });

  it('never passes false boolean flags like noOverwrites: false to yt-dlp', () => {
    const xvidOpts = buildYtDlpOptions({
      isVideo: true,
      isXvid: true,
      videoFormatStr: 'best',
      audioQuality: '0',
      outputTemplate: 'out.%(ext)s',
      overwrite: false,
    });
    assert.equal('noOverwrites' in xvidOpts, false);
    assert.equal(xvidOpts.forceOverwrites, true);

    const overwriteMp3Opts = buildYtDlpOptions({
      isVideo: false,
      isXvid: false,
      videoFormatStr: 'best',
      audioQuality: '0',
      outputTemplate: 'out.%(ext)s',
      overwrite: true,
    });
    assert.equal('noOverwrites' in overwriteMp3Opts, false);
    assert.equal(overwriteMp3Opts.forceOverwrites, true);

    const mp4Opts = buildYtDlpOptions({
      isVideo: true,
      isXvid: false,
      videoFormatStr: 'best',
      audioQuality: '0',
      outputTemplate: 'out.%(ext)s',
      overwrite: false,
    });
    assert.equal(mp4Opts.remuxVideo, 'mp4');
    assert.equal('remuxVideo' in xvidOpts, false);

    const defaultMp3Opts = buildYtDlpOptions({
      isVideo: false,
      isXvid: false,
      videoFormatStr: 'best',
      audioQuality: '0',
      outputTemplate: 'out.%(ext)s',
      overwrite: false,
    });
    assert.equal(defaultMp3Opts.noOverwrites, true);
    assert.equal('forceOverwrites' in defaultMp3Opts, false);
    assert.equal(defaultMp3Opts.retries, 3);
    assert.equal(defaultMp3Opts.fragmentRetries, 3);

    const retryOpts = buildYtDlpOptions({
      isVideo: true,
      isXvid: true,
      videoFormatStr: 'best',
      audioQuality: '0',
      outputTemplate: 'out.%(ext)s',
      overwrite: false,
      extractorArgs: 'youtube:player_client=android,web',
      rmCacheDir: true,
    });
    assert.equal(retryOpts.extractorArgs, 'youtube:player_client=android,web');
    assert.equal(retryOpts.rmCacheDir, true);
  });

  it('detects HTTP 403 Forbidden errors for automatic retry', () => {
    assert.equal(
      isHttp403Error(new Error('ERROR: unable to download video data: HTTP Error 403: Forbidden')),
      true
    );
    assert.equal(isHttp403Error(new Error('ERROR: Video unavailable')), false);
  });
});

describe('URL detection & HTML entity decoding', () => {
  it('detects direct URLs and rejects domain-like search queries', () => {
    assert.equal(isDirectUrl('https://www.youtube.com/watch?v=dQw4w9WgXcQ'), true);
    assert.equal(isDirectUrl('youtu.be/dQw4w9WgXcQ'), true);
    assert.equal(isDirectUrl('https://youtu.be/a https://youtu.be/b'), true);
    assert.equal(isDirectUrl('will.i.am'), false);
    assert.equal(isDirectUrl('last.fm top hits'), false);
    assert.equal(isDirectUrl('best songs on youtube.com/watch'), false);
  });

  it('extracts and normalizes URLs wrapped in punctuation', () => {
    const urls = extractUrls('(https://youtu.be/abc), www.youtube.com/watch?v=123.');
    assert.deepEqual(urls, [
      'https://youtu.be/abc',
      'https://www.youtube.com/watch?v=123',
    ]);
  });

  it('decodes named and numeric HTML entities', () => {
    assert.equal(cleanHtmlEntities('Rock &amp; Roll &#x27;99 &#39;Live&#39;'), "Rock & Roll '99 'Live'");
  });
});

describe('Xvid converter helpers', () => {
  it('returns 1 for missing or empty folder and highest+1 when numbered files exist', () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'mscfetch-test-'));
    try {
      assert.equal(findNextFileNumber(tmpDir), 1);
      fs.writeFileSync(path.join(tmpDir, '12-first.avi'), '');
      fs.writeFileSync(path.join(tmpDir, '46-second.avi'), '');
      fs.writeFileSync(path.join(tmpDir, 'notes.txt'), '');
      assert.equal(findNextFileNumber(tmpDir), 47);
      assert.equal(
        findExistingNumberedFile(tmpDir, 'first', 'avi'),
        path.join(tmpDir, '12-first.avi')
      );
      assert.equal(findExistingNumberedFile(tmpDir, 'missing', 'avi'), null);
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });

  it('builds FFmpeg Xvid args with yuv420p and even-dimension scale filter', () => {
    const args = buildXvidFFmpegArgs('in.mp4', 'out.avi');
    assert.ok(args.includes('-pix_fmt'));
    assert.ok(args.includes('yuv420p'));
    assert.ok(args.includes('scale=trunc(iw/2)*2:trunc(ih/2)*2'));
  });
});

describe('Terminal helpers', () => {
  it('strips ANSI and leading emojis for menu type-ahead', () => {
    assert.equal(stripAnsiAndSymbols('\x1b[36m🔍 Search & add\x1b[0m'), 'Search & add');
  });

  it('calculates CJK display width and pads accurately', () => {
    assert.equal(getDisplayWidth('音楽'), 4);
    assert.equal(getDisplayWidth(truncateDisplay('音楽テスト曲名', 7)), 7);
    assert.equal(getDisplayWidth(padEndDisplay('音楽', 8)), 8);
  });
});

describe('CLI headless JSON error contract', () => {
  it('returns valid JSON on unknown flags when --json is passed', () => {
    const binPath = path.resolve('bin/index.js');
    try {
      execFileSync(process.execPath, [binPath, '--unknown-flag', '--json'], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      assert.fail('Expected non-zero exit code');
    } catch (err) {
      assert.equal(err.status, 1);
      const parsed = JSON.parse(err.stdout.trim());
      assert.equal(parsed.success, false);
      assert.match(parsed.error, /Unknown option/i);
    }
  });
});
