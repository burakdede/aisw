import { distinctVersions, resolveAgent } from './upstream_compatibility.mjs';
import { readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const targets = [
  {runner:'ubuntu-latest',platform:'linux',arch:'x64'},
  {runner:'ubuntu-24.04-arm',platform:'linux',arch:'arm64'},
  {runner:'macos-15-intel',platform:'darwin',arch:'x64'},
  {runner:'macos-latest',platform:'darwin',arch:'arm64'},
  {runner:'windows-latest',platform:'win32',arch:'x64'},
];
const tools = {claude:'Claude',codex:'Codex',gemini:'Gemini',antigravity:'Antigravity'};

export function baselinesFromRust(source) {
  const result = {};
  for (const [tool,variant] of Object.entries(tools)) {
    const matches = [...source.matchAll(new RegExp(`Tool::${variant}\\s*=>\\s*"([^"]+)"`, 'g'))];
    if (matches.length !== 1) throw new Error('Expected exactly one shipped baseline per tool');
    distinctVersions(matches[0][1],matches[0][1]);
    result[tool] = matches[0][1];
  }
  return result;
}

export async function freezePlan({baselines,commit,resolve=resolveAgent,pins=[]}) {
  if (!/^[a-f\d]{40}$/.test(commit || '')) throw new Error('An exact AISW commit is required');
  const cases = [];
  const failures = [];
  for (const target of targets) {
    const results = await Promise.all(Object.keys(tools).map(async tool => {
      try {
        const latest = await resolve(tool,'latest',target,{pins});
        const baseline = await resolve(tool,baselines[tool],target,{pins});
        for (const spec of [latest,baseline]) {
          if (spec.tool !== tool || spec.platform !== target.platform || spec.arch !== target.arch
              || !spec.integrity || !spec.url || !spec.sourceUrl || !spec.sourceRevision) {
            throw new Error('Release descriptor does not match the requested case');
          }
        }
        const versions = distinctVersions(baseline.version,latest.version);
        if (versions.length === 1 && ['integrity','url','format','sourceRevision']
          .some(field=>latest[field]!==baseline[field])) {
          throw new Error('Same-version release metadata changed during resolution');
        }
        return {cases:versions.map(({version,roles})=>({
          ...(roles.includes('latest')?latest:baseline),runner:target.runner,roles,
          resolutionSources:roles.map(role=>(role==='latest'?latest:baseline).sourceUrl),version,
        }))};
      } catch {
        return {failure:{tool,platform:target.platform,arch:target.arch,reason:'release-resolution-failed'}};
      }
    }));
    for (const result of results) {
      if (result.failure) failures.push(result.failure);
      else cases.push(...result.cases);
    }
  }
  return {schemaVersion:1,commit,fixtureRevision:commit,timestamp:new Date().toISOString(),
    status:failures.length?'failed':'passed',baselines,targets,cases,failures};
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [destination,commit] = process.argv.slice(2);
  if (!destination) throw new Error('Expected report path and exact AISW commit');
  const baselines = baselinesFromRust(await readFile(new URL('../../src/compatibility.rs',import.meta.url),'utf8'));
  const pins = JSON.parse(await readFile(new URL('./fixtures/antigravity_artifact_pins.json',import.meta.url),'utf8'));
  const plan = await freezePlan({baselines,commit,pins});
  await writeFile(destination,JSON.stringify(plan,null,2));
  console.log(JSON.stringify({status:plan.status,cases:plan.cases.length,failures:plan.failures}));
  if (plan.status !== 'passed' && (!plan.cases.length || !process.argv.includes('--allow-partial'))) process.exitCode = 1;
}
