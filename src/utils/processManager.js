import { spawn } from 'node:child_process';

const activeChildren = new Set();
const signalKilledChildren = new WeakSet();
let signalHandlersInstalled = false;

export function killProcessTree(child) {
  if (!child || child.exitCode !== null) return;
  try {
    if (process.platform === 'win32' && child.pid) {
      const killer = spawn('taskkill', ['/PID', String(child.pid), '/T', '/F'], {
        stdio: 'ignore',
        windowsHide: true,
      });
      killer.on('error', () => {
        try {
          child.kill();
        } catch {
          // ignore
        }
      });
      try {
        child.kill();
      } catch {
        // ignore
      }
      return;
    }

    child.kill('SIGTERM');
    const forceTimer = setTimeout(() => {
      if (child.exitCode === null) {
        try {
          child.kill('SIGKILL');
        } catch {
          // ignore
        }
      }
    }, 1500);
    if (typeof forceTimer.unref === 'function') {
      forceTimer.unref();
    }
  } catch {
    // ignore kill errors on already-exited processes
  }
}

export function killAllActiveChildren() {
  for (const child of Array.from(activeChildren)) {
    killProcessTree(child);
  }
}

export function getActiveChildCount() {
  return activeChildren.size;
}

/**
 * Installs SIGINT/SIGTERM cleanup handlers that terminate active child processes
 * without interfering with @inquirer's ExitPromptError when idle at a prompt.
 */
export function installSignalCleanup() {
  if (signalHandlersInstalled) return;
  signalHandlersInstalled = true;

  const onSignal = (sig) => {
    if (activeChildren.size > 0) {
      for (const child of Array.from(activeChildren)) {
        signalKilledChildren.add(child);
      }
      killAllActiveChildren();
    } else if (sig === 'SIGTERM') {
      process.exit(143);
    }
  };

  process.on('SIGINT', () => onSignal('SIGINT'));
  process.on('SIGTERM', () => onSignal('SIGTERM'));
  process.on('exit', () => {
    killAllActiveChildren();
  });
}

function createLineSplitter(onLine) {
  let buffer = '';
  return {
    push(chunk) {
      buffer += chunk;
      const parts = buffer.split(/\r?\n|\r/);
      buffer = parts.pop() ?? '';
      for (const line of parts) {
        if (line.length > 0) onLine(line);
      }
    },
    flush() {
      if (buffer.length > 0) {
        onLine(buffer);
        buffer = '';
      }
    },
  };
}

/**
 * Parses a yt-dlp `[download]` progress line into structured metrics.
 * Returns null if the line is not a download progress line.
 */
export function parseYtDlpProgressLine(line) {
  if (!line || typeof line !== 'string') return null;
  const trimmed = line.trim();
  if (!trimmed.startsWith('[download]')) return null;

  const pctMatch = /\[download\]\s+(\d+(?:\.\d+)?)%/.exec(trimmed);
  if (!pctMatch) return null;

  const percent = Number.parseFloat(pctMatch[1]);
  if (Number.isNaN(percent)) return null;

  const speedMatch = /\bat\s+([^\s]+)\b/i.exec(trimmed);
  const etaMatch = /\bETA\s+([0-9:]+|Unknown)\b/i.exec(trimmed);

  return {
    percent: Math.max(0, Math.min(100, percent)),
    speed: speedMatch ? speedMatch[1] : null,
    eta: etaMatch ? etaMatch[1] : null,
  };
}

/**
 * Spawns a tracked subprocess with optional timeout, line callbacks, and
 * clean child-tree termination on timeout or signal.
 */
export function runTrackedCommand(command, args = [], options = {}) {
  const { timeoutMs = 0, onStdoutLine, onStderrLine, signal } = options;

  installSignalCleanup();

  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      const err = new Error('Operation canceled');
      err.code = 'ABORT_ERR';
      reject(err);
      return;
    }

    const child = spawn(command, args, {
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    });
    activeChildren.add(child);

    let stdout = '';
    let stderr = '';
    let settled = false;
    let timedOut = false;
    let aborted = false;

    const stdoutSplitter = typeof onStdoutLine === 'function' ? createLineSplitter(onStdoutLine) : null;
    const stderrSplitter = typeof onStderrLine === 'function' ? createLineSplitter(onStderrLine) : null;

    let timer = null;
    if (Number.isFinite(timeoutMs) && timeoutMs > 0) {
      timer = setTimeout(() => {
        timedOut = true;
        killProcessTree(child);
      }, timeoutMs);
      if (typeof timer.unref === 'function') {
        timer.unref();
      }
    }

    const onAbort = () => {
      aborted = true;
      killProcessTree(child);
    };
    if (signal) {
      signal.addEventListener('abort', onAbort, { once: true });
    }

    const cleanupListeners = () => {
      activeChildren.delete(child);
      if (timer) clearTimeout(timer);
      if (signal) signal.removeEventListener('abort', onAbort);
    };

    child.stdout?.on('data', (chunk) => {
      const str = chunk.toString();
      stdout += str;
      stdoutSplitter?.push(str);
    });

    child.stderr?.on('data', (chunk) => {
      const str = chunk.toString();
      stderr += str;
      stderrSplitter?.push(str);
    });

    child.on('error', (err) => {
      if (settled) return;
      settled = true;
      cleanupListeners();
      err.stdout = stdout;
      err.stderr = stderr;
      reject(err);
    });

    child.on('close', (code, termSignal) => {
      if (settled) return;
      settled = true;
      stdoutSplitter?.flush();
      stderrSplitter?.flush();
      cleanupListeners();

      if (timedOut) {
        const err = new Error(`Command timed out after ${Math.round(timeoutMs / 1000)}s`);
        err.code = 'ETIMEDOUT';
        err.timedOut = true;
        err.stdout = stdout;
        err.stderr = stderr;
        reject(err);
        return;
      }

      if (aborted || signalKilledChildren.has(child)) {
        const err = new Error('Operation canceled');
        err.code = 'ABORT_ERR';
        err.aborted = true;
        err.stdout = stdout;
        err.stderr = stderr;
        reject(err);
        return;
      }

      if (code === 0) {
        resolve({ stdout, stderr, exitCode: 0 });
        return;
      }

      const err = new Error(
        stderr.trim() || stdout.trim() || `Process exited with code ${code ?? termSignal ?? 'unknown'}`
      );
      err.exitCode = code;
      err.signal = termSignal;
      err.stdout = stdout;
      err.stderr = stderr;
      reject(err);
    });
  });
}
