import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { once } from 'node:events';
import test from 'node:test';
import {
  resolveAgent,
  distinctVersions,
  verifyIntegrity,
  fetchMetadata,
} from './upstream_compatibility.mjs';

const sha256 = 'a'.repeat(64);
const sha512 = 'b'.repeat(128);
const target = { platform: 'linux', arch: 'x64' };
const release = { tag_name: 'v1.2.3', prerelease: false, draft: false };

function metadata(...values) {
  return async () => {
    assert.ok(values.length, 'unexpected metadata request');
    const value = values.shift();
    if (value instanceof Error) throw value;
    return value;
  };
}

test('Claude resolves an exact stable release and platform manifest checksum', async () => {
  const result = await resolveAgent('claude', 'latest', target, {
    json: metadata(release, { platforms: { 'linux-x64': { checksum: sha256 } } }),
  });
  assert.equal(result.version, '1.2.3');
  assert.equal(result.integrity, `sha256:${sha256}`);
  assert.equal(result.url, 'https://downloads.claude.ai/claude-code-releases/1.2.3/linux-x64/claude');
  assert.equal(result.signatureUrl, `${result.manifestUrl}.sig`);
});

test('Codex selects only the matching official CLI release asset', async () => {
  const result = await resolveAgent('codex', 'latest', target, {
    json: metadata({ ...release, tag_name: 'rust-v1.2.3', assets: [
      { name: 'codex-app-server-x86_64-unknown-linux-musl.tar.gz' },
      { name: 'codex-x86_64-unknown-linux-musl.tar.gz', digest: `sha256:${sha256}`,
        browser_download_url: 'https://github.com/openai/codex/releases/download/rust-v1.2.3/codex-x86_64-unknown-linux-musl.tar.gz' },
    ] }),
  });
  assert.equal(result.version, '1.2.3');
  assert.equal(result.integrity, `sha256:${sha256}`);
});

test('Gemini freezes stable npm version, source revision and package integrity', async () => {
  const integrity = `sha512-${Buffer.alloc(64).toString('base64')}`;
  const result = await resolveAgent('gemini', 'latest', target, { json: metadata({
    version: '1.2.3', gitHead: 'c'.repeat(40),
    dist: { integrity, tarball: 'https://registry.npmjs.org/@google/gemini-cli/-/gemini-cli-1.2.3.tgz' },
  }) });
  assert.equal(result.sourceRevision, 'c'.repeat(40));
  assert.equal(result.integrity, integrity);
  assert.equal(result.format, 'npm');
});

test('Antigravity uses the official platform manifest without guessing a release URL', async () => {
  const result = await resolveAgent('antigravity', 'latest', target, { json: metadata({
    version: '1.2.3', sha512,
    url: 'https://storage.googleapis.com/antigravity-public/antigravity-cli/1.2.3-123/linux-x64/cli_linux_amd64.tar.gz',
  }) });
  assert.match(result.manifestUrl, /manifests\/linux_amd64\.json$/);
  assert.equal(result.integrity, `sha512:${sha512}`);
});

test('an unavailable Antigravity historical version requires a recorded artifact pin', async () => {
  await assert.rejects(resolveAgent('antigravity', '1.1.0', target, { json: metadata({
    version: '1.2.3', sha512,
    url: 'https://storage.googleapis.com/antigravity-public/antigravity-cli/1.2.3-123/linux/cli.tar.gz',
  }) }), /historical.*pin/i);
});

test('stable selection rejects prereleases, drafts and mismatched versions', async () => {
  for (const invalid of [{ ...release, prerelease: true }, { ...release, draft: true },
    { ...release, tag_name: 'v1.2.3-beta' }, { ...release, tag_name: 'v2.0.0' }]) {
    await assert.rejects(resolveAgent('claude', '1.2.3', target, { json: metadata(invalid) }));
  }
  await assert.rejects(resolveAgent('claude', '../secret', target), /version/i);
});

test('missing platform artifacts and malformed checksum metadata fail closed', async () => {
  await assert.rejects(resolveAgent('claude', 'latest', target, { json: metadata(release, {}) }), /platform/i);
  await assert.rejects(resolveAgent('codex', 'latest', target, { json: metadata({ ...release, assets: [] }) }), /artifact/i);
  await assert.rejects(resolveAgent('gemini', 'latest', target, { json: metadata({ version: '1.2.3', dist: {} }) }), /integrity|artifact/i);
  await assert.rejects(resolveAgent('antigravity', 'latest', target, { json: metadata({ version: '1.2.3', sha512: 'wrong', url: 'https://example.com/cli.tar.gz' }) }));
  await assert.rejects(resolveAgent('claude', 'latest', { platform: 'linux', arch: 'ia32' }), /platform/i);
});

