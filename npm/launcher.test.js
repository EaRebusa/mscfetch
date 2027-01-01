import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { resolveBinaryPath } from '../bin/index.js';

describe('mscfetch npx launcher', () => {
  it('resolves local Rust release binary during development', () => {
    const resolved = resolveBinaryPath();
    assert.ok(resolved, 'Expected local release/debug mscfetch binary to be resolved');
  });

  it('forwards -v and --json error contract cleanly through bin/index.js', () => {
    const binPath = path.resolve('bin/index.js');
    const ver = execFileSync(process.execPath, [binPath, '-v'], { encoding: 'utf8' }).trim();
    assert.match(ver, /^mscfetch 2\./);

    try {
      execFileSync(process.execPath, [binPath, '--unknown-flag', '--json'], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      assert.fail('Expected non-zero exit code');
    } catch (err) {
      assert.equal(err.status, 1);
      const parsed = JSON.parse(err.stdout.trim());
      assert.equal(parsed.schemaVersion, 2);
      assert.equal(parsed.success, false);
      assert.equal(parsed.errorCode, 'INVALID_ARGS');
    }
  });
});
