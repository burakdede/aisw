import assert from 'node:assert/strict';
import test from 'node:test';
import { selectCases } from './upstream_runner.mjs';

const commit='a'.repeat(40);
const plan={schemaVersion:1,status:'passed',commit,cases:['claude','codex','gemini','antigravity'].map(tool=>({tool,
  version:'1.2.3',platform:'linux',arch:'arm64',roles:['baseline','latest']}))};

test('execution requires every provider and evidence role on the exact candidate architecture',()=>{
  assert.equal(selectCases(plan,'linux','arm64',commit).length,4);
  for (const [value,platform,arch,sha] of [
    [plan,'linux','x64',commit],[plan,'linux','arm64','b'.repeat(40)],
    [{...plan,cases:plan.cases.slice(1)},'linux','arm64',commit],
    [{...plan,cases:plan.cases.map(row=>({...row,roles:['latest']}))},'linux','arm64',commit],
    [{...plan,cases:[...plan.cases,plan.cases[0]]},'linux','arm64',commit],
  ]) assert.throws(()=>selectCases(value,platform,arch,sha));
});

test('artifact path identities cannot contain arbitrary versions or providers',()=>{
  for (const replacement of [{tool:'../../outside'},{version:'1.2.3/../../outside'}]) {
    assert.throws(()=>selectCases({...plan,cases:[{...plan.cases[0],...replacement},...plan.cases.slice(1)]},'linux','arm64',commit));
  }
});
