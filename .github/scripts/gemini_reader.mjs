import { createHash, randomUUID } from 'node:crypto';
import { chmod, copyFile, mkdir, readFile, realpath, rm, stat, writeFile } from 'node:fs/promises';
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { pathToFileURL } from 'node:url';
import { isolatedEnvironment } from './upstream_probe.mjs';
import { acquireWindowsProfile } from './windows_probe_profile.mjs';

const addedExport = '\nexport {fetchCachedCredentialsList as aiswFetchCachedCredentialsList};\n';
const digest = value => createHash('sha256').update(value).digest('hex');

export async function prepareGeminiReaders(packageRoot) {
  const root = await realpath(packageRoot);
  const contained = path => {
    const name = relative(root, path);
    if (isAbsolute(name) || name === '..' || name.startsWith(`..${sep}`)) {
      throw new Error('Gemini reader escapes the verified package');
    }
    return path;
  };
  const source = async path => {
    const canonical = contained(await realpath(contained(resolve(path))));
    const metadata = await stat(canonical);
    if (!metadata.isFile() || metadata.size > 64 * 1024 * 1024) throw new Error('Gemini reader source is not a bounded regular file');
    return { path: canonical, text: await readFile(canonical, 'utf8') };
  };
  const entry = await source(join(root, 'bundle/gemini.js'));
  const indirections = [...entry.text.matchAll(/const\s+\{\s*main\s*\}\s*=\s*await\s*import\(["'](\.[^"']+)["']\)/g)];
  if (indirections.length > 1) throw new Error('Ambiguous Gemini runtime entrypoint');
  const main = indirections.length ? await source(resolve(dirname(entry.path), indirections[0][1])) : entry;
  const bindings = new Map();
  for (const match of main.text.matchAll(/import\s*\{([^}]+)\}\s*from\s*["']([^"']+)["']/g)) {
    for (const item of match[1].split(',')) {
      const names = item.trim().split(/\s+as\s+/);
      const local = names[1] || names[0];
      if (!['loadSettings', 'Storage'].includes(local)) continue;
      if (bindings.has(local)) throw new Error('Ambiguous Gemini reader binding');
      if (!match[2].startsWith('.')) throw new Error('Gemini reader must use package-local modules');
      bindings.set(local, { name: names[0], ...await source(resolve(dirname(main.path), match[2])) });
    }
  }
  const settings = bindings.get('loadSettings');
  const storage = bindings.get('Storage');
  if (!settings || !storage) throw new Error('Required Gemini reader binding is missing');
  if ([...storage.text.matchAll(/\basync\s+function\s+fetchCachedCredentialsList\s*\(/g)].length !== 1
      || storage.text.includes('aiswFetchCachedCredentialsList')) {
    throw new Error('Released Gemini credential reader is missing or ambiguous');
  }
  const instrumented = join(dirname(storage.path), `aisw-cache-reader-${randomUUID()}.mjs`);
  const originalHash = digest(storage.text);
  await writeFile(instrumented, storage.text + addedExport, { flag: 'wx', mode: 0o600 });
  return {
    entry: entry.path, settings: { path: settings.path, name: settings.name }, storage: { path: storage.path, name: storage.name },
    credentialReader: instrumented,
    provenance: { entry: relative(root, entry.path), main: relative(root, main.path),
      settingsModule: relative(root, settings.path), credentialModule: relative(root, storage.path),
      entrySha256: digest(entry.text), mainSha256: digest(main.text), settingsSha256: digest(settings.text),
      originalModuleSha256: originalHash, instrumentedModuleSha256: digest(storage.text + addedExport),
      instrumentation: 'one-added-export-unchanged-released-reader' },
    async dispose() {
      try {
        for (const original of [entry, main, settings, storage]) {
          if (digest(await readFile(original.path, 'utf8')) !== digest(original.text)) throw new Error('Original Gemini reader changed during the probe');
        }
      } finally { await rm(instrumented, { force: true }); }
    },
  };
}

