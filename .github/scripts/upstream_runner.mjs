import { createHash } from 'node:crypto';
import { chmod, copyFile, cp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { acquireClaudeBinary } from './claude_signature.mjs';
import { acquireGeminiPackage } from './gemini_package.mjs';
import { probeGemini } from './gemini_reader.mjs';
import { downloadArtifact } from './upstream_compatibility.mjs';
import { extractExecutable, offlineExecutor, verifyProbeControls } from './codex_storage_probe.mjs';
import { isolatedEnvironment, macSandbox, probeCodex, runProcess } from './upstream_probe.mjs';
import { probeAgentEnvironment } from './agent_environment_probe.mjs';
import { acquireWindowsProfile } from './windows_probe_profile.mjs';

const toolNames = ['gemini','codex','claude','antigravity'];
const suffix = process.platform === 'win32'?'.exe':'';

export function selectCases(plan,platform,arch,commit) {
  const failures = plan.failures ?? [];
  if (plan.schemaVersion !== 1 || !Array.isArray(failures) || plan.status !== (failures.length ? 'failed' : 'passed')
      || plan.commit !== commit
      || !/^[a-f\d]{40}$/.test(commit || '') || !Array.isArray(plan.cases)) throw new Error('Invalid frozen release plan');
  const onTarget = row=>row.platform === platform && row.arch === arch;
  const cases = plan.cases.filter(onTarget);
  const unresolved = new Set();
  for (const row of failures.filter(onTarget)) {
    if (!toolNames.includes(row.tool) || row.reason !== 'release-resolution-failed' || unresolved.has(row.tool)) {
      throw new Error('Invalid provider resolution failure');
    }
    unresolved.add(row.tool);
  }
  const seen = new Set();
  for (const row of cases) {
    const key = `${row.tool}/${row.version}`;
    if (!toolNames.includes(row.tool) || !/^\d+\.\d+\.\d+$/.test(row.version) || seen.has(key)
        || !row.roles?.length || row.roles.some(role=>!['baseline','latest'].includes(role))) throw new Error('Invalid frozen provider case');
    seen.add(key);
  }
  for (const tool of toolNames) {
    const roles = new Set(cases.filter(row=>row.tool === tool).flatMap(row=>row.roles));
    if (unresolved.has(tool) && !roles.size) continue;
    if (unresolved.has(tool) || !roles.has('baseline') || !roles.has('latest')) throw new Error('A supported provider case is missing');
  }
  return cases.sort((a,b)=>toolNames.indexOf(a.tool)-toolNames.indexOf(b.tool));
}

async function acquire(root,planPath,commit) {
  const plan = JSON.parse(await readFile(planPath,'utf8'));
  const cases = selectCases(plan,process.platform,process.arch,commit);
  for (const name of ['bin','reports','artifacts','home','tmp']) await mkdir(join(root,name),{recursive:true,mode:0o700});
  await writeFile(join(root,'plan.json'),JSON.stringify(plan));
  await cp(dirname(fileURLToPath(import.meta.url)),join(root,'runtime'),{recursive:true});
  for (const name of ['control-node','worker-node']) {
    await copyFile(process.execPath,join(root,'bin',`${name}${suffix}`));
    await chmod(join(root,'bin',`${name}${suffix}`),0o700);
  }
  await copyFile(new URL('./offline-linux.sh',import.meta.url),join(root,'offline-linux.sh'));
  await chmod(join(root,'offline-linux.sh'),0o700);
  const artifacts = [];
  for (const spec of cases) {
    const directory = join(root,'artifacts',`${spec.tool}-${spec.version}`);
    let report;
    if (spec.tool === 'claude') report = (await acquireClaudeBinary(spec,directory)).report;
    else if (spec.tool === 'gemini') report = (await acquireGeminiPackage(spec,directory)).report;
    else {
      await mkdir(directory,{mode:0o700});
      const archive = join(directory,'download');
      const downloaded = await downloadArtifact(spec,archive);
      const binary = join(directory,`${spec.tool}${suffix}`);
      if (spec.format === 'binary') await copyFile(archive,binary);
      else await extractExecutable(archive,binary,spec.tool === 'codex'
        ?new URL(spec.url).pathname.split('/').at(-1).replace(/\.tar\.gz$/,''):'antigravity');
      await chmod(binary,0o700);
      report = {...spec,sha256:downloaded.sha256};
      await rm(archive);
      if (spec.tool === 'antigravity' && process.platform === 'darwin') {
        const signed = await runProcess('/usr/bin/codesign',['--verify','--strict','-R',
          '=anchor apple generic and certificate leaf[subject.OU] = "EQHXZ8M8AV"',binary],
        {env:{PATH:'/usr/bin:/bin'},cwd:directory});
        if (signed.code !== 0) throw new Error('Antigravity signature verification failed');
        report.signatureVerification = 'apple-anchor-and-google-team-EQHXZ8M8AV';
      }
    }
    artifacts.push({...report,roles:spec.roles});
    await writeFile(join(root,'reports/artifacts.json'),JSON.stringify(artifacts,null,2));
  }
}

async function preflight(root) {
  if (process.platform !== 'win32') throw new Error('Profile preflight requires Windows');
  for (const provider of ['gemini','codex','claude']) {
    const path = join(root,`preflight-${provider}`);
    await mkdir(path,{mode:0o700});
    const lease = await acquireWindowsProfile(path,provider);
    try {
      const competing = join(root,`preflight-refusal-${provider}`);
      await mkdir(competing,{mode:0o700});
      let refused = false;
      try {await acquireWindowsProfile(competing,provider);} catch {refused = true;}
      if (!refused) throw new Error('Existing provider state was not protected');
    } finally {await lease.dispose();}
  }
  console.log(JSON.stringify({profilePreflight:'passed',providers:['gemini','codex','claude']}));
}

function executeForPort(port) {
  if (process.platform !== 'darwin') return runProcess;
  const policy = `(version 1) (allow default) (deny network*)
    (allow network-bind (local ip "localhost:*")) (allow network-inbound (local ip "localhost:*"))
    (allow network-outbound (remote ip "localhost:${port}"))
    (deny file-read* file-write* (subpath "/Users"))
    (deny mach-lookup (global-name "com.apple.securityd"))`;
  return (command,args,options)=>runProcess('/usr/bin/sandbox-exec',['-p',policy,command,...args],options);
}

async function worker(root,spec) {
  const caseRoot = join(root,`case-${spec.tool}-${spec.version}`);
  await mkdir(caseRoot,{mode:0o700});
  let lease;
  try {
    if (process.platform === 'win32' && spec.tool !== 'gemini') {
      lease = await acquireWindowsProfile(caseRoot,spec.tool === 'antigravity'?'gemini':spec.tool);
    }
    const directory = join(root,'artifacts',`${spec.tool}-${spec.version}`);
    const binary = join(directory,`${spec.tool === 'claude'?'claude':spec.tool}${suffix}`);
    const aiswBinary = join(root,'bin',`aisw-release${suffix}`);
    if (spec.tool === 'gemini') return await probeGemini({root:caseRoot,version:spec.version,
      packageRoot:join(directory,'node_modules/@google/gemini-cli'),aiswBinary,
      execute:process.platform === 'darwin'?macSandbox:offlineExecutor(root),
      incompatibleFixture:process.env.AISW_INCOMPATIBLE_FIXTURE === 'true'});
    if (spec.tool === 'codex') return await probeCodex({root:caseRoot,version:spec.version,
      agentBinary:binary,aiswBinary,homeOverride:lease?.home,
      execute:process.platform === 'darwin'?macSandbox:offlineExecutor(root)});
    return await probeAgentEnvironment({root:caseRoot,tool:spec.tool,version:spec.version,
      agentBinary:binary,aiswBinary,executeForPort,homeOverride:lease?.home});
  } finally {await lease?.dispose();}
}

async function probe(root,commit) {
  const plan = JSON.parse(await readFile(join(root,'plan.json'),'utf8'));
  const cases = selectCases(plan,process.platform,process.arch,commit);
  const artifacts = JSON.parse(await readFile(join(root,'reports/artifacts.json'),'utf8'));
  const execute = process.platform === 'darwin'?macSandbox:offlineExecutor(root);
  await verifyProbeControls(root,execute,{native:false});
  const aiswSha256 = createHash('sha256').update(await readFile(join(root,'bin',`aisw-release${suffix}`))).digest('hex');
  const reports = [];
  for (const spec of cases) {
    const started = Date.now();
    console.log(JSON.stringify({stage:'provider-case-started',tool:spec.tool,version:spec.version,platform:process.platform,arch:process.arch}));
    let result;
    try {
      if (process.platform === 'linux' && ['claude','antigravity'].includes(spec.tool)) {
        const env = {...isolatedEnvironment(root,join(root,'bin')),AISW_DISPOSABLE_STORE_PROBE:'1',
          GITHUB_ACTIONS:'true',RUNNER_ENVIRONMENT:'github-hosted'};
        const invoked = await runProcess('/usr/bin/sudo',['-n','/usr/bin/unshare','--mount','--net','--fork',
          join(root,'offline-linux.sh'),String(process.getuid()),String(process.getgid()),'--fixture-loopback',
          '/usr/bin/env','-i',...Object.entries(env).map(([name,value])=>`${name}=${value}`),
          join(root,'bin','worker-node'),join(root,'runtime/upstream_runner.mjs'),'worker',root,spec.tool,spec.version],
        {env,cwd:root,timeoutMs:300_000,maxBytes:131_072});
        if (invoked.code !== 0) throw new Error('Isolated provider worker failed');
        result = JSON.parse(await readFile(join(root,`worker-${spec.tool}-${spec.version}.json`),'utf8'));
      } else result = await worker(root,spec);
    } catch (error) {
      result = {status:'failed',reason:error.message === 'Probe timed out'?'process-timeout':'provider-probe-failed',
        diagnostic:error.diagnostic || error.probeDiagnostic};
    }
    reports.push({...spec,...result,artifact:artifacts.find(row=>row.tool === spec.tool && row.version === spec.version)});
    console.log(JSON.stringify({stage:'provider-case-finished',tool:spec.tool,version:spec.version,
      status:result.status,checks:result.checks?.length || 0,durationMs:Date.now()-started}));
    await writeFile(join(root,'reports/compatibility.json'),JSON.stringify({schemaVersion:1,commit,aiswSha256,fixtureRevision:commit,
      platform:process.platform,arch:process.arch,timestamp:new Date().toISOString(),networkControl:'passed',
      runUrl:`https://github.com/${process.env.GITHUB_REPOSITORY}/actions/runs/${process.env.GITHUB_RUN_ID}`,
      nativeStore:{status:'unsupported',reason:'Run the separate credential-store canary; this gate tests upstream file/environment contracts.'},
      providerSession:{status:'unsupported',reason:'Synthetic offline credentials do not certify paid provider accounts.'},
      status:reports.every(row=>row.status === 'passed') && reports.length === cases.length?'passed':'failed',reports},null,2));
  }
  if (reports.some(row=>row.status !== 'passed')) process.exitCode = 1;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [mode,root,first,second] = process.argv.slice(2);
  if (!root || !['acquire','probe','worker','preflight'].includes(mode)) throw new Error('Expected acquire|probe|worker|preflight and disposable root');
  if (mode === 'preflight') await preflight(root);
  else if (mode === 'acquire') await acquire(root,first,second);
  else if (mode === 'probe') await probe(root,first);
  else {
    const result = await worker(root,{tool:first,version:second});
    await writeFile(join(root,`worker-${first}-${second}.json`),JSON.stringify(result));
  }
}
