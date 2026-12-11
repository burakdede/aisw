import { createHash } from 'node:crypto';
import { chmod, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { runProcess } from './upstream_probe.mjs';
import { downloadArtifact } from './upstream_compatibility.mjs';

const fingerprint = '31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE';

async function officialBytes(url) {
  const response = await fetch(url, { signal: AbortSignal.timeout(30_000), redirect: 'error' });
  if (!response.ok || !response.body) throw new Error('Claude signature acquisition failed');
  const chunks = [];
  let size = 0;
  for await (const chunk of response.body) {
    size += chunk.length;
    if (size > 1_000_000) throw new Error('Claude signature input exceeds the limit');
    chunks.push(chunk);
  }
  return Buffer.concat(chunks);
}

export async function acquireClaudeBinary(spec, directory) {
  if (spec.tool !== 'claude' || !/^\d+\.\d+\.\d+$/.test(spec.version)) throw new Error('Expected an exact Claude release');
  await mkdir(directory, { mode: 0o700 });
  const manifestUrl = `https://downloads.claude.ai/claude-code-releases/${spec.version}/manifest.json`;
  const [manifest, signature, key] = await Promise.all([officialBytes(manifestUrl),
    officialBytes(`${manifestUrl}.sig`), officialBytes('https://downloads.claude.ai/keys/claude-code.asc')]);
  const verification = await verifyClaudeManifest({ spec, manifest, signature, key, root: directory });
  for (const [name, value] of [['manifest.json', manifest], ['manifest.json.sig', signature], ['claude-code.asc', key]]) {
    await writeFile(join(directory, name), value, { mode: 0o600, flag: 'wx' });
  }
  const binary = join(directory, spec.platform === 'win32' ? 'claude.exe' : 'claude');
  const artifact = await downloadArtifact(spec, binary);
  await chmod(binary, 0o700);
  const report = { ...spec, sha256: artifact.sha256, signatureVerification: verification };
  await writeFile(join(directory, 'artifact.json'), JSON.stringify(report, null, 2), { mode: 0o600 });
  return { binary, report };
}

export async function verifyClaudeManifest({ spec, manifest, signature, key, root }) {
  if ([manifest, signature, key].some(value => !Buffer.isBuffer(value) || value.length === 0 || value.length > 1_000_000)) {
    throw new Error('Claude signature inputs must be bounded bytes');
  }
  const home = await mkdtemp(join(root, 'claude-gpg-'));
  try {
    for (const [name, value] of [['key.asc', key], ['manifest.json', manifest], ['manifest.json.sig', signature]]) {
      await writeFile(join(home, name), value, { mode: 0o600, flag: 'wx' });
    }
    const env = { HOME: home, GNUPGHOME: home, PATH: process.env.PATH, LC_ALL: 'C' };
    if (process.platform === 'win32') {
      env.SystemRoot = process.env.SystemRoot;
      env.WINDIR = process.env.SystemRoot;
    }
    const invoke = args => runProcess('gpg', ['--no-options', '--homedir', home, '--batch', '--no-tty', '--no-autostart', '--no-auto-key-retrieve', ...args],
      { env, cwd: home, timeoutMs: 30_000, maxBytes: 65_536 });
    const shown = await invoke(['--with-colons', '--import-options', 'show-only', '--import', join(home, 'key.asc')]);
    const primary = [];
    let expectingPrimary = false;
    for (const row of shown.stdout.split(/\r?\n/)) {
      const fields = row.split(':');
      if (fields[0] === 'pub') expectingPrimary = true;
      else if (fields[0] === 'sub') expectingPrimary = false;
      else if (fields[0] === 'fpr' && expectingPrimary) {
        primary.push(fields[9]); expectingPrimary = false;
      }
    }
    if (shown.code !== 0 || primary.length !== 1 || primary[0] !== fingerprint) {
      throw Object.assign(new Error('Claude signing key fingerprint does not match the official pin'), {
        diagnostic: { stage: 'signing-key-inspection', exitCode: shown.code, primaryFingerprints: primary,
          message: shown.stderr.split(home).join('<gpg-home>').slice(0, 1000) },
      });
    }
    const keyring = join(home, 'release-key.gpg');
    if ((await invoke(['--dearmor', '--output', keyring, join(home, 'key.asc')])).code !== 0) throw new Error('Claude signing key conversion failed');
    const verified = await invoke(['--no-default-keyring', '--keyring', keyring, '--status-fd', '1',
      '--verify', join(home, 'manifest.json.sig'), join(home, 'manifest.json')]);
    const statuses = verified.stdout.split(/\r?\n/).filter(row => row.startsWith('[GNUPG:] ')).map(row => row.slice(9).split(' '));
    const valid = statuses.filter(row => row[0] === 'VALIDSIG');
    if (verified.code !== 0 || valid.length !== 1 || ![valid[0][1], valid[0].at(-1)].includes(fingerprint)
        || statuses.some(row => ['BADSIG', 'ERRSIG', 'EXPSIG', 'EXPKEYSIG', 'REVKEYSIG', 'KEYREVOKED', 'NO_PUBKEY', 'NODATA'].includes(row[0]))) {
      throw new Error('Claude manifest signature verification failed');
    }
    const parsed = JSON.parse(manifest);
    const entry = parsed.platforms?.[`${spec.platform}-${spec.arch}`];
    if (spec.tool !== 'claude' || parsed.version !== spec.version || !entry
        || `sha256:${entry.checksum}` !== spec.integrity) {
      throw new Error('Signed Claude manifest does not match the frozen artifact');
    }
    return { status: 'verified', fingerprint, manifestSha256: createHash('sha256').update(manifest).digest('hex'),
      signatureSha256: createHash('sha256').update(signature).digest('hex'), keySha256: createHash('sha256').update(key).digest('hex'),
      documentation: 'https://code.claude.com/docs/en/setup#verify-the-manifest-signature' };
  } finally { await rm(home, { force: true, recursive: true }); }
}
