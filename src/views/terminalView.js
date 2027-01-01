import path from 'node:path';
import chalk from 'chalk';
import ora from 'ora';
import { getDownloadDir } from '../config/paths.js';
import {
  customCheckbox,
  customInput,
  customSelect,
  customConfirm,
  BACK_ACTION,
} from './customPrompts.js';

export { BACK_ACTION };

function isWideCodePoint(code) {
  return (
    code >= 0x1100 &&
    (code <= 0x115f ||
      code === 0x2329 ||
      code === 0x232a ||
      (code >= 0x2e80 && code <= 0xa4cf && code !== 0x303f) ||
      (code >= 0xac00 && code <= 0xd7a3) ||
      (code >= 0xf900 && code <= 0xfaff) ||
      (code >= 0xfe10 && code <= 0xfe19) ||
      (code >= 0xfe30 && code <= 0xfe6f) ||
      (code >= 0xff00 && code <= 0xff60) ||
      (code >= 0xffe0 && code <= 0xffe6) ||
      (code >= 0x1f300 && code <= 0x1faff) ||
      (code >= 0x20000 && code <= 0x3fffd))
  );
}

export function getDisplayWidth(str) {
  if (!str) return 0;
  const plain = String(str).replace(/\x1b\[[0-9;]*m/g, '');
  let width = 0;
  for (const ch of plain) {
    const code = ch.codePointAt(0);
    if (code === 0xfe0f || code === 0x200d) continue;
    width += isWideCodePoint(code) ? 2 : 1;
  }
  return width;
}

export function truncateDisplay(str, maxWidth) {
  if (maxWidth <= 0) return '';
  const plain = String(str ?? '').replace(/\x1b\[[0-9;]*m/g, '');
  if (getDisplayWidth(plain) <= maxWidth) return plain;
  let result = '';
  let width = 0;
  for (const ch of plain) {
    const code = ch.codePointAt(0);
    const w = code === 0xfe0f || code === 0x200d ? 0 : isWideCodePoint(code) ? 2 : 1;
    if (width + w > maxWidth - 1) break;
    result += ch;
    width += w;
  }
  return result + '…';
}

export function truncateDisplayStart(str, maxWidth) {
  if (maxWidth <= 0) return '';
  const plain = String(str ?? '').replace(/\x1b\[[0-9;]*m/g, '');
  if (getDisplayWidth(plain) <= maxWidth) return plain;
  if (maxWidth === 1) return '…';
  const chars = Array.from(plain);
  let width = 0;
  const kept = [];
  for (let i = chars.length - 1; i >= 0; i--) {
    const ch = chars[i];
    const code = ch.codePointAt(0);
    const w = code === 0xfe0f || code === 0x200d ? 0 : isWideCodePoint(code) ? 2 : 1;
    if (width + w > maxWidth - 1) break;
    kept.push(ch);
    width += w;
  }
  return '…' + kept.reverse().join('');
}

export function padEndDisplay(str, targetWidth) {
  const truncated = truncateDisplay(str, targetWidth);
  const pad = Math.max(0, targetWidth - getDisplayWidth(truncated));
  return truncated + ' '.repeat(pad);
}

function getColumnWidths() {
  const cols = process.stdout.columns || 90;
  const total = Math.max(54, Math.min(cols, 110));
  const durWidth = 8;
  const channelWidth = Math.max(12, Math.min(22, Math.floor(total * 0.22)));
  const titleWidth = Math.max(16, total - channelWidth - durWidth - 14);
  return { titleWidth, channelWidth, durWidth, total };
}

export async function promptSearchQuery(canGoBack = false) {
  const escHint = canGoBack ? chalk.dim('(Esc to go back)') : chalk.dim('(Esc to exit)');
  return await customInput({
    message: chalk.hex('#38bdf8').bold('🔍 Search YouTube') + ` ${escHint}:`,
    validate: (value) => value.trim().length > 0 || 'Query cannot be empty',
  });
}

function buildTrackChoice(track, idx, { titleWidth, channelWidth, durWidth }, checked = false) {
  const num = `${idx + 1}.`.padEnd(4);
  const rawTitle = (track.title || 'Unknown Title').replace(/\s+/g, ' ').trim();
  const rawChannel = (track.channel || 'Unknown Artist').replace(/\s+/g, ' ').trim();
  const durationStr = track.getFormattedDuration();

  const title = padEndDisplay(rawTitle, titleWidth);
  const channel = padEndDisplay(rawChannel, channelWidth);
  const duration = durationStr.padStart(durWidth);

  return {
    name: `${chalk.dim(num)}${chalk.white(title)}  ${chalk.hex('#a78bfa')(channel)}  ${chalk.hex('#facc15')(duration)}`,
    short: rawTitle,
    searchText: `${rawTitle} ${rawChannel}`,
    value: track,
    checked,
  };
}

export async function promptTrackSelection(tracks) {
  const widths = getColumnWidths();
  const { titleWidth, channelWidth, durWidth, total } = widths;
  const header =
    '  ' +
    chalk.bold.hex('#64748b')(
      `${'#'.padEnd(4)}${'TITLE'.padEnd(titleWidth)}  ${'CHANNEL'.padEnd(channelWidth)}  ${'DURATION'.padStart(durWidth)}`
    ) +
    '\n  ' +
    chalk.hex('#334155')('─'.repeat(Math.max(10, total - 4)));

  const choices = tracks.map((track, idx) => buildTrackChoice(track, idx, widths, false));

  return await customCheckbox({
    message:
      chalk.hex('#38bdf8').bold('🎵 Select Tracks') +
      chalk.dim(` (${tracks.length} found • Space/d toggle • / filter • ←/→ page):`),
    tableHeader: header,
    pageSize: 12,
    required: true,
    requiredError: 'No tracks marked — press Space or d to select, or Esc to go back.',
    choices,
  });
}

export async function promptManageQueue(queue) {
  const widths = getColumnWidths();
  const { titleWidth, channelWidth, durWidth, total } = widths;
  const header =
    '  ' +
    chalk.bold.hex('#64748b')(
      `${'#'.padEnd(4)}${'TITLE'.padEnd(titleWidth)}  ${'CHANNEL'.padEnd(channelWidth)}  ${'DURATION'.padStart(durWidth)}`
    ) +
    '\n  ' +
    chalk.hex('#334155')('─'.repeat(Math.max(10, total - 4)));

  const choices = queue.map((track, idx) => buildTrackChoice(track, idx, widths, true));

  return await customCheckbox({
    message:
      chalk.hex('#38bdf8').bold('📋 Manage Queue') +
      chalk.dim(' (uncheck tracks to remove, Enter to save, Esc to cancel):'),
    tableHeader: header,
    pageSize: 12,
    required: false,
    choices,
  });
}

export async function promptUrlInput(canGoBack = false) {
  const escHint = canGoBack ? chalk.dim('(Esc to go back)') : chalk.dim('(Esc to exit)');
  return await customInput({
    message: chalk.hex('#38bdf8').bold('🔗 Paste link(s) or playlist') + ` ${escHint}:`,
    collapseNewlines: true,
    validate: (value) => value.trim().length > 0 || 'Please enter at least one URL',
  });
}

export async function promptDownloadFormat() {
  const choices = [
    {
      name: `${chalk.hex('#10b981')('🎵 MP3 Audio (Best Available)')} ${chalk.dim('• default high fidelity')}`,
      short: 'MP3 Audio',
      value: 'mp3',
    },
    {
      name: `${chalk.hex('#38bdf8')('🎬 MP4 Video (Best Available)')} ${chalk.dim('• standard H.264/MP4 video')}`,
      short: 'MP4 Video',
      value: 'mp4',
    },
    {
      name: `${chalk.hex('#f59e0b')('🎞️  AVI Video (Xvid)')} ${chalk.dim('• car stereo / DVD compatible, auto-converts via FFmpeg')}`,
      short: 'AVI (Xvid)',
      value: 'avi',
    },
  ];

  return await customSelect({
    message: chalk.hex('#38bdf8').bold('📦 Select Download Format') + chalk.dim(' (Esc to cancel):'),
    choices,
  });
}

export async function promptQualitySelection(format) {
  if (format === 'mp3') {
    const choices = [
      {
        name: `${chalk.hex('#10b981')('🌟 Best Available (~320 kbps)')} ${chalk.dim('• highest fidelity VBR 0 (Default)')}`,
        short: '320 kbps',
        value: '320k',
      },
      {
        name: `${chalk.white('🎵 256 kbps')} ${chalk.dim('• high quality VBR 2')}`,
        short: '256 kbps',
        value: '256k',
      },
      {
        name: `${chalk.white('🎵 192 kbps')} ${chalk.dim('• standard audio quality VBR 4')}`,
        short: '192 kbps',
        value: '192k',
      },
      {
        name: `${chalk.dim('🎵 128 kbps')} ${chalk.dim('• compact / small file size')}`,
        short: '128 kbps',
        value: '128k',
      },
    ];

    return await customSelect({
      message: chalk.hex('#38bdf8').bold('🔊 Select Audio Quality') + chalk.dim(' (Esc to go back):'),
      choices,
    });
  }

  if (format === 'avi') {
    const choices = [
      {
        name: `${chalk.hex('#10b981')('🌟 360p (Recommended)')} ${chalk.dim('• fast Xvid encode, best for car stereos / DVD players')}`,
        short: '360p',
        value: '360p',
      },
      {
        name: `${chalk.white('🎬 480p')} ${chalk.dim('• Standard Definition')}`,
        short: '480p',
        value: '480p',
      },
      {
        name: `${chalk.white('🎬 720p')} ${chalk.dim('• HD')}`,
        short: '720p',
        value: '720p',
      },
      {
        name: `${chalk.white('🎬 1080p')} ${chalk.dim('• Full HD (larger file)')}`,
        short: '1080p',
        value: '1080p',
      },
      {
        name: `${chalk.dim('🎬 Best Available')} ${chalk.dim('• source maximum')}`,
        short: 'Best',
        value: 'best',
      },
    ];

    return await customSelect({
      message: chalk.hex('#38bdf8').bold('🎞️  Select Xvid Video Quality') + chalk.dim(' (Esc to go back):'),
      choices,
    });
  }

  const choices = [
    {
      name: `${chalk.hex('#10b981')('🌟 Best Available')} ${chalk.dim('• source maximum (4K / 1080p - Default)')}`,
      short: 'Best',
      value: 'best',
    },
    {
      name: `${chalk.white('🎬 1080p')} ${chalk.dim('• Full HD')}`,
      short: '1080p',
      value: '1080p',
    },
    {
      name: `${chalk.white('🎬 720p')} ${chalk.dim('• HD')}`,
      short: '720p',
      value: '720p',
    },
    {
      name: `${chalk.white('🎬 480p')} ${chalk.dim('• Standard Definition')}`,
      short: '480p',
      value: '480p',
    },
    {
      name: `${chalk.dim('🎬 360p')} ${chalk.dim('• Data Saver / Low Bandwidth')}`,
      short: '360p',
      value: '360p',
    },
  ];

  return await customSelect({
    message: chalk.hex('#38bdf8').bold('🎥 Select Video Quality') + chalk.dim(' (Esc to go back):'),
    choices,
  });
}

export async function promptXvidNumbering() {
  return await customConfirm({
    message:
      chalk.hex('#38bdf8')('Auto-number AVI files sequentially (e.g. 1-song.avi, 2-song.avi)?') +
      chalk.dim(' (Esc to go back)'),
    default: true,
    cancelValue: BACK_ACTION,
  });
}

export async function promptConvertDirs(defaultInputDir) {
  const inputDir = await customInput({
    message: chalk.hex('#38bdf8').bold('📂 Input folder with MP4 files') + chalk.dim(' (Tab to edit, Esc to cancel):'),
    default: defaultInputDir,
    validate: (val) => val.trim().length > 0 || 'Input folder cannot be empty',
  });
  if (inputDir === BACK_ACTION) return BACK_ACTION;

  const defaultOut = path.join(path.resolve(inputDir.trim()), 'Xvid');
  const outputDir = await customInput({
    message: chalk.hex('#38bdf8').bold('📁 Output folder for Xvid AVI files') + chalk.dim(' (Tab to edit, Esc to cancel):'),
    default: defaultOut,
    validate: (val) => val.trim().length > 0 || 'Output folder cannot be empty',
  });
  if (outputDir === BACK_ACTION) return BACK_ACTION;

  const numbered = await promptXvidNumbering();
  if (numbered === BACK_ACTION) return BACK_ACTION;

  return {
    inputDir: inputDir.trim(),
    outputDir: outputDir.trim(),
    numbered,
  };
}

export async function promptQueueAction(queue) {
  const countBadge =
    queue.length > 0
      ? chalk.hex('#facc15')(`[${queue.length} track${queue.length === 1 ? '' : 's'}]`)
      : chalk.dim('[empty]');
  const choices = [
    {
      name: `${chalk.hex('#38bdf8')('🔍 Search & add more songs')} ${chalk.dim('• query YouTube (up to 25 results)')}`,
      short: 'Search',
      value: 'search',
    },
    {
      name: `${chalk.hex('#a78bfa')('🔗 Paste link(s) / playlist')} ${chalk.dim('• direct URL batch import')}`,
      short: 'Paste link(s)',
      value: 'import_url',
    },
    {
      name: `${chalk.green('⬇️  Download queue')} ${countBadge} ${chalk.dim('• batch download as MP3 / MP4 / AVI (Xvid)')}`,
      short: 'Download queue',
      value: 'download',
      disabled: queue.length === 0 ? chalk.dim('(queue is empty)') : false,
    },
    {
      name: `${chalk.hex('#f59e0b')('🎞️  Convert MP4 folder → Xvid AVI')} ${chalk.dim('• batch convert existing MP4s')}`,
      short: 'Convert MP4 → Xvid',
      value: 'convert_xvid',
    },
  ];

  if (queue.length > 0) {
    choices.push({
      name: `${chalk.hex('#38bdf8')('📋 Manage / remove queued tracks')} ${chalk.dim('• uncheck individual tracks')}`,
      short: 'Manage queue',
      value: 'manage_queue',
    });
    choices.push({
      name: `${chalk.hex('#f43f5e')('🗑️  Clear queue')} ${chalk.dim('• remove all queued tracks')}`,
      short: 'Clear queue',
      value: 'clear',
    });
  }

  choices.push({
    name: `${chalk.hex('#94a3b8')('❌ Exit')} ${chalk.dim('• exit application')}`,
    short: 'Exit',
    value: 'exit',
  });

  return await customSelect({
    message: chalk.hex('#38bdf8').bold('⚡ Action Menu') + chalk.dim(' (type to jump, Esc to search):'),
    choices,
  });
}

export function displayQueueSummary(queue) {
  if (!queue || queue.length === 0) return;
  const { titleWidth, channelWidth, durWidth, total } = getColumnWidths();

  console.log(
    chalk.bold.hex('#38bdf8')('\n📋 Current Download Queue ') +
      chalk.hex('#facc15')(`(${queue.length} track${queue.length === 1 ? '' : 's'}):`)
  );
  console.log(
    '  ' +
      chalk.bold.hex('#64748b')(
        `${'#'.padEnd(4)}${'TITLE'.padEnd(titleWidth)}  ${'CHANNEL'.padEnd(channelWidth)}  ${'DURATION'.padStart(durWidth)}`
      )
  );
  console.log('  ' + chalk.hex('#334155')('─'.repeat(Math.max(10, total - 4))));

  queue.forEach((track, idx) => {
    const num = `${idx + 1}.`.padEnd(4);
    const rawTitle = (track.title || 'Unknown Title').replace(/\s+/g, ' ').trim();
    const rawChannel = (track.channel || 'Unknown Artist').replace(/\s+/g, ' ').trim();
    const durationStr = track.getFormattedDuration();

    const title = padEndDisplay(rawTitle, titleWidth);
    const channel = padEndDisplay(rawChannel, channelWidth);

    console.log(
      `  ${chalk.dim(num)}${chalk.white(title)}  ${chalk.hex('#a78bfa')(channel)}  ${chalk.hex('#facc15')(durationStr.padStart(durWidth))}`
    );
  });
  console.log();
}

export async function promptContinue() {
  return await customConfirm({
    message: chalk.hex('#38bdf8')('Start another search session?'),
    default: true,
  });
}

export function createSpinner(text) {
  return ora({
    text: chalk.hex('#38bdf8')(text),
    spinner: 'dots',
  });
}

export function displayBanner(customDir) {
  const savePath = getDownloadDir(customDir);
  const cols = process.stdout.columns || 80;
  const width = Math.max(44, Math.min(cols, 80));
  const innerWidth = width - 4;
  const border = '─'.repeat(innerWidth + 2);

  const renderLine = (content) => {
    const visible = getDisplayWidth(content);
    const pad = Math.max(0, innerWidth - visible);
    return chalk.cyan('│ ') + content + ' '.repeat(pad) + chalk.cyan(' │');
  };

  const titleLine =
    chalk.bold.hex('#38bdf8')('🎵 MSCFETCH') +
    chalk.dim('  ::  Modern Terminal Music Downloader');

  const pathLabel = '📁 Download folder: ';
  const maxPathWidth = Math.max(10, innerWidth - getDisplayWidth(pathLabel));
  const displayPath = truncateDisplayStart(savePath, maxPathWidth);
  const pathLine = chalk.hex('#94a3b8')(pathLabel) + chalk.hex('#a78bfa')(displayPath);

  console.log(chalk.cyan(`\n╭${border}╮`));
  console.log(renderLine(titleLine));
  console.log(renderLine(pathLine));
  console.log(chalk.cyan(`╰${border}╯\n`));
}
