import { spawn } from 'node:child_process';
import { createReadStream, createWriteStream } from 'node:fs';
import { chmod, copyFile, mkdir, readFile, readdir, realpath, rename, rm, stat, writeFile } from 'node:fs/promises';
import { createHash, randomUUID } from 'node:crypto';
import { createServer } from 'node:net';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Transform } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { downloadArtifact, resolveAgent } from './upstream_compatibility.mjs';
import { codexReportsKey, isolatedEnvironment, runProcess } from './upstream_probe.mjs';

const versions = ['0.153.4', '0.177.1'];

export async function extractExecutable(archive, destination, member, { maxBytes = 1_000_000_000 } = {}) {
  const staging = `${destination}.${randomUUID()}.part`;
  const child = spawn('/usr/bin/tar', ['-xOf', archive, member], {
    env: { PATH: '/usr/bin:/bin' }, stdio: ['ignore', 'pipe', 'ignore'],
  });
  const timer = setTimeout(() => child.kill('SIGKILL'), 60_000);
  const completion = new Promise((resolve, reject) => {
    child.on('error', () => reject(new Error('Executable extraction could not start')));
    child.on('close', code => code === 0 ? resolve() : reject(new Error('Executable extraction failed')));
  });
  let size = 0;
  let sizeError;
  const transfer = pipeline(child.stdout, new Transform({
    transform(chunk, encoding, callback) {
      size += chunk.length;
      if (size > maxBytes) {
        sizeError = new Error('Extracted executable exceeds the allowed size');
        callback(sizeError);
      } else callback(null, chunk);
    },
  }), createWriteStream(staging, { flags: 'wx', mode: 0o700 }));
  try {
    await Promise.all([completion, transfer]);
    await rename(staging, destination);
  } catch (error) {
    child.kill('SIGKILL');
    await Promise.allSettled([completion, transfer]);
    throw sizeError || error;
  } finally {
    clearTimeout(timer);
    await rm(staging, { force: true });
  }
}

export async function acquire(root) {
  await mkdir(join(root, 'bin'), { recursive: true, mode: 0o700 });
  await mkdir(join(root, 'reports'), { recursive: true, mode: 0o700 });
  const node = join(root, 'bin', process.platform === 'win32' ? 'control-node.exe' : 'control-node');
  await copyFile(process.execPath, node);
  await chmod(node, 0o700);
  if (process.platform === 'linux') {
    const script = join(root, 'offline-linux.sh');
    await copyFile(fileURLToPath(new URL('./offline-linux.sh', import.meta.url)), script);
    await chmod(script, 0o700);
  }
  const artifacts = [];
  for (const version of versions) {
    const spec = await resolveAgent('codex', version, { platform: process.platform, arch: process.arch });
    const archive = join(root, `download-${version}`);
    const downloaded = await downloadArtifact(spec, archive);
    const binary = join(root, 'bin', `codex-${version}${process.platform === 'win32' ? '.exe' : ''}`);
    if (spec.format === 'binary') await copyFile(archive, binary);
    else {
      const member = new URL(spec.url).pathname.split('/').at(-1).replace(/\.tar\.gz$/, '');
      await extractExecutable(archive, binary, member);
    }
    await chmod(binary, 0o700);
    await rm(archive);
    artifacts.push({ ...spec, sha256: downloaded.sha256 });
    await writeFile(join(root, 'reports/artifacts.json'), JSON.stringify(artifacts, null, 2));
  }
}

export function nativeEnvironment(root, bin, session = {}) {
  const env = isolatedEnvironment(root, bin);
  delete env.AISW_KEYRING_TEST_DIR;
  delete env.AISW_TEST_USER_HOME;
  if (process.platform === 'linux') {
    if (!session.DBUS_SESSION_BUS_ADDRESS?.startsWith('unix:path=/tmp/')) {
      throw new Error('A disposable Unix-path D-Bus session is required');
    }
    env.DBUS_SESSION_BUS_ADDRESS = session.DBUS_SESSION_BUS_ADDRESS;
  }
  return env;
}

