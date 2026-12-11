import { chmod, copyFile, mkdir, readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { acquireGeminiPackage } from './gemini_package.mjs';
import { probeGemini } from './gemini_reader.mjs';
import { offlineExecutor, verifyProbeControls } from './codex_storage_probe.mjs';
import { macSandbox } from './upstream_probe.mjs';
import { resolveAgent } from './upstream_compatibility.mjs';

const versions = ['0.59.0', '0.73.0'];

async function acquire(root) {
  for (const name of ['bin', 'reports', 'home', 'tmp']) await mkdir(join(root, name), { recursive: true, mode: 0o700 });
  const node = join(root, 'bin', process.platform === 'win32' ? 'control-node.exe' : 'control-node');
  await copyFile(process.execPath, node); await chmod(node, 0o700);
  if (process.platform === 'linux') {
    await copyFile(fileURLToPath(new URL('./offline-linux.sh', import.meta.url)), join(root, 'offline-linux.sh'));
    await chmod(join(root, 'offline-linux.sh'), 0o700);
  }
  const artifacts = [];
  for (const version of versions) {
    const spec = await resolveAgent('gemini', version, { platform: process.platform, arch: process.arch });
    const result = await acquireGeminiPackage(spec, join(root, `package-${version}`));
    artifacts.push(result.report);
    await writeFile(join(root, 'reports/artifacts.json'), JSON.stringify(artifacts, null, 2));
  }
}

async function probe(root) {
  const base = { tool: 'gemini', platform: process.platform, arch: process.arch,
    commit: process.env.GITHUB_SHA, fixtureRevision: process.env.GITHUB_SHA, timestamp: new Date().toISOString(),
    runUrl: `https://github.com/${process.env.GITHUB_REPOSITORY}/actions/runs/${process.env.GITHUB_RUN_ID}`,
    providerSession: 'not-tested', nativeStore: 'not-tested' };
  const execute = process.platform === 'darwin' ? macSandbox : offlineExecutor(root);
  const reports = [];
  try { await verifyProbeControls(root, execute, { native: false }); }
  catch {
    await writeFile(join(root, 'reports/gemini.json'), JSON.stringify({ ...base, status: 'failed', reason: 'isolation-control-failure', reports }, null, 2));
    throw new Error('Gemini offline isolation controls failed');
  }
  for (const version of versions) {
    const caseRoot = join(root, `case-${version}`);
    await mkdir(caseRoot, { mode: 0o700 });
    try {
      reports.push(await probeGemini({ root: caseRoot,
        packageRoot: join(root, `package-${version}/node_modules/@google/gemini-cli`), version,
        aiswBinary: process.env.AISW_RELEASE_PROBE_BINARY, execute,
        incompatibleFixture: process.env.AISW_INCOMPATIBLE_FIXTURE === 'true' }));
    } catch (error) {
      const stage = await readFile(join(caseRoot, 'gemini-stage'), 'utf8').catch(error => { if (error.code === 'ENOENT') return undefined; throw error; });
      const knownStages = ['profile-acquire', 'filesystem-setup', 'reader-discovery', 'installed-version', 'aisw-add', 'aisw-use', 'aisw-status',
        'released-reader', 'aisw-verify', 'aisw-rollback', 'complete', 'windows-context', 'windows-root-acl', 'windows-state-preflight',
        'windows-provider-acl', 'windows-lease'];
      reports.push({ version, status: 'failed', reason: error.message === 'Probe timed out' ? 'process-timeout' : 'gemini-probe-error',
        lastStage: knownStages.includes(stage) ? stage : undefined, diagnostic: error.probeDiagnostic });
    }
  }
  const report = { ...base, status: reports.every(row => row.status === 'passed') ? 'passed' : 'failed', networkControl: 'passed', reports };
  await writeFile(join(root, 'reports/gemini.json'), JSON.stringify(report, null, 2));
  if (report.status !== 'passed') process.exitCode = 1;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.env.GITHUB_ACTIONS !== 'true' || process.env.RUNNER_ENVIRONMENT !== 'github-hosted'
      || process.env.AISW_DISPOSABLE_STORE_PROBE !== '1') throw new Error('Gemini experiments require disposable hosted runners');
  const [mode, root] = process.argv.slice(2);
  if (!root || !['acquire', 'probe'].includes(mode)) throw new Error('Expected acquire|probe and a disposable root');
  try { await (mode === 'acquire' ? acquire(root) : probe(root)); }
  catch {
    await writeFile(join(root, 'reports/failure.json'), JSON.stringify({ status: 'failed', reason: `${mode}-failed` }));
    process.exitCode = 1;
  }
}
