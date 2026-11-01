// Desk capture for checks (DESK-1101-RUN P0-0): opens the running desk in its own headless Edge,
// emulates the viewport (phone = mobile + touch), waits, measures horizontal overflow and the
// "응답 없음" / raw-code text a page shows, and writes a PNG per shot. Read only: GET page loads,
// no clicks. It starts and stops its own Edge with a throwaway profile and leaves nothing behind.
//
//   node scripts/ops/desk_shot.mjs --out <dir> --shot <name>:<W>x<H>[m]:<path> [--shot ...]
//        [--wait 30000] [--max-h 6000] [--desk http://127.0.0.1:9120]
//
// Git Bash rewrites a leading "/" in arguments - run it with MSYS_NO_PATHCONV=1.
// One JSON line per shot: {name, w, h, mobile, sw, cw, sh, overflow, no_answer, raw_codes, png}.
import { spawn, execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync, mkdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createServer } from 'node:net';

const EDGE = 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';

function parseArgs(argv) {
  const out = { shots: [], wait: 30000, maxH: 6000, desk: 'http://127.0.0.1:9120', out: null };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const v = argv[i + 1];
    if (a === '--out') { out.out = v; i++; }
    else if (a === '--wait') { out.wait = Number(v); i++; }
    else if (a === '--max-h') { out.maxH = Number(v); i++; }
    else if (a === '--desk') { out.desk = v; i++; }
    else if (a === '--shot') {
      const m = /^([^:]+):(\d+)x(\d+)(m?):(\/.*)$/.exec(v);
      if (!m) throw new Error(`--shot ${v}: expected <name>:<W>x<H>[m]:<path>`);
      out.shots.push({ name: m[1], w: Number(m[2]), h: Number(m[3]), mobile: m[4] === 'm', path: m[5] });
      i++;
    } else throw new Error(`unknown argument ${a}`);
  }
  if (!out.out || out.shots.length === 0) throw new Error('need --out and at least one --shot');
  // MSYS_NO_PATHCONV=1 also leaves a Git Bash "/c/Users/..." --out as is; on Windows that would be
  // C:\c\Users\... - turn it into the drive path it names.
  const drive = /^\/([a-zA-Z])\/(.*)$/.exec(out.out);
  if (process.platform === 'win32' && drive) out.out = `${drive[1].toUpperCase()}:/${drive[2]}`;
  return out;
}

function freePort() {
  return new Promise((resolve, reject) => {
    const s = createServer();
    s.once('error', reject);
    s.listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => resolve(port)); });
  });
}

async function waitFor(url, ms) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    try { const r = await fetch(url); if (r.ok) return await r.json(); } catch { /* not up yet */ }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`${url} did not answer in ${ms} ms`);
}

class Cdp {
  constructor(wsUrl) { this.wsUrl = wsUrl; this.id = 0; this.pending = new Map(); }
  async open() {
    this.ws = new WebSocket(this.wsUrl);
    await new Promise((resolve, reject) => {
      this.ws.addEventListener('open', resolve, { once: true });
      this.ws.addEventListener('error', reject, { once: true });
    });
    this.ws.addEventListener('message', (e) => {
      const m = JSON.parse(e.data);
      if (m.id && this.pending.has(m.id)) { this.pending.get(m.id)(m); this.pending.delete(m.id); }
    });
  }
  send(method, params = {}) {
    return new Promise((resolve) => { const i = ++this.id; this.pending.set(i, resolve); this.ws.send(JSON.stringify({ id: i, method, params })); });
  }
  close() { try { this.ws.close(); } catch { /* already closed */ } }
}

// Text a finished page must not show: the desk's failure word and raw upper-snake codes
// (BOS_RETEST, HTTPStatusError-style class names are caught by the second pattern).
const PAGE_TEXT = `(() => {
  const t = document.body ? document.body.innerText : '';
  const noAnswer = (t.match(/응답 없음/g) || []).length;
  const raw = Array.from(new Set(t.match(/\\b[A-Z][A-Z0-9]+(?:_[A-Z0-9]+)+\\b|\\b[A-Za-z]+(?:Error|Exception)\\b/g) || [])).slice(0, 20);
  const d = document.documentElement;
  return JSON.stringify({ sw: d.scrollWidth, cw: d.clientWidth, sh: d.scrollHeight, noAnswer, raw });
})()`;

async function shoot(port, desk, outDir, shot, wait, maxH) {
  const target = await (await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: 'PUT' })).json();
  const cdp = new Cdp(target.webSocketDebuggerUrl);
  await cdp.open();
  try {
    await cdp.send('Emulation.setDeviceMetricsOverride', { width: shot.w, height: shot.h, deviceScaleFactor: 1, mobile: shot.mobile });
    if (shot.mobile) await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: true });
    await cdp.send('Page.enable');
    const nav = await cdp.send('Page.navigate', { url: desk + shot.path });
    if (nav.result && nav.result.errorText) throw new Error(`navigate ${shot.path}: ${nav.result.errorText}`);
    await new Promise((r) => setTimeout(r, wait));
    const ev = await cdp.send('Runtime.evaluate', { expression: PAGE_TEXT, returnByValue: true });
    const page = JSON.parse(ev.result.result.value);
    const height = Math.min(page.sh, maxH);
    // A phone page's fixed bottom bar sits at the viewport's bottom: grown to the page's height, the
    // viewport puts it at the image's bottom instead of over the middle of a beyond-viewport capture.
    if (shot.mobile && height > shot.h) {
      await cdp.send('Emulation.setDeviceMetricsOverride', { width: shot.w, height, deviceScaleFactor: 1, mobile: true });
      await new Promise((r) => setTimeout(r, 1500));
    }
    const png = await cdp.send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true, clip: { x: 0, y: 0, width: shot.w, height, scale: 1 } });
    const file = join(outDir, `${shot.name}.png`);
    writeFileSync(file, Buffer.from(png.result.data, 'base64'));
    return { name: shot.name, w: shot.w, h: shot.h, mobile: shot.mobile, sw: page.sw, cw: page.cw, sh: page.sh, overflow: page.sw > page.cw, no_answer: page.noAnswer, raw_codes: page.raw, png: file };
  } finally {
    await cdp.send('Target.closeTarget', { targetId: target.id }).catch(() => {});
    cdp.close();
  }
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  mkdirSync(args.out, { recursive: true });
  const profile = mkdtempSync(join(tmpdir(), 'desk_shot-'));
  const port = await freePort();
  const edge = spawn(EDGE, ['--headless=new', '--disable-gpu', '--hide-scrollbars', '--no-first-run', `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore', windowsHide: true });
  let failed = 0;
  try {
    await waitFor(`http://127.0.0.1:${port}/json/version`, 20000);
    for (const shot of args.shots) {
      try {
        console.log(JSON.stringify(await shoot(port, args.desk, args.out, shot, args.wait, args.maxH)));
      } catch (e) {
        failed++;
        console.log(JSON.stringify({ name: shot.name, error: String(e && e.message ? e.message : e) }));
      }
    }
  } finally {
    try { execFileSync('taskkill', ['/PID', String(edge.pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* already gone */ }
    await new Promise((r) => setTimeout(r, 800));
    try { rmSync(profile, { recursive: true, force: true }); } catch { /* Edge still holds a file; tmp is swept later */ }
  }
  process.exit(failed ? 1 : 0);
}

main().catch((e) => { console.error(e); process.exit(2); });
