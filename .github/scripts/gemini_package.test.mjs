import assert from 'node:assert/strict';
import test from 'node:test';
import { validateGeminiLock } from './gemini_package.mjs';

const spec = { tool: 'gemini', version: '0.73.0', url: 'https://registry.npmjs.org/@google/gemini-cli/-/gemini-cli-0.73.0.tgz', integrity: `sha512-${Buffer.alloc(64, 1).toString('base64')}` };
const lock = () => ({ lockfileVersion: 3, packages: {
  '': { dependencies: { '@google/gemini-cli': spec.version } },
  'node_modules/@google/gemini-cli': { version: spec.version, resolved: spec.url, integrity: spec.integrity },
  'node_modules/example': { version: '1.0.0', resolved: 'https://registry.npmjs.org/example/-/example-1.0.0.tgz', integrity: spec.integrity, optional: true },
} });

test('Gemini lock retains the exact frozen root and registry dependency provenance', () => {
  const result = validateGeminiLock(lock(), spec);
  assert.equal(result.length, 2);
  assert.equal(result[0].integrity, spec.integrity);
});

test('Gemini installation rejects changed roots, unaudited sources and malformed locks', () => {
  for (const mutate of [
    value => { value.lockfileVersion = 2; },
    value => { value.packages['node_modules/@google/gemini-cli'].integrity = `sha512-${Buffer.alloc(64, 2).toString('base64')}`; },
    value => { value.packages['node_modules/@google/gemini-cli'].version = '0.74.0'; },
    value => { value.packages[''].dependencies.extra = 'latest'; },
    value => { value.packages['node_modules/example'].resolved = 'https://example.com/package.tgz'; },
    value => { value.packages['node_modules/example'].resolved = 'https://registry.npmjs.org/package.tgz?token=secret'; },
    value => { value.packages['node_modules/example'].integrity = 'sha512-broken'; },
    value => { value.packages['node_modules/example'].link = true; },
    value => { value.packages['../escape'] = value.packages['node_modules/example']; },
  ]) {
    const value = lock(); mutate(value);
    assert.throws(() => validateGeminiLock(value, spec));
  }
});
