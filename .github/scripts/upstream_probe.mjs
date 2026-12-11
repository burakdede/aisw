import { spawn } from 'node:child_process';
import { chmod, copyFile, mkdir, readFile, writeFile } from 'node:fs/promises';
import { join, win32 } from 'node:path';

export function windowsSystemEnvironment(systemRoot) {
  if (!systemRoot || !win32.isAbsolute(systemRoot)) throw new Error('Windows system root is required');
  return { SystemRoot: systemRoot, WINDIR: systemRoot,
    ComSpec: win32.join(systemRoot, 'System32/cmd.exe'), PATHEXT: '.COM;.EXE;.BAT;.CMD' };
}

export function isolatedEnvironment(root, bin, systemRoot = process.env.SystemRoot, home = join(root, 'home')) {
  const env = {
    HOME: home, USERPROFILE: home, USER: 'aisw-probe',
    PATH: process.platform === 'win32' ? `${bin};${systemRoot}\\System32` : `${bin}:/usr/bin:/bin:/usr/sbin:/sbin`,
    TMPDIR: join(root, 'tmp'), TEMP: join(root, 'tmp'), TMP: join(root, 'tmp'),
    AISW_HOME: join(root, 'aisw'), AISW_TEST_USER_HOME: home,
    AISW_KEYRING_TEST_DIR: join(root, 'keyring'),
    CLAUDE_CONFIG_DIR: join(home, '.claude'), CODEX_HOME: join(home, '.codex'),
    GEMINI_CLI_HOME: home, XDG_CONFIG_HOME: join(home, '.config'), XDG_DATA_HOME: join(home, '.local/share'),
    GEMINI_FORCE_ENCRYPTED_FILE_STORAGE: 'false',
    DISABLE_AUTOUPDATER: '1', AGY_CLI_DISABLE_AUTO_UPDATE: 'true',
    CI: '1', NO_COLOR: '1', TERM: 'dumb',
  };
  if (process.platform === 'win32') {
    Object.assign(env, windowsSystemEnvironment(systemRoot));
    env.APPDATA = join(home, 'AppData/Roaming');
    env.LOCALAPPDATA = join(home, 'AppData/Local');
  }
  return env;
}

export function runProcess(command, args, { env, cwd, input = '', timeoutMs = 30_000, maxBytes = 65_536 }) {
  if (!env || !cwd) throw new Error('Explicit isolated environment and working directory are required');
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { env, cwd, detached: process.platform !== 'win32', stdio: ['pipe', 'pipe', 'pipe'] });
    const stdout = [];
    const stderr = [];
    let size = 0;
    let failure;
    const terminate = () => {
      if (!child.pid) return;
      if (process.platform === 'win32') {
        const killer = spawn('taskkill', ['/PID', String(child.pid), '/T', '/F'], { env, stdio: 'ignore' });
        killer.on('error', () => child.kill());
      } else {
        try { process.kill(-child.pid, 'SIGKILL'); }
        catch (error) { if (error.code !== 'ESRCH') child.kill('SIGKILL'); }
      }
    };
    const collect = output => chunk => {
      size += chunk.length;
      if (size > maxBytes) {
        failure = new Error('Probe output exceeded the limit');
        terminate();
      } else output.push(chunk);
    };
    child.stdout.on('data', collect(stdout));
    child.stderr.on('data', collect(stderr));
    const timer = setTimeout(() => { failure = new Error('Probe timed out'); terminate(); }, timeoutMs);
    child.on('error', error => { clearTimeout(timer); reject(error); });
    child.on('close', code => {
      clearTimeout(timer);
      if (failure) reject(failure);
      else resolve({ code, stdout: Buffer.concat(stdout).toString('utf8'), stderr: Buffer.concat(stderr).toString('utf8') });
    });
    child.stdin.on('error', error => { if (error.code !== 'EPIPE') { failure = error; terminate(); } });
    child.stdin.end(input);
  });
}

export function macSandbox(command, args, options) {
  if (process.platform !== 'darwin') throw new Error('macOS sandbox requested on another platform');
  const policy = '(version 1) (allow default) (deny network*) (deny file-read* file-write* (subpath "/Users")) (deny mach-lookup (global-name "com.apple.securityd"))';
  return runProcess('/usr/bin/sandbox-exec', ['-p', policy, command, ...args], options);
}

export function codexReportsKey(result, marker) {
  return result.code === 0 && `${result.stdout}\n${result.stderr}`.split(/\r?\n/).some(line =>
    (line.startsWith('API key configured - ') || line.startsWith('Logged in using an API key - '))
      && line.includes(marker));
}

