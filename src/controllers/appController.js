import path from 'node:path';
import {
  checkFFmpeg,
  autoUpdateYtDlp,
  shouldCheckYtDlpUpdate,
  resolveAuthOptions,
} from '../utils/envCheck.js';
import { getDownloadDir } from '../config/paths.js';
import { searchTracks, fetchTracksFromUrls, isDirectUrl } from '../services/searchService.js';
import { downloadBatch, isAuthRequiredError } from '../services/downloadService.js';
import { convertDirectoryToXvid } from '../services/converterService.js';
import {
  displayBanner,
  promptSearchQuery,
  promptTrackSelection,
  promptManageQueue,
  promptQueueAction,
  promptUrlInput,
  promptDownloadFormat,
  promptQualitySelection,
  promptXvidNumbering,
  promptConvertDirs,
  displayQueueSummary,
  promptContinue,
  createSpinner,
  BACK_ACTION,
} from '../views/terminalView.js';
import chalk from 'chalk';

const SCHEMA_VERSION = 2;
const VALID_FORMATS = new Set(['mp3', 'mp4', 'avi']);
const VALID_QUALITIES = {
  mp3: new Set(['320k', '256k', '192k', '128k']),
  mp4: new Set(['best', '1080p', '720p', '480p', '360p']),
  avi: new Set(['best', '1080p', '720p', '480p', '360p']),
};
const QUALITY_MAX_HEIGHT = {
  '360p': 360,
  '480p': 480,
  '720p': 720,
  '1080p': 1080,
  best: undefined,
};

function emitJsonLine(obj) {
  process.stdout.write(`${JSON.stringify(obj)}\n`);
}

/**
 * Runs a non-interactive batch MP4 -> Xvid AVI folder conversion.
 */
export async function runConvertHeadless(options = {}) {
  const {
    inputDir,
    outputDir,
    quality,
    numbered = true,
    overwrite = false,
    timeoutMs = 0,
    json = false,
    ndjson = false,
  } = options;

  const wantStructured = Boolean(json || ndjson);

  const emitFailure = (message, errorCode = 'CONVERSION_FAILED') => {
    if (wantStructured) {
      emitJsonLine({
        schemaVersion: SCHEMA_VERSION,
        ...(ndjson ? { event: 'error' } : {}),
        success: false,
        errorCode,
        error: message,
      });
    } else {
      console.error(`Error: ${message}`);
    }
    return 1;
  };

  if (!inputDir || typeof inputDir !== 'string' || !inputDir.trim()) {
    return emitFailure('Missing input directory for --convert.', 'INVALID_ARGS');
  }

  let maxHeight;
  if (quality !== undefined) {
    const resolvedQ = String(quality).toLowerCase();
    if (!VALID_QUALITIES.avi.has(resolvedQ)) {
      const allowed = Array.from(VALID_QUALITIES.avi).join(', ');
      return emitFailure(
        `Invalid quality "${quality}" for --convert. Allowed: ${allowed}.`,
        'INVALID_ARGS'
      );
    }
    maxHeight = QUALITY_MAX_HEIGHT[resolvedQ];
  }

  try {
    await checkFFmpeg({ nonInteractive: true });
  } catch (err) {
    return emitFailure(err.message, 'FFMPEG_NOT_FOUND');
  }

  const resolvedInput = path.resolve(inputDir.trim());
  const resolvedOutput = outputDir
    ? path.resolve(outputDir)
    : path.join(resolvedInput, 'Xvid');

  if (!wantStructured) {
    console.log(`Converting MP4 files in ${resolvedInput} → ${resolvedOutput} (Xvid AVI)...`);
  }

  let summary;
  try {
    summary = await convertDirectoryToXvid(
      resolvedInput,
      resolvedOutput,
      (update) => {
        if (ndjson) {
          emitJsonLine({
            schemaVersion: SCHEMA_VERSION,
            event: update.status,
            index: update.index,
            total: update.total,
            filename: update.filename,
            outputPath: update.outputPath,
            ...(update.result ? { result: update.result } : {}),
          });
          return;
        }
        if (json) return;
        if (update.status === 'completed') {
          if (update.result.success && update.result.skipped) {
            console.log(`[${update.index + 1}/${update.total}] Skipped (exists): ${update.outputPath}`);
          } else if (update.result.success) {
            console.log(`[${update.index + 1}/${update.total}] Converted: ${update.outputPath}`);
          } else {
            console.error(
              `[${update.index + 1}/${update.total}] Failed: ${update.filename} (${update.result.error})`
            );
          }
        }
      },
      { numbered, overwrite, maxHeight, timeoutMs }
    );
  } catch (err) {
    return emitFailure(err.message, 'CONVERSION_FAILED');
  }

  if (summary.total === 0) {
    return emitFailure(`No .mp4 files found in ${resolvedInput}.`, 'NO_RESULTS');
  }

  const allSucceeded = summary.failed === 0;
  if (wantStructured) {
    emitJsonLine({
      schemaVersion: SCHEMA_VERSION,
      ...(ndjson ? { event: 'summary' } : {}),
      success: allSucceeded,
      ...(!allSucceeded ? { errorCode: 'CONVERSION_FAILED' } : {}),
      ...summary,
    });
  } else {
    console.log(
      `Done: ${summary.succeeded} converted, ${summary.skipped} skipped, ${summary.failed} failed. Output: ${summary.outputDir}`
    );
  }

  return allSucceeded ? 0 : 1;
}

