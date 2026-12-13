import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { chromium } from 'playwright';

const font = fs.readFileSync(new URL('./fonts/GeistMono-Variable.woff2', import.meta.url), 'base64');
const terminal = `<!doctype html>
<style>
  @font-face { font-family: Geist; src: url(data:font/woff2;base64,${font}); font-weight: 100 900 }
  body { margin: 0; background: #101419; color: #f6f8fc; font: 460 53px/1.36 Geist; font-variant-ligatures: none }
  header { display: flex; justify-content: space-between; align-items: center; padding: 22px 54px;
    background: #181e27; border-bottom: 2px solid #323a49; font-size: 39px; color: #d0d8e3 }
  aside { display: flex; gap: 12px }
  i { width: 40px; height: 7px; background: #475367; border-radius: 4px }
  i.on { background: #a6b1ff }
  main { padding: 32px 54px }
  section { font-weight: 560; white-space: pre; margin-bottom: 28px }
  section.typing::after { content: ''; display: inline-block; vertical-align: -0.14em;
    width: 0.53em; height: 1.05em; margin-left: 0.06em; background: #a6b1ff }
  b, .hint { color: #a6b1ff }
  pre { margin: 0; font: inherit; color: #d7deeb }
  .success { color: #62e8a4; font-weight: 520 }
  .error { color: #ff8984; font-weight: 520 }
</style>
<header><div><b>aisw</b> · <span></span></div><aside></aside></header>
<main><section><b>$ </b><span></span></section><pre></pre></main>`;

function formatRow(text) {
  if (text.startsWith('Error:')) {
    return { text: text.replace('guard refused', 'guard\nrefused'), tone: 'error' };
  }
  if (text.startsWith('Run ')) return { text, tone: 'hint' };
  if (text.includes(' -> ')) {
    const [tool, profile] = text.split(' -> ');
    return { text: tool.padEnd(16) + '→ ' + profile, tone: 'success' };
  }
  const success = /\[active\]$|: (exact|match)$|^Activated context$|→ work$/.test(text);
  return { text, tone: success ? 'success' : '' };
}

async function draw(page, frame) {
  const fits = await page.evaluate(({ title, command, rows, index, count }) => {
    document.querySelector('header span').textContent = title;
    document.querySelector('aside').replaceChildren(...Array.from({ length: count }, (_, n) => {
      const bar = document.createElement('i');
      bar.classList.toggle('on', n <= index);
      return bar;
    }));
    document.querySelector('section').classList.toggle('typing', !rows.length);
    document.querySelector('section span').textContent = command;
    document.querySelector('pre').replaceChildren(...rows.map(({ text, tone }) => {
      const line = document.createElement('div');
      line.className = tone;
      line.textContent = text;
      return line;
    }));
    return document.querySelector('main').getBoundingClientRect().bottom <= innerHeight
      && [...document.querySelectorAll('header, section, pre')].every(el => el.scrollWidth <= el.clientWidth);
  }, frame);
  if (!fits) throw new Error(`Demo frame overflows: ${frame.command}`);
}

function* frames({ command, hold, rows }) {
  yield { command: '', rows: [], duration: 0.36 };
  for (let end = 1; end <= command.length; end++) {
    // Pause at word boundaries and before Enter. Keep timing repeatable across builds.
    const delay = command[end - 1] === ' ' ? 0.24 : [0.12, 0.16, 0.08, 0.12, 0.16][end % 5];
    yield { command: command.slice(0, end), rows: [], duration: end === command.length ? 0.72 : delay };
  }
  yield { command, rows: rows.map(formatRow), duration: hold };
}

export async function renderGif(scenes, output) {
  const browser = await chromium.launch();
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aisw-frames-'));
  try {
    const page = await browser.newPage({ viewport: { width: 1080, height: 632 } });
    await page.setContent(terminal);
    await page.evaluate(() => document.fonts.ready);
    const list = [];
    let last;
    for (const [index, scene] of scenes.entries()) {
      for (const { command, rows, duration } of frames(scene)) {
        await draw(page, { title: scene.title, command, rows, index, count: scenes.length });
        last = `frame-${list.length}.png`;
        await page.screenshot({ path: path.join(dir, last) });
        list.push(`file '${last}'\nduration ${duration}`);
      }
    }
    // Repeat the final still so the concat demuxer honors its reading time.
    fs.writeFileSync(path.join(dir, 'frames.txt'), [...list, `file '${last}'`].join('\n'));
    execFileSync('ffmpeg', [
      '-y', '-loglevel', 'error', '-f', 'concat', '-i', 'frames.txt', '-fps_mode', 'vfr',
      '-vf', 'split[a][b];[a]palettegen=max_colors=160[p];[b][p]paletteuse=dither=none',
      '-loop', '0', output + '.gif',
    ], { cwd: dir });
    fs.copyFileSync(path.join(dir, last), output + '.png');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
    await browser.close();
  }
}
