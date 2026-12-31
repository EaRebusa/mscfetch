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
      --json              Output machine-readable JSON to stdout
  -y, --yes               Force non-interactive mode
  -h, --help              Show this help message
  -v, --version           Show version`);
}

function getVersion() {
  const pkgPath = new URL('../package.json', import.meta.url);
  const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
  return pkg.version;
}

function emitCliError(message, wantJson) {
  if (wantJson) {
    console.log(JSON.stringify({ success: false, error: message }));
  } else {
    console.error(`Error: ${message}`);
  }
}

async function main() {
  const rawWantJson = process.argv.includes('--json');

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
        numbered: { type: 'boolean', default: false },
        'no-numbered': { type: 'boolean', default: false },
        'search-only': { type: 'boolean', default: false },
        overwrite: { type: 'boolean', default: false },
        json: { type: 'boolean', default: false },
        yes: { type: 'boolean', short: 'y', default: false },
        help: { type: 'boolean', short: 'h', default: false },
        version: { type: 'boolean', short: 'v', default: false },
      },
    }));
  } catch (err) {
    emitCliError(err.message, rawWantJson);
    process.exit(1);
  }

  if (values.help) {
    printHelp();
    process.exit(0);
  }

  if (values.version) {
    console.log(getVersion());
    process.exit(0);
  }

  if (values.convert !== undefined) {
    const exitCode = await runConvertHeadless({
      inputDir: values.convert,
      outputDir: values.output,
      numbered: !values['no-numbered'],
      overwrite: values.overwrite,
      json: values.json,
    });
    process.exit(exitCode);
  }

  const positionalQuery = positionals.join(' ').trim();
  const query = values.query ?? (positionalQuery || undefined);
  const isHeadless = Boolean(
    query ||
      values.yes ||
      values.json ||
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
        emitCliError(`Invalid limit "${values.limit}". Expected a positive integer.`, values.json);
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
      json: values.json,
    });
    process.exit(exitCode);
  }

  if (!process.stdin.isTTY) {
    emitCliError(
      'No query provided and stdin is not a TTY. Pass a query/URL or --convert <dir> for headless mode.',
      values.json
    );
    process.exit(1);
  }

  await runController({ outputDir: values.output });
}

main().catch((error) => {
  const rawWantJson = process.argv.includes('--json');
  emitCliError(error.message || String(error), rawWantJson);
  process.exit(1);
});
