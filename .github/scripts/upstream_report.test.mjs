import assert from 'node:assert/strict';
import test from 'node:test';
import { aggregateReports, antigravityPins, syncDriftIssues } from './upstream_report.mjs';

const spec = {tool:'claude',version:'1.2.3',platform:'linux',arch:'x64',integrity:`sha256:${'a'.repeat(64)}`};
const plan = {schemaVersion:1,commit:'b'.repeat(40),cases:[spec],failures:[]};
const complete = {commit:plan.commit,platform:'linux',arch:'x64',reports:[{...spec,status:'passed',checks:[{name:'selected-key',status:'passed'}],artifact:{integrity:spec.integrity,sha256:'c'.repeat(64)}}]};

test('only exact candidate reports with verified artifacts can pass',()=>{
  assert.equal(aggregateReports(plan,[complete]).status,'passed');
  for (const reports of [[],[{...complete,commit:'d'.repeat(40)}],
    [{...complete,reports:[{...complete.reports[0],artifact:{sha256:'c'.repeat(64),integrity:'wrong'}}]}],
    [complete,complete]]) assert.equal(aggregateReports(plan,reports).status,'failed');
});

test('resolver and controlled reader failures remain explicit',()=>{
  assert.equal(aggregateReports({...plan,failures:[{tool:'codex',platform:'linux',arch:'x64',reason:'release-resolution-failed'}]},[complete]).status,'failed');
  const report={...complete,reports:[{...complete.reports[0],status:'failed',checks:[{name:'selected-key',status:'failed'}]}]};
  const result=aggregateReports(plan,[report]);
  assert.equal(result.status,'failed');
  assert.equal(result.cases[0].failedChecks[0],'selected-key');
});

test('repeated platform drift updates one issue/comment per tool and version',async()=>{
  const issues=[];const comments=[];let updates=0;
  const api={
    listIssues:async()=>issues,
    createIssue:async value=>{const issue={...value,number:issues.length+1,state:'open'};issues.push(issue);return issue;},
    listComments:async()=>comments,
    createComment:async(number,body)=>{comments.push({id:1,body});},
    updateComment:async(id,body)=>{updates++;comments[0].body=body;},
    reopenIssue:async()=>{},
  };
  const failures=[{...spec,status:'failed'},{...spec,platform:'darwin',status:'failed'}];
  await syncDriftIssues(failures,api,'https://github.com/owner/repo/actions/runs/1');
  await syncDriftIssues(failures,api,'https://github.com/owner/repo/actions/runs/2');
  assert.equal(issues.length,1);assert.equal(comments.length,1);assert.equal(updates,1);
  assert.ok(comments[0].body.includes('/runs/2'));
});

test('a skipped matrix fails the gate but only the unresolved provider opens an issue',async()=>{
  const failure={tool:'antigravity',platform:'linux',arch:'x64',reason:'release-resolution-failed'};
  const report=aggregateReports({...plan,failures:[failure]},[]);
  assert.equal(report.status,'failed');
  const issues=[];
  await syncDriftIssues([...report.cases,...report.failures],{
    listIssues:async()=>[],createIssue:async issue=>{issues.push(issue);return issue;},
    listComments:async()=>[],createComment:async()=>{},
  },'https://github.com/owner/repo/actions/runs/1');
  assert.deepEqual(issues.map(issue=>issue.title),['Compatibility drift: antigravity unresolved']);
  assert.match(issues[0].body,/resolve/i);
  assert.equal(report.cases[0].reason,'missing-report');
});

test('only passing evidence exports latest Antigravity manifest pins',()=>{
  const latest={...spec,tool:'antigravity',roles:['latest']};
  const report={status:'passed',runUrl:'https://github.com/burakdede/aisw/actions/runs/1',
    cases:[spec,{...latest,roles:['baseline']},latest]};
  assert.deepEqual(antigravityPins({...report,status:'failed'}),[]);
  const pins=antigravityPins(report);
  assert.equal(pins.length,1);
  assert.equal(pins[0].integrity,latest.integrity);
  assert.equal(pins[0].runUrl,report.runUrl);
});