export async function probeCodex({ aiswBinary, agentBinary, root, execute, backend = 'file', legacyAiswBinary, homeOverride, version }) {
  if (!['file', 'system-keyring'].includes(backend)) throw new Error('Unsupported managed backend');
  if (typeof execute !== 'function') throw new Error('A verified offline sandbox executor is required');
  const bin = join(root, 'bin');
  const home = homeOverride || join(root, 'home');
  await mkdir(bin, { recursive: true, mode: 0o700 });
  await mkdir(join(root, 'tmp'), { recursive: true });
  await mkdir(join(home, '.codex'), { recursive: true });
  const aisw = join(bin, process.platform === 'win32' ? 'aisw.exe' : 'aisw');
  const codex = join(bin, process.platform === 'win32' ? 'codex.exe' : 'codex');
  await copyFile(aiswBinary, aisw);
  await copyFile(agentBinary, codex);
  await chmod(aisw, 0o700);
  await chmod(codex, 0o700);
  const creator = legacyAiswBinary ? join(bin, process.platform === 'win32' ? 'aisw-create.exe' : 'aisw-create') : aisw;
  if (legacyAiswBinary) {
    await copyFile(legacyAiswBinary, creator);
    await chmod(creator, 0o700);
  }
  const env = isolatedEnvironment(root, bin, process.env.SystemRoot, home);
  const options = { env, cwd: home };
  const checks = [];
  const check = (name, passed) => checks.push({ name, status: passed ? 'passed' : 'failed' });
  const aiswCommand = async (args, binary = aisw) => {
    const result = await execute(binary, [...args, '--json'], options);
    if (result.code !== 0) throw new Error(`AISW ${args[0]} failed`);
    return JSON.parse(result.stdout);
  };
  const state = json => json.result ?? json;
  if (version) {
    const installed = await execute(codex, ['--version'], options);
    check('installed-exact-version', installed.code === 0 && installed.stdout.split(/\s+/).includes(version));
  }
  await writeFile(join(home, '.codex/config.toml'), 'cli_auth_credentials_store = "file"\n');
  const sentinel = join(home, '.codex/runtime-sentinel');
  await writeFile(sentinel, 'preserve runtime');
  for (const name of ['a', 'b']) {
    const added = await aiswCommand(['add', 'codex', name, '--api-key', `sk-${name.repeat(7)}-synthetic-${name.repeat(8)}`, '--credential-backend', backend], creator);
    check(`add-${name}`, added.ok !== false);
  }
  for (const name of ['a', 'b', 'a']) {
    await aiswCommand(['use', 'codex', name, '--state-mode', 'shared']);
    const actual = await execute(codex, ['login', 'status'], options);
    check(`upstream-api-key-${name}`, codexReportsKey(actual, name.repeat(5)));
    const status = state(await aiswCommand(['status', '--tool', 'codex']));
    const rows = Array.isArray(status) ? status : status.tools;
    const row = rows.find(item => item.tool === 'codex');
    check(`aisw-live-match-${name}`, row.active_profile === name && row.active_profile_applied === true);
  }
  for (const name of ['a', 'b', 'a']) {
    const exported = await execute(aisw, ['use', 'codex', name, '--state-mode', 'isolated', '--emit-env'], options);
    const profile = join(root, 'aisw/profiles/codex', name);
    check(`isolated-export-${name}`, exported.code === 0 && exported.stdout.includes(`export CODEX_HOME='${profile}'`));
    env.CODEX_HOME = profile;
    const actual = await execute(codex, ['login', 'status'], options);
    check(`isolated-upstream-key-${name}`, codexReportsKey(actual, name.repeat(5)));
    const status = state(await aiswCommand(['status', '--tool', 'codex']));
    const row = (Array.isArray(status) ? status : status.tools).find(item => item.tool === 'codex');
    check(`isolated-live-match-${name}`, row.active_profile === name && row.active_profile_applied === true);
  }
  check('runtime-preserved', await readFile(sentinel, 'utf8') === 'preserve runtime');
  const authPath = join(env.CODEX_HOME, 'auth.json');
  const oldAuth = await readFile(authPath);
  await mkdir(join(root, 'aisw/config.json.tmp'));
  const failed = await execute(aisw, ['use', 'codex', 'b', '--state-mode', 'shared', '--json'], options);
  check('failed-switch-reported', failed.code !== 0);
  check('failed-switch-restored-credentials', (await readFile(authPath)).equals(oldAuth));
  return { tool: 'codex', backend, profileOrigin: legacyAiswBinary ? 'legacy' : 'current', coverage: 'offline-credential-configuration', nativeStore: 'not-tested',
    providerSession: 'not-tested', status: checks.some(item => item.status === 'failed') ? 'failed' : 'passed', checks };
}
