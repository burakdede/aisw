import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join, resolve } from 'node:path';
import { isolatedEnvironment } from './upstream_probe.mjs';

const [binary, installation] = process.argv.slice(2);
if (!binary || !installation) throw new Error('Expected aisw binary and isolated npm installation directory');
const require = createRequire(resolve(installation, 'package.json'));
const reader = require.resolve('@deepseek-ai/dsh-credentials-local');
const version = '0.3.0-rc.4';
assert.equal(require('@deepseek-ai/dsh-credentials-local/package.json').version, version);
const root = mkdtempSync(join(tmpdir(), 'aisw-deepseek-'));
try {
  const env = isolatedEnvironment(root, join(root, 'bin'));
  for (const dir of [env.HOME, env.TMPDIR, join(root, 'bin')]) mkdirSync(dir);
  env.PATH = [join(resolve(installation), 'node_modules', '.bin'), dirname(process.execPath), env.PATH].join(delimiter);
  const run = (args, environment = env) => execFileSync(resolve(binary), args, {
    cwd: root, env: environment, encoding: 'utf8',
  });
  for (const name of ['work', 'personal']) {
    const home = join(root, name);
    mkdirSync(home);
    writeFileSync(join(home, '.credentials.yaml'), JSON.stringify({
      version: 1,
      records: { 'deepseek-account-platform/default': {
        kind: 'grant', payload: { version: 1, issuer: 'https://platform.deepseek.com', token: 'fixture-' + name },
      } },
    }), { mode: 0o600 });
    const output = run(['add', 'deepseek', name, '--from-live', '--json'], { ...env, DSH_HOME: home });
    assert.equal(JSON.parse(output).ok, true);
    assert.ok(!output.includes('fixture-'));
  }
  const key = run(['add', 'deepseek', 'api', '--from-env', '--json'], { ...env, DEEPSEEK_API_KEY: 'fixture-key' });
  assert.equal(JSON.parse(key).result.auth_method, 'api_key');
  assert.ok(!key.includes('fixture-key'));
  for (const name of ['work', 'personal', 'api', 'work']) {
    const lines = run(['use', 'deepseek', name, '--emit-env']).trim();
    const home = name === 'api' ? join(env.HOME, '.dsh-aisw', name) : join(root, name);
    assert.equal(lines, "export DSH_HOME='" + home + "'");
    // Run each read in a fresh process. Let Harness resolve the file and decode the record.
    const result = execFileSync(process.execPath, ['-e', `
      const { parseCredentialsDocument, resolveSpec } = require(process.argv[1]);
      const { filename } = resolveSpec({});
      const data = parseCredentialsDocument(require('node:fs').readFileSync(filename, 'utf8'), filename);
      const grant = data.records.get('deepseek-account-platform/default');
      if (process.argv[2] === 'api') {
        if (grant || data.refs.get('DEEPSEEK_API_KEY') !== 'fixture-key') process.exit(1);
      } else if (data.refs.has('DEEPSEEK_API_KEY') || grant.kind !== 'grant' || grant.payload.token !== 'fixture-' + process.argv[2]) process.exit(1);
      console.log('matched');
    `, reader, name], { cwd: root, env: { ...env, DSH_HOME: lines.slice("export DSH_HOME='".length, -1) }, encoding: 'utf8' });
    assert.equal(result.trim(), 'matched');
  }
  console.log(`Harness ${version} resolved synthetic browser A → browser B → API key → browser A. No online account check.`);
} finally {
  rmSync(root, { recursive: true, force: true });
}
