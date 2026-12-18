// Run cargo build, then npm run demos in website/ with ffmpeg and Playwright Chromium.
import path from 'node:path';
import { stripVTControlCharacters } from 'node:util';
import { createSandbox, recordSession } from './record.mjs';
import { renderGif } from './render.mjs';

const outDir = path.resolve(import.meta.dirname, '../../public/demos');
const setup = (...commands) => commands.map(command => ({ command, hidden: true }));
const accounts = setup(
  'aisw add claude personal --from-live',
  'ANTHROPIC_API_KEY=$DEMO_CLAUDE aisw add claude work --from-env',
);
const contexts = [
  ...accounts,
  ...setup(
    'aisw add codex personal --from-live',
    'OPENAI_API_KEY=$DEMO_CODEX aisw add codex work-api-key --from-env',
    'GEMINI_API_KEY=$DEMO_PERSONAL aisw add gemini personal --from-env',
    'GEMINI_API_KEY=$DEMO_WORK aisw add gemini work --from-env',
    'GEMINI_API_KEY=$DEMO_WORK aisw add antigravity work --from-env',
    'aisw context create personal --claude personal --codex personal --gemini personal',
    'aisw context create work --claude work --codex work-api-key --gemini work --antigravity work',
    'aisw context use personal',
  ),
];

const activate = {
  title: 'Switch to work', command: 'aisw context use work', hold: 4,
  lines: [/^Activated context$/, /^Context\s+: work$/],
};
const profiles = active => ({
  title: active === 'personal' ? 'Current account' : 'Check the switch',
  command: 'aisw list claude', hold: 5,
  lines: [/^Claude Code$/, /^personal /, /^work /],
  active,
});

const demos = {
  'deepseek': [
    ...setup(
      'DSH_HOME=~/.dsh-aisw/work aisw add deepseek work --from-live',
      'DSH_HOME=~/.dsh-aisw/personal aisw add deepseek personal --from-live',
    ),
    {
      title: 'Saved profiles', command: 'aisw list deepseek', hold: 4,
      lines: [/^DeepSeek Harness$/, /^personal /, /^work /], active: 'personal',
    },
    {
      title: 'Switch to work', command: 'aisw use deepseek work', hold: 4,
      lines: [/^DeepSeek Harness → work$/, /^Active profile updated\.$/],
    },
    {
      title: 'Check the next launch', command: 'echo "$DSH_HOME"', hold: 4,
      lines: [/^~\/\.dsh-aisw\/work$/],
    },
  ],
  'guard-repository': [
    ...contexts,
    ...setup('cd ~/code/company-api', 'aisw workspace bind . --context work', 'aisw workspace guard --mode strict'),
    {
      title: 'Client repository', command: 'claude', expectFailure: true, hold: 7,
      lines: [/^Error: workspace guard refused to launch Claude Code\.$/, /^Expected context: 'work'$/, /^Current state: 'personal'$/, /^Run 'aisw context use work'\.$/],
    },
    activate,
    {
      title: 'Check the repository', command: 'aisw workspace status', hold: 6,
      lines: [/^Expected\s+: work$/, /^Active context: work$/, /^Status\s+: match$/],
    },
  ],
  'switch-accounts': [
    ...accounts,
    profiles('personal'),
    {
      title: 'Switch to work', command: 'aisw use claude work', hold: 4,
      lines: [/^Claude Code → work$/, /^Active profile updated\.$/],
    },
    profiles('work'),
  ],
  'switch-contexts': [
    ...contexts,
    {
      title: 'Switch four agents', command: 'aisw context use work', hold: 7,
      lines: [/^Claude Code -> work$/, /^Codex CLI -> work-api-key$/, /^Gemini CLI -> work$/, /^Antigravity CLI -> work$/],
    },
    {
      title: 'Verify the switch', command: 'aisw status --context', hold: 5,
      lines: [/^Context\s+: exact$/, /^Active context: work$/, /^Matches\s+: work$/],
    },
  ],
};

// Keep the recorded names and states, omitting backend and isolation annotations.
function excerpt(step) {
  const rows = stripVTControlCharacters(step.output).split('\n').map(line =>
    line.trim().replace(/^[●○] /, '').replace(' [oauth-file]', '').replace(/ \(isolated\)$/, ''));
  const selected = step.lines.map(pattern => {
    const row = rows.find(line => pattern.test(line));
    if (!row) throw new Error(`${step.command}: missing ${pattern}`);
    return row;
  });
  if (step.active) {
    const active = selected.filter(row => row.endsWith('[active]'));
    if (active.length !== 1 || !active[0].startsWith(step.active + ' ')) throw new Error('Unexpected active profile');
  }
  return { ...step, rows: selected };
}

for (const [name, steps] of Object.entries(demos)) {
  const box = createSandbox();
  try {
    Object.assign(box.env, {
      DEMO_CLAUDE: 'sk-ant-api03-' + 'w'.repeat(90),
      DEMO_CODEX: 'sk-proj-' + 'c'.repeat(60),
      DEMO_WORK: 'AIza' + 'g'.repeat(35),
      DEMO_PERSONAL: 'AIza' + 'p'.repeat(35),
    });
    if (name === 'deepseek') {
      for (const profile of ['personal', 'work']) {
        box.write(`.dsh-aisw/${profile}/.credentials.yaml`, JSON.stringify({
          version: 1,
          records: {
            'deepseek-account-platform/default': {
              kind: 'grant',
              payload: { version: 1, issuer: 'https://platform.deepseek.com', token: `demo-${profile}` },
            },
          },
        }));
      }
    }
    box.liveClaudeLogin('you@personal.dev');
    box.liveCodexLogin('you@personal.dev');
    box.git('code/company-api', 'git@github.com:your-org/company-api.git');
    const scenes = recordSession(box, steps).filter(step => !step.hidden).map(excerpt);
    await renderGif(scenes, path.join(outDir, `aisw-${name}`));
  } finally {
    box.cleanup();
  }
}
