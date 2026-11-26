#!/usr/bin/env node

import { parseArgs } from 'node:util';
import fs from 'node:fs';
import { runController, runHeadless } from '../src/controllers/appController.js';

function printHelp() {
  console.log(`Usage: mscfetch [query-or-url] [options]

Run without arguments to launch the interactive terminal UI.
Pass a query or URL to run in non-interactive (headless) mode.

Options:
  -q, --query <text>      Search query or direct URL(s)
  -o, --output <dir>      Output directory (default: ~/Downloads/MusicDownloads)
  -f, --format <fmt>      Output format: mp3 | mp4 (default: mp3)
  -Q, --quality <tier>    Audio: 320k, 256k, 192k, 128k (default: 320k)
                          Video: best, 1080p, 720p, 480p, 360p (default: best)
  -n, --limit <count>     Max tracks to download/return (default: 1 download, 5 search-only, all URLs)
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

async function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      query: { type: 'string', short: 'q' },
      output: { type: 'string', short: 'o' },
      format: { type: 'string', short: 'f' },
      quality: { type: 'string', short: 'Q' },
      limit: { type: 'string', short: 'n' },
      'search-only': { type: 'boolean', default: false },
      overwrite: { type: 'boolean', default: false },
      json: { type: 'boolean', default: false },
      yes: { type: 'boolean', short: 'y', default: false },
      help: { type: 'boolean', short: 'h', default: false },
      version: { type: 'boolean', short: 'v', default: false },
    },
  });

  if (values.help) {
    printHelp();
    process.exit(0);
  }

  if (values.version) {
    console.log(getVersion());
    process.exit(0);
  }

  const positionalQuery = positionals.join(' ').trim();
  const query = values.query ?? (positionalQuery || undefined);
  const isHeadless = Boolean(query || values.yes || values.json || values['search-only']);

  if (isHeadless) {
    let parsedLimit;
    if (values.limit !== undefined) {
      parsedLimit = Number(values.limit);
      if (!Number.isInteger(parsedLimit) || parsedLimit < 1) {
        if (values.json) {
          console.log(JSON.stringify({ success: false, error: `Invalid limit "${values.limit}". Expected a positive integer.` }));
        } else {
          console.error(`Error: Invalid limit "${values.limit}". Expected a positive integer.`);
        }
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
      json: values.json,
    });
    process.exit(exitCode);
  }

  await runController();
}

main().catch((error) => {
  console.error('Fatal error:', error.message || error);
  process.exit(1);
});
