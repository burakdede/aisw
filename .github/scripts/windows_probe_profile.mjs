import { randomUUID } from 'node:crypto';
import { basename, dirname, isAbsolute, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { mkdir } from 'node:fs/promises';
import { runProcess, windowsSystemEnvironment } from './upstream_probe.mjs';

export async function acquireWindowsProfile(root, provider = 'gemini') {
  if (!['gemini', 'claude', 'codex'].includes(provider)) throw new Error('Unsupported profile provider');
  if (process.platform !== 'win32' || process.env.GITHUB_ACTIONS !== 'true'
      || process.env.RUNNER_ENVIRONMENT !== 'github-hosted') {
    throw new Error('Windows profile fixtures require a disposable GitHub-hosted runner');
  }
  const systemRoot = process.env.SystemRoot;
  if (!systemRoot) throw new Error('Windows system root is required');
  const powershell = process.env.AISW_PROFILE_POWERSHELL;
  if (!powershell || !isAbsolute(powershell) || basename(powershell).toLowerCase() !== 'pwsh.exe') {
    throw new Error('The hosted PowerShell executable must be recorded before profile probes');
  }
  const script = fileURLToPath(new URL('./windows_probe_profile.ps1', import.meta.url));
  const leaseId = randomUUID();
  const temporary = join(root, 'profile-adapter-tmp');
  for (const path of [temporary, join(temporary, 'Roaming'), join(temporary, 'Local')]) await mkdir(path, { mode: 0o700 });
  const invoke = async action => {
    const result = await runProcess(powershell, ['-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', script,
      '-Action', action, '-Root', root, '-LeaseId', leaseId, '-Provider', provider], {
      env: { ...windowsSystemEnvironment(systemRoot), PATH: join(systemRoot, 'System32'), TEMP: temporary, TMP: temporary,
        USERPROFILE: process.env.USERPROFILE, APPDATA: join(temporary, 'Roaming'), LOCALAPPDATA: join(temporary, 'Local'),
        ProgramFiles: process.env.ProgramFiles, ProgramData: process.env.ProgramData,
        PSModulePath: join(dirname(powershell), 'Modules'), POWERSHELL_TELEMETRY_OPTOUT: '1', POWERSHELL_UPDATECHECK: 'Off',
        GITHUB_ACTIONS: 'true', RUNNER_ENVIRONMENT: 'github-hosted',
        GITHUB_RUN_ID: process.env.GITHUB_RUN_ID, GITHUB_RUN_ATTEMPT: process.env.GITHUB_RUN_ATTEMPT },
      cwd: root, timeoutMs: 30_000, maxBytes: 16_384,
    });
    if (result.code !== 0) throw new Error(`Disposable Windows profile ${action} failed`);
    return result.stdout;
  };
  const profile = JSON.parse((await invoke('acquire')).trim());
  if (typeof profile.home !== 'string' || !/^[A-Za-z]:\\/.test(profile.home) || !Number.isInteger(profile.engineMajor) || profile.engineMajor < 7
      || profile.isolation !== 'disposable-hosted-os-profile-private-provider-directory') {
    throw new Error('Invalid disposable Windows profile response');
  }
  return { ...profile, async dispose() { await invoke('release'); } };
}
