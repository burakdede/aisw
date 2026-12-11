import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises';
import { execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { extractExecutable, failureDiagnostic, nativeEnvironment, nativeInteropCandidate, offlineExecutor, storageCandidate } from './codex_storage_probe.mjs';

const session = { DBUS_SESSION_BUS_ADDRESS: 'unix:path=/tmp/aisw-disposable-test' };

test('interop orchestration invokes one exact test with isolated environment and sanitized failures', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aisw-interop-test-'));
  try {
    await mkdir(join(root, 'bin'));
    const binary = join(root, 'bin', 'codex');
    await writeFile(binary, 'executable fixture');
    for (const outcome of ['success', 'failure', 'no-tests', 'timeout']) {
      const report = await nativeInteropCandidate({ root: join(root, outcome), binary,
        testBinary: join(root, 'bin', 'unit-test'), session,
        execute: async (command, args, { env, timeoutMs }) => {
          assert.equal(command, join(root, 'bin', 'unit-test'));
          assert.deepEqual(args, ['auth::codex::native_store_canary::native_store_interoperability_probe', '--exact', '--ignored', '--nocapture']);
          assert.equal(env.AISW_KEYRING_TEST_DIR, undefined);
          assert.equal(env.GITHUB_TOKEN, undefined);
          assert.equal(env.OPENAI_API_KEY, undefined);
          assert.equal(env.AISW_CODEX_INTEROP_BINARY, binary);
          assert.equal(timeoutMs, 60_000);
          assert.equal(await readFile(join(env.AISW_CODEX_INTEROP_ROOT, 'interop-marker'), 'utf8'), 'aisw-codex-native-interop-v1\n');
          if (outcome === 'timeout') {
            await writeFile(join(env.AISW_CODEX_INTEROP_ROOT, 'interop-stage'), 'snapshot-a');
            await writeFile(join(env.AISW_CODEX_INTEROP_ROOT, 'interop-native-control'), JSON.stringify({ status: 'interaction-required', osStatus: -25308, raw: 'do-not-publish-native-value' }));
            throw new Error('Probe timed out');
          }
          return { code: outcome === 'failure' ? 101 : 0,
            stdout: outcome === 'failure' ? 'AISW native read failed: sk-aaaaaaa-synthetic-aaaaaaaa unexpected-raw-output'
              : outcome === 'success' ? 'test auth::codex::native_store_canary::native_store_interoperability_probe ... ok\ntest result: ok. 1 passed;'
                : 'test result: ok. 0 passed;', stderr: '' };
        } });
      assert.equal(report.status, outcome === 'success' ? 'passed' : 'failed');
      assert.equal(report.initialOwnership, 'upstream-created-entry');
      assert.equal(report.nativeReader, 'existing-system-keyring');
      if (outcome === 'failure') assert.equal(report.reason, 'AISW native read failed');
      if (outcome === 'no-tests') assert.equal(report.reason, 'native-interop-test-not-executed');
      if (outcome === 'timeout') {
        assert.equal(report.reason, 'process-timeout');
        assert.equal(report.lastStage, 'snapshot-a');
        assert.deepEqual(report.nativeReadControl, { status: 'interaction-required', osStatus: -25308 });
      }
      assert(!JSON.stringify(report).includes('synthetic'));
      assert(!JSON.stringify(report).includes('unexpected-raw-output'));
      assert(!JSON.stringify(report).includes('do-not-publish-native-value'));
    }
  } finally { await rm(root, { recursive: true, force: true }); }
});

test('owned-entry experiment is explicit and distinct from upstream-created credentials', async () => {
  const owned = { ...session, AISW_CODEX_PREAUTHORIZE_OWNED_ENTRY: '1' };
  if (process.platform !== 'darwin') {
    await assert.rejects(nativeInteropCandidate({ session: owned }), /macOS-only/);
    return;
  }
  const root = await mkdtemp(join(tmpdir(), 'aisw-owned-interop-test-'));
  try {
    await mkdir(join(root, 'bin'));
    const binary = join(root, 'bin/codex');
    await writeFile(binary, 'executable fixture');
    const report = await nativeInteropCandidate({ root: join(root, 'owned'), binary, testBinary: 'fixture-test', session: owned,
      execute: async (_command, _args, { env }) => {
        assert.equal(env.AISW_CODEX_PREAUTHORIZE_OWNED_ENTRY, '1');
        return { code: 0, stdout: 'test auth::codex::native_store_canary::native_store_interoperability_probe ... ok\ntest result: ok. 1 passed;', stderr: '' };
      } });
    assert.equal(report.initialOwnership, 'aisw-initialized-owned-entry');
    assert.equal(report.nativeReader, 'prototype-direct-native-api');
    assert.equal(report.applicationTrust, 'aisw-and-codex-only');
    assert.equal(report.status, 'passed');
  } finally { await rm(root, { force: true, recursive: true }); }
});

