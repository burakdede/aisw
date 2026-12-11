import { randomUUID } from 'node:crypto';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { mkdir } from 'node:fs/promises';
import { runProcess, windowsSystemEnvironment } from './upstream_probe.mjs';

export async function acquireWindowsProfile(root) {
  if (process.platform !== 'win32' || process.env.GITHUB_ACTIONS !== 'true'
      || process.env.RUNNER_ENVIRONMENT !== 'github-hosted') {
    throw new Error('Windows profile fixtures require a disposable GitHub-hosted runner');
  }
  const systemRoot = process.env.SystemRoot;
  if (!systemRoot) throw new Error('Windows system root is required');
  const powershell = join(systemRoot, 'System32/WindowsPowerShell/v1.0/powershell.exe');
  const script = fileURLToPath(new URL('./windows_probe_profile.ps1', import.meta.url));
  const leaseId = randomUUID();
  const temporary = join(root, 'profile-adapter-tmp');
  await mkdir(temporary, { mode: 0o700 });
  const invoke = async action => {
    const result = await runProcess(powershell, ['-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', script,
      '-Action', action, '-Root', root, '-LeaseId', leaseId], {
      env: { ...windowsSystemEnvironment(systemRoot), PATH: join(systemRoot, 'System32'), TEMP: temporary, TMP: temporary,
        GITHUB_ACTIONS: 'true', RUNNER_ENVIRONMENT: 'github-hosted',
        GITHUB_RUN_ID: process.env.GITHUB_RUN_ID, GITHUB_RUN_ATTEMPT: process.env.GITHUB_RUN_ATTEMPT },
      cwd: root, timeoutMs: 30_000, maxBytes: 16_384,
    });
    if (result.code !== 0) throw new Error(`Disposable Windows profile ${action} failed`);
    return result.stdout;
  };
  const profile = JSON.parse((await invoke('acquire')).trim());
  if (typeof profile.home !== 'string' || !/^[A-Za-z]:\\/.test(profile.home)
      || profile.isolation !== 'disposable-hosted-os-profile-private-provider-directory') {
    throw new Error('Invalid disposable Windows profile response');
  }
  return { ...profile, async dispose() { await invoke('release'); } };
}
