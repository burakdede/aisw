import { createHash } from 'node:crypto';
import { mkdir, readFile, realpath, rm, stat, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { downloadArtifact } from './upstream_compatibility.mjs';
import { isolatedEnvironment, runProcess } from './upstream_probe.mjs';

export function validateGeminiLock(lock, spec) {
  const packages = lock?.packages;
  const dependencies = packages?.['']?.dependencies;
  const root = packages?.['node_modules/@google/gemini-cli'];
  if (spec.tool !== 'gemini' || lock?.lockfileVersion !== 3 || !packages
      || JSON.stringify(dependencies) !== JSON.stringify({ '@google/gemini-cli': spec.version })
      || root?.version !== spec.version || root?.resolved !== spec.url || root?.integrity !== spec.integrity) {
    throw new Error('Gemini lock does not match the frozen release');
  }
  const result = [];
  for (const [path, entry] of Object.entries(packages)) {
    if (path === '') continue;
    if (!path.startsWith('node_modules/') || path.split('/').some(part => !part || part === '.' || part === '..')
        || path.includes('\\') || entry.link || typeof entry.version !== 'string'
        || !/^sha512-[A-Za-z\d+/]{86}==$/.test(entry.integrity || '')) {
      throw new Error('Gemini lock contains an unverified dependency');
    }
    let url;
    try { url = new URL(entry.resolved); } catch { throw new Error('Gemini dependency URL is missing'); }
    if (url.protocol !== 'https:' || url.hostname !== 'registry.npmjs.org' || url.username || url.password
        || url.port || url.search || url.hash || !url.pathname.endsWith('.tgz')) {
      throw new Error('Gemini dependency is outside the official registry');
    }
    result.push({ path, version: entry.version, url: entry.resolved, integrity: entry.integrity, optional: entry.optional === true });
  }
  return result;
}

async function npmEntrypoint() {
  for (const candidate of [join(dirname(process.execPath), '../lib/node_modules/npm/bin/npm-cli.js'),
    join(dirname(process.execPath), 'node_modules/npm/bin/npm-cli.js')]) {
    try { if ((await stat(candidate)).isFile()) return await realpath(candidate); }
    catch (error) { if (error.code !== 'ENOENT') throw error; }
  }
  throw new Error('Node installation must include the npm CLI');
}

export async function acquireGeminiPackage(spec, directory) {
  const root = resolve(directory);
  await mkdir(root, { mode: 0o700 });
  const cache = join(root, 'cache');
  try {
    for (const path of ['home', 'tmp', 'bin']) await mkdir(join(root, path), { mode: 0o700 });
    const artifact = await downloadArtifact(spec, join(root, 'package.tgz'));
    await writeFile(join(root, 'package.json'), JSON.stringify({ name: 'aisw-gemini-probe', private: true,
      version: '0.0.0', dependencies: { '@google/gemini-cli': spec.version } }), { mode: 0o600, flag: 'wx' });
    for (const name of ['user.npmrc', 'global.npmrc']) await writeFile(join(root, name), '', { mode: 0o600, flag: 'wx' });
    const npm = await npmEntrypoint();
    const env = { ...isolatedEnvironment(root, dirname(process.execPath)),
      NPM_CONFIG_USERCONFIG: join(root, 'user.npmrc'), NPM_CONFIG_GLOBALCONFIG: join(root, 'global.npmrc'),
      NPM_CONFIG_CACHE: cache, NPM_CONFIG_REGISTRY: 'https://registry.npmjs.org/',
      NPM_CONFIG_IGNORE_SCRIPTS: 'true', NPM_CONFIG_AUDIT: 'false', NPM_CONFIG_FUND: 'false' };
    const invoke = async args => {
      const result = await runProcess(process.execPath, [npm, ...args, '--ignore-scripts', '--omit=optional', '--no-audit', '--fund=false'],
        { env, cwd: root, timeoutMs: 180_000, maxBytes: 262_144 });
      if (result.code !== 0) throw new Error('Isolated Gemini package installation failed');
    };
    await invoke(['install', '--package-lock-only']);
    const lockPath = join(root, 'package-lock.json');
    const lockBytes = await readFile(lockPath);
    const dependencies = validateGeminiLock(JSON.parse(lockBytes), spec);
    await invoke(['ci']);
    if (!(await readFile(lockPath)).equals(lockBytes)) throw new Error('Gemini lock changed during installation');
    const packageRoot = join(root, 'node_modules/@google/gemini-cli');
    const installed = JSON.parse(await readFile(join(packageRoot, 'package.json'), 'utf8'));
    if (installed.name !== '@google/gemini-cli' || installed.version !== spec.version) throw new Error('Installed Gemini release does not match');
    const report = { ...spec, sha256: artifact.sha256, nodeVersion: process.version,
      lockSha256: createHash('sha256').update(lockBytes).digest('hex'), dependencies,
      lifecycleScripts: 'disabled', optionalNativeAddons: 'not-installed' };
    await writeFile(join(root, 'artifact.json'), JSON.stringify(report, null, 2), { mode: 0o600 });
    return { packageRoot, report };
  } finally { await rm(cache, { force: true, recursive: true }); }
}
