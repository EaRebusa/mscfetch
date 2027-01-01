#!/usr/bin/env node

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const PLATFORM_PACKAGES = {
  'win32-x64': { pkg: '@madbabushka/mscfetch-win32-x64', bin: 'bin/mscfetch.exe' },
  'darwin-arm64': { pkg: '@madbabushka/mscfetch-darwin-arm64', bin: 'bin/mscfetch' },
  'darwin-x64': { pkg: '@madbabushka/mscfetch-darwin-x64', bin: 'bin/mscfetch' },
  'linux-x64': { pkg: '@madbabushka/mscfetch-linux-x64', bin: 'bin/mscfetch' },
};

export function resolveBinaryPath(
  platform = process.platform,
  arch = process.arch,
  env = process.env
) {
  if (env.MSCFETCH_BIN && fs.existsSync(env.MSCFETCH_BIN)) {
    return env.MSCFETCH_BIN;
  }

  const key = `${platform}-${arch}`;
  const target = PLATFORM_PACKAGES[key];
  if (target) {
    try {
      const require = createRequire(import.meta.url);
      return require.resolve(`${target.pkg}/${target.bin}`);
    } catch {
      // Fall through to local dev build lookup
    }
  }

  const binName = platform === 'win32' ? 'mscfetch.exe' : 'mscfetch';
  const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const localCandidates = [
    path.join(rootDir, 'target', 'release', binName),
    path.join(rootDir, 'target', 'debug', binName),
  ];
  for (const candidate of localCandidates) {
    if (fs.existsSync(candidate)) {
      return candidate;
    }
  }

  return null;
}

function main() {
  const args = process.argv.slice(2);
  const binary = resolveBinaryPath();

  if (!binary) {
    const key = `${process.platform}-${process.arch}`;
    const msg = `No prebuilt mscfetch binary found for ${key}. Reinstall without --omit=optional or build from source with "cargo build --release".`;
    const wantNdjson = args.includes('--ndjson');
    const wantJson = args.includes('--json');
    if (wantJson || wantNdjson) {
      process.stdout.write(
        `${JSON.stringify({
          schemaVersion: 2,
          ...(wantNdjson && !wantJson ? { event: 'error' } : {}),
          success: false,
          errorCode: 'BINARY_NOT_FOUND',
          error: msg,
        })}\n`
      );
    } else {
      console.error(`Error: ${msg}`);
    }
    process.exit(1);
  }

  const result = spawnSync(binary, args, { stdio: 'inherit' });
  if (result.error) {
    console.error(`Error launching mscfetch binary (${binary}): ${result.error.message}`);
    process.exit(1);
  }
  if (result.signal) {
    process.kill(process.pid, result.signal);
  }
  process.exit(result.status ?? 1);
}

const isDirectRun =
  process.argv[1] &&
  path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url));
if (isDirectRun) {
  main();
}
