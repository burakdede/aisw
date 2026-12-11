import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import test from 'node:test';

test('Windows profile adapter refuses ordinary machines before inspecting any home', () => {
  const module = new URL('./windows_probe_profile.mjs', import.meta.url).href;
  const output = execFileSync(process.execPath, ['--input-type=module', '-e',
    `import { acquireWindowsProfile } from ${JSON.stringify(module)};
     try { await acquireWindowsProfile('must-not-be-accessed'); process.exitCode = 1; }
     catch (error) { console.log(error.message); }`], {
    cwd: tmpdir(), env: { SystemRoot: process.env.SystemRoot || '', GITHUB_ACTIONS: 'false' }, encoding: 'utf8',
  });
  assert.match(output, /require a disposable GitHub-hosted runner/);
});
