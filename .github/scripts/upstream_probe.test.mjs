import assert from 'node:assert/strict';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { isolatedEnvironment, runProcess, probeCodex, codexReportsKey, windowsSystemEnvironment } from './upstream_probe.mjs';

test('probe environment excludes ambient credentials, proxies and runtime injection', () => {
  const env = isolatedEnvironment('/tmp/synthetic-probe', '/tmp/synthetic-probe/bin');
  for (const key of ['GITHUB_TOKEN', 'GH_TOKEN', 'OPENAI_API_KEY', 'ANTHROPIC_API_KEY',
    'GEMINI_API_KEY', 'GOOGLE_APPLICATION_CREDENTIALS', 'NODE_OPTIONS', 'HTTP_PROXY', 'HTTPS_PROXY']) {
    assert.equal(env[key], undefined);
  }
  assert.equal(env.CODEX_HOME, join(env.HOME, '.codex'));
  assert.equal(env.AISW_TEST_USER_HOME, env.HOME);
  assert.notEqual(env.HOME, process.env.HOME);
});

test('process execution requires explicit isolation inputs', () => {
  assert.throws(() => runProcess('unused', [], {}), /isolated environment/);
});

test('command capture propagates failure and bounds output and lifetime', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aisw-probe-command-'));
  const options = { env: isolatedEnvironment(root, root), cwd: root };
  try {
    const result = await runProcess(process.execPath, ['-e', 'process.stdout.write("fixture");process.exit(7)'], options);
    assert.equal(result.code, 7);
    assert.equal(result.stdout, 'fixture');
    await assert.rejects(runProcess(process.execPath, ['-e', 'setInterval(()=>{},1000)'], { ...options, timeoutMs: 200 }), /timed out/);
    await assert.rejects(runProcess(process.execPath, ['-e', 'process.stdout.write("x".repeat(100000))'], { ...options, maxBytes: 16 }), /output exceeded/);
    await assert.rejects(runProcess(join(root, 'missing-executable'), [], options), /ENOENT/);
  } finally { await rm(root, { recursive: true, force: true }); }
});

test('real agent probes cannot start without an offline sandbox executor', async () => {
  await assert.rejects(probeCodex({ root: '/unused' }), /offline sandbox/);
});


test('real Codex status formats must identify the selected synthetic key', () => {
  for (const text of ['API key configured - sk-aaaaa***aaaaa', 'Logged in using an API key - sk-aaaaa***aaaaa']) {
    assert.equal(codexReportsKey({ code: 0, stdout: '', stderr: text }, 'aaaaa'), true);
    assert.equal(codexReportsKey({ code: 0, stdout: '', stderr: text }, 'bbbbb'), false);
  }
  assert.equal(codexReportsKey({ code: 0, stdout: 'Logged in using ChatGPT', stderr: '' }, 'aaaaa'), false);
  assert.equal(codexReportsKey({ code: 1, stdout: 'API key configured - aaaaa', stderr: '' }, 'aaaaa'), false);
});


test('Windows probes retain safe command discovery without ambient credentials', () => {
  const env = windowsSystemEnvironment('C:\\Windows');
  assert.equal(env.PATHEXT, '.COM;.EXE;.BAT;.CMD');
  assert.equal(env.ComSpec, 'C:\\Windows\\System32\\cmd.exe');
  assert.equal(env.SystemRoot, 'C:\\Windows');
  assert.deepEqual(Object.keys(env).sort(), ['ComSpec', 'PATHEXT', 'SystemRoot', 'WINDIR']);
  assert.throws(() => windowsSystemEnvironment(undefined), /system root/);
});
