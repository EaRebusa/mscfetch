#!/usr/bin/env node

import { parseArgs } from 'node:util';
import fs from 'node:fs';
import {
  runController,
  runHeadless,
  runConvertHeadless,
} from '../src/controllers/appController.js';

function printHelp() {
  console.log(`Usage: mscfetch [query-or-url] [options]

Run without arguments (or with -o <dir>) to launch the interactive terminal UI.
Pass a query, URL, or --convert <dir> to run in non-interactive (headless) mode.

Options:
  -q, --query <text>      Search query or direct URL(s)
  -o, --output <dir>      Output directory (default: ~/Downloads/MusicDownloads)
  -f, --format <fmt>      Output format: mp3 | mp4 | avi (default: mp3)
  -Q, --quality <tier>    Audio: 320k, 256k, 192k, 128k (default: 320k)
                          Video (mp4): best, 1080p, 720p, 480p, 360p (default: best)
                          Xvid  (avi): 360p, 480p, 720p, 1080p, best (default: 360p)
  -n, --limit <count>     Max tracks to download/return (default: 1 download, 5 search-only, all URLs)
  -c, --convert <dir>     Batch-convert all .mp4 files in <dir> to Xvid .avi
      --numbered          Auto-number downloaded AVI files (e.g. 1-song.avi)
      --no-numbered       Disable auto-numbering during --convert
      --search-only       Return search results without downloading
      --overwrite         Overwrite existing files (default: skip existing)
      --timeout <sec>     Per-operation timeout in seconds
      --concurrency <n>   Max parallel downloads (default: 2)
      --cookies <file>    Path to Netscape cookies.txt (or env MSCFETCH_COOKIES)
      --cookies-from-browser <name>  Browser profile for cookies (or env MSCFETCH_COOKIES_FROM_BROWSER)
      --json              Output single machine-readable JSON object to stdout
      --ndjson            Stream newline-delimited JSON progress & summary events
  -y, --yes               Force non-interactive mode
  -h, --help              Show this help message
  -v, --version           Show version`);
}

function getVersion() {
  const pkgPath = new URL('../package.json', import.meta.url);
  const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
  return pkg.version;
}

function emitCliError(message, wantStructured, errorCode = 'INVALID_ARGS', isNdjson = false) {
  if (wantStructured) {
    process.stdout.write(
      `${JSON.stringify({
        schemaVersion: 2,
        ...(isNdjson ? { event: 'error' } : {}),
        success: false,
        errorCode,
        error: message,
      })}\n`
    );
  } else {
    console.error(`Error: ${message}`);
  }
}

