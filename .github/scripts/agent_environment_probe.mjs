import { createServer } from 'node:http';
import { chmod, copyFile, mkdir, readFile, rmdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { isolatedEnvironment } from './upstream_probe.mjs';

const exportNames = new Set(['ANTHROPIC_API_KEY','AISW_CLAUDE_API_KEY_SHA256','CLAUDE_CONFIG_DIR','GEMINI_API_KEY','CODEX_HOME']);

export function applyFixtureExports(before,text) {
  const after = {...before};
  for (const line of text.split(/\r?\n/).filter(Boolean)) {
    const assignment = /^export ([A-Z_\d]+)='([^'\r\n]*)'$/.exec(line);
    const unset = /^unset ([A-Z_\d]+)$/.exec(line);
    const name = assignment?.[1] || unset?.[1];
    if (!name || !exportNames.has(name)) throw new Error('Unsupported fixture export');
    if (assignment) after[name] = assignment[2];
    else delete after[name];
  }
  return after;
}

function sendMessage(response,tool) {
  response.writeHead(200,{'content-type':'text/event-stream','cache-control':'no-cache'});
  if (tool === 'antigravity') {
    response.end(`data: ${JSON.stringify({candidates:[{index:0,content:{role:'model',parts:[{text:'probe complete'}]},finishReason:'STOP'}],
      usageMetadata:{promptTokenCount:1,candidatesTokenCount:2,totalTokenCount:3}})}\n\n`);
    return;
  }
  const message = {id:'msg_fixture',type:'message',role:'assistant',content:[],model:'claude-sonnet-4-6',stop_reason:null,
    stop_sequence:null,usage:{input_tokens:1,output_tokens:0}};
  const events = [
    ['message_start',{type:'message_start',message}],
    ['content_block_start',{type:'content_block_start',index:0,content_block:{type:'text',text:''}}],
    ['content_block_delta',{type:'content_block_delta',index:0,delta:{type:'text_delta',text:'probe complete'}}],
    ['content_block_stop',{type:'content_block_stop',index:0}],
    ['message_delta',{type:'message_delta',delta:{stop_reason:'end_turn',stop_sequence:null},usage:{output_tokens:2}}],
    ['message_stop',{type:'message_stop'}],
  ];
  for (const [event,data] of events) response.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
  response.end();
}

