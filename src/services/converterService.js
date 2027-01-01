import fs from 'node:fs';
import path from 'node:path';
import { runTrackedCommand } from '../utils/processManager.js';

/**
 * Scans outputDir for files matching "<number>-<name>" (e.g., "46-song.avi")
 * and returns the next sequential number (highest + 1, starting at 1).
 */
export function findNextFileNumber(outputDir) {
  let highestNum = 0;
  if (outputDir && fs.existsSync(outputDir)) {
    const entries = fs.readdirSync(outputDir);
    for (const filename of entries) {
      const match = /^(\d+)-/.exec(filename);
      if (match) {
        const num = Number.parseInt(match[1], 10);
        if (num > highestNum) {
          highestNum = num;
        }
      }
    }
  }
  return highestNum + 1;
}

function extractFFmpegError(stderr) {
  const lines = String(stderr || '')
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(Boolean);
  for (let i = lines.length - 1; i >= 0; i--) {
    if (/error|invalid|unable|failed|no such|permission/i.test(lines[i])) {
      return lines[i];
    }
  }
  return lines[lines.length - 1] || 'FFmpeg conversion failed';
}

/**
 * Scans outputDir for an already-numbered file matching "<N>-<baseName>.<ext>"
 * (case-insensitive) and returns its full path, or null if none exists.
 */
export function findExistingNumberedFile(outputDir, baseName, ext = 'avi') {
  if (!outputDir || !baseName || !fs.existsSync(outputDir)) {
    return null;
  }
  const targetSuffix = `-${baseName}.${ext}`.toLowerCase();
  const entries = fs.readdirSync(outputDir);
  for (const filename of entries) {
    const match = /^(\d+)(-.+)$/.exec(filename);
    if (match && match[2].toLowerCase() === targetSuffix) {
      return path.join(outputDir, filename);
    }
  }
  return null;
}

export function buildXvidFFmpegArgs(inputFile, outputFile, options = {}) {
  const { overwrite = false, maxHeight } = options;
  const vfFilter =
    Number.isInteger(maxHeight) && maxHeight > 0
      ? `scale=-2:min(${maxHeight}\\,trunc(ih/2)*2)`
      : 'scale=trunc(iw/2)*2:trunc(ih/2)*2';

  return [
    overwrite ? '-y' : '-n',
    '-hide_banner',
    '-loglevel',
    'error',
    '-i',
    inputFile,
    '-vf',
    vfFilter,
    '-pix_fmt',
    'yuv420p',
    '-c:v',
    'libxvid',
    '-qscale:v',
    '5',
    '-c:a',
    'libmp3lame',
    '-qscale:a',
    '2',
    outputFile,
  ];
}

function cleanupPartialFile(filePath) {
  if (filePath && fs.existsSync(filePath)) {
    try {
      fs.unlinkSync(filePath);
    } catch {
      // ignore cleanup failure
    }
  }
}

/**
 * Converts a single MP4 (or other video) file into an Xvid AVI file using FFmpeg.
 */
export async function convertMp4ToXvid(inputFile, outputFile, options = {}) {
  const { overwrite = false, maxHeight, timeoutMs = 0 } = options;

  if (!inputFile || !fs.existsSync(inputFile)) {
    return {
      success: false,
      skipped: false,
      inputPath: inputFile,
      outputPath: outputFile,
      error: `Input file not found: ${inputFile}`,
    };
  }

  const outDir = path.dirname(outputFile);
  if (!fs.existsSync(outDir)) {
    fs.mkdirSync(outDir, { recursive: true });
  }

  if (!overwrite && fs.existsSync(outputFile)) {
    return {
      success: true,
      skipped: true,
      inputPath: inputFile,
      outputPath: outputFile,
    };
  }

  const args = buildXvidFFmpegArgs(inputFile, outputFile, { overwrite, maxHeight });

  try {
    await runTrackedCommand('ffmpeg', args, { timeoutMs });
    if (fs.existsSync(outputFile)) {
      return {
        success: true,
        skipped: false,
        inputPath: inputFile,
        outputPath: outputFile,
      };
    }
    cleanupPartialFile(outputFile);
    return {
      success: false,
      skipped: false,
      inputPath: inputFile,
      outputPath: outputFile,
      error: 'FFmpeg exited 0 but output file was not created',
    };
  } catch (err) {
    cleanupPartialFile(outputFile);
    return {
      success: false,
      skipped: false,
      inputPath: inputFile,
      outputPath: outputFile,
      error: err.timedOut
        ? err.message
        : err.stderr
          ? extractFFmpegError(err.stderr)
          : err.message,
      ...(err.timedOut ? { errorCode: 'TIMEOUT' } : {}),
    };
  }
}

