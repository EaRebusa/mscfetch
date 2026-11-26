import os from 'os';
import path from 'path';
import fs from 'fs';

export function getDownloadDir(customDir) {
  const downloadDir = customDir
    ? path.resolve(customDir)
    : path.join(os.homedir(), 'Downloads', 'MusicDownloads');
  if (!fs.existsSync(downloadDir)) {
    fs.mkdirSync(downloadDir, { recursive: true });
  }
  return downloadDir;
}
