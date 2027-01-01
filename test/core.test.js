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
  isAuthRequiredError,
  isYtDlpTempArtifact,
} from '../src/services/downloadService.js';
import { resolveAuthOptions } from '../src/utils/envCheck.js';
import {
  findNextFileNumber,
  findExistingNumberedFile,
  buildXvidFFmpegArgs,
  convertDirectoryToXvid,
} from '../src/services/converterService.js';
import { stripAnsiAndSymbols } from '../src/views/customPrompts.js';
import {
  getDisplayWidth,
  truncateDisplay,
  truncateDisplayStart,
  padEndDisplay,
} from '../src/views/terminalView.js';
import {
  parseYtDlpProgressLine,
  runTrackedCommand,
  getActiveChildCount,
} from '../src/utils/processManager.js';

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

  it('avoids secondary collisions when a title already contains a numeric suffix', () => {
    const names = resolveUniqueFilenames([
      { title: 'Song' },
      { title: 'Song (2)' },
      { title: 'Song' },
    ]);
    assert.deepEqual(names, ['Song', 'Song (2)', 'Song (3)']);
  });

  it('respects maxLength even when appending deduplication suffixes', () => {
    const long = 'A'.repeat(40);
    const names = resolveUniqueFilenames([{ title: long }, { title: long }], 20);
    assert.equal(names[0].length, 20);
    assert.equal(names[1].length <= 20, true);
    assert.notEqual(names[0], names[1]);
  });

  it('identifies strict yt-dlp temp artifacts without matching valid user files', () => {
    assert.equal(isYtDlpTempArtifact('My Song.mp3.part', 'My Song'), true);
    assert.equal(isYtDlpTempArtifact('My Song.mp3.ytdl', 'My Song'), true);
    assert.equal(isYtDlpTempArtifact('My Song.temp.mp3', 'My Song'), true);
    assert.equal(isYtDlpTempArtifact('My Song.f251.webm', 'My Song'), true);
    assert.equal(isYtDlpTempArtifact('My Song.mp4.part-Frag3', 'My Song'), true);
    assert.equal(isYtDlpTempArtifact('My Song.mp3', 'My Song'), false);
    assert.equal(isYtDlpTempArtifact('My Song.mp4', 'My Song'), false);
    assert.equal(isYtDlpTempArtifact('My Song.flac', 'My Song'), false);
    assert.equal(isYtDlpTempArtifact('Other Song.mp3.part', 'My Song'), false);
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

  it('detects YouTube sign-in / bot-check errors and wires optional cookies + sleepRequests', () => {
    assert.equal(
      isAuthRequiredError(new Error("ERROR: [youtube] abc: Sign in to confirm you're not a bot.")),
      true
    );
    assert.equal(isAuthRequiredError(new Error('ERROR: Video unavailable')), false);

    const opts = buildYtDlpOptions({
      isVideo: false,
      isXvid: false,
      videoFormatStr: 'best',
      audioQuality: '0',
      outputTemplate: 'out.%(ext)s',
      overwrite: false,
      cookiesFromBrowser: 'firefox',
    });
    assert.equal(opts.sleepRequests, 1);
    assert.equal(opts.cookiesFromBrowser, 'firefox');
    assert.equal('cookies' in opts, false);

    assert.deepEqual(
      resolveAuthOptions({}, { MSCFETCH_COOKIES_FROM_BROWSER: 'firefox' }),
      { cookies: undefined, cookiesFromBrowser: 'firefox' }
    );
    assert.deepEqual(
      resolveAuthOptions(
        { cookiesFromBrowser: 'firefox' },
        { MSCFETCH_COOKIES: 'nonexistent-env-cookies.txt' }
      ),
      { cookies: undefined, cookiesFromBrowser: 'firefox' }
    );
    assert.throws(
      () => resolveAuthOptions({ cookies: '' }, { MSCFETCH_COOKIES_FROM_BROWSER: 'firefox' }),
      /Empty path/
    );
    assert.throws(
      () => resolveAuthOptions({ cookies: 'a.txt', cookiesFromBrowser: 'firefox' }, {}),
      /Cannot combine/
    );
    assert.throws(
      () => resolveAuthOptions({ cookies: 'nonexistent-cookies-file-12345.txt' }, {}),
      /Cookies file not found/
    );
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

  it('decodes named and numeric HTML entities safely without throwing on invalid code points', () => {
    assert.equal(cleanHtmlEntities('Rock &amp; Roll &#x27;99 &#39;Live&#39;'), "Rock & Roll '99 'Live'");
    assert.equal(cleanHtmlEntities('Bad &#99999999; &#x110000; &#xD800; &#57343;'), 'Bad &#99999999; &#x110000; &#xD800; &#57343;');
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
  it('skips already-numbered AVI files in convertDirectoryToXvid without creating duplicates', async () => {
    const tmpIn = fs.mkdtempSync(path.join(os.tmpdir(), 'mscfetch-in-'));
    const tmpOut = fs.mkdtempSync(path.join(os.tmpdir(), 'mscfetch-out-'));
    try {
      fs.writeFileSync(path.join(tmpIn, 'song.mp4'), 'dummy');
      fs.writeFileSync(path.join(tmpOut, '12-song.avi'), 'existing');
      const summary = await convertDirectoryToXvid(tmpIn, tmpOut, null, {
        numbered: true,
        overwrite: false,
      });
      assert.equal(summary.total, 1);
      assert.equal(summary.skipped, 1);
      assert.equal(summary.succeeded, 0);
      assert.equal(summary.failed, 0);
      assert.equal(summary.results[0].outputFilename, '12-song.avi');
      assert.equal(fs.existsSync(path.join(tmpOut, '13-song.avi')), false);
    } finally {
      fs.rmSync(tmpIn, { recursive: true, force: true });
      fs.rmSync(tmpOut, { recursive: true, force: true });
    }
  });
});

describe('Terminal helpers', () => {
  it('strips ANSI and leading emojis for menu type-ahead', () => {
    assert.equal(stripAnsiAndSymbols('\x1b[36m🔍 Search & add\x1b[0m'), 'Search & add');
  });

  it('calculates CJK display width and pads/truncates accurately', () => {
    assert.equal(getDisplayWidth('音楽'), 4);
    assert.equal(getDisplayWidth(truncateDisplay('音楽テスト曲名', 7)), 7);
    assert.equal(getDisplayWidth(padEndDisplay('音楽', 8)), 8);
    assert.equal(getDisplayWidth(truncateDisplayStart('C:/Users/音楽/テスト/MusicDownloads', 14)) <= 14, true);
    assert.equal(truncateDisplayStart('C:/Users/音楽/テスト/MusicDownloads', 14).startsWith('…'), true);
  });
});

describe('Process manager & progress parser', () => {
  it('parses yt-dlp download progress lines', () => {
    const parsed = parseYtDlpProgressLine('[download]  42.5% of 4.12MiB at 2.10MiB/s ETA 00:02');
    assert.deepEqual(parsed, { percent: 42.5, speed: '2.10MiB/s', eta: '00:02' });
    assert.equal(parseYtDlpProgressLine('[ffmpeg] Destination: test.mp3'), null);
  });

  it('terminates timed-out child processes cleanly and clears active tracking', async () => {
    await assert.rejects(
      () =>
        runTrackedCommand(process.execPath, ['-e', 'setTimeout(() => {}, 5000)'], {
          timeoutMs: 150,
        }),
      (err) => err.timedOut === true && err.code === 'ETIMEDOUT'
    );
    assert.equal(getActiveChildCount(), 0);
  });
});

describe('CLI headless JSON error contract', () => {
  const binPath = path.resolve('bin/index.js');

  function runCliExpectError(args) {
    try {
      execFileSync(process.execPath, [binPath, ...args], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      assert.fail(`Expected non-zero exit code for args: ${args.join(' ')}`);
    } catch (err) {
      assert.equal(err.status, 1);
      return JSON.parse(err.stdout.trim());
    }
  }

  it('returns valid JSON with schemaVersion and errorCode on unknown flags', () => {
    const parsed = runCliExpectError(['--unknown-flag', '--json']);
    assert.equal(parsed.schemaVersion, 2);
    assert.equal(parsed.success, false);
    assert.equal(parsed.errorCode, 'INVALID_ARGS');
    assert.equal('event' in parsed, false);
    assert.match(parsed.error, /Unknown option/i);

    const ndjsonErr = runCliExpectError(['--unknown-flag', '--ndjson']);
    assert.equal(ndjsonErr.event, 'error');
    assert.equal(ndjsonErr.errorCode, 'INVALID_ARGS');
  });

  it('rejects conflicting --numbered and --no-numbered flags', () => {
    const parsed = runCliExpectError(['--numbered', '--no-numbered', '--json']);
    assert.equal(parsed.success, false);
    assert.equal(parsed.errorCode, 'INVALID_ARGS');
    assert.match(parsed.error, /--numbered/);
  });

  it('rejects combining --json and --ndjson', () => {
    const parsed = runCliExpectError(['--json', '--ndjson']);
    assert.equal(parsed.success, false);
    assert.equal(parsed.errorCode, 'INVALID_ARGS');
  });

  it('validates --timeout, --concurrency, --convert -Q, and --cookies flags', () => {
    assert.equal(runCliExpectError(['-q', 'test', '--timeout', '-5', '--json']).errorCode, 'INVALID_ARGS');
    assert.equal(runCliExpectError(['-q', 'test', '--concurrency', '0', '--json']).errorCode, 'INVALID_ARGS');
    assert.equal(runCliExpectError(['--convert', '.', '-Q', 'invalid', '--json']).errorCode, 'INVALID_ARGS');
    assert.equal(
      runCliExpectError(['-q', 'test', '--cookies', 'a.txt', '--cookies-from-browser', 'firefox', '--json']).errorCode,
      'INVALID_ARGS'
    );
    assert.equal(
      runCliExpectError(['-q', 'test', '--cookies', 'missing-cookies-999.txt', '--search-only', '--json']).errorCode,
      'INVALID_ARGS'
    );
  });
});
