import assert from 'node:assert/strict';
import { mkdtemp, readFile, readdir, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { verifyClaudeManifest } from './claude_signature.mjs';

const fixture = name => readFile(new URL(`./fixtures/claude/${name}`, import.meta.url));

test('official Claude signature authenticates exact bytes and rejects tampering', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aisw-claude-signature-test-'));
  try {
    const manifest = await fixture('manifest-2.1.266.json');
    const signature = await fixture('manifest-2.1.266.json.sig');
    const key = await fixture('claude-code.asc');
    const checksum = JSON.parse(manifest).platforms['linux-x64'].checksum;
    const spec = { tool: 'claude', version: '2.1.266', platform: 'linux', arch: 'x64', integrity: `sha256:${checksum}` };
    const result = await verifyClaudeManifest({ spec, manifest, signature, key, root });
    assert.equal(result.fingerprint, '31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE');
    assert.equal(result.status, 'verified');
    await assert.rejects(verifyClaudeManifest({ spec, manifest: Buffer.concat([manifest, Buffer.from('\n')]), signature, key, root }), /signature/);
    await assert.rejects(verifyClaudeManifest({ spec: { ...spec, integrity: `sha256:${'0'.repeat(64)}` }, manifest, signature, key, root }), /artifact/);
    await assert.rejects(verifyClaudeManifest({ spec, manifest, signature, key: Buffer.from('not a public key'), root }), /key/);
    assert.deepEqual(await readdir(root), []);
  } finally { await rm(root, { force: true, recursive: true }); }
});