/**
 * Batch-converts all .mp4 files in inputDir into Xvid .avi files in outputDir.
 * Mirrors Converter.py behavior with sequential "<N>-<baseName>.avi" numbering.
 */
export async function convertDirectoryToXvid(inputDir, outputDir, onUpdate, options = {}) {
  const { numbered = true, overwrite = false, maxHeight, timeoutMs = 0 } = options;

  const resolvedInput = path.resolve(inputDir);
  const resolvedOutput = path.resolve(outputDir);

  if (!fs.existsSync(resolvedInput) || !fs.statSync(resolvedInput).isDirectory()) {
    throw new Error(`Input directory does not exist: ${resolvedInput}`);
  }

  if (!fs.existsSync(resolvedOutput)) {
    fs.mkdirSync(resolvedOutput, { recursive: true });
  }

  const mp4Files = fs
    .readdirSync(resolvedInput)
    .filter((f) => /\.mp4$/i.test(f))
    .sort((a, b) => a.localeCompare(b));

  if (mp4Files.length === 0) {
    return {
      inputDir: resolvedInput,
      outputDir: resolvedOutput,
      total: 0,
      succeeded: 0,
      skipped: 0,
      failed: 0,
      results: [],
    };
  }

  let nextNum = numbered ? findNextFileNumber(resolvedOutput) : null;
  const results = [];

  for (let i = 0; i < mp4Files.length; i++) {
    const filename = mp4Files[i];
    const inputPath = path.join(resolvedInput, filename);
    const baseName = path.basename(filename, path.extname(filename));

    let outputFilename;
    let outputPath;
    let reusedExistingNumbered = false;

    if (numbered) {
      const existing = findExistingNumberedFile(resolvedOutput, baseName, 'avi');
      if (existing) {
        reusedExistingNumbered = true;
        outputPath = existing;
        outputFilename = path.basename(existing);
      } else {
        outputFilename = `${nextNum}-${baseName}.avi`;
        outputPath = path.join(resolvedOutput, outputFilename);
      }
    } else {
      outputFilename = `${baseName}.avi`;
      outputPath = path.join(resolvedOutput, outputFilename);
    }

    if (typeof onUpdate === 'function') {
      onUpdate({
        status: 'started',
        index: i,
        total: mp4Files.length,
        filename,
        inputPath,
        outputPath,
      });
    }

    let res;
    if (reusedExistingNumbered && !overwrite) {
      res = {
        success: true,
        skipped: true,
        inputPath,
        outputPath,
      };
    } else {
      res = await convertMp4ToXvid(inputPath, outputPath, { overwrite, maxHeight, timeoutMs });
    }
    results.push({ filename, outputFilename, ...res });

    if (numbered && !reusedExistingNumbered && res.success && !res.skipped) {
      nextNum++;
    }

    if (typeof onUpdate === 'function') {
      onUpdate({
        status: 'completed',
        index: i,
        total: mp4Files.length,
        filename,
        outputFilename,
        inputPath,
        outputPath,
        result: res,
      });
    }
  }

  const succeeded = results.filter((r) => r.success && !r.skipped).length;
  const skipped = results.filter((r) => r.success && r.skipped).length;
  const failed = results.filter((r) => !r.success).length;

  return {
    inputDir: resolvedInput,
    outputDir: resolvedOutput,
    total: results.length,
    succeeded,
    skipped,
    failed,
    results,
  };
}