test('package metadata cannot redirect acquisition to an untrusted host or package', async () => {
  for (const url of ['http://registry.npmjs.org/pkg.tgz', 'https://registry.npmjs.org.evil.test/pkg.tgz',
    'https://registry.npmjs.org/@attacker/cli/-/cli.tgz']) {
    await assert.rejects(resolveAgent('gemini', 'latest', target, { json: metadata({
      version: '1.2.3', dist: { integrity: `sha512-${Buffer.alloc(64).toString('base64')}`, tarball: url },
    }) }), /artifact/i);
  }
});

test('integrity checks accept exact bytes and reject corrupt downloads', () => {
  const bytes = Buffer.from('synthetic artifact');
  for (const algorithm of ['sha256', 'sha512']) {
    const digest = createHash(algorithm).update(bytes).digest('hex');
    verifyIntegrity(bytes, `${algorithm}:${digest}`);
    assert.throws(() => verifyIntegrity(Buffer.from('corrupt'), `${algorithm}:${digest}`), /integrity/i);
  }
  verifyIntegrity(bytes, `sha512-${createHash('sha512').update(bytes).digest('base64')}`);
  assert.throws(() => verifyIntegrity(bytes, 'md5:abc'), /integrity/i);
});

test('baseline/latest deduplication retains both evidence roles', () => {
  assert.deepEqual(distinctVersions('v1.2.3', '1.2.3'), [{ version: '1.2.3', roles: ['baseline', 'latest'] }]);
  assert.equal(distinctVersions('rust-v1.2.3', '1.2.4').length, 2);
});

test('metadata failures propagate without silently skipping a tool', async () => {
  await assert.rejects(resolveAgent('claude', 'latest', target, { json: metadata(new Error('download failed')) }), /download failed/);
});

