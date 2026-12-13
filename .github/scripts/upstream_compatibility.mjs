import { createHash, randomUUID, timingSafeEqual } from 'node:crypto';
import { createWriteStream } from 'node:fs';
import { rename, rm } from 'node:fs/promises';
import { Readable, Transform } from 'node:stream';
import { pipeline } from 'node:stream/promises';

const github = 'https://api.github.com/repos';
const claudeReleases = 'https://downloads.claude.ai/claude-code-releases';
const antigravityReleases = 'https://antigravity-cli-auto-updater-974169037036.us-central1.run.app';
const platforms = new Set(['linux', 'darwin', 'win32']);
const architectures = new Set(['x64', 'arm64']);

function version(value) {
  if (typeof value !== 'string' || !/^(?:rust-v|v)?\d+\.\d+\.\d+$/.test(value)) {
    throw new Error('Expected an exact stable release version');
  }
  return value.replace(/^(?:rust-v|v)/, '');
}

function stableRelease(release, requested) {
  if (!release || release.draft !== false || release.prerelease !== false) throw new Error('Release is not stable');
  const resolved = version(release.tag_name);
  if (requested !== 'latest' && resolved !== version(requested)) {
    throw new Error('Release version does not match the requested version');
  }
  return resolved;
}

function artifactUrl(value, host, pathPrefix) {
  let url;
  try { url = new URL(value); } catch { throw new Error('Missing or malformed artifact URL'); }
  if (url.protocol !== 'https:' || url.hostname !== host || url.username || url.password
      || url.port || url.search || url.hash || !url.pathname.startsWith(pathPrefix)) {
    throw new Error('Artifact URL is outside the official release source');
  }
  return url.href;
}

function integrity(value) {
  if (typeof value !== 'string' || !/^(?:sha256:[a-f\d]{64}|sha512:[a-f\d]{128}|sha512-[A-Za-z\d+/]{86}==)$/.test(value)) {
    throw new Error('Missing or malformed artifact integrity');
  }
  return value;
}

function integrityParts(expected) {
  integrity(expected);
  const sri = expected.startsWith('sha512-');
  return {
    algorithm: sri ? 'sha512' : expected.split(':')[0],
    digest: Buffer.from(sri ? expected.slice(7) : expected.split(':')[1], sri ? 'base64' : 'hex'),
  };
}

function compareDigest(actual, expected) {
  if (actual.length !== expected.length || !timingSafeEqual(actual, expected)) {
    throw new Error('Artifact integrity mismatch');
  }
}

export function verifyIntegrity(bytes, expected) {
  const { algorithm, digest } = integrityParts(expected);
  compareDigest(createHash(algorithm).update(bytes).digest(), digest);
}

export async function downloadArtifact(spec, destination, {
  fetchArtifact = fetch, timeoutMs = 120_000, maxBytes = 1_000_000_000,
} = {}) {
  const roots = {
    claude: ['downloads.claude.ai', `/claude-code-releases/${version(spec.version)}/`],
    codex: ['github.com', `/openai/codex/releases/download/rust-v${version(spec.version)}/`],
    gemini: ['registry.npmjs.org', `/@google/gemini-cli/-/gemini-cli-${version(spec.version)}.tgz`],
    antigravity: ['storage.googleapis.com', `/antigravity-public/antigravity-cli/${version(spec.version)}-`],
  };
  if (!roots[spec.tool]) throw new Error('Unsupported artifact source');
  let url = artifactUrl(spec.url, ...roots[spec.tool]);
  const { algorithm, digest } = integrityParts(spec.integrity);
  const signal = AbortSignal.timeout(timeoutMs);
  const redirectHosts = new Set([new URL(url).hostname, 'release-assets.githubusercontent.com', 'objects.githubusercontent.com']);
  let response;
  for (let redirects = 0; redirects < 5; redirects += 1) {
    response = await fetchArtifact(url, { signal, redirect: 'manual' });
    if (![301, 302, 303, 307, 308].includes(response.status)) break;
    const next = new URL(response.headers.get('location'), url);
    if (next.protocol !== 'https:' || !redirectHosts.has(next.hostname) || next.username || next.password || next.port) {
      throw new Error('Artifact redirect left the official distribution');
    }
    await response.body?.cancel();
    url = next.href;
  }
  if (!response.ok || !response.body) throw new Error(`Artifact download failed: HTTP ${response.status}`);
  const staging = `${destination}.${randomUUID()}.part`;
  const hasher = createHash(algorithm);
  const sha256 = createHash('sha256');
  let size = 0;
  try {
    await pipeline(Readable.fromWeb(response.body), new Transform({
      transform(chunk, encoding, callback) {
        size += chunk.length;
        if (size > maxBytes) return callback(new Error('Artifact exceeds the allowed size'));
        hasher.update(chunk);
        sha256.update(chunk);
        callback(null, chunk);
      },
    }), createWriteStream(staging, { flags: 'wx', mode: 0o600 }));
    compareDigest(hasher.digest(), digest);
    await rename(staging, destination);
    return { path: destination, size, sha256: sha256.digest('hex') };
  } finally {
    await rm(staging, { force: true });
  }
}

