import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { nativeEnvironment, storageCandidate } from './codex_storage_probe.mjs';

const session = { DBUS_SESSION_BUS_ADDRESS: 'unix:path=/tmp/aisw-disposable-test' };

function fixture(store, { leak = false, wrongProfile = false } = {}) {
  const credentials = new Map();
  return async (binary, args, { env, input }) => {
    assert.equal(env.AISW_KEYRING_TEST_DIR, undefined);
    assert.equal(env.OPENAI_API_KEY, undefined);
    assert.equal(env.GH_TOKEN, undefined);
    const root = env.CODEX_HOME;
    if (args[0] === 'logout') {
      credentials.delete(root);
      await rm(join(root, 'auth.json'), { force: true });
      return { code: 0, stdout: '', stderr: '' };
    }
    if (args.includes('--with-api-key')) {
      credentials.set(root, input.trim());
      if (store === 'file') {
        await writeFile(join(root, 'auth.json'), JSON.stringify({ OPENAI_API_KEY: input.trim() }), { mode: 0o600 });
      } else if (leak) await writeFile(join(root, 'unexpected-secret'), input.trim());
      return { code: 0, stdout: '', stderr: '' };
    }
    const key = credentials.get(root);
    return key ? { code: 0, stdout: `API key configured - sk-${wrongProfile ? 'zzzzz' : key.includes('aaaaa') ? 'aaaaa' : 'bbbbb'}***`, stderr: '' }
      : { code: 1, stdout: '', stderr: 'Not logged in' };
  };
}

test('native probe removes managed test-store transport and ambient credentials', () => {
  const env = nativeEnvironment(join(tmpdir(), 'aisw-fixture'), tmpdir(), session);
  assert.equal(env.AISW_KEYRING_TEST_DIR, undefined);
  assert.equal(env.GITHUB_TOKEN, undefined);
  assert.equal(env.HTTP_PROXY, undefined);
  if (process.platform === 'linux') {
    assert.throws(() => nativeEnvironment('/tmp/probe', '/tmp/bin', {}), /disposable/);
    assert.throws(() => nativeEnvironment('/tmp/probe', '/tmp/bin', { DBUS_SESSION_BUS_ADDRESS: 'tcp:host=remote' }), /disposable/);
  }
});

for (const store of ['file', 'keyring']) {
  test(`storage experiment covers selection, overwrite and logout for ${store}`, async () => {
    const root = await mkdtemp(join(tmpdir(), 'aisw-storage-test-'));
    try {
      const report = await storageCandidate({ root, store, binary: 'fixture', execute: fixture(store), session });
      assert.equal(report.status, 'passed');
      assert.equal(report.aiswAdapter, 'not-tested');
      assert.equal(report.providerSession, 'not-tested');
      assert(report.checks.some(check => check.name === 'other-profile-preserved'));
      assert(report.checks.some(check => check.name === 'logout-cleared-a'));
      assert(!JSON.stringify(report).includes('synthetic'));
    } finally { await rm(root, { recursive: true, force: true }); }
  });
}

test('native storage experiment rejects silent wrong-profile selection and plaintext leakage', async () => {
  for (const options of [{ leak: true }, { wrongProfile: true }]) {
    const root = await mkdtemp(join(tmpdir(), 'aisw-storage-test-'));
    try {
      const report = await storageCandidate({ root, store: 'keyring', binary: 'fixture', execute: fixture('keyring', options), session });
      assert.equal(report.status, 'failed');
      const name = options.leak ? 'no-plaintext-in-runtime-roots' : 'isolated-read-a';
      assert(report.checks.some(check => check.name === name && check.status === 'failed'));
      assert(!JSON.stringify(report).includes('sk-aaaaaaa'));
    } finally { await rm(root, { recursive: true, force: true }); }
  }
});
