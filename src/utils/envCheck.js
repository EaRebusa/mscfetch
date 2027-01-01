import { execSync, execFile } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { confirm } from '@inquirer/prompts';
import chalk from 'chalk';

const UPDATE_INTERVAL_MS = 24 * 60 * 60 * 1000; // 24 hours
const UPDATE_STAMP_PATH = path.join(os.tmpdir(), 'mscfetch-ytdlp-update.json');

export function resolveAuthOptions({ cookies, cookiesFromBrowser } = {}, env = process.env) {
  if (cookies !== undefined && cookiesFromBrowser !== undefined) {
    throw new Error('Cannot combine --cookies and --cookies-from-browser.');
  }

  if (cookies !== undefined) {
    const cliCookies = String(cookies).trim();
    if (!cliCookies) {
      throw new Error('Empty path provided for --cookies.');
    }
    const resolvedPath = path.resolve(cliCookies);
    if (!fs.existsSync(resolvedPath)) {
      throw new Error(`Cookies file not found: ${resolvedPath}`);
    }
    return { cookies: resolvedPath, cookiesFromBrowser: undefined };
  }

  if (cookiesFromBrowser !== undefined) {
    const cliBrowser = String(cookiesFromBrowser).trim();
    if (!cliBrowser) {
      throw new Error('Empty browser name provided for --cookies-from-browser.');
    }
    return { cookies: undefined, cookiesFromBrowser: cliBrowser };
  }

  const envCookies = (env.MSCFETCH_COOKIES || '').trim();
  if (envCookies) {
    const resolvedPath = path.resolve(envCookies);
    if (!fs.existsSync(resolvedPath)) {
      throw new Error(`Cookies file not found: ${resolvedPath}`);
    }
    return { cookies: resolvedPath, cookiesFromBrowser: undefined };
  }

  const envBrowser = (env.MSCFETCH_COOKIES_FROM_BROWSER || '').trim();
  if (envBrowser) {
    return { cookies: undefined, cookiesFromBrowser: envBrowser };
  }

  return { cookies: undefined, cookiesFromBrowser: undefined };
}

export function resolveYtDlpBinary() {
  try {
    const require = createRequire(import.meta.url);
    const { YOUTUBE_DL_PATH } = require('yt-dlp-exec/src/constants.js');
    if (YOUTUBE_DL_PATH && fs.existsSync(YOUTUBE_DL_PATH)) {
      return YOUTUBE_DL_PATH;
    }
  } catch {
    // fallback below
  }
  return null;
}

export function shouldCheckYtDlpUpdate(now = Date.now(), stampPath = UPDATE_STAMP_PATH) {
  try {
    if (!fs.existsSync(stampPath)) return true;
    const data = JSON.parse(fs.readFileSync(stampPath, 'utf8'));
    const lastCheck = Number(data?.lastCheck || 0);
    return now - lastCheck >= UPDATE_INTERVAL_MS;
  } catch {
    return true;
  }
}

function writeUpdateStamp(stampPath = UPDATE_STAMP_PATH) {
  try {
    fs.writeFileSync(stampPath, JSON.stringify({ lastCheck: Date.now() }), 'utf8');
  } catch {
    // ignore temp write errors
  }
}

/**
 * Checks for yt-dlp updates at most once every 24 hours (unless force=true).
 * Never throws or blocks startup if offline or lacking write permissions.
 */
export async function autoUpdateYtDlp({ force = false, stampPath = UPDATE_STAMP_PATH } = {}) {
  if (!force && !shouldCheckYtDlpUpdate(Date.now(), stampPath)) {
    return { checked: false, updated: false };
  }

  const binPath = resolveYtDlpBinary();
  if (!binPath) {
    return { checked: false, updated: false };
  }

  return await new Promise((resolve) => {
    execFile(binPath, ['-U'], { timeout: 15000, windowsHide: true }, (err, stdout = '') => {
      if (err) {
        resolve({ checked: true, updated: false, error: err.message });
        return;
      }
      writeUpdateStamp(stampPath);
      const updated = /Updating to|Updated yt-dlp/i.test(stdout);
      resolve({ checked: true, updated, output: stdout.trim() });
    });
  });
}

export function isFFmpegInstalled() {
  try {
    execSync('ffmpeg -version', { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
}

function hasCommand(cmd) {
  try {
    execSync(`command -v ${cmd}`, { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
}

export function getInstallCommand() {
  const platform = process.platform;
  if (platform === 'win32') {
    return 'winget install Gyan.FFmpeg --accept-package-agreements --accept-source-agreements';
  }
  if (platform === 'darwin') {
    return 'brew install ffmpeg';
  }
  if (hasCommand('apt-get')) {
    return 'sudo apt-get update && sudo apt-get install -y ffmpeg';
  }
  if (hasCommand('dnf')) {
    return 'sudo dnf install -y ffmpeg';
  }
  if (hasCommand('pacman')) {
    return 'sudo pacman -S --noconfirm ffmpeg';
  }
  if (hasCommand('apk')) {
    return 'sudo apk add ffmpeg';
  }
  if (hasCommand('zypper')) {
    return 'sudo zypper install -y ffmpeg';
  }
  return 'sudo apt-get update && sudo apt-get install -y ffmpeg';
}

export async function checkFFmpeg(options = {}) {
  const { nonInteractive = false } = options;

  if (isFFmpegInstalled()) {
    return true;
  }

  if (nonInteractive || !process.stdin.isTTY) {
    throw new Error(
      `FFmpeg is required but was not found in system PATH. Install it with: ${getInstallCommand()}`
    );
  }

  console.log(
    chalk.yellow('\n⚠️  FFmpeg is required for audio/video conversion, but was not found in your system PATH.')
  );
  const installCmd = getInstallCommand();
  console.log(chalk.gray(`Detected install command for your system: ${installCmd}\n`));

  let shouldInstall = false;
  try {
    shouldInstall = await confirm({
      message: chalk.cyan('Would you like mscfetch to run this install command for you?'),
      default: false,
    });
  } catch (err) {
    if (err?.name === 'ExitPromptError') {
      console.log(chalk.gray('\nInstallation aborted.'));
      process.exit(1);
    }
  }

  if (!shouldInstall) {
    console.log(chalk.gray('\nInstallation declined. You can install FFmpeg manually at any time by running:'));
    console.log(chalk.bold.white(`  ${installCmd}`));
    console.log(chalk.gray('Or download directly from https://ffmpeg.org/download.html\n'));
    process.exit(1);
  }

  console.log(chalk.cyan('\nInstalling FFmpeg...\n'));
  try {
    execSync(installCmd, { stdio: 'inherit' });
  } catch (error) {
    console.error(chalk.red(`\nAutomatic installation failed: ${error.message}`));
    console.log(chalk.yellow('\nPlease run the command manually in your terminal/admin prompt:'));
    console.log(chalk.bold.white(`  ${installCmd}\n`));
    process.exit(1);
  }

  if (!isFFmpegInstalled()) {
    console.log(chalk.green('\n✔ FFmpeg installation finished!'));
    console.log(
      chalk.yellow(
        '⚠️  Your current terminal session has not loaded the updated PATH yet. Please close and reopen your terminal, then run mscfetch again.\n'
      )
    );
    process.exit(1);
  }

  console.log(chalk.green('\n✔ FFmpeg installation completed!\n'));
  return true;
}