test('metadata fetch rejects HTTP failures, malformed JSON, oversized bodies and timeouts', async () => {
  const server = createServer((request, response) => {
    if (request.url === '/slow') return;
    if (request.url === '/fail') response.writeHead(503);
    response.end(request.url === '/json' ? '{}' : 'invalid JSON payload');
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const url = `http://127.0.0.1:${server.address().port}`;
  try {
    assert.deepEqual(await fetchMetadata(`${url}/json`), {});
    await assert.rejects(fetchMetadata(`${url}/fail`), /503/);
    await assert.rejects(fetchMetadata(`${url}/bad`), /JSON/i);
    await assert.rejects(fetchMetadata(`${url}/bad`, { maxBytes: 4 }), /size/i);
    await assert.rejects(fetchMetadata(`${url}/slow`, { timeoutMs: 20 }), /timeout|abort/i);
  } finally {
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
});

test('artifact downloads verify bytes before publishing and remove failed partial files', async () => {
  const { mkdtemp, readFile, readdir, rm } = await import('node:fs/promises');
  const { tmpdir } = await import('node:os');
  const { join } = await import('node:path');
  const { downloadArtifact } = await import('./upstream_compatibility.mjs');
  const root = await mkdtemp(join(tmpdir(), 'aisw-artifact-test-'));
  const bytes = Buffer.from('synthetic official artifact');
  const digest = createHash('sha256').update(bytes).digest('hex');
  const spec = { tool: 'codex', version: '1.2.3', integrity: `sha256:${digest}`,
    url: 'https://github.com/openai/codex/releases/download/rust-v1.2.3/codex.tar.gz' };
  const fetchArtifact = async () => new Response(bytes);
  try {
    const result = await downloadArtifact(spec, join(root, 'artifact'), { fetchArtifact });
    assert.equal(result.sha256, digest);
    assert.deepEqual(await readFile(result.path), bytes);
    for (const [file, settings] of [
      ['corrupt', { fetchArtifact: async () => new Response('corrupt') }],
      ['oversize', { fetchArtifact, maxBytes: 2 }],
      ['http', { fetchArtifact: async () => new Response('', { status: 503 }) }],
      ['redirect', { fetchArtifact: async () => new Response('', { status: 302, headers: { location: 'https://evil.test/payload' } }) }],
    ]) {
      await assert.rejects(downloadArtifact(spec, join(root, file), settings));
      assert.deepEqual(await readdir(root), ['artifact']);
    }
  } finally { await rm(root, { recursive: true, force: true }); }
});

test('historical Antigravity pins replay exact reviewed artifact metadata', async () => {
  const pin = { tool: 'antigravity', ...target, version: '1.1.0', integrity: `sha512:${sha512}`,
    url: 'https://storage.googleapis.com/antigravity-public/antigravity-cli/1.1.0-123/linux/cli.tar.gz',
    sourceUrl: 'https://storage.googleapis.com/storage/v1/b/antigravity-public/o/antigravity-cli%2F1.1.0-123%2Flinux%2Fcli.tar.gz',
    generation: '123456789', integrityOrigin: 'locally-computed-after-generation-size-crc32c-and-official-https' };
  const result = await resolveAgent('antigravity', '1.1.0', target, {
    json: async () => { throw new Error('must not fetch mutable latest metadata'); }, pins: [pin],
  });
  assert.equal(result.version, '1.1.0');
  assert.equal(result.url, pin.url);
  assert.equal(result.sourceUrl, pin.sourceUrl);
  assert.equal(result.sourceRevision, `gcs-generation:${pin.generation}`);
  assert.equal(result.manifestUrl, undefined);
  await assert.rejects(resolveAgent('antigravity', '1.1.0', target, { pins: [{ ...pin, url: 'https://evil.test/payload' }] }), /artifact/i);
  for (const change of [{ sourceUrl: 'https://example.com/manifest' }, { generation: undefined }, { integrityOrigin: 'official-signed-manifest' }]) {
    await assert.rejects(resolveAgent('antigravity', '1.1.0', target, { pins: [{ ...pin, ...change }] }), /provenance/);
  }
});

test('npm version provenance does not invent an unobserved Git tag', async () => {
  const result = await resolveAgent('gemini', 'latest', target, { json: metadata({
    version: '1.2.3', dist: { integrity: `sha512-${Buffer.alloc(64).toString('base64')}`,
      tarball: 'https://registry.npmjs.org/@google/gemini-cli/-/gemini-cli-1.2.3.tgz' },
  }) });
  assert.equal(result.sourceRevision, 'npm:@google/gemini-cli@1.2.3');
});

test('recorded Antigravity baseline covers every release target with honest provenance', async () => {
  const { readFile } = await import('node:fs/promises');
  const recorded = JSON.parse(await readFile(new URL('./fixtures/antigravity_artifact_pins.json', import.meta.url), 'utf8'));
  const pins = recorded.filter(pin => pin.version === '1.1.28');
  assert.deepEqual(pins.map(pin => `${pin.platform}-${pin.arch}`).sort(), ['darwin-arm64', 'darwin-x64', 'linux-arm64', 'linux-x64', 'win32-x64']);
  for (const pin of pins) {
    assert.equal(pin.metadata.generation, pin.generation);
    assert.equal(Number(pin.metadata.size), pin.size);
    assert.equal(pin.metadata.crc32c, pin.crc32c);
    assert.equal(new URL(pin.url).pathname, `/antigravity-public/${pin.metadata.name}`);
    assert.match(pin.sha256, /^[a-f\d]{64}$/);
    const result = await resolveAgent('antigravity', '1.1.28', pin, {
      pins, json: async () => { throw new Error('must not fetch mutable metadata for the baseline'); },
    });
    assert.equal(result.integrity, pin.integrity);
    assert.equal(result.sourceUrl, pin.sourceUrl);
    assert.equal(result.sourceRevision, `gcs-generation:${pin.generation}`);
  }
});

test('recorded updater pins require the target manifest, SHA-512 and source run', async () => {
  const pin = {tool:'antigravity', ...target, version:'1.5.29', integrity:'sha512:'+sha512,
    url:'https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.29-123/linux-x64/cli.tar.gz',
    sourceUrl:'https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/linux_amd64.json',
    integrityOrigin:'updater-manifest',runUrl:'https://github.com/burakdede/aisw/actions/runs/1'};
  for (const change of [{sourceUrl:'https://example.com'}, {integrity:'sha256:'+sha256}, {runUrl:undefined}]) {
    await assert.rejects(resolveAgent('antigravity',pin.version,target,{pins:[{...pin,...change}]}),/provenance/);
  }
});