export async function inspectGeminiConfiguration({ readers, root, nodeBinary, execute, env, cwd, expectedApiKey = null, expectedAccessToken = null }) {
  if (typeof execute !== 'function') throw new Error('A verified offline sandbox executor is required');
  const api = typeof expectedApiKey === 'string' && expectedApiKey.length > 0;
  const oauth = typeof expectedAccessToken === 'string' && expectedAccessToken.length > 0;
  if (api === oauth) throw new Error('Expected exactly one Gemini authentication mode');
  const driver = join(root, `gemini-reader-${randomUUID()}.mjs`);
  const prefix = 'AISW_GEMINI_READER_RESULT:';
  const program = `const settings = await import(${JSON.stringify(pathToFileURL(readers.settings.path).href)});
const core = await import(${JSON.stringify(pathToFileURL(readers.storage.path).href)});
await core.loadTrustedFolders().setValue(process.cwd(), core.TrustLevel.TRUST_FOLDER);
const loaded = settings[${JSON.stringify(readers.settings.name)}](process.cwd());
settings.loadEnvironment(loaded.merged, process.cwd());
const type = loaded.merged.security?.auth?.selectedType;
let oauthSelected = null;
if (${JSON.stringify(oauth)}) {
  const reader = await import(${JSON.stringify(pathToFileURL(readers.credentialReader).href)});
  const credentials = await reader.aiswFetchCachedCredentialsList();
  oauthSelected = credentials.length === 1 && credentials[0].access_token === ${JSON.stringify(expectedAccessToken)};
}

console.log(${JSON.stringify(prefix)} + JSON.stringify({
  keySelected: process.env.GEMINI_API_KEY === ${api ? JSON.stringify(expectedApiKey) : 'undefined'},
  authTypeMatched: type === ${JSON.stringify(api ? 'gemini-api-key' : 'oauth-personal')},
  authTypeRecognized: Object.values(core.AuthType || {}).includes(type),
  oauthSelected,
  authPathMatched: core[${JSON.stringify(readers.storage.name)}].getOAuthCredsPath() === ${JSON.stringify(join(env.GEMINI_CLI_HOME || env.HOME, '.gemini/oauth_creds.json'))}
}));\n`;
  await writeFile(driver, program, { flag: 'wx', mode: 0o600 });
  try {
    const result = await execute(nodeBinary, [driver], { env, cwd, timeoutMs: 30_000, maxBytes: 65_536 });
    if (result.code !== 0) throw new Error('Released Gemini reader failed');
    const rows = result.stdout.split(/\r?\n/).filter(line => line.startsWith(prefix));
    if (rows.length !== 1) throw new Error('Released Gemini reader result is missing or ambiguous');
    const parsed = JSON.parse(rows[0].slice(prefix.length));
    if (['keySelected', 'authTypeMatched', 'authTypeRecognized', 'authPathMatched'].some(key => typeof parsed[key] !== 'boolean')
        || (oauth ? typeof parsed.oauthSelected !== 'boolean' : parsed.oauthSelected !== null)) {
      throw new Error('Released Gemini reader result has an unexpected shape');
    }
    return parsed;
  } finally { await rm(driver, { force: true }); }
}


export async function probeGemini({ root, packageRoot, version, aiswBinary, execute, incompatibleFixture = false }) {
  if (typeof execute !== 'function') throw new Error('A verified offline sandbox executor is required');
  const stage = name => writeFile(join(root, 'gemini-stage'), name, { mode: 0o600 });
  await stage('profile-acquire');
  const profile = process.platform === 'win32' ? await acquireWindowsProfile(root) : undefined;
  try { return await probeGeminiInProfile({ root, packageRoot, version, aiswBinary, execute, incompatibleFixture, profile, stage }); }
  finally { await profile?.dispose(); }
}

