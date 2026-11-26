import { checkFFmpeg } from '../utils/envCheck.js';
import { getDownloadDir } from '../config/paths.js';
import { searchTracks, fetchTracksFromUrls, isDirectUrl } from '../services/searchService.js';
import { downloadBatch } from '../services/downloadService.js';
import {
  displayBanner,
  promptSearchQuery,
  promptTrackSelection,
  promptQueueAction,
  promptUrlInput,
  promptDownloadFormat,
  promptQualitySelection,
  displayQueueSummary,
  promptContinue,
  createSpinner,
  BACK_ACTION,
} from '../views/terminalView.js';
import chalk from 'chalk';

const VALID_FORMATS = new Set(['mp3', 'mp4']);
const VALID_QUALITIES = {
  mp3: new Set(['320k', '256k', '192k', '128k']),
  mp4: new Set(['best', '1080p', '720p', '480p', '360p']),
};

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
    json = false,
  } = options;

  const resolvedFormat = format.toLowerCase();
  const resolvedQuality = (quality || (resolvedFormat === 'mp4' ? 'best' : '320k')).toLowerCase();

  const emitFailure = (message, extra = {}) => {
    if (json) {
      console.log(JSON.stringify({ success: false, error: message, ...extra }));
    } else {
      console.error(`Error: ${message}`);
    }
    return 1;
  };

  if (!query || typeof query !== 'string' || query.trim().length === 0) {
    return emitFailure('Missing search query or URL. Pass a query/URL or run without flags for interactive mode.');
  }

  if (!VALID_FORMATS.has(resolvedFormat)) {
    return emitFailure(`Invalid format "${format}". Expected "mp3" or "mp4".`);
  }

  if (!VALID_QUALITIES[resolvedFormat].has(resolvedQuality)) {
    const allowed = Array.from(VALID_QUALITIES[resolvedFormat]).join(', ');
    return emitFailure(`Invalid quality "${resolvedQuality}" for ${resolvedFormat}. Allowed: ${allowed}.`);
  }

  if (limit !== undefined && (!Number.isInteger(limit) || limit < 1)) {
    return emitFailure(`Invalid limit "${limit}". Expected a positive integer.`);
  }

  if (!searchOnly) {
    try {
      await checkFFmpeg({ nonInteractive: true });
    } catch (err) {
      return emitFailure(err.message);
    }
  }

  const trimmedQuery = query.trim();
  const direct = isDirectUrl(trimmedQuery);

  let tracks;
  try {
    const defaultLimit = searchOnly ? 5 : 1;
    const searchMax = direct ? 25 : Math.max(limit ?? defaultLimit, 5);
    tracks = await searchTracks(trimmedQuery, searchMax);
  } catch (err) {
    return emitFailure(err.message);
  }

  if (!tracks || tracks.length === 0) {
    return emitFailure('No tracks found for the provided query or URL.');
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
    }));

    if (json) {
      console.log(
        JSON.stringify({
          success: true,
          query: trimmedQuery,
          total: formatted.length,
          results: formatted,
        })
      );
    } else {
      formatted.forEach((item) => {
        console.log(`${item.index}. ${item.title} | ${item.channel} | ${item.durationFormatted} | ${item.url}`);
      });
    }
    return 0;
  }

  const targetDir = getDownloadDir(outputDir);

  if (!json) {
    console.log(
      `Downloading ${selectedTracks.length} track(s) as ${resolvedFormat.toUpperCase()} (${resolvedQuality}) to ${targetDir}...`
    );
  }

  const results = await downloadBatch(
    selectedTracks,
    (update) => {
      if (json) return;
      if (update.status === 'completed') {
        if (update.result.success) {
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
    }
  );

  const succeeded = results.filter((r) => r?.success).length;
  const failed = results.length - succeeded;
  const allSucceeded = failed === 0 && succeeded > 0;

  if (json) {
    console.log(
      JSON.stringify({
        success: allSucceeded,
        query: trimmedQuery,
        outputDir: targetDir,
        format: resolvedFormat,
        quality: resolvedQuality,
        total: results.length,
        succeeded,
        failed,
        results,
      })
    );
  } else {
    console.log(`Done: ${succeeded}/${results.length} succeeded. Output: ${targetDir}`);
  }

  return allSucceeded ? 0 : 1;
}

export async function runController() {
  await checkFFmpeg();
  getDownloadDir();

  displayBanner();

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

        const spinnerText = isDirectUrl(query) ? 'Fetching media from link(s)...' : 'Searching YouTube...';
        const spinner = createSpinner(spinnerText).start();
        let tracks;
        try {
          tracks = await searchTracks(query);
        } finally {
          spinner.stop();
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
            tracks = await fetchTracksFromUrls(rawUrls);
          } catch (err) {
            spinner.fail(chalk.hex('#ef4444')(`Failed: ${err.message}`));
            continue;
          } finally {
            spinner.stop();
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
        } else if (action === 'download') {
          if (queue.length === 0) {
            console.log(chalk.hex('#f59e0b')('Queue is empty. Search and select tracks first.'));
            continue;
          }

          const formatChoice = await promptDownloadFormat();
          if (formatChoice === BACK_ACTION) {
            continue;
          }

          const qualityChoice = await promptQualitySelection(formatChoice);
          if (qualityChoice === BACK_ACTION) {
            continue;
          }

          const formatUpper = formatChoice.toUpperCase();
          const qualityLabel =
            formatChoice === 'mp3'
              ? (qualityChoice === '320k' ? 'Best / 320kbps' : `${qualityChoice}bps`)
              : (qualityChoice === 'best' ? 'Best Available' : qualityChoice);
          const formatStreamLabel = formatChoice === 'mp4' ? 'video stream' : 'audio stream';

          console.log(
            chalk.hex('#38bdf8')(
              `\n⬇️  Starting batch ${formatUpper} (${qualityLabel}) download of ${queue.length} track(s)...`
            )
          );
          const downloadSpinner = createSpinner(`Initializing ${formatStreamLabel}...`).start();

          let completedCount = 0;
          const total = queue.length;
          await downloadBatch(
            queue,
            (update) => {
              if (update.status === 'started') {
                downloadSpinner.text = `[${update.index + 1}/${total}] Fetching [${formatUpper} ${qualityLabel}]: ${update.track.title}`;
              } else if (update.status === 'completed') {
                completedCount++;
                if (update.result.success) {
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
            { format: formatChoice, quality: qualityChoice }
          );

          downloadSpinner.stop();
          console.log(chalk.hex('#10b981')(`\n✔ Completed! All files saved to: ${chalk.bold(getDownloadDir())}`));
          queue = [];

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