export function offlineExecutor(root) {
  if (process.env.GITHUB_ACTIONS !== 'true' || process.env.AISW_DISPOSABLE_STORE_PROBE !== '1') {
    throw new Error('Native-store executors require a disposable hosted runner');
  }
  if (process.platform === 'darwin') {
    const home = process.env.HOME;
    if (!/^\/Users\/[A-Za-z0-9._-]+$/.test(home || '')) throw new Error('Unexpected hosted macOS home');
    const policy = `(version 1) (allow default) (deny network*)
      (deny file-read* file-write* (subpath "/Users"))
      (allow file-read* file-write* (subpath ${JSON.stringify(join(home, 'Library/Keychains'))}))
      (allow file-read* (subpath ${JSON.stringify(join(home, 'Library/Preferences'))}))`;
    return (command, args, options) => runProcess('/usr/bin/sandbox-exec', ['-p', policy, command, ...args], options);
  }
  if (process.platform === 'linux') {
    return (command, args, options) => runProcess('/usr/bin/sudo', [
      '-n', '/usr/bin/unshare', '--mount', '--net', '--fork',
      join(root, 'offline-linux.sh'), String(process.getuid()), String(process.getgid()),
      '/usr/bin/env', '-i', ...Object.entries(options.env).map(([name, value]) => `${name}=${value}`), command, ...args,
    ], options);
  }
  if (process.platform === 'win32') return runProcess;
  throw new Error('Unsupported disposable runner');
}

async function fileDigest(path) {
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  return hash.digest('hex');
}

async function containsPlaintext(root, keys, allowedExecutable, base = root) {
  for (const item of await readdir(root, { withFileTypes: true })) {
    const path = join(root, item.name);
    if (item.isSymbolicLink()) {
      // Codex arg0 dispatch aliases point to the verified executable, not auth.
      if (allowedExecutable && ['apply_patch', 'applypatch', 'codex-linux-sandbox', 'codex-execve-wrapper'].includes(item.name)
          && await realpath(path) === allowedExecutable) continue;
      throw Object.assign(new Error('Unexpected credential-store symlink'), { reason: 'runtime-symlink', path: relative(base, path) });
    }
    if (item.isDirectory()) {
      if (await containsPlaintext(path, keys, allowedExecutable, base)) return true;
    } else if (item.isFile()) {
      if ((await stat(path)).size > 2_000_000) {
        throw Object.assign(new Error('Unexpected credential-store file size'), { reason: 'runtime-file-size', path: relative(base, path) });
      }
      const bytes = await readFile(path);
      if (keys.some(key => bytes.includes(Buffer.from(key)))) return true;
    }
  }
  return false;
}