async function probeGeminiInProfile({ root, packageRoot, version, aiswBinary, execute, incompatibleFixture, profile, stage }) {
  await stage('filesystem-setup');
  const bin = join(root, 'bin');
  const home = profile?.home || join(root, 'home');
  const workspace = join(root, 'workspace');
  for (const directory of [bin, join(root, 'tmp'), join(workspace, '.git'), join(home, '.gemini/antigravity-cli'), join(home, '.gemini/config')]) {
    await mkdir(directory, { recursive: true, mode: 0o700 });
  }
  const node = join(bin, process.platform === 'win32' ? 'node.exe' : 'node');
  const aisw = join(bin, process.platform === 'win32' ? 'aisw.exe' : 'aisw');
  await copyFile(process.execPath, node); await chmod(node, 0o700);
  await copyFile(aiswBinary, aisw); await chmod(aisw, 0o700);
  await stage('reader-discovery');
  const readers = await prepareGeminiReaders(packageRoot);
  try {
    if (process.platform === 'win32') {
      if ([node, readers.entry].some(path => /[\r\n"%]/.test(path))) throw new Error('Unsafe Windows probe executable path');
      await writeFile(join(bin, 'gemini.cmd'), `@echo off\r\n"${node}" "${readers.entry}" %*\r\n`);
    } else {
      const quote = value => `'${value.replaceAll("'", "'\\''")}'`;
      await writeFile(join(bin, 'gemini'), `#!/bin/sh\nexec ${quote(node)} ${quote(readers.entry)} "$@"\n`, { mode: 0o700 });
    }
    const env = { ...isolatedEnvironment(root, bin, process.env.SystemRoot, home), GEMINI_CLI_NO_RELAUNCH: '1', GEMINI_TELEMETRY_ENABLED: 'false', NO_UPDATE_NOTIFIER: '1' };
    const options = { env, cwd: workspace };
    const checks = [];
    const check = (name, passed) => checks.push({ name, status: passed ? 'passed' : 'failed' });
    await stage('installed-version');
    const startup = await execute(node, [readers.entry, '--version'], options);
    check('installed-exact-version', startup.code === 0 && startup.stdout.split(/\s+/).some(word => word.replace(/^v/, '') === version));
    const runAisw = async args => {
      await stage(`aisw-${args[0]}`);
      const result = await execute(aisw, [...args, '--json'], options);
      if (result.code !== 0) {
        const kinds = ['validation_error', 'tool_not_installed', 'permission_denied', 'profile_already_exists', 'config_locked', 'config_corrupt', 'auth_failed'];
        let kind;
        try { const json = JSON.parse(result.stdout); if (kinds.includes(json.error?.kind)) kind = json.error.kind; } catch { /* Raw process output is intentionally omitted. */ }
        throw Object.assign(new Error(`AISW ${args[0]} failed during Gemini probe`), { probeDiagnostic: { kind, exitCode: result.code } });
      }
      const json = JSON.parse(result.stdout);
      if (json.ok === false) throw new Error(`AISW ${args[0]} rejected the Gemini fixture`);
      return json.result ?? json;
    };
    const gemini = join(home, '.gemini');
    const sentinels = [join(gemini, 'antigravity-cli/runtime-sentinel'), join(gemini, 'config/runtime-sentinel')];
    for (const path of sentinels) await writeFile(path, 'preserve other provider state\n', { mode: 0o600 });
    const apiKeys = { 'api-a': 'AIza-aisw-synthetic-api-a', 'api-b': 'AIza-aisw-synthetic-api-b' };
    for (const [name, key] of Object.entries(apiKeys)) await runAisw(['add', 'gemini', name, '--api-key', key]);
    const accessTokens = {};
    for (const name of ['oauth-a', 'oauth-b']) {
      const encode = value => Buffer.from(JSON.stringify(value)).toString('base64url');
      accessTokens[name] = `synthetic-access-${name}`;
      const idToken = `${encode({ alg: 'none' })}.${encode({ email: `${name}@aisw.invalid`, sub: name, exp: 4102444800 })}.synthetic`;
      await rm(join(gemini, '.env'), { force: true });
      await writeFile(join(gemini, 'settings.json'), JSON.stringify({ security: { auth: { selectedType: 'oauth-personal' } } }), { mode: 0o600 });
      await writeFile(join(gemini, 'oauth_creds.json'), JSON.stringify({ access_token: accessTokens[name], refresh_token: `synthetic-refresh-${name}`, id_token: idToken, expiry_date: 4102444800000 }), { mode: 0o600 });
      await writeFile(join(gemini, 'profile-sentinel'), name, { mode: 0o600 });
      await runAisw(['add', 'gemini', name, '--from-live']);
    }
    const inspect = async name => {
      await stage('released-reader');
      const selected = await inspectGeminiConfiguration({ readers, root, nodeBinary: node, execute, env, cwd: workspace,
        ...(apiKeys[name] ? { expectedApiKey: apiKeys[name] } : { expectedAccessToken: accessTokens[name] }) });
      check(`released-reader-${name}`, Object.values(selected).every(value => value === true || value === null));
      if (accessTokens[name]) check(`coupled-profile-state-${name}`, await readFile(join(gemini, 'profile-sentinel'), 'utf8') === name);
      const status = await runAisw(['status', '--tool', 'gemini']);
      const row = (Array.isArray(status) ? status : status.tools).find(item => item.tool === 'gemini');
      check(`aisw-live-match-${name}`, row?.active_profile === name && row.active_profile_applied === true);
      await stage('aisw-verify');
      const verified = await execute(aisw, ['verify', '--json'], options);
      const report = JSON.parse(verified.stdout);
      check(`aisw-verify-${name}`, report.tools?.find(item => item.tool === 'gemini')?.status === 'pass');
      for (let index = 0; index < sentinels.length; index++) check(`other-provider-state-${name}-${index}`, await readFile(sentinels[index], 'utf8') === 'preserve other provider state\n');
    };
    let injected = false;
    for (const name of ['api-a', 'api-b', 'api-a', 'oauth-a', 'oauth-b', 'oauth-a', 'api-b', 'oauth-b', 'oauth-a']) {
      await runAisw(['use', 'gemini', name]);
      if (incompatibleFixture && !injected && name === 'api-a') {
        await writeFile(join(gemini, '.env'), 'UNRECOGNIZED_API_KEY=synthetic-incompatible-key\n', { mode: 0o600 });
        injected = true;
      }
      await inspect(name);
    }
    const snapshot = async () => Promise.all(['oauth_creds.json', 'settings.json', '.env', 'profile-sentinel'].map(async name => {
      const bytes = await readFile(join(gemini, name)).catch(error => { if (error.code === 'ENOENT') return null; throw error; });
      return [name, bytes === null ? null : digest(bytes)];
    }));
    await mkdir(join(root, 'aisw/config.json.tmp'));
    for (const target of ['api-b', 'oauth-b']) {
      const before = await snapshot();
      await stage('aisw-rollback');
      const failed = await execute(aisw, ['use', 'gemini', target, '--json'], options);
      check(`failed-${target}-reported`, failed.code !== 0);
      check(`failed-${target}-restored-auth-state`, JSON.stringify(await snapshot()) === JSON.stringify(before));
      await inspect('oauth-a');
    }
    await stage('complete');
    return { tool: 'gemini', version, coverage: 'offline-credential-configuration-with-released-readers',
      nativeStore: 'not-tested', providerSession: 'not-tested', optionalNativeAddons: 'not-installed',
      incompatibleFixture, isolation: profile?.isolation || 'redirected-home', provenance: readers.provenance,
      status: checks.some(item => item.status !== 'passed') ? 'failed' : 'passed', checks };
  } finally { await readers.dispose(); }
}