async function main() {
  const rawWantNdjson = process.argv.includes('--ndjson');
  const rawWantStructured = process.argv.includes('--json') || rawWantNdjson;

  let values;
  let positionals;
  try {
    ({ values, positionals } = parseArgs({
      allowPositionals: true,
      options: {
        query: { type: 'string', short: 'q' },
        output: { type: 'string', short: 'o' },
        format: { type: 'string', short: 'f' },
        quality: { type: 'string', short: 'Q' },
        limit: { type: 'string', short: 'n' },
        convert: { type: 'string', short: 'c' },
        timeout: { type: 'string' },
        concurrency: { type: 'string' },
        cookies: { type: 'string' },
        'cookies-from-browser': { type: 'string' },
        numbered: { type: 'boolean', default: false },
        'no-numbered': { type: 'boolean', default: false },
        'search-only': { type: 'boolean', default: false },
        overwrite: { type: 'boolean', default: false },
        json: { type: 'boolean', default: false },
        ndjson: { type: 'boolean', default: false },
        yes: { type: 'boolean', short: 'y', default: false },
        help: { type: 'boolean', short: 'h', default: false },
        version: { type: 'boolean', short: 'v', default: false },
      },
    }));
  } catch (err) {
    emitCliError(err.message, rawWantStructured, 'INVALID_ARGS', rawWantNdjson);
    process.exit(1);
  }

  const wantStructured = Boolean(values.json || values.ndjson);
  const isNdjson = Boolean(values.ndjson);

  if (values.help) {
    printHelp();
    process.exit(0);
  }

  if (values.version) {
    console.log(getVersion());
    process.exit(0);
  }

  if (values.numbered && values['no-numbered']) {
    emitCliError('Cannot combine --numbered and --no-numbered.', wantStructured, 'INVALID_ARGS', isNdjson);
    process.exit(1);
  }

  if (values.json && values.ndjson) {
    emitCliError('Cannot combine --json and --ndjson.', true, 'INVALID_ARGS', false);
    process.exit(1);
  }

  if (values.cookies !== undefined && values['cookies-from-browser'] !== undefined) {
    emitCliError(
      'Cannot combine --cookies and --cookies-from-browser.',
      wantStructured,
      'INVALID_ARGS',
      isNdjson
    );
    process.exit(1);
  }

  let timeoutMs = 0;
  if (values.timeout !== undefined) {
    const parsedTimeout = Number(values.timeout);
    if (!Number.isFinite(parsedTimeout) || parsedTimeout <= 0) {
      emitCliError(
        `Invalid timeout "${values.timeout}". Expected a positive number of seconds.`,
        wantStructured,
        'INVALID_ARGS',
        isNdjson
      );
      process.exit(1);
    }
    timeoutMs = Math.round(parsedTimeout * 1000);
  }

  let parsedConcurrency;
  if (values.concurrency !== undefined) {
    parsedConcurrency = Number(values.concurrency);
    if (!Number.isInteger(parsedConcurrency) || parsedConcurrency < 1) {
      emitCliError(
        `Invalid concurrency "${values.concurrency}". Expected a positive integer.`,
        wantStructured,
        'INVALID_ARGS',
        isNdjson
      );
      process.exit(1);
    }
  }

  if (values.convert !== undefined) {
    const exitCode = await runConvertHeadless({
      inputDir: values.convert,
      outputDir: values.output,
      quality: values.quality,
      numbered: !values['no-numbered'],
      overwrite: values.overwrite,
      timeoutMs,
      json: values.json,
      ndjson: values.ndjson,
    });
    process.exit(exitCode);
  }

  const positionalQuery = positionals.join(' ').trim();
  const query = values.query ?? (positionalQuery || undefined);
  const isHeadless = Boolean(
    query ||
      values.yes ||
      values.json ||
      values.ndjson ||
      values['search-only'] ||
      values.format ||
      values.quality ||
      values.limit
  );

  if (isHeadless) {
    let parsedLimit;
    if (values.limit !== undefined) {
      parsedLimit = Number(values.limit);
      if (!Number.isInteger(parsedLimit) || parsedLimit < 1) {
        emitCliError(
          `Invalid limit "${values.limit}". Expected a positive integer.`,
          wantStructured,
          'INVALID_ARGS',
          isNdjson
        );
        process.exit(1);
      }
    }

    const exitCode = await runHeadless({
      query,
      outputDir: values.output,
      format: values.format,
      quality: values.quality,
      limit: parsedLimit,
      searchOnly: values['search-only'],
      overwrite: values.overwrite,
      numbered: values.numbered,
      timeoutMs,
      concurrency: parsedConcurrency,
      cookies: values.cookies,
      cookiesFromBrowser: values['cookies-from-browser'],
      json: values.json,
      ndjson: values.ndjson,
    });
    process.exit(exitCode);
  }

  if (!process.stdin.isTTY) {
    emitCliError(
      'No query provided and stdin is not a TTY. Pass a query/URL or --convert <dir> for headless mode.',
      wantStructured,
      'INVALID_ARGS',
      isNdjson
    );
    process.exit(1);
  }

  await runController({
    outputDir: values.output,
    cookies: values.cookies,
    cookiesFromBrowser: values['cookies-from-browser'],
  });
}

main().catch((error) => {
  const rawWantNdjson = process.argv.includes('--ndjson');
  const rawWantStructured = process.argv.includes('--json') || rawWantNdjson;
  emitCliError(
    error.message || String(error),
    rawWantStructured,
    'UNEXPECTED_ERROR',
    rawWantNdjson
  );
  process.exit(1);
});