export function distinctVersions(baseline, latest) {
  const first = version(baseline);
  const second = version(latest);
  return first === second ? [{ version: first, roles: ['baseline', 'latest'] }]
    : [{ version: first, roles: ['baseline'] }, { version: second, roles: ['latest'] }];
}

export async function fetchMetadata(url, { timeoutMs = 30_000, maxBytes = 2_000_000 } = {}) {
  const headers = { 'User-Agent': 'aisw-compatibility', Accept: 'application/json' };
  const token = process.env.GH_TOKEN || process.env.GITHUB_TOKEN;
  if (new URL(url).hostname === 'api.github.com' && token) headers.Authorization = `Bearer ${token}`;
  const response = await fetch(url, { headers, signal: AbortSignal.timeout(timeoutMs), redirect: 'error' });
  if (!response.ok) throw new Error(`Metadata request failed: HTTP ${response.status}`);
  const chunks = [];
  let size = 0;
  for await (const chunk of response.body) {
    size += chunk.length;
    if (size > maxBytes) throw new Error('Metadata exceeds the allowed size');
    chunks.push(chunk);
  }
  try { return JSON.parse(Buffer.concat(chunks).toString('utf8')); }
  catch { throw new Error('Metadata response is not valid JSON'); }
}

export async function resolveAgent(tool, requested, target, { json = fetchMetadata, pins = [] } = {}) {
  if (!platforms.has(target.platform) || !architectures.has(target.arch)) {
    throw new Error('Unsupported runner platform or architecture');
  }
  if (requested !== 'latest') version(requested);
  const { platform, arch } = target;
  const base = { tool, platform, arch };
  switch (tool) {
    case 'claude': {
      const sourceUrl = `${github}/anthropics/claude-code/releases/${requested === 'latest' ? 'latest' : `tags/v${version(requested)}`}`;
      const release = await json(sourceUrl);
      const resolved = stableRelease(release, requested);
      const manifestUrl = `${claudeReleases}/${resolved}/manifest.json`;
      const manifest = await json(manifestUrl);
      const entry = manifest?.platforms?.[`${platform}-${arch}`];
      if (!entry) throw new Error('Claude manifest has no artifact for this platform');
      const digest = integrity(`sha256:${entry.checksum}`);
      return { ...base, version: resolved, sourceUrl, sourceRevision: release.tag_name,
        manifestUrl, signatureUrl: `${manifestUrl}.sig`, format: 'binary', integrity: digest,
        url: `${claudeReleases}/${resolved}/${platform}-${arch}/claude${platform === 'win32' ? '.exe' : ''}` };
    }
    case 'codex': {
      const sourceUrl = `${github}/openai/codex/releases/${requested === 'latest' ? 'latest' : `tags/rust-v${version(requested)}`}`;
      const release = await json(sourceUrl);
      const resolved = stableRelease(release, requested);
      const cpu = arch === 'arm64' ? 'aarch64' : 'x86_64';
      const os = { linux: 'unknown-linux-musl', darwin: 'apple-darwin', win32: 'pc-windows-msvc' }[platform];
      const name = `codex-${cpu}-${os}${platform === 'win32' ? '.exe' : '.tar.gz'}`;
      const entry = release.assets?.find(asset => asset.name === name);
      if (!entry) throw new Error('Codex release has no CLI artifact for this platform');
      const url = artifactUrl(entry.browser_download_url, 'github.com', `/openai/codex/releases/download/rust-v${resolved}/`);
      return { ...base, version: resolved, sourceUrl, sourceRevision: release.tag_name,
        integrity: integrity(entry.digest), url, format: platform === 'win32' ? 'binary' : 'tar' };
    }
    case 'gemini': {
      const sourceUrl = `https://registry.npmjs.org/@google%2Fgemini-cli/${requested === 'latest' ? 'latest' : version(requested)}`;
      const release = await json(sourceUrl);
      const resolved = version(release?.version);
      if (requested !== 'latest' && resolved !== version(requested)) throw new Error('Npm version mismatch');
      const digest = integrity(release.dist?.integrity);
      const url = artifactUrl(release.dist?.tarball, 'registry.npmjs.org', `/@google/gemini-cli/-/gemini-cli-${resolved}.tgz`);
      return { ...base, version: resolved, sourceUrl, sourceRevision: release.gitHead || `npm:@google/gemini-cli@${resolved}`,
        integrity: digest, url, format: 'npm' };
    }
    case 'antigravity': {
      const os = platform === 'win32' ? 'windows' : platform;
      const cpu = arch === 'x64' ? 'amd64' : 'arm64';
      const manifestUrl = `${antigravityReleases}/manifests/${os}_${cpu}.json`;
      const pin = requested === 'latest' ? undefined : pins.find(entry => entry.tool === tool
        && entry.platform === platform && entry.arch === arch && entry.version === version(requested));
      const manifest = pin || await json(manifestUrl);
      const resolved = version(manifest?.version);
      if (requested !== 'latest' && resolved !== version(requested)) {
        throw new Error('Historical Antigravity artifact requires a recorded manifest pin');
      }
      const digest = integrity(pin ? pin.integrity : `sha512:${manifest.sha512}`);
      const url = artifactUrl(manifest.url, 'storage.googleapis.com', `/antigravity-public/antigravity-cli/${resolved}-`);
      let sourceUrl = manifestUrl;
      let sourceRevision = resolved;
      if (pin?.integrityOrigin === 'updater-manifest') {
        if (pin.sourceUrl !== manifestUrl || !pin.integrity.startsWith('sha512:')
            || !/^https:\/\/github\.com\/burakdede\/aisw\/actions\/runs\/\d+$/.test(pin.runUrl)) {
          throw new Error('Invalid Antigravity manifest provenance');
        }
      } else if (pin) {
        const object = new URL(url).pathname.slice('/antigravity-public/'.length);
        const metadataUrl = `https://storage.googleapis.com/storage/v1/b/antigravity-public/o/${encodeURIComponent(object)}`;
        if (pin.sourceUrl !== metadataUrl || !/^\d{1,20}$/.test(pin.generation || '') || !pin.integrity.startsWith('sha512:')
            || pin.integrityOrigin !== 'locally-computed-after-generation-size-crc32c-and-official-https') {
          throw new Error('Historical Antigravity pin is missing official generation provenance');
        }
        sourceUrl = metadataUrl;
        sourceRevision = `gcs-generation:${pin.generation}`;
      }
      return { ...base, version: resolved, sourceUrl, sourceRevision, manifestUrl: pin?.generation ? undefined : manifestUrl,
        ...(pin && { generation: pin.generation, integrityOrigin: pin.integrityOrigin, evidenceUrl: pin.runUrl }),
        integrity: digest, url, format: url.endsWith('.exe') ? 'binary' : 'tar' };
    }
    default: throw new Error('Unsupported agent');
  }
}