export async function probeAgentEnvironment({tool,root,agentBinary,aiswBinary,version,executeForPort,homeOverride,backends=['file']}) {
  if (typeof executeForPort !== 'function') throw new Error('An isolated executor is required');
  if (!['claude','antigravity'].includes(tool)) throw new Error('Unsupported environment agent');
  if (!backends.length || backends.some(backend=>!['file','system-keyring'].includes(backend))) throw new Error('Unsupported managed backend');
  const home = homeOverride || join(root,'home');
  const bin = join(root,'bin');
  for (const path of [home,bin,join(root,'tmp')]) await mkdir(path,{recursive:true,mode:0o700});
  const suffix = process.platform === 'win32'?'.exe':'';
  const aisw = join(bin,`aisw${suffix}`);
  const agent = join(bin,`${tool === 'claude'?'claude':'agy'}${suffix}`);
  await copyFile(aiswBinary,aisw); await chmod(aisw,0o700);
  await copyFile(agentBinary,agent); await chmod(agent,0o700);
  let env = isolatedEnvironment(root,bin,process.env.SystemRoot,home);
  env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC = '1';
  const checks = [];
  const check = (name,passed)=>checks.push({name,status:passed?'passed':'failed'});
  let expectedKey;
  let requests = [];
  const server = createServer(async(request,response)=>{
    try {
      let size = 0;
      for await (const chunk of request) {
        size += chunk.length;
        if (size > 2_000_000) {response.writeHead(413);response.end();return;}
      }
      const url = new URL(request.url,'http://fixture.invalid');
      const isModel = tool === 'claude'?url.pathname === '/v1/messages':url.pathname.includes(':streamGenerateContent');
      if (isModel) requests.push({keyMatched:tool === 'claude'?request.headers['x-api-key'] === expectedKey
        :request.headers['x-goog-api-key'] === expectedKey || url.searchParams.get('key') === expectedKey});
      if (isModel) sendMessage(response,tool);
      else {
        response.writeHead(200,{'content-type':'application/json'});
        response.end(JSON.stringify(url.pathname.includes('countTokens')?{totalTokens:1}
          :url.pathname.includes('count_tokens')?{input_tokens:1}:{}));
      }
    } catch {response.destroy();}
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  try {
    const port = server.address().port;
    const execute = executeForPort(port);
    const options = ()=>({env,cwd:home,timeoutMs:45_000,maxBytes:131_072});
    env[tool === 'claude'?'ANTHROPIC_BASE_URL':'GOOGLE_GEMINI_BASE_URL'] = `http://127.0.0.1:${port}`;
    const installed = await execute(agent,['--version'],options());
    check('installed-exact-version',installed.code === 0 && installed.stdout.split(/\s+/).includes(version));
    const aiswCommand = async args=>{
      const result = await execute(aisw,[...args,'--json'],options());
      if (result.code !== 0) {
        const kinds = new Set(['validation_error','tool_not_installed','permission_denied','profile_already_exists','config_locked','config_corrupt','auth_failed']);
        let kind;
        try { const json = JSON.parse(result.stdout);if(kinds.has(json.error?.kind))kind=json.error.kind; } catch { /* Omit raw provider output. */ }
        throw Object.assign(new Error(`aisw-${args[0]}-failed`),{diagnostic:{exitCode:result.code,kind}});
      }
      const json = JSON.parse(result.stdout);
      if (json.ok === false) throw new Error(`aisw-${args[0]}-rejected`);
      return json.result ?? json;
    };
    const sentinel = join(home,tool === 'claude'?'.claude/runtime-sentinel':'.gemini/antigravity-cli/runtime-sentinel');
    await mkdir(join(sentinel,'..'),{recursive:true,mode:0o700});
    await writeFile(sentinel,'preserve runtime state\n',{mode:0o600});
    for (const backend of backends) {
      const profiles = {};
      for (const label of ['a','b']) {
        const name = `api-${label}-${backend}`;
        profiles[name] = `${tool === 'claude'?'sk-ant':'AIza'}-aisw-synthetic-${label}-${backend}`;
        await aiswCommand(['add',tool,name,'--api-key',profiles[name],'--credential-backend',backend]);
      }
      const first = `api-a-${backend}`;
      const second = `api-b-${backend}`;
      const context = `context-${backend}`;
      await aiswCommand(['context','create',context,tool === 'claude'?'--claude':'--antigravity',first]);
      for (const mode of tool === 'claude'?['isolated','shared']:['shared']) {
        for (const [name,route] of [[first,'single'],[second,'all'],[first,'context']]) {
          const args = route === 'single'?['use',tool,name]:route === 'all'?['use','--all','--profile',name]:['context','use',context];
          if (tool === 'claude' && route !== 'context') args.push('--state-mode',mode);
          const exported = await execute(aisw,[...args,'--emit-env'],options());
          if (exported.code !== 0) throw new Error('aisw-export-failed');
          env = applyFixtureExports(env,exported.stdout);
          const applied = await aiswCommand(args);
          expectedKey = profiles[name];
          const prefix = `${backend}-${mode}-${route}`;
          const status = await aiswCommand(['status','--tool',tool]);
          const row = (Array.isArray(status)?status:status.tools).find(item=>item.tool === (tool === 'claude'?'claude':'agy'));
          check(`${prefix}-aisw-status`,row?.active_profile === name && row.active_profile_applied === true);
          check(`${prefix}-activation-envelope`,applied.active?.[tool === 'claude'?'claude':'agy'] === name || applied.context?.name === context);
          const verified = await execute(aisw,['verify','--json'],options());
          check(`${prefix}-aisw-verify`,JSON.parse(verified.stdout).tools?.find(item=>item.tool === (tool === 'claude'?'claude':'agy'))?.status === 'pass');
          if (tool === 'claude') {
            const reader = await execute(agent,['auth','status'],options());
            const auth = JSON.parse(reader.stdout);
            check(`${prefix}-released-reader`,reader.code === 0 && auth.authMethod === 'api_key' && auth.loggedIn === true);
          }
          requests = [];
          const prompt = tool === 'claude'?['-p','Reply with probe complete','--model','claude-sonnet-4-6','--max-turns','1','--no-session-persistence']
            :['-p','Reply with probe complete','--print-timeout','20s'];
          const conversation = await execute(agent,prompt,options());
          check(`${prefix}-fixture-conversation`,conversation.code === 0 && conversation.stdout.includes('probe complete'));
          check(`${prefix}-selected-key`,requests.length > 0 && requests.every(request=>request.keyMatched));
          check(`${prefix}-sentinel`,await readFile(sentinel,'utf8') === 'preserve runtime state\n');
        }
      }
      const config = join(root,'aisw/config.json');
      const before = await readFile(config);
      await mkdir(join(root,'aisw/config.json.tmp'));
      const failed = await execute(aisw,['use',tool,second,'--emit-env'],options());
      check(`${backend}-failed-save-reported`,failed.code !== 0);
      check(`${backend}-failed-save-no-exports`,failed.stdout === '');
      check(`${backend}-failed-save-metadata-restored`,before.equals(await readFile(config)));
      await rmdir(join(root,'aisw/config.json.tmp'));
    }
    return {tool,version,status:checks.every(row=>row.status === 'passed')?'passed':'failed',checks,
      coverage:'released-api-reader-and-synthetic-loopback-transport',managedBackends:backends,
      managedKeyring:backends.includes('system-keyring')?'disposable-test-store':'not-tested',nativeStore:'not-tested',providerSession:'not-tested',
      shellEvaluation:'fixture-exports-parsed-without-executing-shell-code',
      limitations:tool === 'antigravity'?['OAuth native runtime acceptance requires a separately authenticated disposable account.']:[],
      sources:tool === 'claude'?['https://code.claude.com/docs/en/authentication#authentication-precedence']
        :['https://antigravity.google/docs/install/?tab=cli','https://github.com/googleapis/go-genai/blob/main/client.go']};
  } finally {server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
}