export function failureDiagnostic(result, root, keys) {
  const text = `${result.stdout}\n${result.stderr}`;
  const code = /(?:^|[^\d])(-\d{4,6})(?!\d)/.exec(text)?.[1];
  let message = text.split(/\r?\n/).find(line => /^(?:Error(?: (?:saving|loading|deleting|reading|writing) credentials| logging (?:in|out))?:|security: Sec(?:Keychain|Item)[A-Za-z]+:)/i.test(line));
  if (message) {
    for (const key of keys) message = message.split(key).join('<synthetic-key>');
    message = message.split(root).join('<probe-root>')
      .replace(/sk-[A-Za-z0-9_-]+/g, '<synthetic-key>')
      .replace(/\/Users\/[^\s'"`]+/g, '<runner-home-path>')
      .replace(/[\u0000-\u001f\u007f]/g, '').slice(0, 320);
  }
  return { exitCode: result.code, osStatus: code ? Number(code) : undefined, message };
}

async function prepareMacKeychainHome(root, options, execute) {
  if (process.platform !== 'darwin' || process.env.GITHUB_ACTIONS !== 'true'
      || process.env.AISW_DISPOSABLE_STORE_PROBE !== '1') {
    throw new Error('Keychain home setup requires a disposable macOS runner');
  }
  const keychain = join(root, 'native.keychain-db');
  for (const directory of ['Library/Preferences', 'Library/Keychains']) {
    await mkdir(join(options.env.HOME, directory), { recursive: true, mode: 0o700 });
  }
  for (const args of [['list-keychains', '-d', 'user', '-s', keychain], ['default-keychain', '-d', 'user', '-s', keychain]]) {
    const result = await runProcess('/usr/bin/security', args, options);
    if (result.code !== 0) {
      throw Object.assign(new Error('Could not configure isolated Keychain home'), {
        reason: 'native-home-setup', diagnostic: failureDiagnostic(result, root, []),
      });
    }
  }
  const selected = await execute('/usr/bin/security', ['default-keychain', '-d', 'user'], options);
  const path = selected.stdout.trim().replace(/^"|"$/g, '');
  const expected = await realpath(keychain);
  const actual = selected.code === 0 ? await realpath(path).catch(() => null) : null;
  if (actual !== expected) {
    throw Object.assign(new Error('Isolated home cannot resolve the disposable default Keychain'), {
      reason: 'native-default-keychain-unavailable', diagnostic: failureDiagnostic(selected, root, []),
    });
  }
}

export async function storageCandidate({ root, binary, store, execute, session, prepareNativeHome }) {
  if (!['file', 'keyring'].includes(store)) throw new Error('Unsupported candidate');
  const keys = { a: 'sk-aaaaaaa-synthetic-aaaaaaaa', b: 'sk-bbbbbbb-synthetic-bbbbbbbb' };
  const checks = [];
  const envs = {};
  const executable = await realpath(binary).catch(error => { if (error.code === 'ENOENT') return null; throw error; });
  const digest = executable ? await fileDigest(executable) : undefined;
  const check = (name, passed, result) => {
    checks.push({ name, status: passed ? 'passed' : 'failed',
      ...(!passed && result ? failureDiagnostic(result, root, Object.values(keys)) : {}) });
  };
  for (const name of ['a', 'b']) {
    const profileRoot = join(root, name);
    envs[name] = nativeEnvironment(profileRoot, join(root, 'bin'), session);
    for (const path of [envs[name].HOME, envs[name].CODEX_HOME, envs[name].TMPDIR]) {
      await mkdir(path, { recursive: true, mode: 0o700 });
    }
    await writeFile(join(envs[name].CODEX_HOME, 'config.toml'), `cli_auth_credentials_store = "${store}"\n`, { mode: 0o600 });
    if (store === 'keyring' && prepareNativeHome) {
      await prepareNativeHome({ env: envs[name], cwd: envs[name].HOME });
    }
  }
  const invoke = (name, args, input) => execute(binary, args, {
    env: envs[name], cwd: envs[name].HOME, input, timeoutMs: 20_000,
  });
  for (const name of ['a', 'b']) {
    const result = await invoke(name, ['login', '--with-api-key'], `${keys[name]}\n`);
    check(`login-${name}`, result.code === 0, result);
  }
  for (const name of ['a', 'b', 'a']) {
    check(`isolated-read-${name}`, codexReportsKey(await invoke(name, ['login', 'status']), name.repeat(5)));
  }
  for (const name of ['b', 'a']) {
    check(`replace-with-${name}`, (await invoke('a', ['login', '--with-api-key'], `${keys[name]}\n`)).code === 0);
    check(`read-replacement-${name}`, codexReportsKey(await invoke('a', ['login', 'status']), name.repeat(5)));
  }
  check('other-profile-preserved', codexReportsKey(await invoke('b', ['login', 'status']), 'bbbbb'));
  for (const name of ['a', 'b']) {
    const auth = join(envs[name].CODEX_HOME, 'auth.json');
    const metadata = await stat(auth).catch(error => { if (error.code === 'ENOENT') return null; throw error; });
    check(`auth-json-${name}`, store === 'file' ? metadata !== null : metadata === null);
    if (store === 'file' && metadata) {
      check(`canonical-field-${name}`, JSON.parse(await readFile(auth, 'utf8')).OPENAI_API_KEY === keys[name]);
      if (process.platform !== 'win32') check(`private-mode-${name}`, (metadata.mode & 0o777) === 0o600);
    }
  }
  let auditFailure;
  if (store === 'keyring') {
    try { check('no-plaintext-in-runtime-roots', !await containsPlaintext(root, Object.values(keys), executable)); }
    catch (error) {
      auditFailure = { reason: error.reason || 'runtime-scan-error', path: error.path,
        errorCode: /^[A-Z_]{1,30}$/.test(error.code || '') ? error.code : undefined };
      check('runtime-plaintext-scan', false);
    }
  }
  for (const name of ['a', 'b']) {
    check(`logout-${name}`, (await invoke(name, ['logout'])).code === 0);
    const result = await invoke(name, ['login', 'status']);
    check(`logout-cleared-${name}`, result.code !== 0 && /Not logged in/i.test(`${result.stdout}\n${result.stderr}`));
  }
  if (executable) check('verified-executable-unchanged', await fileDigest(executable) === digest);
  return { store, coverage: 'upstream-offline-storage', aiswAdapter: 'not-tested', providerSession: 'not-tested',
    status: checks.some(check => check.status === 'failed') ? 'failed' : 'passed', checks, ...auditFailure };
}

export async function nativeInteropCandidate({ root, binary, upgradeBinary, testBinary, execute, session, prepareNativeHome }) {
  const ownedEntryInitialization = session?.AISW_CODEX_PREAUTHORIZE_OWNED_ENTRY === '1';
  if (ownedEntryInitialization && process.platform !== 'darwin') throw new Error('Owned-entry initialization is a macOS-only experiment');
  const env = nativeEnvironment(root, join(dirname(root), 'bin'), session);
  for (const directory of [env.HOME, env.CODEX_HOME, env.TMPDIR]) {
    await mkdir(directory, { recursive: true, mode: 0o700 });
  }
  await writeFile(join(root, 'interop-marker'), 'aisw-codex-native-interop-v1\n', { mode: 0o600 });
  await writeFile(join(env.CODEX_HOME, 'config.toml'), 'cli_auth_credentials_store = "keyring"\n', { mode: 0o600 });
  const options = { env: { ...env,
    GITHUB_ACTIONS: process.env.GITHUB_ACTIONS || '', RUNNER_ENVIRONMENT: process.env.RUNNER_ENVIRONMENT || '',
    AISW_ENABLE_REAL_CREDENTIAL_STORE_CANARY: '1', AISW_CODEX_INTEROP_ROOT: root,
    AISW_CODEX_INTEROP_BINARY: binary,
    ...(upgradeBinary ? { AISW_CODEX_INTEROP_UPGRADE_BINARY: upgradeBinary } : {}),
    AISW_CODEX_PREAUTHORIZE_OWNED_ENTRY: ownedEntryInitialization ? '1' : '0',
  }, cwd: env.HOME, timeoutMs: 60_000 };
  if (prepareNativeHome) await prepareNativeHome(options);
  const before = await fileDigest(binary);
  const upgradeBefore = upgradeBinary ? await fileDigest(upgradeBinary) : undefined;
  let processFailure;
  let result;
  try {
    result = await execute(testBinary, ['auth::codex::native_store_canary::native_store_interoperability_probe', '--exact', '--ignored', '--nocapture'], options);
  } catch (error) {
    processFailure = error.message === 'Probe timed out' ? 'process-timeout' : 'native-interop-process-error';
    result = { code: null, stdout: '', stderr: '' };
  }
  const stageNames = ['initial-native-read', 'initialize-owned-entry', 'login-a', 'select-a', 'native-library-read', 'snapshot-a',
    'upgrade-read-a', 'upgrade-login-b', 'upgrade-read-b', 'upgrade-restored-read-a', 'login-b', 'select-b', 'read-b',
    'replace-native', 'check-replacement', 'restore-a', 'select-restored-a', 'logout', 'cleanup', 'complete'];
  const stageText = await readFile(join(root, 'interop-stage'), 'utf8').catch(error => {
    if (error.code === 'ENOENT') return undefined;
    throw error;
  });
  const lastStage = stageNames.includes(stageText) ? stageText : undefined;
  let nativeReadControl;
  try {
    const control = JSON.parse(await readFile(join(root, 'interop-native-control'), 'utf8'));
    if (['readable', 'wrong-value', 'no-entry', 'interaction-required', 'native-access-error', 'ui-control-unavailable'].includes(control.status)) {
      nativeReadControl = { status: control.status,
        osStatus: Number.isInteger(control.osStatus) && Math.abs(control.osStatus) < 1_000_000 ? control.osStatus : undefined };
    }
  } catch (error) { if (error.code !== 'ENOENT') throw error; }
  const output = `${result.stdout}\n${result.stderr}`;
  const executed = output.includes('test auth::codex::native_store_canary::native_store_interoperability_probe ... ok')
    && output.includes('test result: ok. 1 passed;');
  const upgradeMarker = upgradeBinary ? await readFile(join(root, 'interop-upgrade-verified'), 'utf8').catch(error => {
    if (error.code === 'ENOENT') return undefined; throw error;
  }) : undefined;
  const passed = result.code === 0 && executed && (!upgradeBinary || upgradeMarker === 'passed');
  const stages = ['owned native API read failed', 'owned native entry initialization could not start', 'owned native entry initialization failed',
    'hosted runner required', 'disposable hosted runner required', 'native-store opt-in required',
    'AISW native read failed', 'AISW could not see Codex native entry A', 'AISW could not see native entry B',
    'AISW read stale native auth after Codex replacement', 'AISW could not replace the owned native entry',
    'Codex ignored the native entry written by AISW', 'AISW could not restore native snapshot A',
    'Codex did not select the snapshot restored by AISW', 'Codex native login A failed', 'Codex native login B failed'];
  const plaintext = await containsPlaintext(root, ['sk-aaaaaaa-synthetic-aaaaaaaa', 'sk-bbbbbbb-synthetic-bbbbbbbb'], await realpath(binary));
  const unchanged = await fileDigest(binary) === before;
  const upgradeUnchanged = !upgradeBinary || await fileDigest(upgradeBinary) === upgradeBefore;
  const reason = plaintext ? 'runtime-plaintext-found' : !unchanged ? 'verified-executable-changed' : !upgradeUnchanged ? 'paired-executable-changed'
    : !passed ? processFailure || stages.find(stage => output.includes(stage))
      || (result.code === 0 ? (executed && upgradeBinary ? 'native-upgrade-not-executed' : 'native-interop-test-not-executed') : 'native-interop-failed') : undefined;
  return { store: 'aisw-native-transport', status: reason ? 'failed' : 'passed',
    initialOwnership: ownedEntryInitialization ? 'aisw-initialized-owned-entry' : 'upstream-created-entry',
    nativeReader: ownedEntryInitialization ? 'prototype-direct-native-api' : 'existing-system-keyring',
    applicationTrust: ownedEntryInitialization ? 'aisw-and-codex-only' : undefined,
    coverage: ownedEntryInitialization ? 'prototype-native-api-snapshot-restore' : 'actual-aisw-native-snapshot-restore',
    providerSession: 'not-tested', lastStage, nativeReadControl,
    providerUpgrade: upgradeBinary ? (upgradeMarker === 'passed' ? 'passed' : 'failed') : 'not-tested',
    checks: [{ name: 'native-round-trip', status: passed ? 'passed' : 'failed' },
      { name: 'no-runtime-plaintext', status: plaintext ? 'failed' : 'passed' },
      { name: 'verified-executable-unchanged', status: unchanged ? 'passed' : 'failed' },
      ...(upgradeBinary ? [{ name: 'paired-executable-unchanged', status: upgradeUnchanged ? 'passed' : 'failed' }] : [])],
    ...(reason ? { reason,
      diagnostic: failureDiagnostic(result, root, ['sk-aaaaaaa-synthetic-aaaaaaaa', 'sk-bbbbbbb-synthetic-bbbbbbbb']) } : {}) };
}

export async function verifyProbeControls(root, execute, { native = true } = {}) {
  const testRoot = join(root, 'controls');
  await mkdir(join(testRoot, 'home'), { recursive: true, mode: 0o700 });
  await mkdir(join(testRoot, 'tmp'), { recursive: true, mode: 0o700 });
  const env = native ? nativeEnvironment(testRoot, join(root, 'bin'), process.env) : isolatedEnvironment(testRoot, join(root, 'bin'));
  const options = { env, cwd: env.HOME, timeoutMs: 10_000 };
  const node = join(root, 'bin', process.platform === 'win32' ? 'control-node.exe' : 'control-node');
  const script = 'const net=require("node:net");const s=net.connect({host:process.argv[1],port:Number(process.argv[2])});s.on("connect",()=>{s.destroy();process.exit(0)});s.on("error",()=>process.exit(3));setTimeout(()=>process.exit(4),3000)';
  let host;
  let port;
  let server;
  if (process.platform === 'win32') {
    host = process.env.AISW_PROBE_CONTROL_IP;
    port = '443';
    if (!/^\d+\.\d+\.\d+\.\d+$/.test(host || '')) throw new Error('Missing firewall control target');
    if ((await runProcess(process.execPath, ['-e', script, host, port], options)).code !== 0) {
      throw new Error('Positive network control failed');
    }
  } else {
    server = createServer(socket => socket.end());
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    host = '127.0.0.1';
    port = String(server.address().port);
    if ((await runProcess(node, ['-e', script, host, port], options)).code !== 0) {
      server.close();
      throw new Error('Positive network control failed');
    }
  }
  try {
    const result = await execute(node, ['-e', script, host, port], options);
    if (![3, 4].includes(result.code)) throw new Error('Network isolation control failed');
  } finally { server?.close(); }
  if (process.platform !== 'win32') {
    const sentinel = process.env.AISW_REAL_HOME_SENTINEL;
    if (!sentinel?.startsWith(process.platform === 'darwin' ? '/Users/' : '/home/')) throw new Error('Missing real-home control');
    const result = await execute(node, ['-e', 'try{require("node:fs").readFileSync(process.argv[1]);process.exit(0)}catch{process.exit(3)}', sentinel], options);
    if (result.code !== 3) throw new Error('Real-home isolation control failed');
  }
  if (process.platform === 'darwin' && native) {
    await prepareMacKeychainHome(root, options, execute);
    const keychain = join(root, 'native.keychain-db');
    const entry = ['-s', 'aisw-codex-probe-control', '-a', 'synthetic-control'];
    const added = await execute('/usr/bin/security', ['add-generic-password', ...entry, '-w', 'public-fixture', '-T', '/usr/bin/security', keychain], options);
    if (added.code !== 0) {
      throw Object.assign(new Error('Disposable Keychain write control failed'), { diagnostic: failureDiagnostic(added, root, ['public-fixture']) });
    }
    try {
      const read = await execute('/usr/bin/security', ['find-generic-password', ...entry, '-w', keychain], options);
      if (read.code !== 0 || read.stdout.trim() !== 'public-fixture') {
        throw Object.assign(new Error('Disposable Keychain read control failed'), { diagnostic: failureDiagnostic(read, root, ['public-fixture']) });
      }
    } finally { await execute('/usr/bin/security', ['delete-generic-password', ...entry, keychain], options); }
  }
}

async function probe(root) {
  const execute = offlineExecutor(root);
  const base = { platform: process.platform, arch: process.arch, commit: process.env.GITHUB_SHA,
    timestamp: new Date().toISOString(), runUrl: `https://github.com/${process.env.GITHUB_REPOSITORY}/actions/runs/${process.env.GITHUB_RUN_ID}` };
  try { await verifyProbeControls(root, execute); }
  catch (error) {
    const report = { ...base, status: 'failed', reason: 'isolation-control-failure', diagnostic: error.diagnostic, reports: [] };
    await writeFile(join(root, 'reports/storage.json'), JSON.stringify(report, null, 2));
    throw new Error('Disposable probe isolation control failed');
  }
  const reports = [];
  for (const version of versions) {
    for (const store of ['file', 'keyring']) {
      try {
        const result = await storageCandidate({ root: join(root, `${version}-${store}`), store,
          binary: join(root, 'bin', `codex-${version}${process.platform === 'win32' ? '.exe' : ''}`),
          execute, session: process.env, prepareNativeHome: process.platform === 'darwin'
            ? options => prepareMacKeychainHome(root, options, execute) : undefined });
        reports.push({ version, ...result });
      } catch (error) {
        reports.push({ version, store, status: 'failed', reason: error.reason || (error.message === 'Probe timed out' ? 'process-timeout' : 'probe-error'),
          diagnostic: error.diagnostic });
      }
    }
    if (process.env.AISW_CODEX_INTEROP_TEST_BINARY) {
      try {
        reports.push({ version, ...await nativeInteropCandidate({ root: join(root, `interop-${version}`),
          binary: join(root, 'bin', `codex-${version}${process.platform === 'win32' ? '.exe' : ''}`),
          upgradeBinary: join(root, 'bin', `codex-${versions.find(other => other !== version)}${process.platform === 'win32' ? '.exe' : ''}`),
          testBinary: process.env.AISW_CODEX_INTEROP_TEST_BINARY, execute, session: process.env,
          prepareNativeHome: process.platform === 'darwin' ? options => prepareMacKeychainHome(root, options, execute) : undefined }) });
      } catch (error) {
        reports.push({ version, store: 'aisw-native-transport', status: 'failed', reason: error.reason || 'native-interop-error', diagnostic: error.diagnostic });
      }
    }
  }
  const report = { ...base,
    networkControl: 'passed', nativeDefaultControl: process.platform === 'darwin' ? 'passed' : 'not-applicable',
    nativeStore: 'disposable-runner', reports };
  await writeFile(join(root, 'reports/storage.json'), JSON.stringify(report, null, 2));
  if (reports.some(report => report.status !== 'passed')) process.exitCode = 1;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.env.GITHUB_ACTIONS !== 'true' || process.env.AISW_DISPOSABLE_STORE_PROBE !== '1') {
    throw new Error('Native-store probes are restricted to disposable GitHub runners');
  }
  const [mode, root] = process.argv.slice(2);
  if (!root || !['acquire', 'probe'].includes(mode)) throw new Error('Expected acquire|probe and a disposable root');
  await (mode === 'acquire' ? acquire(root) : probe(root));
}