test('paired provider coverage requires an executed transition and unchanged executable', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aisw-paired-interop-test-'));
  try {
    await mkdir(join(root, 'bin'));
    const binary = join(root, 'bin/codex');
    const upgradeBinary = join(root, 'bin/codex-paired');
    await writeFile(binary, 'primary executable fixture');
    for (const outcome of ['verified', 'missing', 'changed']) {
      await writeFile(upgradeBinary, 'paired executable fixture');
      const report = await nativeInteropCandidate({ root: join(root, outcome), binary, upgradeBinary,
        testBinary: 'fixture-test', session, execute: async (_command, _args, { env }) => {
          assert.equal(env.AISW_CODEX_INTEROP_UPGRADE_BINARY, upgradeBinary);
          if (outcome !== 'missing') await writeFile(join(env.AISW_CODEX_INTEROP_ROOT, 'interop-upgrade-verified'), 'passed');
          if (outcome === 'changed') await writeFile(upgradeBinary, 'changed fixture');
          return { code: 0, stdout: 'test auth::codex::native_store_canary::native_store_interoperability_probe ... ok\ntest result: ok. 1 passed;', stderr: '' };
        } });
      assert.equal(report.status, outcome === 'verified' ? 'passed' : 'failed');
      if (outcome === 'missing') assert.equal(report.reason, 'native-upgrade-not-executed');
      if (outcome === 'changed') {
        assert.equal(report.reason, 'paired-executable-changed');
        assert.equal(report.checks.find(check => check.name === 'paired-executable-unchanged').status, 'failed');
      }
    }
  } finally { await rm(root, { force: true, recursive: true }); }
});

test('extraction selects one member and cleans partial oversized or missing output', { skip: process.platform === 'win32' }, async () => {
  const root = await mkdtemp(join(tmpdir(), 'aisw-extraction-test-'));
  try {
    const bytes = Buffer.alloc(1024 * 1024, 0x7f);
    await writeFile(join(root, 'executable'), bytes);
    await writeFile(join(root, 'unrelated'), 'do not extract');
    const archive = join(root, 'archive.tar.gz');
    execFileSync('/usr/bin/tar', ['-czf', archive, '-C', root, 'executable', 'unrelated']);
    const output = join(root, 'output');
    await extractExecutable(archive, output, 'executable');
    assert.deepEqual(await readFile(output), bytes);
    await rm(output);
    await assert.rejects(extractExecutable(archive, output, 'executable', { maxBytes: 16 }), /allowed size/);
    await assert.rejects(extractExecutable(archive, output, 'missing-member'), /extraction failed/);
    assert(!(await readdir(root)).some(name => name === 'output' || name.endsWith('.part')));
  } finally { await rm(root, { recursive: true, force: true }); }
});

