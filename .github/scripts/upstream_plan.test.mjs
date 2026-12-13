import assert from 'node:assert/strict';
import test from 'node:test';
import { baselinesFromRust, freezePlan, targets } from './upstream_plan.mjs';

const baselines = { claude: 'v1.2.3', codex: 'rust-v1.2.3', gemini: 'v1.2.3', antigravity: '1.2.3' };
const rust = `pub fn baseline(tool: Tool) -> &'static str { match tool {
Tool::Claude => "v1.2.3", Tool::Codex => "rust-v1.2.3",
Tool::Gemini => "v1.2.3", Tool::Antigravity => "1.2.3", } }`;
const resolve = async (tool, requested, target) => ({tool,...target,
  version: requested === 'latest' ? '1.2.3' : requested.replace(/^(rust-v|v)/,''),
  sourceUrl:'https://official.example/release',sourceRevision:'stable-release',
  integrity:`sha256:${'a'.repeat(64)}`,url:'https://official.example/cli',format:'binary'});

test('baseline selection uses the shipped Rust contract and rejects incomplete or ambiguous input',()=>{
  assert.deepEqual(baselinesFromRust(rust),baselines);
  assert.throws(()=>baselinesFromRust(rust.replace('Tool::Gemini','Tool::Missing')));
  assert.throws(()=>baselinesFromRust(`${rust}\nTool::Claude => "v2.0.0"`));
});

test('the frozen matrix covers all five supported targets and deduplicates matching roles',async()=>{
  const plan=await freezePlan({baselines,resolve,commit:'a'.repeat(40)});
  assert.equal(targets.length,5);
  assert.equal(plan.cases.length,20);
  assert.ok(plan.cases.every(row=>row.roles.join(',')==='baseline,latest'));
  assert.equal(new Set(plan.cases.map(row=>`${row.tool}/${row.platform}/${row.arch}`)).size,20);
  assert.ok(plan.cases.every(row=>row.integrity===`sha256:${'a'.repeat(64)}`));
});

test('a different latest stable release retains separate immutable cases',async()=>{
  const plan=await freezePlan({baselines,commit:'b'.repeat(40),resolve:async(...args)=>{
    const result=await resolve(...args);if(args[1]==='latest')result.version='1.2.4';return result;
  }});
  assert.equal(plan.cases.length,40);
  assert.ok(plan.cases.every(row=>row.roles.length===1));
});

test('resolution failure is explicit and cannot silently turn a platform green',async()=>{
  const plan=await freezePlan({baselines,commit:'c'.repeat(40),resolve:async(...args)=>{
    if(args[0]==='claude' && args[2].platform==='win32')throw new Error('HTTP 503');
    return resolve(...args);
  }});
  assert.equal(plan.status,'failed');
  assert.equal(plan.failures.length,1);
  assert.deepEqual(plan.failures[0],{tool:'claude',platform:'win32',arch:'x64',reason:'release-resolution-failed'});
  assert.equal(plan.cases.length,19);
});

test('contradictory baseline/latest bytes fail the freeze rather than testing whichever came last',async()=>{
  const plan=await freezePlan({baselines,commit:'d'.repeat(40),resolve:async(...args)=>{
    const result=await resolve(...args);if(args[1]!=='latest')result.integrity=`sha256:${'b'.repeat(64)}`;return result;
  }});
  assert.equal(plan.status,'failed');
  assert.equal(plan.failures.length,20);
  assert.equal(plan.cases.length,0);
});

test('the shipped Antigravity baseline resolves offline on every target after an upstream update',async()=>{
  const {readFile}=await import('node:fs/promises');
  const {resolveAgent}=await import('./upstream_compatibility.mjs');
  const {antigravity}=baselinesFromRust(await readFile(new URL('../../src/compatibility.rs',import.meta.url),'utf8'));
  const pins=JSON.parse(await readFile(new URL('./fixtures/antigravity_artifact_pins.json',import.meta.url),'utf8'));
  for (const target of targets) {
    const result=await resolveAgent('antigravity',antigravity,target,{pins,json:async()=>assert.fail('missing baseline pin')});
    assert.equal(result.version,antigravity);
    assert.match(result.integrity,/^sha512:[a-f0-9]{128}$/);
  }
});
