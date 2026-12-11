import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { inspectGeminiConfiguration, prepareGeminiReaders, probeGemini } from './gemini_reader.mjs';

const bindings = 'import {loadSettings} from "./settings.js"; import {Storage} from "./core.js";';
const core = 'export class Storage {}\nasync function fetchCachedCredentialsList() { return ["fixture"]; }\n';

test('real Gemini switching cannot start without an offline executor', async () => {
  await assert.rejects(probeGemini({}), /offline sandbox/);
});

async function fixture(run) {
  const root = await mkdtemp(join(tmpdir(), 'aisw-gemini-reader-test-'));
  const pkg = join(root, 'package');
  const bundle = join(pkg, 'bundle');
  try {
    await mkdir(bundle, { recursive: true });
    await writeFile(join(bundle, 'gemini.js'), 'const {main}=await import("./main.js");');
    await writeFile(join(bundle, 'main.js'), bindings);
    await writeFile(join(bundle, 'settings.js'), 'export function loadSettings() {}');
    await writeFile(join(bundle, 'core.js'), core);
    await run({ root, pkg, bundle });
  } finally { await rm(root, { recursive: true, force: true }); }
}

test('reader discovery preserves released source and adds only one export', async () => {
  await fixture(async ({ pkg, bundle }) => {
    const before = await readdir(bundle);
    const reader = await prepareGeminiReaders(pkg);
    try {
      assert.equal(await readFile(reader.credentialReader, 'utf8'), core + '\nexport {fetchCachedCredentialsList as aiswFetchCachedCredentialsList};\n');
      assert.equal(await readFile(join(bundle, 'core.js'), 'utf8'), core);
      assert.equal(reader.settings.name, 'loadSettings');
      assert.equal(reader.storage.name, 'Storage');
      assert.notEqual(reader.provenance.originalModuleSha256, reader.provenance.instrumentedModuleSha256);
    } finally { await reader.dispose(); }
    assert.deepEqual(await readdir(bundle), before);
  });
});

test('discovery rejects missing or ambiguous bindings and credentials functions', async () => {
  for (const main of [bindings + bindings, 'import {Storage} from "./core.js";']) {
    await fixture(async ({ pkg, bundle }) => {
      await writeFile(join(bundle, 'main.js'), main);
      await assert.rejects(prepareGeminiReaders(pkg), /binding/);
      assert(!(await readdir(bundle)).some(name => name.startsWith('aisw-cache-reader-')));
    });
  }
  await fixture(async ({ pkg, bundle }) => {
    await writeFile(join(bundle, 'core.js'), 'export class Storage {}');
    await assert.rejects(prepareGeminiReaders(pkg), /missing or ambiguous/);
  });
});

test('reader paths cannot escape the verified package lexically or through links', async () => {
  await fixture(async ({ root, pkg, bundle }) => {
    await writeFile(join(root, 'outside.js'), core);
    await writeFile(join(bundle, 'main.js'), 'import {loadSettings} from "./settings.js"; import {Storage} from "../../outside.js";');
    await assert.rejects(prepareGeminiReaders(pkg), /escapes/);
    if (process.platform !== 'win32') {
      await writeFile(join(bundle, 'main.js'), bindings);
      await rm(join(bundle, 'core.js'));
      await symlink(join(root, 'outside.js'), join(bundle, 'core.js'));
      await assert.rejects(prepareGeminiReaders(pkg), /escapes/);
    }
  });
});

test('cleanup removes its module even when original-source mutation is detected', async () => {
  await fixture(async ({ pkg, bundle }) => {
    const reader = await prepareGeminiReaders(pkg);
    await writeFile(join(bundle, 'core.js'), core + '// changed fixture\n');
    await assert.rejects(reader.dispose(), /changed during/);
    assert(!(await readdir(bundle)).some(name => name.startsWith('aisw-cache-reader-')));
  });
});

test('reader execution requires isolation and rejects missing, ambiguous or malformed results', async () => {
  await assert.rejects(inspectGeminiConfiguration({}), /offline sandbox/);
  await fixture(async ({ root, pkg, bundle }) => {
    const readers = await prepareGeminiReaders(pkg);
    const prefix = 'AISW_GEMINI_READER_RESULT:';
    const result = { keySelected: true, authTypeMatched: true, authTypeRecognized: true, authPathMatched: true, oauthSelected: null };
    try {
      for (const stdout of ['', prefix + JSON.stringify({ ...result, keySelected: 'true' }), `${prefix}${JSON.stringify(result)}\n${prefix}${JSON.stringify(result)}`]) {
        await assert.rejects(inspectGeminiConfiguration({ readers, root, nodeBinary: 'fixture',
          execute: async () => ({ code: 0, stdout, stderr: '' }), env: { HOME: root }, cwd: root, expectedApiKey: 'fixture-key' }));
      }
      const read = await inspectGeminiConfiguration({ readers, root, nodeBinary: 'fixture',
        execute: async () => ({ code: 0, stdout: `unrelated-output\n${prefix}${JSON.stringify(result)}`, stderr: '' }),
        env: { HOME: root }, cwd: root, expectedApiKey: 'fixture-key' });
      assert.deepEqual(read, result);
      assert(!(await readdir(root)).some(name => name.startsWith('gemini-reader-')));
      assert.equal(await readFile(join(bundle, 'core.js'), 'utf8'), core);
    } finally { await readers.dispose(); }
  });
});