function fixture(store, { leak = false, wrongProfile = false, runtimeLink = false, linkTarget, linkName = 'apply_patch' } = {}) {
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
      if (runtimeLink) await symlink('config.toml', join(root, 'runtime-link')).catch(error => { if (error.code !== 'EEXIST') throw error; });
      if (linkTarget) await symlink(linkTarget, join(root, linkName)).catch(error => { if (error.code !== 'EEXIST') throw error; });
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

test('native executor cannot be selected accidentally on a developer machine', () => {
  const previous = process.env.AISW_DISPOSABLE_STORE_PROBE;
  delete process.env.AISW_DISPOSABLE_STORE_PROBE;
  try { assert.throws(() => offlineExecutor(tmpdir()), /disposable hosted runner/); }
  finally {
    if (previous === undefined) delete process.env.AISW_DISPOSABLE_STORE_PROBE;
    else process.env.AISW_DISPOSABLE_STORE_PROBE = previous;
  }
});

test('failure diagnostics redact fixture keys and paths before truncating', () => {
  const key = 'sk-aaaaaaa-synthetic-aaaaaaaa';
  const output = failureDiagnostic({ code: 1, stdout: 'unrelated credential log',
    stderr: `Error saving credentials: (-25293) ${key} fixture-token /tmp/probe/auth.json /Users/runner/Library/Keychains/login.keychain-db ${'x'.repeat(500)}`,
  }, '/tmp/probe', [key, 'fixture-token']);
  assert.equal(output.osStatus, -25293);
  assert.equal(output.exitCode, 1);
  for (const secret of [key, 'fixture-token', '/tmp/probe', '/Users/runner', 'unrelated credential log']) {
    assert(!output.message.includes(secret));
  }
  assert(output.message.length <= 320);
  assert.equal(failureDiagnostic({ code: 1, stdout: 'raw unexpected output', stderr: '' }, '/tmp/probe', []).message, undefined);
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

test('native home setup completes before Codex can access the store', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aisw-native-home-test-'));
  try {
    const homes = [];
    const report = await storageCandidate({ root: join(root, 'prepared'), store: 'keyring', binary: 'fixture', session,
      execute: fixture('keyring'), prepareNativeHome: async options => {
        assert.equal(await readFile(join(options.env.CODEX_HOME, 'config.toml'), 'utf8'), 'cli_auth_credentials_store = "keyring"\n');
        homes.push(options.env.HOME);
      } });
    assert.equal(report.status, 'passed');
    assert.equal(new Set(homes).size, 2);
    let invocations = 0;
    await assert.rejects(storageCandidate({ root: join(root, 'unavailable'), store: 'keyring', binary: 'fixture', session,
      execute: async () => { invocations++; throw new Error('must not launch'); },
      prepareNativeHome: async () => { throw Object.assign(new Error('no default Keychain'), { reason: 'native-home-setup' }); },
    }), error => error.reason === 'native-home-setup');
    assert.equal(invocations, 0);
  } finally { await rm(root, { recursive: true, force: true }); }
});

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

test('native scan failures preserve prior checks and still clean native logins', { skip: process.platform === 'win32' }, async () => {
  const root = await mkdtemp(join(tmpdir(), 'aisw-storage-test-'));
  try {
    const report = await storageCandidate({ root, store: 'keyring', binary: 'fixture', execute: fixture('keyring', { runtimeLink: true }), session });
    assert.equal(report.status, 'failed');
    assert.equal(report.reason, 'runtime-symlink');
    assert.equal(report.path, join('a', 'home', '.codex', 'runtime-link'));
    assert(report.checks.some(check => check.name === 'login-a' && check.status === 'passed'));
    assert(report.checks.some(check => check.name === 'logout-cleared-a' && check.status === 'passed'));
    assert(!JSON.stringify(report).includes(root));
  } finally { await rm(root, { recursive: true, force: true }); }
});

test('native audit permits Codex aliases only to its unchanged executable', { skip: process.platform === 'win32' }, async () => {
  const root = await mkdtemp(join(tmpdir(), 'aisw-alias-test-'));
  try {
    const binary = join(root, 'verified-codex');
    const other = join(root, 'other-file');
    await writeFile(binary, 'verified executable fixture');
    await writeFile(other, 'outside runtime root');
    for (const [name, linkTarget] of [['apply_patch', binary], ['applypatch', binary], ['codex-linux-sandbox', binary], ['codex-execve-wrapper', binary], ['invalid', other]]) {
      const linkName = name === 'invalid' ? 'apply_patch' : name;
      const report = await storageCandidate({ root: join(root, name), store: 'keyring', binary, execute: fixture('keyring', { linkTarget, linkName }), session });
      assert.equal(report.status, name === 'invalid' ? 'failed' : 'passed');
      assert(report.checks.some(check => check.name === 'verified-executable-unchanged' && check.status === 'passed'));
      if (name === 'invalid') assert.equal(report.reason, 'runtime-symlink');
    }
    const invoke = fixture('keyring', { linkTarget: binary });
    const changed = await storageCandidate({ root: join(root, 'changed'), store: 'keyring', binary, session,
      execute: async (...args) => {
        if (args[1][0] === 'logout') await writeFile(binary, 'changed executable fixture');
        return invoke(...args);
      } });
    assert.equal(changed.status, 'failed');
    assert(changed.checks.some(check => check.name === 'verified-executable-unchanged' && check.status === 'failed'));
  } finally { await rm(root, { recursive: true, force: true }); }
});

test('native failures expose numeric OS codes without raw credential output', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aisw-error-code-test-'));
  try {
    const invoke = fixture('keyring');
    const report = await storageCandidate({ root, store: 'keyring', binary: 'fixture', session,
      execute: async (...args) => {
        const result = await invoke(...args);
        return args[1].includes('--with-api-key')
          ? { code: 1, stdout: '', stderr: 'Keychain failed (-25293) sk-aaaaaaa-synthetic-aaaaaaaa' } : result;
      } });
    assert.equal(report.status, 'failed');
    const check = report.checks.find(check => check.name === 'login-a');
    assert.equal(check.osStatus, -25293);
    assert.equal(check.exitCode, 1);
    assert(!JSON.stringify(report).includes('synthetic'));
    assert(!JSON.stringify(report).includes('Keychain failed'));
  } finally { await rm(root, { recursive: true, force: true }); }
});
