import { createHash, randomUUID } from 'node:crypto';
import { readFile, realpath, rm, stat, writeFile } from 'node:fs/promises';
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { pathToFileURL } from 'node:url';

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