/**
 * Runs a single non-interactive search/URL fetch and download batch.
 * Returns an exit code (0 on full success, 1 on validation/search/download failure).
 */
export async function runHeadless(options = {}) {
  const {
    query,
    outputDir,
    format = 'mp3',
    quality,
    limit,
    searchOnly = false,
    overwrite = false,
    numbered = false,
    timeoutMs = 0,
    concurrency,
    cookies,
    cookiesFromBrowser,
    json = false,
    ndjson = false,
  } = options;

  const wantStructured = Boolean(json || ndjson);
  const resolvedFormat = format.toLowerCase();
  const defaultQuality =
    resolvedFormat === 'mp4' ? 'best' : resolvedFormat === 'avi' ? '360p' : '320k';
  const resolvedQuality = (quality || defaultQuality).toLowerCase();

  const emitFailure = (message, errorCode = 'DOWNLOAD_FAILED', extra = {}) => {
    if (wantStructured) {
      emitJsonLine({
        schemaVersion: SCHEMA_VERSION,
        ...(ndjson ? { event: 'error' } : {}),
        success: false,
        errorCode,
        error: message,
        ...extra,
      });
    } else {
      console.error(`Error: ${message}`);
    }
    return 1;
  };

  if (!query || typeof query !== 'string' || query.trim().length === 0) {
    return emitFailure(
      'Missing search query or URL. Pass a query/URL or run without flags for interactive mode.',
      'INVALID_ARGS'
    );
  }

  if (!VALID_FORMATS.has(resolvedFormat)) {
    return emitFailure(
      `Invalid format "${format}". Expected "mp3", "mp4", or "avi".`,
      'INVALID_ARGS'
    );
  }

  if (!VALID_QUALITIES[resolvedFormat].has(resolvedQuality)) {
    const allowed = Array.from(VALID_QUALITIES[resolvedFormat]).join(', ');
    return emitFailure(
      `Invalid quality "${resolvedQuality}" for ${resolvedFormat}. Allowed: ${allowed}.`,
      'INVALID_ARGS'
    );
  }

  if (limit !== undefined && (!Number.isInteger(limit) || limit < 1)) {
    return emitFailure(
      `Invalid limit "${limit}". Expected a positive integer.`,
      'INVALID_ARGS'
    );
  }

  if (!searchOnly) {
    try {
      await checkFFmpeg({ nonInteractive: true });
    } catch (err) {
      return emitFailure(err.message, 'FFMPEG_NOT_FOUND');
    }
  }

  let authOpts;
  try {
    authOpts = resolveAuthOptions({ cookies, cookiesFromBrowser });
  } catch (err) {
    return emitFailure(err.message, 'INVALID_ARGS');
  }

  const trimmedQuery = query.trim();
  const direct = isDirectUrl(trimmedQuery);

  let tracks;
  try {
    const defaultLimit = searchOnly ? 5 : 1;
    const searchMax = direct ? limit : Math.max(limit ?? defaultLimit, 5);
    tracks = await searchTracks(trimmedQuery, searchMax, {
      ...(timeoutMs > 0 ? { timeoutMs } : {}),
      ...authOpts,
    });
  } catch (err) {
    const code =
      err?.timedOut || err?.code === 'ETIMEDOUT'
        ? 'TIMEOUT'
        : isAuthRequiredError(err)
          ? 'AUTH_REQUIRED'
          : 'SEARCH_FAILED';
    return emitFailure(err.message, code, err?.failedUrls ? { failedUrls: err.failedUrls } : {});
  }

  const failedUrls = Array.isArray(tracks?.failedUrls) ? tracks.failedUrls : [];

  if (!tracks || tracks.length === 0) {
    return emitFailure('No tracks found for the provided query or URL.', 'NO_RESULTS', {
      failedUrls,
    });
  }

  const effectiveLimit = limit ?? (direct ? tracks.length : (searchOnly ? 5 : 1));
  const selectedTracks = tracks.slice(0, effectiveLimit);

  if (searchOnly) {
    const formatted = selectedTracks.map((t, idx) => ({
      index: idx + 1,
      id: t.id,
      title: t.title,
      channel: t.channel,
      duration: t.duration,
      durationFormatted: t.getFormattedDuration(),
      url: t.url,
      thumbnail: t.thumbnail ?? null,
    }));

    if (wantStructured) {
      emitJsonLine({
        schemaVersion: SCHEMA_VERSION,
        ...(ndjson ? { event: 'summary' } : {}),
        success: true,
        query: trimmedQuery,
        total: formatted.length,
        results: formatted,
        failedUrls,
      });
    } else {
      formatted.forEach((item) => {
        console.log(`${item.index}. ${item.title} | ${item.channel} | ${item.durationFormatted} | ${item.url}`);
      });
    }
    return 0;
  }

  let targetDir;
  try {
    targetDir = getDownloadDir(outputDir);
  } catch (err) {
    return emitFailure(`Cannot prepare output directory "${outputDir}": ${err.message}`, 'INVALID_ARGS');
  }

  if (!wantStructured) {
    console.log(
      `Downloading ${selectedTracks.length} track(s) as ${resolvedFormat.toUpperCase()} (${resolvedQuality}) to ${targetDir}...`
    );
  }

  const results = await downloadBatch(
    selectedTracks,
    (update) => {
      if (ndjson) {
        if (update.status === 'started') {
          emitJsonLine({
            schemaVersion: SCHEMA_VERSION,
            event: 'started',
            index: update.index,
            total: selectedTracks.length,
            title: update.track.title,
            url: update.track.url,
          });
        } else if (update.status === 'progress') {
          emitJsonLine({
            schemaVersion: SCHEMA_VERSION,
            event: 'progress',
            index: update.index,
            total: selectedTracks.length,
            title: update.track.title,
            percent: update.progress.percent,
            speed: update.progress.speed,
            eta: update.progress.eta,
          });
        } else if (update.status === 'completed') {
          emitJsonLine({
            schemaVersion: SCHEMA_VERSION,
            event: 'completed',
            index: update.index,
            total: selectedTracks.length,
            result: update.result,
          });
        }
        return;
      }
      if (json) return;
      if (update.status === 'completed') {
        if (update.result.success && update.result.skipped) {
          console.log(`[${update.index + 1}/${selectedTracks.length}] Skipped (exists): ${update.result.path}`);
        } else if (update.result.success) {
          console.log(`[${update.index + 1}/${selectedTracks.length}] Downloaded: ${update.result.path}`);
        } else {
          console.error(
            `[${update.index + 1}/${selectedTracks.length}] Failed: ${update.track.title} (${update.result.error})`
          );
        }
      }
    },
    {
      format: resolvedFormat,
      quality: resolvedQuality,
      outputDir: targetDir,
      overwrite,
      numbered,
      timeoutMs,
      concurrency,
      ...authOpts,
    }
  );

  const downloaded = results.filter((r) => r?.success && !r?.skipped).length;
  const skipped = results.filter((r) => r?.success && r?.skipped).length;
  const succeeded = downloaded + skipped;
  const failed = results.length - succeeded;
  const allSucceeded = failed === 0 && succeeded > 0;
  const firstError = results.find((r) => r && !r.success);

  if (wantStructured) {
    emitJsonLine({
      schemaVersion: SCHEMA_VERSION,
      ...(ndjson ? { event: 'summary' } : {}),
      success: allSucceeded,
      ...(!allSucceeded
        ? {
            errorCode: firstError?.errorCode || 'DOWNLOAD_FAILED',
            error: firstError?.error || 'One or more downloads failed',
          }
        : {}),
      query: trimmedQuery,
      outputDir: targetDir,
      format: resolvedFormat,
      quality: resolvedQuality,
      total: results.length,
      succeeded,
      downloaded,
      skipped,
      failed,
      failedUrls,
      results,
    });
  } else {
    const skipText = skipped > 0 ? `, ${skipped} skipped` : '';
    console.log(`Done: ${downloaded} downloaded${skipText}, ${failed} failed. Output: ${targetDir}`);
  }

  return allSucceeded ? 0 : 1;
}

