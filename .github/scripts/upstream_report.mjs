import { appendFile, readFile, readdir, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const tools = new Set(['claude','codex','gemini','antigravity']);
const evidenceGaps = new Set(['missing-report','duplicate-report']);
const key = row=>`${row.tool}/${row.version}/${row.platform}/${row.arch}`;

export function aggregateReports(plan,reports) {
  if (plan.schemaVersion !== 1 || !/^[a-f\d]{40}$/.test(plan.commit || '') || !Array.isArray(plan.cases)) throw new Error('Invalid frozen plan');
  const cases = plan.cases.map(spec=>{
    if (!tools.has(spec.tool) || !/^\d+\.\d+\.\d+$/.test(spec.version)) throw new Error('Invalid frozen provider');
    const matches = reports.filter(report=>report.commit === plan.commit)
      .flatMap(report=>report.reports || []).filter(row=>key(row) === key(spec));
    const found = matches[0];
    const valid = matches.length === 1 && found.status === 'passed'
      && found.artifact?.integrity === spec.integrity && /^[a-f\d]{64}$/.test(found.artifact?.sha256 || '')
      && found.checks?.length > 0 && found.checks.every(check=>check.status === 'passed');
    return {...spec,status:valid?'passed':'failed',checkCount:found?.checks?.length || 0,
      artifact:found?.artifact,coverage:found?.coverage,
      failedChecks:(found?.checks || []).filter(check=>check.status !== 'passed').map(check=>
        /^[a-zA-Z0-9:/_. -]{1,120}$/.test(check.name || '')?check.name:'unrecognized-check'),
      ...(!valid?{reason:matches.length === 0?'missing-report':matches.length > 1?'duplicate-report':found.reason || 'provider-or-artifact-check-failed'}:{})};
  });
  const failures = (plan.failures || []).map(row=>({...row,version:'unresolved',status:'failed'}));
  return {schemaVersion:1,commit:plan.commit,fixtureRevision:plan.commit,timestamp:new Date().toISOString(),
    status:failures.length || cases.some(row=>row.status !== 'passed')?'failed':'passed',cases,failures,
    limitations:['Offline synthetic credentials do not certify paid provider accounts.',
      'Native credential stores use the separate opt-in canary, not simulated file results.']};
}

export function antigravityPins(report) {
  if (report.status !== 'passed') return [];
  return report.cases
    .filter(row=>row.tool === 'antigravity' && row.roles.includes('latest'))
    .map(({tool,version,platform,arch,url,sourceUrl,integrity})=>({
      tool,version,platform,arch,url,sourceUrl,integrity,
      integrityOrigin:'updater-manifest',runUrl:report.runUrl,
    }));
}

export async function syncDriftIssues(failures,api,runUrl) {
  if (!/^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\/actions\/runs\/\d+$/.test(runUrl)) throw new Error('Invalid evidence URL');
  const groups = new Map();
  for (const row of failures) {
    if (evidenceGaps.has(row.reason)) continue;
    if (!tools.has(row.tool) || !/^(?:\d+\.\d+\.\d+|unresolved)$/.test(row.version)) throw new Error('Invalid drift identity');
    groups.set(`${row.tool}:${row.version}`,row);
  }
  if (!groups.size) return;
  const issues = [...await api.listIssues()];
  for (const [identity,row] of groups) {
    const marker = `<!-- aisw-compatibility-drift:${identity} -->`;
    let issue = issues.find(item=>item.body?.includes(marker));
    if (!issue) {
      const problem = row.version === 'unresolved'
        ? `Could not resolve the upstream release for ${row.tool}. Credential checks for the affected targets did not run.`
        : `The frozen upstream compatibility suite found a credential or artifact failure for ${row.tool} ${row.version}.`;
      issue = await api.createIssue({title:`Compatibility drift: ${row.tool} ${row.version}`,
        body:`${marker}\n\n${problem} Inspect the automated evidence before promoting a baseline.\n\nBlocked by none. Blocks compatibility baseline promotion for this version.\n\nEvidence: ${runUrl}`,
        labels:['compatibility-drift']});
      issues.push(issue);
    } else if (issue.state === 'closed') await api.reopenIssue(issue.number);
    const body = `${marker}\nLatest failed compatibility run: ${runUrl}\n\nThis report uses synthetic credentials. Native-store and paid-session acceptance are separate.`;
    const comments = await api.listComments(issue.number);
    const existing = comments.find(comment=>comment.body?.startsWith(marker));
    if (existing) await api.updateComment(existing.id,body);
    else await api.createComment(issue.number,body);
  }
}

function markdown(report) {
  return [`# Upstream compatibility: ${report.status}`,`Candidate: \`${report.commit}\``,
    '',...report.limitations.map(value=>`- ${value}`),'',
    '| Tool | Version | OS / arch | Result | Checks |','|---|---|---|---|---|',
    ...report.cases.map(row=>`| ${row.tool} | ${row.version} | ${row.platform} / ${row.arch} | ${evidenceGaps.has(row.reason) ? row.reason : row.status} | ${row.checkCount} |`),
    ...report.failures.map(row=>`| ${row.tool} | unresolved | ${row.platform} / ${row.arch} | resolution failed | 0 |`),''].join('\n');
}

async function githubApi(repository) {
  if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repository || '') || !process.env.GH_TOKEN) throw new Error('Reporter GitHub authorization is missing');
  const request = async(path,method='GET',body)=>{
    const response = await fetch(`https://api.github.com/repos/${repository}${path}`,{
      method,headers:{Authorization:`Bearer ${process.env.GH_TOKEN}`,Accept:'application/vnd.github+json',
        'X-GitHub-Api-Version':'2022-11-28','Content-Type':'application/json'},
      body:body?JSON.stringify(body):undefined,signal:AbortSignal.timeout(30_000)});
    if (!response.ok) throw new Error(`GitHub reporter request failed: HTTP ${response.status}`);
    return response.json();
  };
  const pages = async path=>{
    const rows = [];
    for (let page=1;page<=20;page++) {
      const batch = await request(`${path}${path.includes('?')?'&':'?'}per_page=100&page=${page}`);
      rows.push(...batch);if(batch.length<100)return rows;
    }
    throw new Error('Reporter pagination exceeded its bound');
  };
  const labels = await pages('/labels');
  if (!labels.some(label=>label.name === 'compatibility-drift')) await request('/labels','POST',
    {name:'compatibility-drift',color:'D93F0B',description:'Pinned upstream compatibility evidence failed'});
  return {
    listIssues:()=>pages('/issues?state=all&labels=compatibility-drift'),
    createIssue:body=>request('/issues','POST',body),
    reopenIssue:number=>request(`/issues/${number}`,'PATCH',{state:'open'}),
    listComments:number=>pages(`/issues/${number}/comments`),
    createComment:(number,body)=>request(`/issues/${number}/comments`,'POST',{body}),
    updateComment:(id,body)=>request(`/issues/comments/${id}`,'PATCH',{body}),
  };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const root = process.argv[2];
  if (!root) throw new Error('Expected downloaded report directory');
  const plan = JSON.parse(await readFile(join(root,'upstream-frozen-plan/upstream-plan.json'),'utf8'));
  const reports = [];
  for (const entry of await readdir(root,{withFileTypes:true})) {
    if (!entry.isDirectory() || !entry.name.startsWith('upstream-') || entry.name === 'upstream-frozen-plan') continue;
    try {reports.push(JSON.parse(await readFile(join(root,entry.name,'compatibility.json'),'utf8')));}
    catch(error) {if(error.code !== 'ENOENT')throw error;}
  }
  const report = aggregateReports(plan,reports);
  report.runUrl = `https://github.com/${process.env.GITHUB_REPOSITORY}/actions/runs/${process.env.GITHUB_RUN_ID}`;
  await writeFile(join(root,'release-report.json'),JSON.stringify(report,null,2));
  const pins = antigravityPins(report);
  if (pins.length) await writeFile(join(root,'release-report.antigravity-pins.json'),JSON.stringify(pins,null,2));
  const summary = markdown(report);
  await writeFile(join(root,'release-report.md'),summary);
  if (process.env.GITHUB_STEP_SUMMARY) await appendFile(process.env.GITHUB_STEP_SUMMARY,summary);
  if (process.env.AISW_REPORT_DRIFT === 'true' && report.status === 'failed') {
    await syncDriftIssues([...report.cases.filter(row=>row.status === 'failed'),...report.failures],
      await githubApi(process.env.GITHUB_REPOSITORY),report.runUrl);
  }
  if (report.status !== 'passed') process.exitCode = 1;
}
