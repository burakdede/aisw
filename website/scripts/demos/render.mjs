import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { chromium } from 'playwright';

const font = fs.readFileSync(new URL('./fonts/GeistMono-Variable.woff2', import.meta.url), 'base64');
const terminal = `<!doctype html>
<style>
  @font-face { font-family: Geist; src: url(data:font/woff2;base64,${font}); font-weight: 100 900 }
  body { margin: 0; background: #101419; color: #f6f8fc; font: 520 53px/1.36 Geist; font-variant-ligatures: none }
  header { display: flex; justify-content: space-between; align-items: center; padding: 22px 54px;
    background: #181e27; border-bottom: 2px solid #323a49; font-size: 39px; color: #d0d8e3 }
  aside { display: flex; gap: 12px }
  i { width: 40px; height: 7px; background: #475367; border-radius: 4px }
  i.on { background: #a6b1ff }
  main { padding: 32px 54px }
  section { font-weight: 620; white-space: pre; margin-bottom: 28px }
  b, .hint { color: #a6b1ff }
  pre { margin: 0; font: inherit; color: #d7deeb }
  .success { color: #62e8a4; font-weight: 580 }
  .error { color: #ff8984; font-weight: 570 }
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
      const frame = { title: scene.title, command: scene.command, index, count: scenes.length };
      for (const showResult of [false, true]) {
        await draw(page, { ...frame, rows: showResult ? scene.rows.map(formatRow) : [] });
        last = `frame-${list.length}.png`;
        await page.screenshot({ path: path.join(dir, last) });
        list.push(`file '${last}'\nduration ${showResult ? scene.hold : 1.6}`);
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