export async function runController(options = {}) {
  if (!process.stdin.isTTY) {
    console.error('Error: Interactive mode requires a TTY. Pass a query/URL or flags for headless mode (see --help).');
    process.exit(1);
  }

  await checkFFmpeg();

  if (shouldCheckYtDlpUpdate()) {
    const updateSpinner = createSpinner('Checking for yt-dlp updates...').start();
    const updateRes = await autoUpdateYtDlp();
    if (updateRes.updated) {
      updateSpinner.succeed(chalk.hex('#10b981')('yt-dlp updated to the latest version.'));
    } else {
      updateSpinner.stop();
    }
  }

  const authOpts = resolveAuthOptions({
    cookies: options.cookies,
    cookiesFromBrowser: options.cookiesFromBrowser,
  });

  const targetDir = getDownloadDir(options.outputDir);

  displayBanner(targetDir);

  let queue = [];
  let isRunning = true;
  let currentScreen = 'search';
  let canGoBackFromSearch = false;

  while (isRunning) {
    try {
      if (currentScreen === 'search') {
        const query = await promptSearchQuery(canGoBackFromSearch);
        if (query === BACK_ACTION) {
          if (canGoBackFromSearch) {
            currentScreen = 'queue_menu';
            continue;
          } else {
            isRunning = false;
            break;
          }
        }

        const spinnerText = isDirectUrl(query)
          ? 'Fetching media from link(s)...'
          : 'Searching YouTube (up to 25 results)...';
        const spinner = createSpinner(spinnerText).start();
        let tracks;
        try {
          tracks = await searchTracks(query, 25, authOpts);
        } finally {
          spinner.stop();
        }

        if (tracks?.failedUrls?.length > 0) {
          console.log(
            chalk.hex('#f59e0b')(
              `\n⚠️  ${tracks.failedUrls.length} URL(s) could not be fetched and were skipped.`
            )
          );
        }

        if (!tracks || tracks.length === 0) {
          console.log(chalk.yellow('No tracks found for your query or URL.'));
          continue;
        }

        const selected = await promptTrackSelection(tracks);
        if (selected === BACK_ACTION) {
          console.log(chalk.gray('\nTrack selection canceled.'));
          continue;
        }

        if (selected.length > 0) {
          const newTracks = selected.filter(
            (item) => !queue.some((q) => q.id === item.id || q.url === item.url)
          );
          const duplicates = selected.length - newTracks.length;
          queue.push(...newTracks);

          const dupMsg = duplicates > 0 ? chalk.dim(` (${duplicates} duplicate(s) omitted)`) : '';
          console.log(
            chalk.hex('#10b981')(
              `\n✔ Added ${chalk.bold(newTracks.length)} track(s) to queue.${dupMsg} Total queued: ${chalk.bold(queue.length)}`
            )
          );
        } else {
          console.log(chalk.hex('#f59e0b')('\nNo tracks selected from this search.'));
        }

        currentScreen = 'queue_menu';
      } else if (currentScreen === 'queue_menu') {
        displayQueueSummary(queue);
        const action = await promptQueueAction(queue);

        if (action === BACK_ACTION) {
          currentScreen = 'search';
          canGoBackFromSearch = queue.length > 0;
          continue;
        }

        if (action === 'exit') {
          isRunning = false;
          break;
        }

        if (action === 'search') {
          currentScreen = 'search';
          canGoBackFromSearch = true;
        } else if (action === 'import_url') {
          const rawUrls = await promptUrlInput(true);
          if (rawUrls === BACK_ACTION) {
            continue;
          }

          const spinner = createSpinner('Fetching URL / playlist information...').start();
          let tracks;
          try {
            tracks = await fetchTracksFromUrls(rawUrls, authOpts);
          } catch (err) {
            spinner.fail(chalk.hex('#ef4444')(`Failed: ${err.message}`));
            continue;
          } finally {
            spinner.stop();
          }

          if (tracks?.failedUrls?.length > 0) {
            console.log(
              chalk.hex('#f59e0b')(
                `\n⚠️  ${tracks.failedUrls.length} URL(s) could not be fetched and were skipped.`
              )
            );
          }

          if (!tracks || tracks.length === 0) {
            console.log(chalk.yellow('No playable media found at the provided URL(s).'));
            continue;
          }

          const selected = await promptTrackSelection(tracks);
          if (selected === BACK_ACTION) {
            console.log(chalk.gray('\nLink selection canceled.'));
            continue;
          }

          if (selected.length > 0) {
            const newTracks = selected.filter(
              (item) => !queue.some((q) => q.id === item.id || q.url === item.url)
            );
            const duplicates = selected.length - newTracks.length;
            queue.push(...newTracks);

            const dupMsg = duplicates > 0 ? chalk.dim(` (${duplicates} duplicate(s) omitted)`) : '';
            console.log(
              chalk.hex('#10b981')(
                `\n✔ Added ${chalk.bold(newTracks.length)} track(s) to queue.${dupMsg} Total queued: ${chalk.bold(queue.length)}`
              )
            );
          }
        } else if (action === 'manage_queue') {
          const kept = await promptManageQueue(queue);
          if (kept === BACK_ACTION) {
            continue;
          }
          const removed = queue.length - kept.length;
          queue = kept;
          console.log(
            chalk.hex('#f59e0b')(
              `\n✔ Updated queue (${removed} track${removed === 1 ? '' : 's'} removed, ${queue.length} remaining).`
            )
          );
        } else if (action === 'convert_xvid') {
          const convertConfig = await promptConvertDirs(targetDir);
          if (convertConfig === BACK_ACTION) {
            continue;
          }

          console.log(
            chalk.hex('#38bdf8')(
              `\n🎞️  Converting MP4 files from ${chalk.bold(convertConfig.inputDir)} → ${chalk.bold(convertConfig.outputDir)}...`
            )
          );
          const convSpinner = createSpinner('Scanning for MP4 files...').start();
          try {
            const summary = await convertDirectoryToXvid(
              convertConfig.inputDir,
              convertConfig.outputDir,
              (update) => {
                if (update.status === 'started') {
                  convSpinner.text = `[${update.index + 1}/${update.total}] Converting to Xvid AVI: ${update.filename}`;
                } else if (update.status === 'completed') {
                  if (update.result.success && update.result.skipped) {
                    convSpinner.info(
                      chalk.hex('#f59e0b')(`[${update.index + 1}/${update.total}] Skipped (exists): ${update.outputFilename}`)
                    );
                  } else if (update.result.success) {
                    convSpinner.succeed(
                      chalk.hex('#10b981')(`[${update.index + 1}/${update.total}] Converted: ${update.outputFilename}`)
                    );
                  } else {
                    convSpinner.fail(
                      chalk.hex('#ef4444')(`[${update.index + 1}/${update.total}] Failed: ${update.filename} (${update.result.error})`)
                    );
                  }
                  if (update.index + 1 < update.total) {
                    convSpinner.start('Converting next file...');
                  }
                }
              },
              { numbered: convertConfig.numbered }
            );
            convSpinner.stop();

            if (summary.total === 0) {
              console.log(chalk.hex('#f59e0b')(`\n⚠️  No .mp4 files found in ${summary.inputDir}.`));
            } else {
              console.log(
                chalk.hex('#10b981')(
                  `\n✔ Conversion finished: ${summary.succeeded} converted, ${summary.skipped} skipped, ${summary.failed} failed.\n  Saved to: ${chalk.bold(summary.outputDir)}`
                )
              );
            }
          } catch (err) {
            convSpinner.fail(chalk.hex('#ef4444')(`Conversion failed: ${err.message}`));
          }
        } else if (action === 'download') {
          if (queue.length === 0) {
            console.log(chalk.hex('#f59e0b')('Queue is empty. Search and select tracks first.'));
            continue;
          }

          let formatChoice;
          let qualityChoice;
          let numberedChoice = false;
          let canceledDownload = false;

          while (true) {
            formatChoice = await promptDownloadFormat();
            if (formatChoice === BACK_ACTION) {
              canceledDownload = true;
              break;
            }

            qualityChoice = await promptQualitySelection(formatChoice);
            if (qualityChoice === BACK_ACTION) {
              continue; // Step back to format selection
            }

            if (formatChoice === 'avi') {
              numberedChoice = await promptXvidNumbering();
              if (numberedChoice === BACK_ACTION) {
                continue; // Step back to format/quality selection
              }
            }
            break;
          }

          if (canceledDownload) {
            continue;
          }

          const formatUpper = formatChoice === 'avi' ? 'AVI (Xvid)' : formatChoice.toUpperCase();
          const qualityLabel =
            formatChoice === 'mp3'
              ? (qualityChoice === '320k' ? 'Best / 320kbps' : `${qualityChoice}bps`)
              : (qualityChoice === 'best' ? 'Best Available' : qualityChoice);
          const formatStreamLabel =
            formatChoice === 'avi'
              ? 'video stream + Xvid conversion'
              : formatChoice === 'mp4'
                ? 'video stream'
                : 'audio stream';

          console.log(
            chalk.hex('#38bdf8')(
              `\n⬇️  Starting batch ${formatUpper} (${qualityLabel}) download of ${queue.length} track(s)...`
            )
          );
          const downloadSpinner = createSpinner(`Initializing ${formatStreamLabel}...`).start();

          let completedCount = 0;
          const total = queue.length;
          const batchResults = await downloadBatch(
            queue,
            (update) => {
              if (update.status === 'started') {
                downloadSpinner.text = `[${update.index + 1}/${total}] Processing [${formatUpper} ${qualityLabel}]: ${update.track.title}`;
              } else if (update.status === 'completed') {
                completedCount++;
                if (update.result.success && update.result.skipped) {
                  downloadSpinner.info(
                    chalk.hex('#f59e0b')(`[${update.index + 1}/${total}] Skipped (already exists): ${update.track.title}`)
                  );
                } else if (update.result.success) {
                  downloadSpinner.succeed(
                    chalk.hex('#10b981')(`[${update.index + 1}/${total}] Downloaded (${formatUpper} ${qualityLabel}): ${update.track.title}`)
                  );
                } else {
                  downloadSpinner.fail(
                    chalk.hex('#ef4444')(`[${update.index + 1}/${total}] Failed: ${update.track.title} (${update.result.error})`)
                  );
                }
                if (completedCount < total) {
                  downloadSpinner.start('Processing next track...');
                }
              }
            },
            {
              format: formatChoice,
              quality: qualityChoice,
              outputDir: targetDir,
              numbered: numberedChoice,
              ...authOpts,
            }
          );

          downloadSpinner.stop();

          const downloadedCount = batchResults.filter((r) => r?.success && !r?.skipped).length;
          const skippedCount = batchResults.filter((r) => r?.success && r?.skipped).length;
          const failedTracks = queue.filter((_, idx) => !batchResults[idx]?.success);

          if (failedTracks.length === 0) {
            const skipMsg = skippedCount > 0 ? `, ${skippedCount} skipped` : '';
            console.log(
              chalk.hex('#10b981')(
                `\n✔ Done! ${downloadedCount} downloaded${skipMsg}. Saved to: ${chalk.bold(targetDir)}`
              )
            );
            queue = [];
          } else {
            console.log(
              chalk.hex('#f59e0b')(
                `\n⚠️  Finished with errors: ${downloadedCount} downloaded, ${skippedCount} skipped, ${failedTracks.length} failed.`
              )
            );
            console.log(
              chalk.dim(`   Kept ${failedTracks.length} failed track(s) in your queue so you can retry.`)
            );
            queue = failedTracks;
            continue;
          }

          const continueSession = await promptContinue();
          if (continueSession) {
            currentScreen = 'search';
            canGoBackFromSearch = false;
          } else {
            isRunning = false;
          }
        } else if (action === 'clear') {
          queue = [];
          console.log(chalk.hex('#f59e0b')('\n✔ Queue cleared.'));
        }
      }
    } catch (error) {
      if (error?.name === 'ExitPromptError') {
        console.log(chalk.dim('\nOperation canceled.'));
        break;
      }
      console.error(chalk.hex('#ef4444')(`Error: ${error.message}`));
      try {
        const continueSession = await promptContinue();
        if (continueSession) {
          currentScreen = 'search';
          canGoBackFromSearch = queue.length > 0;
        } else {
          break;
        }
      } catch (promptError) {
        if (promptError?.name === 'ExitPromptError') break;
        throw promptError;
      }
    }
  }
}
