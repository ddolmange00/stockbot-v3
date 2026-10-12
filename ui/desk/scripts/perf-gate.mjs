#!/usr/bin/env node
/**
 * DDOL-X desk performance gate — judges the desk against plan/UI.md §11 budgets using the §14 test hooks.
 *
 * Dependency-free (Node 24 global fetch/WebSocket, raw Chrome DevTools Protocol, no npm packages). Launches a
 * private headless Chrome (own temp --user-data-dir, --remote-debugging-port=0, port read from DevToolsActivePort),
 * warms it up once with a script-disabled load of --base, measures every width in its own fresh browser context,
 * then kills the spawned Chrome through its own handle plus any leftover process that carries this run's exact
 * --user-data-dir argument (re-verified right before the kill; no tree kill), and deletes only that temp profile.
 *
 *   node ui/desk/scripts/perf-gate.mjs [--base http://127.0.0.1:9120/] [--out DIR] [--widths 1440x900,390x844]
 *        [--chrome PATH] [--json] [--ready-timeout 20000] [--switch-timeout 10000] [--idle-ms 2000]
 *        [--pages brief,auto,discover,analysis,account,system,atlas] [--allow-large URL_SUBSTRING]...
 *   node ui/desk/scripts/perf-gate.mjs --self-test [--chrome PATH] [--out DIR]   (needs Chrome)
 *   node ui/desk/scripts/perf-gate.mjs --self-test --offline                      (judging math + cleanup guards only)
 * Chrome: --chrome, else $DESK_PERF_CHROME, else the platform default (see defaultChrome()).
 *
 * Exit codes: 0 every applicable budget passed · 1 a budget failed · 2 the desk never became ready at some width ·
 *             3 harness error (arguments, Chrome/CDP failure, incomplete cleanup, a service/shared worker whose
 *               traffic the gate cannot capture, interrupt).
 *
 * Hooks the desk must honour (plan/UI.md §14): <html data-desk-ready="1"> once the shell has rendered with data;
 * every page root carries data-page="<page>" (and data-subtab) and is a rendered box while active; with focus on
 * the document, digit key N switches to pages[N-1] (default order = §3 rail: brief, auto, discover, analysis,
 * account, system, atlas).
 */
import { spawn, spawnSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';

const SCRIPT_PATH = fileURLToPath(import.meta.url);
const SCHEMA = 'desk.perf_gate.v1';
const KIB = 1024;
const MIB = 1024 * KIB;
const QUIET_MS = 300; // network-idle quiet window (rule: Recorder.#blocking / waitIdle)
const CDP_TIMEOUT_MS = 60000; // per command; only an overloaded machine gets near it
// Response bodies must stay readable (Network.getResponseBody) until the initial-JS gzip measurement after boot.
const NETWORK_BUFFERS = Object.freeze({ maxTotalBufferSize: 256 * MIB, maxResourceBufferSize: 64 * MIB });
const PROFILE_PREFIX = 'desk-perf-chrome-';
const PROFILE_RE = /^desk-perf-chrome-[A-Za-z0-9]{6}$/;
const WINDOWS_CHROME = 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
const MAC_CHROME = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const DEFAULT_PAGES = Object.freeze(['brief', 'auto', 'discover', 'analysis', 'account', 'system', 'atlas']);
const EXIT = Object.freeze({ PASS: 0, BUDGET_FAIL: 1, NOT_READY: 2, HARNESS_ERROR: 3 });
const VERDICT = Object.freeze({ 0: 'PASS', 1: 'FAIL', 2: 'NOT_READY', 3: 'HARNESS_ERROR' });

const BUDGETS = Object.freeze({
  first_screen_cold_ms: { limit: 3000, unit: 'ms', source: '§11 첫 화면 사용 가능 — 차가운 시작 3초 (새 브라우저 컨텍스트, 캐시 없음; 탐색 시작 → data-desk-ready="1")' },
  first_screen_warm_ms: { limit: 1500, unit: 'ms', source: '§11 첫 화면 사용 가능 — 따뜻한 시작 1.5초 (같은 컨텍스트 새로고침)' },
  boot_api_bytes: { limit: 400 * KIB, unit: 'bytes', source: '§11 부팅 데이터(API 응답, 압축 후) 400KB — 부팅(탐색 → 준비 → 네트워크 정지) 중 받은 /api/* 응답의 전송 크기(encodedDataLength) 합. 정적 자산은 넣지 않는다' },
  initial_js_gzip_bytes: { limit: 250 * KIB, unit: 'bytes', source: '§11 초기 JS(gzip) 250KB — deskReady 전에 받은 JS(페이지·Worker 스크립트)의 gzip 크기 합. 서버가 압축해 보냈으면 전송 본문 크기, 아니면 본문을 node zlib gzip(기본 레벨)으로 잰 크기. 스크립트별 방식은 initial_js.scripts' },
  page_data_bytes: { limit: 300 * KIB, unit: 'bytes', source: '§11 페이지당 초기 데이터 300KB — 첫(차가운) 전환 동안 받은 /api/ 전송 바이트 + WS 수신 바이트' },
  switch_cold_ms: { limit: 600, unit: 'ms', source: '§11 페이지 전환(캐시 없음) 600ms — 키 입력 → 페이지 루트 표시 + 전환이 부른 요청의 네트워크 정지(배경 갱신은 제외하고 background 에 기록: config.switch_background)' },
  switch_warm_ms: { limit: 150, unit: 'ms', source: '§11 페이지 전환(캐시 있음) 150ms — 두 번째 방문, 같은 배경 갱신 분리 규칙' },
  single_response_bytes: { limit: 1 * MIB, unit: 'bytes', source: '§11 UI 경로의 단일 응답 최대 1MB (본문 크기)' },
  single_response_exempt_bytes: { limit: 2 * MIB, unit: 'bytes', source: '§11 지도 기본 스냅샷 하루 1회 2MB 예외 (--allow-large 로 지정한 URL만)' },
  long_tasks_after_ready: { limit: 0, unit: 'count', source: '§11 메인 스레드 50ms 넘는 작업(정상 상태) 0건 — 준비 이후 측정 구간(부팅 정지·유휴·전환)' },
  console_errors: { limit: 0, unit: 'count', source: '§11 CI 게이트 콘솔 오류 0 — console.error/assert · 잡히지 않은 예외 · 브라우저 오류 로그 · JS 대화상자' },
  horizontal_overflow_px: { limit: 0, unit: 'px', source: '§11 가로 넘침 0 — scrollWidth − clientWidth, 모든 폭·모든 페이지' },
  layout_shift_first_entry: { limit: 0, unit: 'score', source: '§11 레이아웃 이동 점수(CLS — 골격 → 데이터 교체·서체 로드 포함) 0 — 첫 진입(탐색 시작 → 첫 키 입력 전): layout-shift 값의 엄격 합(hadRecentInput 포함). 표준 CLS(세션 창 최대·최근 입력 제외)와 이동 요소 상위 5개를 함께 기록' },
  layout_shift_switch: { limit: 0, unit: 'score', source: '§11 레이아웃 이동 점수(CLS) 0 — 페이지 전환마다(키 입력 → 다음 전환 직전): 엄격 합. 키 입력 뒤 500ms 안의 이동은 hadRecentInput 이라 표준 CLS에서 빠지므로 엄격 합으로 판정' },
  renderer_crashes: { limit: 0, unit: 'count', source: '하네스 — 렌더러 충돌 0' },
});

const NOT_COVERED = Object.freeze([
  '§11 서버 조회 p95 50ms — 서버 벤치(Rust stock-surface) 소관, 이 게이트는 브라우저 관점만 잰다',
  '§11 시세 변경 → 화면 반영 1초 — 실시간 시세/WS 주입 필요',
  '§11 프레임 p95 16ms(초당 200종목 갱신 중) — 합성 갱신 부하 필요',
  '§11 CLS — 새로고침(따뜻한 시작) 문서의 레이아웃 이동은 재지 않는다. 첫 진입 CLS 는 차가운 시작 기준',
  '§11 정적 자산(글꼴·CSS·문서·이미지 등) — 부팅 전송량을 boot.static_assets 에 유형별로 기록만 하고 판정하지 않는다',
]);

const CHROME_FLAGS = Object.freeze([
  '--headless',
  '--no-first-run',
  '--no-default-browser-check',
  '--disable-extensions',
  '--disable-component-extensions-with-background-pages',
  '--disable-component-update',
  '--disable-background-networking',
  '--disable-default-apps',
  '--disable-sync',
  '--disable-domain-reliability',
  '--disable-client-side-phishing-detection',
  '--metrics-recording-only',
  '--password-store=basic',
  '--mute-audio',
  '--disable-background-timer-throttling',
  '--disable-backgrounding-occluded-windows',
  '--disable-renderer-backgrounding',
  '--disable-features=Translate,MediaRouter,OptimizationHints,CalculateNativeWinOcclusion,AutofillServerCommunication',
  '--force-color-profile=srgb',
  '--lang=ko-KR',
]);

const USAGE = `usage: node ui/desk/scripts/perf-gate.mjs [options]
  --base URL            desk URL (default http://127.0.0.1:9120/)
  --out DIR             report + screenshots (default <tmp>/desk-perf/<timestamp>)
  --widths WxH,...      viewport list (default 1440x900,390x844)
  --chrome PATH         Chrome executable (default $DESK_PERF_CHROME, else Windows ${WINDOWS_CHROME};
                        macOS newest Chrome for Testing under ~/.cache/chrome-for-testing, else ${MAC_CHROME})
  --json                stdout = report.json path only; human summary goes to stderr
  --ready-timeout MS    wait for data-desk-ready="1" (default 20000)
  --switch-timeout MS   per page switch: root visible + network idle (default 10000)
  --idle-ms MS          steady-state observation after boot (default 2000)
  --theme T             light | dark | system — the desk's stored theme (localStorage ddolx.desk.theme) before the first
                        paint script reads it (default: none stored = the desk's light default)
  --pages a,b,...       data-page value for digit keys 1..N (default ${DEFAULT_PAGES.join(',')})
  --allow-large SUBSTR  responses whose URL contains SUBSTR use the 2 MiB map-snapshot limit (repeatable)
  --self-test           verify the harness against pages served by an in-process node:http server (needs Chrome)
  --offline             with --self-test: only the browser-free checks (judging, CLS math, attribution, cleanup guards)
exit: 0 pass | 1 budget failed | 2 never ready | 3 harness error
`;

class HarnessError extends Error {}
class UsageError extends Error {}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const r1 = (x) => (typeof x === 'number' && Number.isFinite(x) ? Math.round(x * 10) / 10 : null);
const stamp = (d = new Date()) => d.toISOString().replace(/[:.]/g, '-');
const kst = (d) => `${new Date(d.getTime() + 9 * 3600 * 1000).toISOString().replace('T', ' ').slice(0, 19)} KST`;
const systemBinary = (...parts) => path.join(process.env.SystemRoot || 'C:\\Windows', 'System32', ...parts);

async function waitUntil(predicate, timeoutMs, stepMs = 25) {
  const end = performance.now() + timeoutMs;
  while (performance.now() < end) {
    if (predicate()) return true;
    await sleep(stepMs);
  }
  return predicate();
}

// ───────────────────────────── arguments ─────────────────────────────

// --chrome beats $DESK_PERF_CHROME beats the platform default. macOS: the newest Chrome for Testing in the
// @puppeteer/browsers layout (~/.cache/chrome-for-testing/chrome/mac_arm-<version>/chrome-mac-arm64/...), else the
// regular Chrome app. Other platforms have no default and must name the executable.
function defaultChrome() {
  if (process.env.DESK_PERF_CHROME) return process.env.DESK_PERF_CHROME;
  if (process.platform === 'win32') return WINDOWS_CHROME;
  if (process.platform !== 'darwin') return null;
  const root = path.join(os.homedir(), '.cache', 'chrome-for-testing', 'chrome');
  const newerFirst = (a, b) => {
    for (let i = 0; i < Math.max(a.length, b.length); i += 1) if ((b[i] || 0) !== (a[i] || 0)) return (b[i] || 0) - (a[i] || 0);
    return 0;
  };
  const builds = (fs.existsSync(root) ? fs.readdirSync(root) : [])
    .map((dir) => /^mac(_arm)?-(\d+(?:\.\d+)*)$/.exec(dir))
    .filter(Boolean)
    .map((m) => ({ dir: m[0], arch: m[1] ? 'arm64' : 'x64', version: m[2].split('.').map(Number) }))
    .sort((a, b) => newerFirst(a.version, b.version));
  for (const build of builds) {
    const exe = path.join(root, build.dir, `chrome-mac-${build.arch}`, 'Google Chrome for Testing.app', 'Contents', 'MacOS', 'Google Chrome for Testing');
    if (fs.existsSync(exe)) return exe;
  }
  return MAC_CHROME;
}

function parseBase(value) {
  let url;
  try {
    url = new URL(value);
  } catch {
    throw new UsageError(`--base is not a URL: ${value}`);
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') throw new UsageError(`--base must be http(s): ${value}`);
  return url.href;
}

function parseWidths(value) {
  const list = String(value).split(',').map((s) => s.trim()).filter(Boolean);
  if (!list.length) throw new UsageError('--widths is empty');
  return list.map((item) => {
    const m = /^(\d{2,5})x(\d{2,5})$/.exec(item);
    if (!m) throw new UsageError(`--widths entry must look like 1440x900: ${item}`);
    const width = Number(m[1]);
    const height = Number(m[2]);
    if (width < 200 || height < 200 || width > 8000 || height > 8000) throw new UsageError(`--widths entry out of range: ${item}`);
    return { width, height };
  });
}

function parsePages(value) {
  const list = String(value).split(',').map((s) => s.trim()).filter(Boolean);
  if (list.length < 1 || list.length > 9) throw new UsageError('--pages needs 1..9 names (digit keys 1..9)');
  for (const name of list) if (!/^[a-z][a-z0-9_-]*$/i.test(name)) throw new UsageError(`--pages name not allowed: ${name}`);
  if (new Set(list).size !== list.length) throw new UsageError('--pages names must be unique');
  return list;
}

function parseInteger(flag, value, min) {
  if (!/^\d+$/.test(String(value)) || Number(value) < min) throw new UsageError(`${flag} needs an integer >= ${min}`);
  return Number(value);
}

function parseArgs(argv) {
  const cfg = {
    base: 'http://127.0.0.1:9120/',
    out: null,
    widths: parseWidths('1440x900,390x844'),
    chrome: defaultChrome(),
    json: false,
    selfTest: false,
    offline: false,
    help: false,
    readyTimeoutMs: 20000,
    switchTimeoutMs: 10000,
    idleMs: 2000,
    pages: [...DEFAULT_PAGES],
    allowLarge: [],
    theme: null,
  };
  const valued = new Set(['--base', '--out', '--widths', '--chrome', '--ready-timeout', '--switch-timeout', '--idle-ms', '--pages', '--allow-large', '--theme']);
  for (let i = 0; i < argv.length; i += 1) {
    let flag = argv[i];
    let value;
    const eq = flag.indexOf('=');
    if (flag.startsWith('--') && eq > 2) {
      value = flag.slice(eq + 1);
      flag = flag.slice(0, eq);
    }
    if (valued.has(flag)) {
      if (value === undefined) {
        i += 1;
        value = argv[i];
      }
      if (value === undefined || value === '') throw new UsageError(`${flag} needs a value`);
    } else if (value !== undefined) {
      throw new UsageError(`${flag} takes no value`);
    }
    switch (flag) {
      case '--base': cfg.base = parseBase(value); break;
      case '--out': cfg.out = path.resolve(value); break;
      case '--widths': cfg.widths = parseWidths(value); break;
      case '--chrome': cfg.chrome = value; break;
      case '--json': cfg.json = true; break;
      case '--self-test': cfg.selfTest = true; break;
      case '--offline': cfg.offline = true; break;
      case '--help': case '-h': cfg.help = true; break;
      case '--ready-timeout': cfg.readyTimeoutMs = parseInteger(flag, value, 100); break;
      case '--switch-timeout': cfg.switchTimeoutMs = parseInteger(flag, value, 100); break;
      case '--idle-ms': cfg.idleMs = parseInteger(flag, value, 0); break;
      case '--pages': cfg.pages = parsePages(value); break;
      case '--allow-large': cfg.allowLarge.push(value); break;
      case '--theme':
        if (value !== 'light' && value !== 'dark' && value !== 'system') throw new UsageError('--theme is light, dark or system');
        cfg.theme = value;
        break;
      default: throw new UsageError(`unknown argument: ${flag}`);
    }
  }
  if (cfg.offline && !cfg.selfTest) throw new UsageError('--offline only applies to --self-test');
  return cfg;
}

// ───────────────────────────── CDP client (flat sessions over one browser socket) ─────────────────────────────

class Cdp {
  #ws = null;
  #nextId = 0;
  #pending = new Map();
  #listeners = new Map();
  closed = false;
  listenerErrors = [];

  static async connect(url, timeoutMs = 10000) {
    const cdp = new Cdp();
    await cdp.#open(url, timeoutMs);
    return cdp;
  }

  async #open(url, timeoutMs) {
    const ws = new WebSocket(url);
    this.#ws = ws;
    await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new HarnessError(`CDP connect timed out: ${url}`)), timeoutMs);
      ws.addEventListener('open', () => { clearTimeout(timer); resolve(); }, { once: true });
      ws.addEventListener('error', () => { clearTimeout(timer); reject(new HarnessError(`CDP connect failed: ${url}`)); }, { once: true });
    });
    ws.addEventListener('message', (event) => this.#dispatch(event.data));
    ws.addEventListener('close', () => {
      this.closed = true;
      for (const p of this.#pending.values()) {
        clearTimeout(p.timer);
        p.reject(new HarnessError(`CDP socket closed while waiting for ${p.method}`));
      }
      this.#pending.clear();
    });
  }

  #dispatch(raw) {
    const at = performance.now();
    const msg = JSON.parse(typeof raw === 'string' ? raw : Buffer.from(raw).toString('utf8'));
    if (msg.id !== undefined) {
      const p = this.#pending.get(msg.id);
      if (!p) return;
      this.#pending.delete(msg.id);
      clearTimeout(p.timer);
      if (msg.error) p.reject(new HarnessError(`${p.method}: ${msg.error.message}${msg.error.data ? ` (${msg.error.data})` : ''}`));
      else p.resolve(msg.result || {});
      return;
    }
    const fns = this.#listeners.get(msg.method);
    if (!fns) return;
    for (const fn of [...fns]) {
      try {
        fn(msg.params || {}, msg.sessionId || null, at);
      } catch (err) {
        this.listenerErrors.push(`${msg.method}: ${err && err.stack ? err.stack : err}`);
      }
    }
  }

  send(method, params = {}, sessionId = null, timeoutMs = CDP_TIMEOUT_MS) {
    if (this.closed) return Promise.reject(new HarnessError(`CDP socket closed before ${method}`));
    this.#nextId += 1;
    const id = this.#nextId;
    const msg = sessionId ? { id, method, params, sessionId } : { id, method, params };
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.#pending.delete(id);
        reject(new HarnessError(`${method} timed out after ${timeoutMs} ms`));
      }, timeoutMs);
      this.#pending.set(id, { resolve, reject, timer, method });
      this.#ws.send(JSON.stringify(msg));
    });
  }

  on(method, fn) {
    if (!this.#listeners.has(method)) this.#listeners.set(method, new Set());
    this.#listeners.get(method).add(fn);
    return () => this.#listeners.get(method).delete(fn);
  }

  close() {
    if (!this.closed && this.#ws) this.#ws.close();
  }
}

// ───────────────────────────── Chrome process: launch, kill, sweep, profile removal ─────────────────────────────

const ACTIVE_CHROMES = new Set();

function readPortFile(file) {
  try {
    return fs.readFileSync(file, 'utf8');
  } catch (err) {
    if (err.code === 'ENOENT' || err.code === 'EBUSY' || err.code === 'EPERM') return null; // Chrome has not written it yet
    throw err;
  }
}

async function launchChrome(chromePath, log) {
  if (!chromePath) throw new HarnessError(`no default Chrome on ${process.platform}: pass --chrome or set DESK_PERF_CHROME`);
  if (!fs.existsSync(chromePath)) throw new HarnessError(`Chrome executable not found: ${chromePath}`);
  const tmpRoot = os.tmpdir();
  const profileDir = fs.mkdtempSync(path.join(tmpRoot, PROFILE_PREFIX));
  const chrome = { pid: null, child: null, tmpRoot, profileDir, imageName: path.basename(chromePath), exit: null, spawnError: null, stderrTail: '', port: null, wsPath: null, cleaned: false };
  ACTIVE_CHROMES.add(chrome);
  const platformFlags = process.platform === 'darwin' ? ['--use-mock-keychain'] : []; // no Keychain prompt over ssh
  const child = spawn(chromePath, [...CHROME_FLAGS, ...platformFlags, '--remote-debugging-port=0', `--user-data-dir=${profileDir}`, 'about:blank'], {
    stdio: ['ignore', 'ignore', 'pipe'],
    windowsHide: true,
  });
  chrome.child = child; // the handle behind rule (a) in killOwnChild
  child.on('exit', (code, signal) => { chrome.exit = { code, signal }; });
  child.on('error', (err) => { chrome.spawnError = err.message; });
  child.stderr.setEncoding('utf8');
  child.stderr.on('data', (d) => { chrome.stderrTail = (chrome.stderrTail + d).slice(-8192); });
  chrome.pid = child.pid ?? null;
  log(`chrome pid=${chrome.pid} profile=${profileDir}`);
  const portFile = path.join(profileDir, 'DevToolsActivePort');
  const deadline = performance.now() + 20000;
  for (;;) {
    if (chrome.spawnError) throw new HarnessError(`Chrome failed to start: ${chrome.spawnError}`);
    if (chrome.exit) throw new HarnessError(`Chrome exited before DevTools was ready (code ${chrome.exit.code}): ${chrome.stderrTail.trim().slice(-400)}`);
    const text = readPortFile(portFile);
    if (text) {
      const [portLine, wsPath] = text.split(/\r?\n/);
      if (/^\d+$/.test(portLine || '') && (wsPath || '').startsWith('/devtools/browser/')) {
        chrome.port = Number(portLine);
        chrome.wsPath = wsPath.trim();
        return chrome;
      }
    }
    if (performance.now() > deadline) throw new HarnessError('DevToolsActivePort did not appear within 20 s');
    await sleep(50);
  }
}

// Kill rules (independent review S2): a process is killed only when it is (a) a child this run spawned and still holds
// a handle to — ChildProcess.kill(), no PID lookup — or (b) a PID whose command line carries this run's exact
// --user-data-dir=<temp profile> argument and whose creation time still equals the sweep's, re-checked right before
// the kill. No tree or group kill: every Chrome process repeats the argument itself (measured: Windows renderer, gpu,
// utility, crashpad; macOS all 9 helpers, which also exit within 45 ms of the root).
function killOwnChild(child) {
  if (!child || child.exitCode !== null || child.signalCode !== null) return { sent: false, note: 'not running' };
  return { sent: child.kill('SIGKILL') }; // Windows: TerminateProcess on the held handle; POSIX: the pid is not yet reaped
}

// Whole-argument match: bare, fully quoted or value-quoted, followed by whitespace or the end — a longer path or
// another flag that merely contains the path does not match. Windows paths compare case-insensitively.
function markerPattern(profileDir) {
  const p = profileDir.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return `(?:^|\\s)(?:"--user-data-dir=${p}"|--user-data-dir="${p}"|--user-data-dir=${p})(?=\\s|$)`;
}

function hasMarkerArg(commandLine, profileDir, caseInsensitive = process.platform === 'win32') {
  return new RegExp(markerPattern(profileDir), caseInsensitive ? 'i' : '').test(String(commandLine || ''));
}

const powershell = (script, env) => spawnSync(systemBinary('WindowsPowerShell', 'v1.0', 'powershell.exe'), ['-NoProfile', '-NonInteractive', '-Command', script], {
  env: { ...process.env, ...env }, encoding: 'utf8', windowsHide: true, timeout: 120000,
});
const psFailure = (r, what) => (r.error ? r.error.message : String(r.stderr || '')).trim().slice(0, 300) || `${what} exit ${r.status}`;
const posixPs = (args) => spawnSync('ps', args, { encoding: 'utf8', env: { ...process.env, LC_ALL: 'C' } }); // -ww below: macOS ps cuts args to the window width even in a pipe
const PS_LSTART = /^(\w{3}\s+\w{3}\s+\d+\s+\d{2}:\d{2}:\d{2}\s+\d{4})\s+(.*)$/;

// Candidates: identity = pid + creation time (Windows: CIM CreationDate ticks, µs; POSIX: ps lstart, 1 s).
const PS_FIND_MARKED = '$m = $env:DESK_PERF_MARKER; $n = $env:DESK_PERF_IMAGE; Get-CimInstance Win32_Process | '
  + 'Where-Object { $_.Name -eq $n -and $_.CommandLine -and $_.CommandLine.IndexOf($m, [System.StringComparison]::OrdinalIgnoreCase) -ge 0 } | '
  + 'ForEach-Object { [string]$_.ProcessId + [char]9 + [string]$_.CreationDate.ToUniversalTime().Ticks + [char]9 + $_.CommandLine }';

function findMarkedProcesses(profileDir, imageName) {
  if (process.platform === 'win32') {
    const r = powershell(PS_FIND_MARKED, { DESK_PERF_MARKER: profileDir, DESK_PERF_IMAGE: imageName });
    if (r.error || r.status !== 0) return { ok: false, procs: [], error: psFailure(r, 'powershell') };
    const procs = r.stdout.split(/\r?\n/).map((line) => line.split('\t')).filter((f) => f.length >= 3 && /^\d+$/.test(f[0]) && /^\d+$/.test(f[1]))
      .map(([pid, created, ...rest]) => ({ pid: Number(pid), created, commandLine: rest.join('\t') }))
      .filter((p) => p.pid !== process.pid && hasMarkerArg(p.commandLine, profileDir));
    return { ok: true, procs, error: null };
  }
  const r = posixPs(['-A', '-ww', '-o', 'pid=,lstart=,args=']);
  if (r.error || r.status !== 0) return { ok: false, procs: [], error: r.error ? r.error.message : `ps exit ${r.status}` };
  const procs = [];
  for (const line of r.stdout.split('\n')) {
    const m = /^\s*(\d+)\s+(.*)$/.exec(line);
    const rest = m && PS_LSTART.exec(m[2]);
    if (!rest || Number(m[1]) === process.pid || !hasMarkerArg(rest[2], profileDir)) continue;
    procs.push({ pid: Number(m[1]), created: rest[1].replace(/\s+/g, ' '), commandLine: rest[2] });
  }
  return { ok: true, procs, error: null };
}

// Windows: the Process handle is taken first, so the PID stays bound to that process while its start time (through the
// handle), CIM creation time and command line are compared and Kill() uses the same handle — no reuse window. Every
// variable is reset per target and every check sits in one try: a failing check can only ever yield "mismatch".
const PS_KILL_VERIFIED = '$re = $env:DESK_PERF_MARKER_RE; foreach ($t in ($env:DESK_PERF_TARGETS -split ";")) { '
  + 'if (-not $t) { continue }; $id = 0; $ticks = [long]0; $p = $null; $c = $null; $same = $false; '
  + 'try { $f = $t -split ","; $id = [int]$f[0]; $ticks = [long]$f[1] } catch { "0 error bad target"; continue }; '
  + 'try { $p = [System.Diagnostics.Process]::GetProcessById($id) } catch { "$id gone"; continue }; '
  + 'try { $null = $p.Handle } catch { "$id inaccessible"; $p.Dispose(); continue }; '
  + 'try { $c = Get-CimInstance Win32_Process -Filter ("ProcessId=" + $id); '
  + '$same = ($null -ne $c) -and ([math]::Abs($p.StartTime.ToUniversalTime().Ticks - $ticks) -lt 10) -and ([math]::Abs($c.CreationDate.ToUniversalTime().Ticks - $ticks) -lt 10) '
  + '-and [bool]$c.CommandLine -and [regex]::IsMatch([string]$c.CommandLine, $re, "IgnoreCase") } catch { $same = $false }; '
  + 'if ($same) { try { $p.Kill(); "$id killed" } catch { "$id error " + $_.Exception.Message } } else { "$id mismatch" }; '
  + '$p.Dispose() }';

// (b): kills a candidate only if it still has the same identity and the exact marker argument; returns one result per
// candidate: killed | mismatch | gone | inaccessible | error.
function killVerified(procs, profileDir) {
  if (!procs.length) return [];
  if (process.platform === 'win32') {
    // ticks (~6.4e17) exceed 2^53: they travel as the digit string from the sweep, never through Number()
    const targets = procs.map((p) => `${Number(p.pid)},${/^\d+$/.test(String(p.created)) ? p.created : '0'}`).join(';');
    const r = powershell(PS_KILL_VERIFIED, { DESK_PERF_MARKER_RE: markerPattern(profileDir), DESK_PERF_TARGETS: targets });
    if (r.error || r.status !== 0) return procs.map((p) => ({ pid: p.pid, result: 'error', detail: psFailure(r, 'powershell') }));
    const lines = new Map(r.stdout.split(/\r?\n/).map((l) => /^(\d+) (\w+)\s*(.*)$/.exec(l.trim())).filter(Boolean).map((m) => [Number(m[1]), { result: m[2], detail: m[3] || null }]));
    return procs.map((p) => ({ pid: p.pid, ...(lines.get(p.pid) || { result: 'error', detail: 'no answer from the verifier' }) }));
  }
  return procs.map((p) => {
    const r = posixPs(['-p', String(p.pid), '-ww', '-o', 'lstart=,args=']);
    if (r.error) return { pid: p.pid, result: 'error', detail: r.error.message };
    if (r.status !== 0) return { pid: p.pid, result: 'gone', detail: null }; // ps -p exits 1 for an unknown pid
    const m = PS_LSTART.exec(r.stdout.trim());
    if (!m || m[1].replace(/\s+/g, ' ') !== String(p.created) || !hasMarkerArg(m[2], profileDir)) return { pid: p.pid, result: 'mismatch', detail: null };
    try {
      process.kill(p.pid, 'SIGKILL'); // POSIX has no handle to pin; the re-check above is the last step before the signal
      return { pid: p.pid, result: 'killed', detail: null };
    } catch (err) {
      return { pid: p.pid, result: err.code === 'ESRCH' ? 'gone' : 'error', detail: err.code === 'ESRCH' ? null : err.message };
    }
  });
}

function assertOwnProfile(profileDir, tmpRoot) {
  if (path.dirname(profileDir) !== tmpRoot || !PROFILE_RE.test(path.basename(profileDir))) {
    throw new HarnessError(`refusing to delete a path this run did not create: ${profileDir}`);
  }
}

function removeProfile(profileDir, tmpRoot) {
  assertOwnProfile(profileDir, tmpRoot);
  const st = fs.lstatSync(profileDir, { throwIfNoEntry: false });
  if (!st) return true;
  if (st.isSymbolicLink() || !st.isDirectory()) throw new HarnessError(`refusing to delete a non-directory: ${profileDir}`);
  fs.rmSync(profileDir, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
  return !fs.existsSync(profileDir);
}

// Measured on Windows: a terminated browser's 'exit' event follows ~2 s later, and file handles in the profile can
// outlive the processes briefly (EPERM right after exit, removal succeeds moments later). Synchronous so the process
// 'exit' handler can use it too.
const LOCK_CODES = Object.freeze(['EPERM', 'EBUSY', 'ENOTEMPTY', 'EACCES']);

function removeProfileWithRetry(profileDir, tmpRoot, timeoutMs) {
  const deadline = performance.now() + timeoutMs;
  const pause = new Int32Array(new SharedArrayBuffer(4));
  for (;;) {
    try {
      return removeProfile(profileDir, tmpRoot);
    } catch (err) {
      if (!LOCK_CODES.includes(err.code) || performance.now() > deadline) throw err;
    }
    Atomics.wait(pause, 0, 0, 500);
  }
}

function pidAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    return err.code === 'EPERM';
  }
}

// When the OS has not finished terminating a killed Chrome, its profile stays locked. A detached helper then retries
// the removal of exactly that directory every 2 s for up to 15 minutes; it kills nothing and touches no other path.
// The path travels in the environment, not argv, so the POSIX `ps args` sweep never mistakes the helper for Chrome.
const DEFERRED_REMOVAL = `const fs = require('fs');
const os = require('os');
const path = require('path');
const dir = process.env.DESK_PERF_PROFILE || '';
if (path.dirname(dir) !== os.tmpdir() || !${PROFILE_RE}.test(path.basename(dir))) process.exit(2);
const end = Date.now() + 15 * 60 * 1000;
let lastError = null;
const tick = () => {
  try { fs.rmSync(dir, { recursive: true, force: true }); } catch (err) { lastError = err.code; }
  if (!fs.existsSync(dir)) process.exit(0);
  if (Date.now() > end) { process.stderr.write('profile still locked: ' + lastError); process.exit(1); }
  setTimeout(tick, 2000);
};
tick();`;

function deferProfileRemoval(profileDir, tmpRoot) {
  assertOwnProfile(profileDir, tmpRoot);
  const helper = spawn(process.execPath, ['-e', DEFERRED_REMOVAL], {
    env: { ...process.env, DESK_PERF_PROFILE: profileDir }, detached: true, stdio: 'ignore', windowsHide: true,
  });
  helper.unref();
  return { helper_pid: helper.pid ?? null, profile_dir: profileDir, retry_for_min: 15 };
}

// Termination time depends on machine load: measured 2–3 s on an idle machine and 3.6 s to over 2 min with 2.5–3 GB
// of 32 GB free. While waiting, liveness is checked cheaply (exit event, process.kill(pid, 0)); the command-line sweep
// (a PowerShell/CIM query that itself takes seconds under load) runs once after the wait and once after any re-kill.
async function shutdownChrome(chrome, log) {
  const started = performance.now();
  const out = { pid: chrome.pid, profile_dir: chrome.profileDir, kill: null, exited: false, swept_pids: [], swept_kills: [], sweep_ok: null, sweep_error: null, leftover_pids: [], profile_removed: false, deferred_removal: null, errors: [], ms: null };
  if (chrome.exit === null && chrome.child) {
    out.kill = killOwnChild(chrome.child); // rule (a): the browser process through the handle this run holds
    let lastLog = performance.now();
    while (chrome.exit === null && performance.now() - started < 120000) {
      if (performance.now() - lastLog >= 10000) {
        log(`cleanup: waiting for Chrome pid ${chrome.pid} to terminate (${Math.round((performance.now() - started) / 1000)} s)`);
        lastLog = performance.now();
      }
      await sleep(100);
    }
  } else {
    out.kill = { status: null, error: null, note: chrome.pid ? 'already exited' : 'never started' };
  }
  out.exited = chrome.exit !== null || !chrome.pid;
  // Authoritative check: any process still carrying this run's exact profile argument (a helper that outlived the
  // browser); each one is killed only after rule (b)'s re-check.
  let sweep = findMarkedProcesses(chrome.profileDir, chrome.imageName);
  if (sweep.ok && sweep.procs.length) {
    out.swept_pids = sweep.procs.map((p) => p.pid);
    out.swept_kills = killVerified(sweep.procs, chrome.profileDir);
    await waitUntil(() => sweep.procs.every((p) => !pidAlive(p.pid)), 30000, 250);
    sweep = findMarkedProcesses(chrome.profileDir, chrome.imageName);
    out.exited = chrome.exit !== null;
  }
  out.sweep_ok = sweep.ok;
  out.sweep_error = sweep.error;
  out.leftover_pids = sweep.procs.map((p) => p.pid);
  try {
    out.profile_removed = removeProfileWithRetry(chrome.profileDir, chrome.tmpRoot, sweep.ok && sweep.procs.length === 0 ? 20000 : 2000);
  } catch (err) {
    out.errors.push(err.message);
  }
  if (!out.profile_removed) {
    try {
      out.deferred_removal = deferProfileRemoval(chrome.profileDir, chrome.tmpRoot);
    } catch (err) {
      out.errors.push(`deferred removal: ${err.message}`);
    }
  }
  out.ms = r1(performance.now() - started);
  chrome.cleaned = true;
  ACTIVE_CHROMES.delete(chrome);
  return out;
}

function installExitCleanup() {
  process.on('exit', () => {
    for (const chrome of ACTIVE_CHROMES) {
      if (chrome.cleaned) continue;
      if (chrome.exit === null) killOwnChild(chrome.child); // rule (a)
      const sweep = findMarkedProcesses(chrome.profileDir, chrome.imageName); // synchronous: fine inside 'exit'
      if (sweep.ok) killVerified(sweep.procs, chrome.profileDir); // rule (b)
      try {
        if (!removeProfileWithRetry(chrome.profileDir, chrome.tmpRoot, 5000)) deferProfileRemoval(chrome.profileDir, chrome.tmpRoot);
      } catch (err) {
        if (LOCK_CODES.includes(err.code)) deferProfileRemoval(chrome.profileDir, chrome.tmpRoot);
        process.stderr.write(`perf-gate: temp profile ${chrome.profileDir}: ${err.message}\n`);
      }
    }
  });
  for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) process.on(signal, () => process.exit(EXIT.HARNESS_ERROR));
}

// ───────────────────────────── in-page probe and expressions ─────────────────────────────

// Injected before any page script: ready timestamp (MutationObserver on <html> only), long tasks, layout shifts,
// keydown times. A shifted node is described when its entry arrives (it may be gone by the time the gate reads).
const PAGE_PROBE = `(() => {
  if (Object.prototype.hasOwnProperty.call(window, '__deskPerf')) return;
  const state = { readyAt: null, longTasks: [], longTaskError: null, layoutShifts: [], layoutShiftError: null, keys: [] };
  const name = (el) => {
    const cls = typeof el.className === 'string' ? el.className.trim().split(' ').filter(Boolean).slice(0, 2) : [];
    const page = el.getAttribute('data-page');
    return el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') + (page ? '[data-page=' + page + ']' : '') + (cls.length ? '.' + cls.join('.') : '');
  };
  const describe = (node) => {
    const el = node && node.nodeType === 3 ? node.parentElement : node;
    if (!el || el.nodeType !== 1) return null;
    const chain = [name(el)];
    for (let p = el.parentElement; p && chain.length < 4 && p !== document.body && p !== document.documentElement; p = p.parentElement) chain.unshift(name(p));
    return chain.join(' > ') + (node.nodeType === 3 ? ' (text)' : '');
  };
  const rect = (r) => (r ? { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height) } : null);
  const keepTasks = (list) => { for (const e of list) state.longTasks.push({ start: e.startTime, duration: e.duration }); };
  const keepShifts = (list) => {
    for (const e of list) {
      state.layoutShifts.push({ start: e.startTime, value: e.value, recentInput: e.hadRecentInput,
        sources: (e.sources || []).map((s) => ({ node: describe(s.node), from: rect(s.previousRect), to: rect(s.currentRect) })) });
    }
  };
  const observe = (type, keep, errorKey) => {
    // observe() on an unsupported type only warns and records nothing, which would read as a clean 0
    if (!(PerformanceObserver.supportedEntryTypes || []).includes(type)) {
      state[errorKey] = type + ' entries are not supported by this browser';
      return null;
    }
    try {
      const observer = new PerformanceObserver((list) => keep(list.getEntries()));
      observer.observe({ type, buffered: true });
      return observer;
    } catch (err) {
      state[errorKey] = String((err && err.message) || err);
      return null;
    }
  };
  const tasks = observe('longtask', keepTasks, 'longTaskError');
  const shifts = observe('layout-shift', keepShifts, 'layoutShiftError');
  state.flush = () => {
    if (tasks) keepTasks(tasks.takeRecords());
    if (shifts) keepShifts(shifts.takeRecords());
    return { longTasks: state.longTasks, longTaskError: state.longTaskError, layoutShifts: state.layoutShifts, layoutShiftError: state.layoutShiftError };
  };
  Object.defineProperty(window, '__deskPerf', { value: state });
  const check = () => {
    const el = document.documentElement;
    if (state.readyAt === null && el && el.getAttribute('data-desk-ready') === '1') state.readyAt = performance.now();
  };
  const watchRoot = () => {
    new MutationObserver(check).observe(document.documentElement, { attributes: true, attributeFilter: ['data-desk-ready'] });
    check();
  };
  if (document.documentElement) watchRoot();
  else new MutationObserver((_, mo) => { if (document.documentElement) { mo.disconnect(); watchRoot(); } }).observe(document, { childList: true });
  window.addEventListener('keydown', (e) => { state.keys.push({ key: e.key, t: e.timeStamp }); }, true);
})();`;

const READY_EXPR = `(() => {
  const p = window.__deskPerf;
  return { probe: !!p, readyAt: p ? p.readyAt : null, origin: performance.timeOrigin, href: location.href,
    flag: document.documentElement ? document.documentElement.getAttribute('data-desk-ready') : null };
})()`;

const SHOWN_FN = `(el) => (typeof el.checkVisibility === 'function'
  ? el.checkVisibility({ visibilityProperty: true, checkVisibilityCSS: true })
  : el.getClientRects().length > 0)`;

const VISIBLE_PAGES_EXPR = `(() => {
  const shown = ${SHOWN_FN};
  return {
    pages: [...document.querySelectorAll('[data-page]')].filter(shown).map((el) => ({ page: el.getAttribute('data-page'), subtab: el.getAttribute('data-subtab') })),
    active: document.activeElement ? document.activeElement.tagName.toLowerCase() : null,
    now: performance.now(),
    keys: window.__deskPerf ? window.__deskPerf.keys.length : 0,
  };
})()`;

function waitRootExpr(page, timeoutMs) {
  const limit = Math.max(0, Math.round(timeoutMs));
  return `new Promise((resolve) => {
    const shown = ${SHOWN_FN};
    const selector = '[data-page="${page}"]';
    const limit = performance.now() + ${limit};
    let done = false;
    const finish = (value) => { if (!done) { done = true; resolve(value); } };
    const tick = () => {
      if (done) return;
      for (const el of document.querySelectorAll(selector)) {
        if (shown(el)) return finish({ found: true, t: performance.now(), subtab: el.getAttribute('data-subtab') });
      }
      if (performance.now() >= limit) return finish({ found: false, t: performance.now() });
      requestAnimationFrame(tick);
    };
    setTimeout(() => { tick(); finish({ found: false, t: performance.now() }); }, ${limit} + 50);
    tick();
  })`;
}

function afterSwitchExpr(keysFrom) {
  return `(() => {
    const shown = ${SHOWN_FN};
    const p = window.__deskPerf;
    return {
      now: performance.now(),
      keys: p ? p.keys.slice(${Number(keysFrom) || 0}) : [],
      pages: [...document.querySelectorAll('[data-page]')].filter(shown).map((el) => el.getAttribute('data-page')),
      path: location.pathname + location.search + location.hash,
    };
  })()`;
}

const OVERFLOW_EXPR = `(() => {
  const d = document.scrollingElement || document.documentElement;
  const sw = d.scrollWidth;
  const cw = d.clientWidth;
  const out = { scroll_width: sw, client_width: cw, px: Math.max(0, sw - cw), offenders: [] };
  if (sw > cw && document.body) {
    const clipped = (el) => {
      for (let p = el.parentElement; p && p !== document.body && p !== document.documentElement; p = p.parentElement) {
        if (getComputedStyle(p).overflowX !== 'visible') return true;
      }
      return false;
    };
    const all = document.body.getElementsByTagName('*');
    for (let i = 0; i < all.length && i < 20000 && out.offenders.length < 8; i += 1) {
      const el = all[i];
      const box = el.getBoundingClientRect();
      if (box.width > 0 && box.right > cw + 0.5 && getComputedStyle(el).position !== 'fixed' && !clipped(el)) {
        const cls = typeof el.className === 'string' ? el.className : (el.className && el.className.baseVal) || '';
        out.offenders.push({ tag: el.tagName.toLowerCase(), id: el.id || null, class: cls.slice(0, 60), right: Math.round(box.right), width: Math.round(box.width) });
      }
    }
  }
  return out;
})()`;

const PROBE_ENTRIES_EXPR = `(() => {
  const p = window.__deskPerf;
  return p ? p.flush() : null;
})()`;

async function evalValue(S, expression, timeoutMs = CDP_TIMEOUT_MS) {
  const r = await S('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, timeoutMs);
  if (r.exceptionDetails) {
    const d = r.exceptionDetails;
    throw new HarnessError(`page evaluate failed: ${(d.exception && d.exception.description) || d.text}`);
  }
  return r.result ? r.result.value : undefined;
}

async function waitReady(S, timeoutMs, startedAt, notOrigin) {
  const deadline = startedAt + timeoutMs;
  let last = null;
  let lastError = null;
  while (performance.now() < deadline) {
    try {
      const v = await evalValue(S, READY_EXPR, 5000);
      last = v;
      if (v && v.probe && v.readyAt !== null && v.origin !== notOrigin) {
        return { ok: true, readyAt: v.readyAt, origin: v.origin, href: v.href, detectedAt: performance.now() };
      }
    } catch (err) {
      lastError = err.message; // the execution context is replaced while the document navigates; poll again
    }
    await sleep(25);
  }
  return { ok: false, last, lastError };
}

// No nativeVirtualKeyCode: it is platform specific. On macOS 49 is kVK_Space, and Chrome 154 answered one press with
// a flood of synthetic "Space" keydowns (167,932 in 14 presses, measured) that kept switching pages on their own.
async function pressDigit(S, n) {
  const key = String(n);
  const code = `Digit${n}`;
  const vk = 48 + n;
  await S('Input.dispatchKeyEvent', { type: 'keyDown', key, code, text: key, unmodifiedText: key, windowsVirtualKeyCode: vk });
  await S('Input.dispatchKeyEvent', { type: 'keyUp', key, code, windowsVirtualKeyCode: vk });
}

// ───────────────────────────── per-page traffic / console recorder ─────────────────────────────

// Switch timing separates background refreshes from what the switch itself asked for (§14 stream contract, as the
// ui/desk data layer implements it: protocol.ts TOPICS / HEALTH_POLL_MS / FALLBACK_POLL_MS, worker.ts onSocketMessage).
const STREAM_TOPIC_PATHS = Object.freeze({
  safety: ['/api/v1/safety'],
  index_strip: ['/api/v1/index-strip'],
  symbols: ['/api/v1/symbols/dictionary', '/api/v1/symbols/search'],
});
const HEALTH_PATH = '/api/v1/health';
const STREAM_PATH = '/ws/v1';
const FALLBACK_TOPICS = Object.freeze(['safety', 'index_strip']);
const STREAM_DOWN_MS = 5000; // the client polls safety/index_strip once the stream has been down this long
const SWITCH_RULE = 'switch-background-v1: switch_ms = max(root visible, last switch-caused request); background (listed, not judged) = '
  + 'GET of a topic after its WS invalidate in the window, every shell topic after a hello/seq-gap resync in the window, '
  + '/api/v1/health polls, safety/index-strip polls while the stream is down >= 5 s; anything else counts';

// One /ws/v1 frame → the refetch it asks the client for: its topic, or a resync of every topic (hello, a seq that does
// not follow the last one, an unknown topic). Returns the new last seq.
function streamSignal(msg, lastSeq) {
  if (!msg || typeof msg !== 'object' || !Number.isInteger(msg.seq)) return { signal: null, seq: lastSeq };
  if (msg.type === 'hello') return { signal: { kind: 'resync', reason: 'hello' }, seq: msg.seq };
  if (msg.type !== 'invalidate') return { signal: null, seq: lastSeq };
  if (lastSeq === null || msg.seq !== lastSeq + 1) return { signal: { kind: 'resync', reason: 'gap' }, seq: msg.seq };
  if (!Object.hasOwn(STREAM_TOPIC_PATHS, msg.topic)) return { signal: { kind: 'resync', reason: 'unknown-topic' }, seq: msg.seq };
  return { signal: { kind: 'invalidate', topic: msg.topic }, seq: msg.seq };
}

// A request of a switch window is background only when one of the rules above explains it; otherwise it is the
// switch's own (conservative). `signals` carry the Node receipt time `at` of each frame.
function classifyBackground(pathname, at, windowStart, signals, streamDownMs) {
  if (pathname === HEALTH_PATH) return { rule: 'health-poll', topic: 'health' };
  const topic = Object.keys(STREAM_TOPIC_PATHS).find((k) => STREAM_TOPIC_PATHS[k].includes(pathname));
  if (!topic) return null;
  const s = signals.find((x) => x.at >= windowStart && x.at <= at && (x.kind === 'resync' || x.topic === topic));
  if (s) return { rule: s.kind === 'resync' ? `stream-resync:${s.reason}` : `invalidate:${topic}`, topic };
  if (FALLBACK_TOPICS.includes(topic) && streamDownMs >= STREAM_DOWN_MS) return { rule: 'fallback-poll', topic };
  return null;
}

const bodySize = (r) => Math.max(r.decoded, Math.max(0, r.encoded - r.headerBytes));

function frameBytes(response) {
  const payload = (response && response.payloadData) || '';
  return response && response.opcode === 1 ? Buffer.byteLength(payload, 'utf8') : Buffer.from(payload, 'base64').length;
}

function argText(arg) {
  if (!arg) return '';
  if (arg.type === 'string') return arg.value;
  if (arg.value !== undefined) return JSON.stringify(arg.value);
  return arg.description || arg.type;
}

class Recorder {
  constructor(cdp, pageSession, baseUrl) {
    this.cdp = cdp;
    this.origin = new URL(baseUrl).origin;
    this.sessions = new Map([[pageSession, 'page']]);
    this.phase = 'setup';
    this.requests = new Map();
    this.inflight = new Set();
    this.lastActivity = performance.now();
    this.frames = [];
    this.errors = [];
    this.consoleCounts = {};
    this.crashes = 0;
    this.notes = [];
    this.attached = [];
    this.window = null; // { start } while a page switch is being measured
    this.signals = []; // /ws/v1 frames that ask for a refetch: { at, kind, topic?, reason? }
    this.streamSeq = null;
    this.unparsedFrames = 0;
    this.sockets = new Map(); // requestId → { desk, openAt, closedAt }
    this.startedAt = performance.now();
    this.unsubscribe = [];
    this.#wire();
  }

  // How long the desk stream (/ws/v1) has been without an open socket at `at`; 0 while one is open.
  streamDownFor(at) {
    let lastClose = null;
    for (const s of this.sockets.values()) {
      if (!s.desk) continue;
      if (s.openAt !== null && s.openAt <= at && (s.closedAt === null || s.closedAt > at)) return 0;
      if (s.closedAt !== null && s.closedAt <= at) lastClose = Math.max(lastClose ?? s.closedAt, s.closedAt);
    }
    return at - (lastClose ?? this.startedAt);
  }

  #on(method, fn) {
    this.unsubscribe.push(this.cdp.on(method, (params, sessionId, at) => {
      if (this.sessions.has(sessionId)) fn(params, sessionId, at);
    }));
  }

  // A request can be reported on two sessions: a dedicated Worker's script request starts on the page session
  // while its response, data and completion arrive on the worker session. The response/body events are taken
  // from the first session that reports them (no double count); completion is accepted from either session.
  #bodyOwner(p, sid) {
    const r = this.requests.get(p.requestId);
    if (!r || (r.respSid !== null && r.respSid !== sid)) return null;
    r.respSid = sid;
    return r;
  }

  #complete(r, at) {
    r.endAt = at;
    this.inflight.delete(r.id);
    if (!r.background) this.lastActivity = at;
  }

  #wire() {
    this.#on('Target.attachedToTarget', (p) => { this.#adopt(p); });
    this.#on('Target.detachedFromTarget', (p) => { this.sessions.delete(p.sessionId); });
    this.#on('Network.requestWillBeSent', (p, sid, at) => {
      const url = (p.request && p.request.url) || '';
      if (!/^https?:/i.test(url)) return;
      const known = this.requests.get(p.requestId);
      if (known) {
        if (known.sid === sid && p.redirectResponse) {
          known.redirects += 1;
          known.url = url;
          if (!known.background) this.lastActivity = at;
        }
        return;
      }
      // decided once, when the request starts: background requests neither hold a switch open nor count as its data
      const bg = this.window ? classifyBackground(new URL(url).pathname, at, this.window.start, this.signals, this.streamDownFor(at)) : null;
      const rec = {
        id: p.requestId, sid, respSid: null, session: this.sessions.get(sid), url, method: p.request.method, type: p.type || null,
        phase: this.phase, startAt: at, respondedAt: null, lastDataAt: null, endAt: null, status: null, mime: null,
        contentEncoding: null, contentLength: null, headerBytes: 0, encoded: 0, decoded: 0, fromCache: false, finished: false,
        failed: null, redirects: 0, background: bg ? { ...bg, windowStart: this.window.start } : null,
      };
      this.requests.set(p.requestId, rec);
      if (rec.background) return;
      if (rec.type !== 'EventSource') this.inflight.add(p.requestId);
      this.lastActivity = at;
    });
    this.#on('Network.requestServedFromCache', (p) => {
      const r = this.requests.get(p.requestId);
      if (r) r.fromCache = true;
    });
    this.#on('Network.responseReceived', (p, sid, at) => {
      const r = this.#bodyOwner(p, sid);
      if (!r) return;
      const res = p.response || {};
      r.status = typeof res.status === 'number' ? res.status : null;
      r.mime = res.mimeType || null;
      r.headerBytes = res.encodedDataLength || 0;
      const header = (name) => {
        const key = Object.keys(res.headers || {}).find((k) => k.toLowerCase() === name);
        return key ? String(res.headers[key]) : null;
      };
      const length = header('content-length');
      r.contentLength = length === null ? null : Number(length);
      r.contentEncoding = header('content-encoding');
      if (res.fromDiskCache || res.fromPrefetchCache || res.fromServiceWorker) r.fromCache = true;
      if (!r.type && p.type) r.type = p.type;
      r.respondedAt = at;
      r.lastDataAt = at;
      if (r.type !== 'EventSource' && !r.background) this.lastActivity = at;
    });
    this.#on('Network.dataReceived', (p, sid, at) => {
      const r = this.#bodyOwner(p, sid);
      if (!r) return;
      r.decoded += p.dataLength || 0;
      r.lastDataAt = at;
    });
    this.#on('Network.loadingFinished', (p, sid, at) => {
      const r = this.requests.get(p.requestId);
      if (!r) return;
      r.encoded = Math.max(r.encoded, p.encodedDataLength || 0);
      if (r.finished || r.failed) return;
      r.finished = true;
      this.#complete(r, at);
    });
    this.#on('Network.loadingFailed', (p, sid, at) => {
      const r = this.requests.get(p.requestId);
      if (!r || r.finished || r.failed) return;
      r.failed = { error: p.errorText || null, canceled: !!p.canceled, blocked: p.blockedReason || null };
      this.#complete(r, at);
    });
    this.#on('Network.webSocketCreated', (p) => {
      this.sockets.set(p.requestId, { desk: new URL(p.url).pathname === STREAM_PATH, openAt: null, closedAt: null });
    });
    this.#on('Network.webSocketHandshakeResponseReceived', (p, sid, at) => {
      const s = this.sockets.get(p.requestId);
      if (s) s.openAt = at;
    });
    this.#on('Network.webSocketClosed', (p, sid, at) => {
      const s = this.sockets.get(p.requestId);
      if (s) s.closedAt = at;
    });
    this.#on('Network.webSocketFrameReceived', (p, sid, at) => {
      this.frames.push({ phase: this.phase, at, dir: 'in', bytes: frameBytes(p.response) });
      const s = this.sockets.get(p.requestId);
      const payload = p.response && p.response.opcode === 1 ? p.response.payloadData || '' : '';
      if (!s || !s.desk || !payload.startsWith('{')) return;
      let msg;
      try {
        msg = JSON.parse(payload);
      } catch {
        this.unparsedFrames += 1; // not a stream message: it explains no request, so nothing is excused by it
        return;
      }
      const { signal, seq } = streamSignal(msg, this.streamSeq);
      this.streamSeq = seq;
      if (signal) this.signals.push({ at, ...signal });
    });
    this.#on('Network.webSocketFrameSent', (p, sid, at) => { this.frames.push({ phase: this.phase, at, dir: 'out', bytes: frameBytes(p.response) }); });
    this.#on('Runtime.consoleAPICalled', (p, sid) => {
      this.consoleCounts[p.type] = (this.consoleCounts[p.type] || 0) + 1;
      if (p.type !== 'error' && p.type !== 'assert') return;
      const top = p.stackTrace && p.stackTrace.callFrames && p.stackTrace.callFrames[0];
      this.#error(`console.${p.type}`, sid, (p.args || []).map(argText).join(' '), top && top.url, top ? top.lineNumber + 1 : null);
    });
    this.#on('Runtime.exceptionThrown', (p, sid) => {
      const d = p.exceptionDetails || {};
      this.#error('exception', sid, (d.exception && d.exception.description) || d.text || 'exception', d.url, typeof d.lineNumber === 'number' ? d.lineNumber + 1 : null);
    });
    this.#on('Log.entryAdded', (p, sid) => {
      const e = p.entry || {};
      if (e.level === 'error') this.#error(`log.${e.source || 'other'}`, sid, e.text || '', e.url, typeof e.lineNumber === 'number' ? e.lineNumber + 1 : null);
    });
    this.#on('Page.javascriptDialogOpening', (p, sid) => {
      this.#error('dialog', sid, `${p.type}: ${p.message}`, p.url, null);
      this.cdp.send('Page.handleJavaScriptDialog', { accept: false }, sid).catch((err) => this.notes.push(`dialog dismiss failed: ${err.message}`));
    });
    this.#on('Inspector.targetCrashed', () => { this.crashes += 1; });
  }

  // Page-session auto-attach brings dedicated workers and service workers (measured on Chrome 153; shared workers
  // are not attached, see the uncaptured_workers check). Every command, the resume included, is sent before any reply
  // is awaited: a service worker paused for the debugger answers Runtime.enable only once it runs, so awaiting the
  // replies first would deadlock it (and with it navigator.serviceWorker.register()).
  #adopt(p) {
    const sid = p.sessionId;
    const info = p.targetInfo || {};
    const type = info.type || 'unknown';
    this.sessions.set(sid, type);
    this.attached.push({ id: info.targetId || null, type, url: info.url || null });
    const commands = [
      ['Network.enable', NETWORK_BUFFERS],
      ['Runtime.enable', {}],
      ['Log.enable', {}],
      ['Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: true, flatten: true }],
    ];
    if (p.waitingForDebugger) commands.push(['Runtime.runIfWaitingForDebugger', {}]);
    const replies = commands.map(([method, params]) => this.cdp.send(method, params, sid).then(() => null, (err) => `${type} ${method}: ${err.message}`));
    Promise.all(replies).then((notes) => { for (const note of notes) if (note) this.notes.push(note); });
  }

  #error(kind, sid, text, url, line) {
    this.errors.push({
      kind, phase: this.phase, session: this.sessions.get(sid) || 'unknown',
      text: String(text).split('\n').slice(0, 3).join(' | ').slice(0, 400), url: url ? this.short(url) : null, line: line ?? null,
    });
  }

  begin(phase, at = performance.now()) {
    this.phase = phase;
    this.lastActivity = at;
    this.window = /^(cold|warm):/.test(phase) ? { start: at } : null;
  }

  // Background requests of one switch phase with their final numbers (called after the passes, once they finished).
  backgroundFor(phase) {
    return [...this.requests.values()].filter((r) => r.phase === phase && r.background).map((r) => ({
      url: this.short(r.url), topic: r.background.topic, rule: r.background.rule, start_ms: r1(r.startAt - r.background.windowStart),
      ms: r.endAt === null ? null : r1(r.endAt - r.startAt), status: r.status, encoded: r.encoded, decoded: r.decoded,
    }));
  }

  short(url) {
    return url.startsWith(this.origin) ? url.slice(this.origin.length) || '/' : url;
  }

  isApi(r) {
    return new URL(r.url).pathname.includes('/api/');
  }

  // Requests that keep the network busy: no response yet, or body data arrived within the quiet window. A request
  // whose headers arrived and whose body then saw no data event for the quiet window is one the page never drained
  // (Chrome reports loadingFinished only once the page reads a fetch body); it does not hold the switch open and is
  // reported as unread_bodies instead.
  #blocking(now, quietMs) {
    const list = [];
    for (const id of this.inflight) {
      const r = this.requests.get(id);
      if (r.respondedAt !== null && now - r.lastDataAt >= quietMs) continue;
      list.push(r);
    }
    return list;
  }

  async waitIdle(quietMs, deadline) {
    for (;;) {
      const now = performance.now();
      const busy = this.#blocking(now, quietMs);
      if (busy.length === 0 && now - this.lastActivity >= quietMs) return { ok: true, lastActivity: this.lastActivity };
      if (now >= deadline) return { ok: false, lastActivity: this.lastActivity, pending: busy.map((r) => this.short(r.url)).slice(0, 10) };
      await sleep(10);
    }
  }

  row(r) {
    return {
      url: this.short(r.url), type: r.type, status: r.status, session: r.session, encoding: r.contentEncoding, encoded: r.encoded,
      decoded: r.decoded, body: bodySize(r), from_cache: r.fromCache, ms: r.endAt === null ? null : r1(r.endAt - r.startAt),
    };
  }

  // The phase's own requests; background ones of a switch are listed separately (backgroundFor), never summed here.
  summarize(phase, listCap = 200) {
    const reqs = [...this.requests.values()].filter((r) => r.phase === phase && !r.background);
    const api = reqs.filter((r) => this.isApi(r));
    const assets = reqs.filter((r) => !this.isApi(r));
    const frames = this.frames.filter((f) => f.phase === phase && f.dir === 'in');
    const total = (list, key) => list.reduce((n, r) => n + r[key], 0);
    return {
      requests: reqs.length,
      encoded_bytes: total(reqs, 'encoded'),
      api_requests: api.length,
      api_encoded_bytes: total(api, 'encoded'),
      api_decoded_bytes: total(api, 'decoded'),
      asset_requests: assets.length,
      asset_encoded_bytes: total(assets, 'encoded'),
      asset_decoded_bytes: total(assets, 'decoded'),
      js_encoded_bytes: total(reqs.filter((r) => r.type === 'Script'), 'encoded'),
      ws_frames_in: frames.length,
      ws_bytes_in: total(frames, 'bytes'),
      unfinished: reqs.filter((r) => !r.finished && !r.failed && r.respondedAt === null).map((r) => this.short(r.url)),
      unread_bodies: reqs.filter((r) => !r.finished && !r.failed && r.respondedAt !== null).map((r) => ({ url: this.short(r.url), status: r.status, content_length: r.contentLength })),
      failed: reqs.filter((r) => r.failed && !r.failed.canceled).map((r) => ({ url: this.short(r.url), error: r.failed.error })),
      http_errors: reqs.filter((r) => typeof r.status === 'number' && r.status >= 400).map((r) => ({ url: this.short(r.url), status: r.status })),
      list: reqs.slice(0, listCap).map((r) => this.row(r)),
      list_truncated: Math.max(0, reqs.length - listCap),
    };
  }

  largest(allowLarge) {
    let normal = null;
    let exempt = null;
    for (const r of this.requests.values()) {
      if (!r.finished) continue;
      const item = { url: this.short(r.url), size: bodySize(r), decoded: r.decoded, encoded: r.encoded, phase: r.phase };
      if (allowLarge.some((s) => r.url.includes(s))) {
        if (!exempt || item.size > exempt.size) exempt = item;
      } else if (!normal || item.size > normal.size) {
        normal = item;
      }
    }
    return { normal, exempt };
  }

  documentInfo() {
    const doc = [...this.requests.values()].find((r) => r.type === 'Document');
    return doc ? { url: this.short(doc.url), status: doc.status, failed: doc.failed } : null;
  }

  dispose() {
    for (const off of this.unsubscribe) off();
    this.unsubscribe = [];
  }
}

// ───────────────────────────── measurement ─────────────────────────────

const isJs = (r) => r.type === 'Script' || /(java|ecma)script/i.test(r.mime || '');
const serverCompressed = (r) => !!r.contentEncoding && !/^\s*identity\s*$/i.test(r.contentEncoding);

// §11 초기 JS(gzip): boot scripts (page and Worker) that had fully arrived when deskReady was seen — arrival stands in
// for execution, so a chunk only preloaded before ready also counts (conservative). A body the server compressed is
// counted at its transfer size (encodedDataLength minus the response headers); any other body is gzipped here.
function initialJsPlan(requests, readyAt) {
  return requests
    .filter((r) => r.phase === 'boot' && isJs(r) && r.finished && r.endAt !== null && r.endAt <= readyAt)
    .map((r) => {
      const wireBody = Math.max(0, r.encoded - r.headerBytes);
      const byTransfer = serverCompressed(r) && wireBody > 0;
      return { r, method: byTransfer ? 'transfer' : 'zlib-gzip', gzip_bytes: byTransfer ? wireBody : null };
    });
}

// §11: static assets (fonts, CSS, the document, images …) are recorded by type and not judged; /api/* and JS have
// their own budgets.
function staticAssetSummary(requests, isApi) {
  const byType = {};
  for (const r of requests) {
    if (r.phase !== 'boot' || isApi(r) || isJs(r)) continue;
    const type = r.type || 'Other';
    const t = byType[type] || (byType[type] = { requests: 0, encoded_bytes: 0, body_bytes: 0 });
    t.requests += 1;
    t.encoded_bytes += r.encoded;
    t.body_bytes += bodySize(r);
  }
  return { judged: false, encoded_bytes: Object.values(byType).reduce((n, t) => n + t.encoded_bytes, 0), by_type: byType };
}

async function measureInitialJs(rec, readyAt) {
  const scripts = [];
  const errors = [];
  for (const item of initialJsPlan([...rec.requests.values()], readyAt)) {
    const { r } = item;
    let gzip = item.gzip_bytes;
    const attempts = [];
    // the body lives on the session that received the response (a Worker script's is the worker session)
    for (const sid of gzip === null ? [...new Set([r.respSid, r.sid])].filter(Boolean) : []) {
      try {
        const { body, base64Encoded } = await rec.cdp.send('Network.getResponseBody', { requestId: r.id }, sid);
        gzip = zlib.gzipSync(Buffer.from(body, base64Encoded ? 'base64' : 'utf8')).length;
        break;
      } catch (err) {
        attempts.push(err.message);
      }
    }
    if (gzip === null) errors.push(`${rec.short(r.url)}: ${attempts.join(' | ') || 'no session to read the body from'}`);
    scripts.push({
      url: rec.short(r.url), session: r.session, encoding: r.contentEncoding, method: gzip === null ? 'unavailable' : item.method,
      gzip_bytes: gzip, body_bytes: bodySize(r), wire_body_bytes: Math.max(0, r.encoded - r.headerBytes),
    });
  }
  const methods = {};
  for (const s of scripts) methods[s.method] = (methods[s.method] || 0) + 1;
  return { scripts, methods, errors, total_gzip_bytes: errors.length ? null : scripts.reduce((n, s) => n + s.gzip_bytes, 0) };
}

function attributeLongTasks(probe, readyAt, windows) {
  const out = { observer_error: probe ? probe.longTaskError : 'probe missing', before_ready: 0, after_ready: [], gaps: [] };
  if (!probe || probe.longTaskError) return out;
  for (const e of probe.longTasks) {
    if (e.start < readyAt) {
      out.before_ready += 1;
      continue;
    }
    const item = { start: r1(e.start), duration: r1(e.duration) };
    const w = windows.find((x) => e.start >= x.from && e.start < x.to);
    if (w) out.after_ready.push({ ...item, window: w.name });
    else out.gaps.push(item); // between measurement windows: harness work (screenshots, probes); reported, not gated
  }
  return out;
}

// Standard CLS (web-vitals): largest session window of shifts without recent input, a window closing after a 1 s
// gap or 5 s after its first shift. The gate judges the strict sum (every shift, recent input included) because a
// page switch starts with a key press and Chrome flags the next 500 ms of shifts as hadRecentInput.
function layoutShiftStats(shifts) {
  let strict = 0;
  let standard = 0;
  let session = 0;
  let sessionStart = -Infinity;
  let previous = -Infinity;
  let withInput = 0;
  const bySource = new Map();
  for (const s of [...shifts].sort((a, b) => a.start - b.start)) {
    strict += s.value;
    if (s.recentInput) {
      withInput += 1;
    } else {
      if (s.start - previous >= 1000 || s.start - sessionStart >= 5000) {
        session = 0;
        sessionStart = s.start;
      }
      session += s.value;
      previous = s.start;
      standard = Math.max(standard, session);
    }
    for (const src of s.sources) {
      const node = src.node || '(node no longer in the document)';
      const agg = bySource.get(node) || { node, score: 0, shifts: 0, max_dx: 0, max_dy: 0 };
      agg.score += s.value;
      agg.shifts += 1;
      if (src.from && src.to) {
        agg.max_dx = Math.max(agg.max_dx, Math.abs(src.to.x - src.from.x));
        agg.max_dy = Math.max(agg.max_dy, Math.abs(src.to.y - src.from.y));
      }
      bySource.set(node, agg);
    }
  }
  return { strict, standard, shifts: shifts.length, with_recent_input: withInput, top_sources: [...bySource.values()].sort((a, b) => b.score - a.score).slice(0, 5) };
}

// First entry = navigation start → the first key press; switch N = its key press → the next switch's key press
// (the last one runs to the end of the warm pass), so a late shift in a harness gap is charged to the switch before it.
function attributeLayoutShifts(probe, windows) {
  const out = { observer_error: probe ? probe.layoutShiftError : 'probe missing', first_entry: null, switches: {} };
  if (!probe || probe.layoutShiftError) return out;
  const switches = windows.filter((w) => /^(cold|warm):/.test(w.name));
  const firstKey = switches.length ? switches[0].from : Infinity;
  out.first_entry = layoutShiftStats(probe.layoutShifts.filter((s) => s.start < firstKey));
  switches.forEach((w, i) => {
    const end = i + 1 < switches.length ? switches[i + 1].from : Infinity;
    out.switches[w.name] = layoutShiftStats(probe.layoutShifts.filter((s) => s.start >= w.from && s.start < end));
  });
  return out;
}

async function switchTo(ctx, pass, key, page) {
  const { S, rec, cfg, windows } = ctx;
  const phase = `${pass}:${key}:${page}`;
  const before = await evalValue(S, VISIBLE_PAGES_EXPR);
  const step = {
    pass, key, page, noop: before.pages.some((p) => p.page === page), from: before.pages.map((p) => p.page),
    active_element: before.active, ok: false, settled: false, switch_ms: null, root_ms: null, root_ms_page: null,
    network_ms: null, subtab: null, fail_reason: null, pending: [], background: [],
  };
  const t0 = performance.now();
  rec.begin(phase, t0);
  const deadline = t0 + cfg.switchTimeoutMs;
  await pressDigit(S, key);
  let found = null;
  try {
    found = await evalValue(S, waitRootExpr(page, deadline - performance.now()), cfg.switchTimeoutMs + 5000);
  } catch (err) {
    step.fail_reason = `ROOT_WAIT_ERROR ${err.message}`;
  }
  const tRoot = performance.now();
  if (found && found.found) {
    step.root_ms = r1(tRoot - t0);
    step.subtab = found.subtab;
    const idle = await rec.waitIdle(QUIET_MS, deadline);
    step.settled = idle.ok;
    step.network_ms = r1(Math.max(0, idle.lastActivity - t0));
    if (idle.ok) {
      step.switch_ms = r1(Math.max(tRoot, idle.lastActivity) - t0);
      step.ok = true;
    } else {
      step.fail_reason = `NETWORK_NOT_IDLE within ${cfg.switchTimeoutMs}ms`;
      step.pending = idle.pending;
    }
  } else if (!step.fail_reason) {
    step.fail_reason = `ROOT_NOT_VISIBLE [data-page="${page}"] within ${cfg.switchTimeoutMs}ms`;
  }
  const after = await evalValue(S, afterSwitchExpr(before.keys));
  windows.push({ name: phase, from: before.now, to: after.now });
  rec.begin('gap');
  const keydown = after.keys.find((k) => k.key === String(key));
  step.keydown_seen = !!keydown;
  if (found && found.found && keydown) step.root_ms_page = r1(found.t - keydown.t);
  step.visible_after = after.pages;
  step.path_after = after.path;
  step.bytes = rec.summarize(phase, 100);
  step.page_data_bytes = step.bytes.api_encoded_bytes + step.bytes.ws_bytes_in;
  step.overflow = await evalValue(S, OVERFLOW_EXPR);
  return step;
}

function noteOverflow(result, at, sample) {
  result.overflow.max_px = Math.max(result.overflow.max_px, sample.px);
  result.overflow.samples.push(sample.px > 0 ? { at, ...sample } : { at, px: 0 });
}

async function measureWidth(ctx) {
  const { S, rec, cfg, result, label, log } = ctx;
  const shoot = async (name) => {
    const file = path.join(cfg.out, `${label}_${name}.png`);
    const { data } = await S('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false }, 60000);
    fs.writeFileSync(file, Buffer.from(data, 'base64'));
    result.screenshots.push(path.basename(file));
  };

  // Cold start: fresh browser context → empty HTTP cache and storage.
  const tNav = performance.now();
  rec.begin('boot', tNav);
  let nav;
  try {
    nav = await S('Page.navigate', { url: cfg.base }, cfg.readyTimeoutMs + 5000);
  } catch (err) {
    result.ready = { ok: false, reason: `NAVIGATION_FAILED ${err.message}` };
    result.boot = rec.summarize('boot');
    return;
  }
  if (nav.errorText) {
    result.ready = { ok: false, reason: `NAVIGATION_FAILED ${nav.errorText}` };
    result.boot = rec.summarize('boot');
    return;
  }
  const ready = await waitReady(S, cfg.readyTimeoutMs, tNav, null);
  if (!ready.ok) {
    result.ready = { ok: false, reason: `TIMEOUT ${cfg.readyTimeoutMs}ms: data-desk-ready never became "1"`, last_probe: ready.last, last_error: ready.lastError, document: rec.documentInfo() };
    result.boot = rec.summarize('boot');
    await shoot('not-ready');
    log(`[${label}] NOT READY after ${cfg.readyTimeoutMs}ms`);
    return;
  }
  result.ready = { ok: true, ms: r1(ready.readyAt), detected_ms: r1(ready.detectedAt - tNav), url: ready.href, document: rec.documentInfo() };
  const bootIdle = await rec.waitIdle(QUIET_MS, performance.now() + cfg.switchTimeoutMs);
  const afterBoot = await evalValue(S, 'performance.now()');
  ctx.windows.push({ name: 'boot-settle', from: ready.readyAt, to: afterBoot });
  rec.begin('gap');
  result.boot = { settled: bootIdle.ok, settle_ms: r1(bootIdle.lastActivity - tNav), pending: bootIdle.pending || [], ...rec.summarize('boot') };
  result.boot.static_assets = staticAssetSummary([...rec.requests.values()], (r) => rec.isApi(r));
  result.initial_js = await measureInitialJs(rec, ready.detectedAt); // while the boot document still holds the bodies
  noteOverflow(result, 'boot', await evalValue(S, OVERFLOW_EXPR));
  log(`[${label}] ready ${Math.round(result.ready.ms)}ms, boot API ${(result.boot.api_encoded_bytes / KIB).toFixed(1)}KiB, initial JS gzip ${result.initial_js.total_gzip_bytes === null ? 'n/a' : `${(result.initial_js.total_gzip_bytes / KIB).toFixed(1)}KiB`}`);

  // Steady state after ready.
  const idleFrom = await evalValue(S, 'performance.now()');
  rec.begin('idle');
  await sleep(cfg.idleMs);
  const idleTo = await evalValue(S, 'performance.now()');
  ctx.windows.push({ name: 'idle', from: idleFrom, to: idleTo });
  rec.begin('gap');
  const idle = rec.summarize('idle', 50);
  result.idle = { ms: cfg.idleMs, requests: idle.requests, encoded_bytes: idle.encoded_bytes, ws_frames_in: idle.ws_frames_in, ws_bytes_in: idle.ws_bytes_in, list: idle.list };

  // Cold pass = first visit of every page; warm pass = second visit (code, data and HTTP cache already filled).
  for (const pass of ['cold', 'warm']) {
    for (let key = 1; key <= cfg.pages.length; key += 1) {
      const page = cfg.pages[key - 1];
      const step = await switchTo(ctx, pass, key, page);
      noteOverflow(result, `${pass}:${key}:${page}`, step.overflow);
      if (pass === 'cold' || !step.ok) await shoot(`${pass}-${key}-${page}`);
      result.switches[pass].push(step);
      log(`[${label}] ${pass} ${key} ${page} ${step.ok ? `${Math.round(step.switch_ms)}ms ${(step.page_data_bytes / KIB).toFixed(1)}KiB${step.noop ? ' (already active)' : ''}` : `FAIL ${step.fail_reason}`}`);
    }
  }

  // Background requests of the switches, with final numbers (a slow one may still be running at its switch's settle).
  await waitUntil(() => [...rec.requests.values()].every((r) => !r.background || r.finished || r.failed), 5000, 20);
  for (const step of [...result.switches.cold, ...result.switches.warm]) step.background = rec.backgroundFor(`${step.pass}:${step.key}:${step.page}`);

  // Long tasks and layout shifts: flush pending observer records before the reload below replaces the document.
  const entries = await evalValue(S, PROBE_ENTRIES_EXPR);
  result.long_tasks = attributeLongTasks(entries, ready.readyAt, ctx.windows);
  const shifts = attributeLayoutShifts(entries, ctx.windows);
  result.layout_shift = { observer_error: shifts.observer_error, first_entry: shifts.first_entry };
  for (const step of [...result.switches.cold, ...result.switches.warm]) {
    step.layout_shift = shifts.switches[`${step.pass}:${step.key}:${step.page}`] || null;
  }
  result.metrics = Object.fromEntries((await S('Performance.getMetrics')).metrics.map((m) => [m.name, m.value]));

  // Warm start: reload in the same context (HTTP cache and storage kept).
  const tReload = performance.now();
  rec.begin('reload', tReload);
  await S('Page.reload', { ignoreCache: false });
  const warm = await waitReady(S, cfg.readyTimeoutMs, tReload, ready.origin);
  if (warm.ok) {
    const warmIdle = await rec.waitIdle(QUIET_MS, performance.now() + cfg.switchTimeoutMs);
    const reload = rec.summarize('reload', 100);
    result.warm_boot = {
      ok: true, ms: r1(warm.readyAt), detected_ms: r1(warm.detectedAt - tReload), settled: warmIdle.ok,
      requests: reload.requests, encoded_bytes: reload.encoded_bytes, api_encoded_bytes: reload.api_encoded_bytes, asset_encoded_bytes: reload.asset_encoded_bytes, list: reload.list,
    };
  } else {
    result.warm_boot = { ok: false, reason: `TIMEOUT ${cfg.readyTimeoutMs}ms: data-desk-ready never became "1" after reload`, last_probe: warm.last, last_error: warm.lastError };
  }
  rec.begin('gap');
}

// A fresh Chrome pays its own start-up cost on the first navigation (measured on this machine: the first document of
// a new instance took 27 ms to 4.1 s, every later one 15–29 ms). One navigation to the base URL with JavaScript
// disabled, in a throwaway context, absorbs that cost without running desk code or calling any API; the context and
// its cache are discarded, so every measured width still starts cold.
async function warmUp(browser, cfg) {
  const started = performance.now();
  const out = { url: cfg.base, script_execution: 'disabled', loaded: false, error: null, ms: null };
  const { browserContextId } = await browser.send('Target.createBrowserContext', { disposeOnDetach: true });
  let off = null;
  let timer = null;
  try {
    const { targetId } = await browser.send('Target.createTarget', { url: 'about:blank', browserContextId });
    const { sessionId } = await browser.send('Target.attachToTarget', { targetId, flatten: true });
    const S = (method, params = {}, timeoutMs = CDP_TIMEOUT_MS) => browser.send(method, params, sessionId, timeoutMs);
    await S('Page.enable');
    await S('Emulation.setScriptExecutionDisabled', { value: true });
    const loaded = new Promise((resolve) => {
      off = browser.on('Page.loadEventFired', (p, sid) => { if (sid === sessionId) resolve(true); });
      timer = setTimeout(() => resolve(false), 10000);
    });
    const nav = await S('Page.navigate', { url: cfg.base });
    if (nav.errorText) out.error = nav.errorText;
    else out.loaded = await loaded;
    await browser.send('Target.closeTarget', { targetId });
  } catch (err) {
    out.error = err.message;
  } finally {
    clearTimeout(timer);
    if (off) off();
    await browser.send('Target.disposeBrowserContext', { browserContextId }).catch((err) => { out.error = out.error || `disposeBrowserContext: ${err.message}`; });
  }
  out.ms = r1(performance.now() - started);
  return out;
}

async function runWidth(browser, cfg, spec, log) {
  const label = `${spec.width}x${spec.height}`;
  const result = {
    label, width: spec.width, height: spec.height, mobile_emulation: spec.width < 800, ready: null, boot: null, idle: null,
    initial_js: null, switches: { cold: [], warm: [] }, warm_boot: null, long_tasks: null, layout_shift: null, console_errors: [], console_counts: {},
    overflow: { max_px: 0, samples: [] }, largest_response: null, screenshots: [], metrics: null, crashes: 0,
    stream: null, attached_targets: [], uncaptured_workers: null, notes: [], error: null,
  };
  const { browserContextId } = await browser.send('Target.createBrowserContext', { disposeOnDetach: true });
  let targetId = null;
  let rec = null;
  try {
    ({ targetId } = await browser.send('Target.createTarget', { url: 'about:blank', browserContextId }));
    const { sessionId } = await browser.send('Target.attachToTarget', { targetId, flatten: true });
    const S = (method, params = {}, timeoutMs = CDP_TIMEOUT_MS) => browser.send(method, params, sessionId, timeoutMs);
    rec = new Recorder(browser, sessionId, cfg.base);
    await Promise.all([S('Page.enable'), S('Runtime.enable'), S('Network.enable', NETWORK_BUFFERS), S('Log.enable'), S('Performance.enable'), S('Inspector.enable')]);
    await S('Network.setCacheDisabled', { cacheDisabled: false });
    await S('Page.addScriptToEvaluateOnNewDocument', { source: PAGE_PROBE });
    if (cfg.theme) {
      // Before index.html's first-paint script reads it (the same key the settings write).
      const theme = JSON.stringify(cfg.theme);
      await S('Page.addScriptToEvaluateOnNewDocument', { source: `try{localStorage.setItem('ddolx.desk.theme',${theme})}catch(e){}` });
    }
    await S('Emulation.setDeviceMetricsOverride', { width: spec.width, height: spec.height, deviceScaleFactor: 1, mobile: spec.width < 800 });
    await S('Emulation.setFocusEmulationEnabled', { enabled: true });
    await S('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
    await measureWidth({ S, rec, cfg, result, label, log, windows: [] });
    // A service or shared worker of this page's context that was not adopted through auto-attach (shared workers never
    // are) has traffic missing from every byte number; the gate then refuses to vouch for the numbers. Browser-internal
    // workers (chrome-extension://, seen on the macOS Chrome for Testing) live outside the page and are not counted.
    const { targetInfos } = await browser.send('Target.getTargets');
    const adopted = new Set(rec.attached.map((a) => a.id));
    const deskOrigin = `${new URL(cfg.base).origin}/`;
    const ours = (t) => (t.browserContextId ? t.browserContextId === browserContextId : String(t.url).startsWith(deskOrigin));
    result.uncaptured_workers = targetInfos
      .filter((t) => (t.type === 'service_worker' || t.type === 'shared_worker') && ours(t) && /^https?:/i.test(t.url) && !adopted.has(t.targetId))
      .map((t) => ({ type: t.type, url: t.url, browser_context: t.browserContextId || null }));
  } catch (err) {
    result.error = err.message;
  } finally {
    if (rec) {
      result.console_errors = rec.errors;
      result.console_counts = rec.consoleCounts;
      result.crashes = rec.crashes;
      result.stream = { signals: rec.signals.length, unparsed_frames: rec.unparsedFrames };
      result.attached_targets = rec.attached;
      result.notes.push(...rec.notes);
      result.largest_response = rec.largest(cfg.allowLarge);
      rec.dispose();
    }
    if (targetId) await browser.send('Target.closeTarget', { targetId }).catch((err) => result.notes.push(`closeTarget: ${err.message}`));
    await browser.send('Target.disposeBrowserContext', { browserContextId }).catch((err) => result.notes.push(`disposeBrowserContext: ${err.message}`));
  }
  return result;
}

// ───────────────────────────── judging, report, summary ─────────────────────────────

function judge(value, limit) {
  return typeof value === 'number' && Number.isFinite(value) && value <= limit;
}

const fmtScore = (x) => (typeof x !== 'number' ? 'n/a' : x === 0 || x >= 0.001 ? x.toFixed(4) : x.toExponential(2));

function jsDetail(js) {
  if (js.errors.length) return `body unreadable: ${js.errors.slice(0, 2).join('; ')}`;
  const biggest = [...js.scripts].sort((a, b) => b.gzip_bytes - a.gzip_bytes)[0];
  const methods = Object.entries(js.methods).map(([m, n]) => `${m} ${n}`).join(', ');
  return `${js.scripts.length} script(s) (${methods || 'none'})${biggest ? `; largest ${biggest.url} ${biggest.gzip_bytes} B` : ''}`;
}

function shiftDetail(stats, observerError) {
  if (!stats) return observerError || 'not measured';
  if (!stats.shifts) return null;
  const top = stats.top_sources.slice(0, 2).map((t) => `${t.node} ${fmtScore(t.score)} (dy ${t.max_dy}px)`).join('; ');
  return `standard CLS ${fmtScore(stats.standard)}; ${stats.shifts} shift(s), ${stats.with_recent_input} after input; top: ${top}`;
}

function buildChecks(results) {
  const checks = [];
  const add = (budget, scope, value, detail = null, opts = {}) => {
    const b = BUDGETS[budget];
    const applicable = opts.applicable !== false;
    checks.push({ budget, scope, value: value ?? null, limit: b.limit, unit: b.unit, applicable, pass: applicable ? judge(value, b.limit) : null, detail });
  };
  for (const r of results) {
    if (!r.ready || !r.ready.ok) {
      add('first_screen_cold_ms', r.label, null, r.ready ? r.ready.reason : r.error);
      continue;
    }
    add('first_screen_cold_ms', r.label, r.ready.ms);
    add('first_screen_warm_ms', r.label, r.warm_boot && r.warm_boot.ok ? r.warm_boot.ms : null, r.warm_boot && !r.warm_boot.ok ? r.warm_boot.reason : null);
    add('boot_api_bytes', r.label, r.boot ? r.boot.api_encoded_bytes : null, r.boot ? `${r.boot.api_requests} API response(s), body ${r.boot.api_decoded_bytes} B${r.boot.settled ? '' : ', boot network never idle'}` : null);
    const js = r.initial_js;
    add('initial_js_gzip_bytes', r.label, js ? js.total_gzip_bytes : null, js ? jsDetail(js) : 'not measured');
    for (const s of r.switches.cold) {
      const scope = `${r.label} ${s.page}`;
      if (s.noop) {
        add('switch_cold_ms', scope, s.switch_ms, 'page already active after boot; its cold cost is first_screen_cold_ms', { applicable: false });
        add('page_data_bytes', scope, r.boot.api_encoded_bytes + r.boot.ws_bytes_in, 'upper bound = all boot API bytes (includes shell data)');
      } else {
        add('switch_cold_ms', scope, s.switch_ms, s.fail_reason);
        add('page_data_bytes', scope, s.page_data_bytes, s.ok ? null : `switch did not complete: ${s.fail_reason}`);
      }
    }
    for (const s of r.switches.warm) {
      add('switch_warm_ms', `${r.label} ${s.page}`, s.noop ? null : s.switch_ms, s.noop ? 'page was already visible: the previous switch did not leave it' : s.fail_reason);
    }
    const big = r.largest_response || {};
    add('single_response_bytes', r.label, big.normal ? big.normal.size : null, big.normal ? big.normal.url : 'no finished response');
    if (big.exempt) add('single_response_exempt_bytes', r.label, big.exempt.size, big.exempt.url);
    const lt = r.long_tasks;
    add('long_tasks_after_ready', r.label, lt && !lt.observer_error ? lt.after_ready.length : null, lt ? lt.observer_error : 'not measured');
    add('console_errors', r.label, r.console_errors.length, r.console_errors.length ? r.console_errors.slice(0, 3).map((e) => `${e.kind}: ${e.text}`).join(' || ').slice(0, 300) : null);
    add('horizontal_overflow_px', r.label, r.overflow.max_px, r.overflow.max_px ? r.overflow.samples.filter((x) => x.px > 0).map((x) => `${x.at} ${x.px}px`).slice(0, 4).join(', ') : null);
    const ls = r.layout_shift;
    const lsError = ls ? ls.observer_error : 'not measured';
    add('layout_shift_first_entry', r.label, ls && ls.first_entry ? ls.first_entry.strict : null, shiftDetail(ls && ls.first_entry, lsError));
    for (const s of [...r.switches.cold, ...r.switches.warm]) {
      add('layout_shift_switch', `${r.label} ${s.pass} ${s.page}`, s.layout_shift ? s.layout_shift.strict : null, shiftDetail(s.layout_shift, lsError));
    }
    add('renderer_crashes', r.label, r.crashes);
  }
  return checks;
}

function exitCodeOf(report) {
  if (report.harness_error) return EXIT.HARNESS_ERROR;
  if (report.results.some((r) => !r.ready || !r.ready.ok)) return EXIT.NOT_READY;
  const applicable = report.checks.filter((c) => c.applicable);
  return applicable.length > 0 && applicable.every((c) => c.pass) ? EXIT.PASS : EXIT.BUDGET_FAIL;
}

function fmtValue(value, unit) {
  if (typeof value !== 'number') return 'n/a';
  if (unit === 'bytes') return `${(value / KIB).toFixed(1)}KiB (${value} B)`;
  if (unit === 'ms') return `${value}ms`;
  if (unit === 'px') return `${value}px`;
  if (unit === 'score') return fmtScore(value);
  return String(value);
}

function widthLines(r) {
  if (r.error && (!r.ready || !r.ready.ok)) return [`[${r.label}] ERROR ${r.error}`];
  if (!r.ready || !r.ready.ok) return [`[${r.label}] NOT READY: ${r.ready ? r.ready.reason : r.error}`];
  const b = r.boot;
  const big = r.largest_response && r.largest_response.normal;
  const lt = r.long_tasks;
  const fe = r.layout_shift && r.layout_shift.first_entry;
  const js = r.initial_js;
  const kib = (x) => (typeof x === 'number' ? `${(x / KIB).toFixed(1)}KiB` : 'n/a');
  const lines = [
    `[${r.label}] ready ${Math.round(r.ready.ms)}ms | warm ready ${r.warm_boot && r.warm_boot.ok ? `${Math.round(r.warm_boot.ms)}ms` : 'n/a'}`
      + (b ? ` | boot API ${kib(b.api_encoded_bytes)}` : ' | boot n/a')
      + ` | initial JS gzip ${js ? `${kib(js.total_gzip_bytes)} (${Object.entries(js.methods).map(([m, n]) => `${m} ${n}`).join(', ') || 'no script'})` : 'n/a'}`
      + (b && b.static_assets ? ` | static ${kib(b.static_assets.encoded_bytes)} recorded` : '')
      + ` | largest body ${big ? `${(big.size / KIB).toFixed(1)}KiB ${big.url}` : 'n/a'}`
      + ` | console errors ${r.console_errors.length} | overflow ${r.overflow.max_px}px`
      + ` | long tasks after ready ${lt && !lt.observer_error ? lt.after_ready.length : 'n/a'} (pre-ready ${lt ? lt.before_ready : 'n/a'}, harness gaps ${lt ? lt.gaps.length : 'n/a'})`
      + ` | CLS first entry ${fe ? `${fmtScore(fe.strict)} (standard ${fmtScore(fe.standard)})` : 'n/a'}`,
  ];
  for (const pass of ['cold', 'warm']) {
    const parts = r.switches[pass].map((s) => {
      const cls = s.layout_shift && s.layout_shift.strict > 0 ? `/CLS${fmtScore(s.layout_shift.strict)}` : '';
      const bg = s.background && s.background.length ? `+bg${s.background.length}` : '';
      if (!s.ok) return `${s.page}=FAIL${cls}${bg}`;
      if (s.noop) return `${s.page}=active-at-boot${cls}${bg}`;
      return `${s.page}=${Math.round(s.switch_ms)}ms/${(s.page_data_bytes / KIB).toFixed(1)}KiB${cls}${bg}`;
    });
    lines.push(`  ${pass}: ${parts.join(' ')}`);
  }
  if (r.error) lines.push(`  ERROR ${r.error}`);
  return lines;
}

function summaryLines(report, file) {
  const env = report.environment;
  const lines = [
    `desk perf gate: ${report.verdict} (exit ${report.exit_code})`,
    `base ${env.base_url} | Chrome ${env.chrome.version || 'n/a'} | ${env.date_kst} | widths ${env.widths.join(', ')}`
      + ` | warm-up ${env.warmup ? `${Math.round(env.warmup.ms)}ms${env.warmup.error ? ` (${env.warmup.error})` : ''}` : 'n/a'}`,
    `rule ${SWITCH_RULE}`,
  ];
  for (const r of report.results) lines.push(...widthLines(r));
  const applicable = report.checks.filter((c) => c.applicable);
  const failed = applicable.filter((c) => !c.pass);
  for (const c of failed.slice(0, 40)) {
    lines.push(`FAIL ${c.budget} [${c.scope}] ${fmtValue(c.value, c.unit)} (limit ${fmtValue(c.limit, c.unit)})${c.detail ? ` | ${c.detail}` : ''}`);
  }
  if (failed.length > 40) lines.push(`... ${failed.length - 40} more failed checks in report.json`);
  lines.push(`checks ${applicable.length} | pass ${applicable.length - failed.length} | fail ${failed.length} | n/a ${report.checks.length - applicable.length}`);
  if (report.harness_error) lines.push(`HARNESS ERROR ${report.harness_error}`);
  const c = report.cleanup;
  if (c) lines.push(`cleanup chrome pid ${c.pid}: exited=${c.exited} leftover=${c.leftover_pids.length} profile_removed=${c.profile_removed}${c.deferred_removal ? ` (deferred to helper pid ${c.deferred_removal.helper_pid})` : ''} in ${Math.round(c.ms / 1000)} s`);
  lines.push(`report ${file}`);
  return lines;
}

async function runGate(cfg, log) {
  const startedAt = new Date();
  fs.mkdirSync(cfg.out, { recursive: true });
  const report = {
    schema: SCHEMA,
    verdict: null,
    exit_code: null,
    started_at: startedAt.toISOString(),
    finished_at: null,
    environment: {
      base_url: cfg.base,
      widths: cfg.widths.map((w) => `${w.width}x${w.height}`),
      date_utc: startedAt.toISOString(),
      date_kst: kst(startedAt),
      node: process.version,
      platform: `${process.platform} ${os.release()} ${process.arch}`,
      harness: SCRIPT_PATH,
      chrome: { path: cfg.chrome },
    },
    config: {
      pages: cfg.pages.map((page, i) => ({ key: i + 1, page })),
      ready_timeout_ms: cfg.readyTimeoutMs,
      switch_timeout_ms: cfg.switchTimeoutMs,
      idle_ms: cfg.idleMs,
      quiet_ms: QUIET_MS,
      allow_large: cfg.allowLarge,
      units: 'KiB = 1024 B. transfer bytes = CDP loadingFinished.encodedDataLength (headers + body on the wire). body = max(decoded body, wire body without headers).',
      initial_js: 'boot scripts (page + Worker) fully received before deskReady was detected. gzip size = wire body (encodedDataLength − response headers) when the server sent Content-Encoding, else zlib.gzipSync(body, default level) of the body read via Network.getResponseBody; per script in initial_js.scripts[].method',
      static_assets: 'boot responses that are neither /api/* nor JS, by resource type in boot.static_assets — recorded, not judged (§11)',
      switch_ms: 'Node monotonic clock: key dispatch → max(page root visible (rAF), last network activity); network idle = for 300 ms no new request, no request waiting for its response and no body data arriving (a response whose body the page never reads is listed in unread_bodies and does not hold the switch open)',
      warmup: 'before the first width: one navigation to --base with JavaScript disabled in a throwaway browser context (absorbs Chrome start-up; each width then runs in its own fresh context = cold cache)',
      switch_background: SWITCH_RULE,
      layout_shift: 'PerformanceObserver layout-shift (buffered) in the page. first entry = navigation start → first key press; switch = its key press → the next switch key press. Judged: strict sum of every shift (hadRecentInput included). Recorded: standard CLS (web-vitals session windows, recent input excluded) and the top 5 shifted elements',
    },
    budgets: BUDGETS,
    not_covered: NOT_COVERED,
    results: [],
    checks: [],
    cleanup: null,
    harness_error: null,
  };
  let chrome = null;
  let browser = null;
  try {
    chrome = await launchChrome(cfg.chrome, log);
    Object.assign(report.environment.chrome, { pid: chrome.pid, debug_port: chrome.port, profile_dir: chrome.profileDir });
    browser = await Cdp.connect(`ws://127.0.0.1:${chrome.port}${chrome.wsPath}`);
    const version = await browser.send('Browser.getVersion');
    Object.assign(report.environment.chrome, {
      product: version.product, version: String(version.product).split('/').pop(), revision: version.revision,
      user_agent: version.userAgent, protocol: version.protocolVersion, v8: version.jsVersion,
    });
    report.environment.warmup = await warmUp(browser, cfg);
    for (const spec of cfg.widths) report.results.push(await runWidth(browser, cfg, spec, log));
    if (browser.listenerErrors.length) throw new HarnessError(`CDP listener errors: ${browser.listenerErrors.slice(0, 3).join(' | ')}`);
  } catch (err) {
    report.harness_error = err.message;
  } finally {
    if (browser) browser.close();
    if (chrome) report.cleanup = await shutdownChrome(chrome, log);
  }
  const broken = report.results.find((r) => r.error && !r.crashes);
  if (!report.harness_error && broken) report.harness_error = `[${broken.label}] ${broken.error}`;
  const blind = report.results.find((r) => r.uncaptured_workers && r.uncaptured_workers.length);
  if (!report.harness_error && blind) {
    report.harness_error = `[${blind.label}] service/shared worker present, its traffic is not captured: ${blind.uncaptured_workers.map((w) => `${w.type} ${w.url}`).join(', ')}`;
  }
  const c = report.cleanup;
  if (!report.harness_error && c && (!c.exited || c.leftover_pids.length || !c.profile_removed || !c.sweep_ok || c.errors.length)) {
    report.harness_error = `cleanup incomplete: exited=${c.exited} leftover=[${c.leftover_pids.join(',')}] profile_removed=${c.profile_removed} sweep_ok=${c.sweep_ok}${c.sweep_error ? ` (${c.sweep_error})` : ''}`
      + `${c.deferred_removal ? ` | profile removal handed to detached helper pid ${c.deferred_removal.helper_pid} (retries ${c.deferred_removal.retry_for_min} min)` : ''}${c.errors.length ? ` | ${c.errors.join('; ')}` : ''}`;
  }
  report.checks = buildChecks(report.results);
  report.exit_code = exitCodeOf(report);
  report.verdict = VERDICT[report.exit_code];
  report.finished_at = new Date().toISOString();
  const file = path.join(cfg.out, 'report.json');
  fs.writeFileSync(file, `${JSON.stringify(report, null, 2)}\n`);
  return { report, file };
}

// ───────────────────────────── self-test ─────────────────────────────

function selfTestPageBody(name, heavyKib = 0) {
  const index = Math.max(0, DEFAULT_PAGES.indexOf(name));
  const body = { schema: 'selftest.page.v1', page: name, rows: Array.from({ length: 12 + 4 * index }, (_, i) => ({ id: i, label: `${name}-${i}` })) };
  if (heavyKib > 0) body.blob = randomBytes(Math.ceil((heavyKib * KIB * 3) / 4)).toString('base64');
  return JSON.stringify(body);
}

function selfTestBigBody(bytes) {
  if (!Number.isInteger(bytes) || bytes < 10) throw new HarnessError(`big body needs >= 10 bytes, got ${bytes}`);
  return `{"pad":"${'x'.repeat(bytes - 10)}"}`; // exactly `bytes` long (ASCII)
}

function selfTestHtml(variant) {
  const edge = variant === 'defects' ? 'calc(100% + 1px)' : '100%'; // 0 px vs 1 px horizontal overflow
  const heavy = variant === 'defects' ? '<script src="/assets/heavy.js?kib=420"></script>' : ''; // initial JS over 250 KiB gzip
  return `<!doctype html>
<html lang="ko"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="icon" href="data:,"><title>perf-gate self-test (${variant})</title>
<style>html,body{margin:0;background:#0f1724;color:#e8edf5;font:15px/1.4 system-ui,sans-serif}#bar{height:40px;padding:0 12px;background:#1b2a41}#edge{height:6px;width:${edge};background:#3d5a80}main{padding:12px}</style>
</head><body><div id="bar"></div><div id="edge"></div><main id="main"></main>
<script>window.SELFTEST_VARIANT = ${JSON.stringify(variant)};</script>${heavy}<script src="/assets/app.js"></script></body></html>`;
}

// Random base64 compresses to about 3/4 (6 bits per character), so a padded body stays large after br/gzip.
const selfTestPad = (kib) => randomBytes(Math.ceil((kib * KIB * 3) / 4)).toString('base64');

// Tiny desk: 7 [data-page] roots bound to keys 1–7; even page indexes load through a Worker, odd ones via fetch;
// data is cached in memory so the second visit makes no request. Variants: ok · never (no ready flag) · defects ·
// sw (ok + a registered service worker, auto-attached and resumed by the gate) · shared (ok + a SharedWorker, which
// auto-attach does not reach) · bg (ok + /ws/v1: on the second visit of auto the server pushes invalidate{safety} and
// the page refetches safety slowly in the background; the second visits of system and analysis make slow requests of
// their own — one of them to index-strip without any invalidate).
const SELFTEST_APP = `(() => {
  'use strict';
  const variant = window.SELFTEST_VARIANT;
  const pages = ${JSON.stringify(DEFAULT_PAGES)};
  const main = document.getElementById('main');
  const cache = new Map();
  const worker = new Worker('/assets/worker.js');
  const waiting = new Map();
  let seq = 0;
  worker.onmessage = (event) => { const done = waiting.get(event.data.id); waiting.delete(event.data.id); done(event.data.body); };
  const viaWorker = (url) => new Promise((resolve) => { seq += 1; waiting.set(seq, resolve); worker.postMessage({ id: seq, url }); });
  const getJson = (url) => fetch(url).then((r) => r.json());
  const busy = (ms) => { const end = performance.now() + ms; while (performance.now() < end) { /* hold the main thread */ } };
  const dataUrl = (name) => '/api/page/' + name + (variant === 'defects' && name === 'system' ? '?heavy_kib=310' : '');
  const load = (index) => {
    const name = pages[index];
    if (!cache.has(name)) cache.set(name, index % 2 === 0 ? viaWorker(dataUrl(name)) : getJson(dataUrl(name)));
    return cache.get(name);
  };
  const visits = new Map();
  let current = -1;
  const show = (index) => {
    if (index === current) return;
    current = index;
    const name = pages[index];
    const visit = (visits.get(name) || 0) + 1;
    visits.set(name, visit);
    if (variant === 'bg' && visit === 2) {
      if (name === 'auto') fetch('/api/selftest/nudge?topic=safety').then((r) => r.text());
      if (name === 'system') fetch('/api/page/system?slow=300').then((r) => r.text());
      if (name === 'analysis') fetch('/api/v1/index-strip?slow=300').then((r) => r.text());
    }
    main.replaceChildren();
    if (variant === 'defects' && name === 'atlas') return;
    const mount = () => {
      if (current !== index) return;
      const root = document.createElement('section');
      root.dataset.page = name;
      root.dataset.subtab = 'default';
      root.textContent = name + ' loading';
      main.replaceChildren(root);
      if (variant === 'defects' && name === 'auto') {
        // 40 px spacer ~250 ms after the key press: a shift with hadRecentInput (invisible to standard CLS)
        setTimeout(() => { if (current === index) { const pad = document.createElement('div'); pad.style.height = '40px'; main.insertBefore(pad, root); } }, 50);
      }
      load(index).then((data) => { if (current === index) root.textContent = name + ': ' + data.rows.length + ' rows'; });
    };
    let delay = 0;
    if (variant === 'defects' && name === 'auto') delay = 200;
    if (variant === 'defects' && name === 'account' && visit === 1) delay = 700;
    if (delay) setTimeout(mount, delay); else mount();
  };
  window.addEventListener('keydown', (event) => {
    const n = Number(event.key);
    if (Number.isInteger(n) && n >= 1 && n <= pages.length) show(n - 1);
  });
  if (variant === 'bg') {
    const stream = new WebSocket(location.origin.replace(/^http/, 'ws') + '/ws/v1');
    stream.onmessage = (event) => {
      const msg = JSON.parse(event.data);
      if (msg.type === 'invalidate' && msg.topic === 'safety') fetch('/api/v1/safety?slow=300').then((r) => r.text());
    };
  }
  (async () => {
    if (variant === 'sw') await navigator.serviceWorker.register('/sw.js');
    if (variant === 'shared') new SharedWorker('/assets/shared.js').port.start();
    await getJson('/api/v1/safety');
    const big = await fetch('/api/v1/big?bytes=' + (variant === 'defects' ? 1048577 : 1048576)).then((r) => r.text());
    document.getElementById('bar').textContent = 'boot payload ' + big.length;
    if (variant === 'defects') {
      await fetch('/assets/heavy.bin?kib=410').then((r) => r.arrayBuffer());
      await fetch('/api/v1/pad?kib=640').then((r) => r.text());
      await fetch('/api/missing').then((r) => r.status);
    }
    show(0);
    await load(0);
    if (variant === 'never') return;
    setTimeout(() => {
      document.documentElement.dataset.deskReady = '1';
      setTimeout(() => {
        busy(variant === 'defects' ? 120 : 25);
        if (variant === 'defects') {
          console.error('selftest defect: console error');
          setTimeout(() => { throw new Error('selftest defect: uncaught exception'); }, 0);
          const banner = document.createElement('div');
          banner.style.height = '60px';
          document.body.insertBefore(banner, main); // pushes <main> down after ready: first-entry shift, no recent input
        }
      }, 50);
    }, 100);
  })();
})();`;

const SELFTEST_WORKER = `self.onmessage = async (event) => {
  const response = await fetch(event.data.url);
  self.postMessage({ id: event.data.id, body: await response.json() });
};`;

// One unmasked server→client text frame (RFC 6455); payloads here stay far below 64 KiB.
function wsTextFrame(value) {
  const payload = Buffer.from(JSON.stringify(value), 'utf8');
  const head = payload.length < 126 ? Buffer.from([0x81, payload.length]) : Buffer.from([0x81, 126, payload.length >> 8, payload.length & 0xff]);
  return Buffer.concat([head, payload]);
}

// Stand-in for the desk server. Like §14's stock-surface, some responses go out br/gzip-compressed according to
// Accept-Encoding (app.js, /api/v1/big, and the defects' heavy.js and /api/v1/pad); the rest stay identity so the
// zlib path and the byte-exact page-data checks keep working. stats.sent records what was put on the wire. `?slow=N`
// delays any response by N ms. /ws/v1 speaks the §14 frames: hello{seq} on connect, invalidate{topic, snapshot_id,
// seq} whenever /api/selftest/nudge?topic=… is requested.
function startSelfTestServer() {
  const stats = { requests: 0, nonGet: 0, sent: new Map(), pushes: 0, wsErrors: [] };
  const streams = new Set();
  const server = http.createServer((req, res) => {
    stats.requests += 1;
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      stats.nonGet += 1;
      res.writeHead(405, { 'content-length': 0 });
      res.end();
      return;
    }
    const url = new URL(req.url, 'http://127.0.0.1');
    const delay = Number(url.searchParams.get('slow') || 0);
    if (delay > 0) setTimeout(() => route(req, res, url), delay);
    else route(req, res, url);
  });
  const route = (req, res, url) => {
    const send = (status, type, body, headers = {}) => {
      const buf = Buffer.isBuffer(body) ? body : Buffer.from(body, 'utf8');
      res.writeHead(status, { 'content-type': type, 'content-length': buf.length, 'cache-control': 'no-store', ...headers });
      res.end(req.method === 'HEAD' ? undefined : buf);
    };
    const sendCompressed = (type, body, headers = {}) => {
      const raw = Buffer.isBuffer(body) ? body : Buffer.from(body, 'utf8');
      const accept = String(req.headers['accept-encoding'] || '');
      const encoding = /\bbr\b/.test(accept) ? 'br' : /\bgzip\b/.test(accept) ? 'gzip' : null;
      const wire = encoding === 'br' ? zlib.brotliCompressSync(raw) : encoding === 'gzip' ? zlib.gzipSync(raw) : raw;
      stats.sent.set(url.pathname + url.search, { encoding, wire: wire.length, body: raw.length });
      send(200, type, wire, { vary: 'Accept-Encoding', ...(encoding ? { 'content-encoding': encoding } : {}), ...headers });
    };
    const p = url.pathname;
    if (['/', '/never', '/defects', '/sw', '/shared', '/bg'].includes(p)) return send(200, 'text/html; charset=utf-8', selfTestHtml(p === '/' ? 'ok' : p.slice(1)));
    if (p === '/api/selftest/nudge') {
      for (const stream of streams) {
        stream.seq += 1;
        stream.socket.write(wsTextFrame({ type: 'invalidate', topic: url.searchParams.get('topic'), snapshot_id: '0123456789abcdef', seq: stream.seq }));
        stats.pushes += 1;
      }
      return send(200, 'application/json', JSON.stringify({ pushed: streams.size }));
    }
    if (p === '/api/v1/index-strip') return send(200, 'application/json', JSON.stringify({ schema: 'ui.index_strip.v1', data: { items: [] } }));
    if (p === '/sw.js') return send(200, 'text/javascript; charset=utf-8', "self.addEventListener('install', () => self.skipWaiting());");
    if (p === '/assets/shared.js') return send(200, 'text/javascript; charset=utf-8', "self.onconnect = () => { fetch('/api/v1/safety'); };");
    if (p === '/assets/app.js') return sendCompressed('text/javascript; charset=utf-8', SELFTEST_APP, { 'cache-control': 'max-age=600' });
    if (p === '/assets/worker.js') return send(200, 'text/javascript; charset=utf-8', SELFTEST_WORKER, { 'cache-control': 'max-age=600' });
    if (p === '/assets/heavy.js') return sendCompressed('text/javascript; charset=utf-8', `window.__selftestPad = "${selfTestPad(Number(url.searchParams.get('kib')))}";`);
    if (p === '/assets/heavy.bin') return send(200, 'application/octet-stream', randomBytes(Number(url.searchParams.get('kib')) * KIB));
    if (p === '/api/v1/safety') return send(200, 'application/json', JSON.stringify({ schema: 'ui.safety.v1', data: { mode: 'SHADOW', order_capability: false } }));
    if (p === '/api/v1/big') return sendCompressed('application/json', selfTestBigBody(Number(url.searchParams.get('bytes'))));
    if (p === '/api/v1/pad') return sendCompressed('application/json', JSON.stringify({ pad: selfTestPad(Number(url.searchParams.get('kib'))) }));
    if (p.startsWith('/api/page/')) return send(200, 'application/json', selfTestPageBody(decodeURIComponent(p.slice('/api/page/'.length)), Number(url.searchParams.get('heavy_kib') || 0)));
    return send(404, 'text/plain; charset=utf-8', 'not found');
  };
  server.on('upgrade', (req, socket) => {
    const key = req.headers['sec-websocket-key'];
    if (new URL(req.url, 'http://127.0.0.1').pathname !== STREAM_PATH || !key) {
      socket.destroy();
      return;
    }
    const accept = createHash('sha1').update(`${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest('base64');
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const stream = { socket, seq: 1 };
    streams.add(stream);
    socket.on('error', (err) => stats.wsErrors.push(err.message));
    socket.on('close', () => streams.delete(stream));
    socket.write(wsTextFrame({ type: 'hello', seq: stream.seq }));
  });
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => resolve({
      port: server.address().port,
      stats,
      close: () => new Promise((done) => {
        for (const stream of streams) stream.socket.destroy();
        server.closeAllConnections();
        server.close(() => done());
      }),
    }));
  });
}

function runChild(args, timeoutMs = 600000) {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, [SCRIPT_PATH, ...args], { stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true });
    let stdout = '';
    let stderr = '';
    let timedOut = false;
    child.stdout.setEncoding('utf8').on('data', (d) => { stdout += d; });
    child.stderr.setEncoding('utf8').on('data', (d) => { stderr += d; });
    const timer = setTimeout(() => { timedOut = true; child.kill(); }, timeoutMs);
    child.on('close', (code) => {
      clearTimeout(timer);
      const m = /^chrome pid=(\d+) profile=(.+)$/m.exec(stderr);
      resolve({ code, stdout, stderr, timedOut, chrome: m ? { pid: Number(m[1]), profileDir: m[2].trim() } : null });
    });
  });
}

class Tally {
  results = [];

  ok(name, condition, detail = '') {
    this.results.push({ name, pass: !!condition, detail: condition ? '' : String(detail) });
  }
}

function judgeTests(t) {
  for (const [id, b] of Object.entries(BUDGETS)) {
    const step = { ms: 0.1, score: 1e-6 }[b.unit] ?? 1;
    t.ok(`judge ${id}: value == limit (${b.limit}) passes`, judge(b.limit, b.limit) === true);
    t.ok(`judge ${id}: limit + ${step} fails`, judge(b.limit + step, b.limit) === false);
    t.ok(`judge ${id}: null / NaN fail`, judge(null, b.limit) === false && judge(Number.NaN, b.limit) === false);
  }
  const ok = { harness_error: null, results: [{ ready: { ok: true } }], checks: [{ applicable: true, pass: true }] };
  t.ok('exit 0 when every applicable check passes', exitCodeOf(ok) === EXIT.PASS);
  t.ok('exit 0 with a not-applicable check beside passing ones', exitCodeOf({ ...ok, checks: [{ applicable: true, pass: true }, { applicable: false, pass: null }] }) === EXIT.PASS);
  t.ok('exit 1 when one check fails', exitCodeOf({ ...ok, checks: [{ applicable: true, pass: true }, { applicable: true, pass: false }] }) === EXIT.BUDGET_FAIL);
  t.ok('exit 1 when nothing was checked', exitCodeOf({ ...ok, checks: [] }) === EXIT.BUDGET_FAIL);
  t.ok('exit 2 when one width never became ready', exitCodeOf({ ...ok, results: [{ ready: { ok: true } }, { ready: { ok: false } }] }) === EXIT.NOT_READY);
  t.ok('exit 3 on harness error, ahead of not-ready', exitCodeOf({ ...ok, harness_error: 'x', results: [{ ready: { ok: false } }] }) === EXIT.HARNESS_ERROR);
  const parsed = parseArgs(['--widths', '1440x900,390x844', '--base=http://127.0.0.1:1/x', '--json', '--allow-large', '/map', '--allow-large', '/arrow']);
  t.ok('args: widths, base=, repeatable --allow-large', parsed.widths.length === 2 && parsed.widths[1].width === 390 && parsed.base === 'http://127.0.0.1:1/x' && parsed.json && parsed.allowLarge.length === 2);
  for (const bad of [['--widths', '1440'], ['--bogus'], ['--pages', 'a,a'], ['--base', 'ftp://x/'], ['--idle-ms', '-1'], ['--json=1'], ['--offline']]) {
    let threw = false;
    try {
      parseArgs(bad);
    } catch (err) {
      threw = err instanceof UsageError;
    }
    t.ok(`args: ${bad.join(' ')} rejected`, threw);
  }
}

// Layout-shift and long-task math on synthetic entries: success boundary (0) next to the first failing value, the
// hadRecentInput case that standard CLS misses, session-window splits, window attribution, and unavailable observers.
function offlineMathTests(t) {
  const close = (a, b) => Math.abs(a - b) < 1e-12;
  const move = (node, dy) => ({ node, from: { x: 0, y: 0, w: 10, h: 10 }, to: { x: 0, y: dy, w: 10, h: 10 } });
  const shift = (start, value, recentInput = false, sources = []) => ({ start, value, recentInput, sources });

  const none = layoutShiftStats([]);
  t.ok('cls: no shift → strict 0 passes the 0 budget (success boundary)', none.strict === 0 && none.standard === 0 && judge(none.strict, 0));
  const tiny = layoutShiftStats([shift(10, 1e-6)]);
  t.ok('cls: one 1e-6 shift fails the 0 budget (next failure boundary)', tiny.strict === 1e-6 && !judge(tiny.strict, 0));
  const input = layoutShiftStats([shift(100, 0.05, true, [move('main > section[data-page=auto]', 40)])]);
  t.ok('cls: a shift right after a key press counts in the strict sum, not in standard CLS', input.strict === 0.05 && input.standard === 0 && input.with_recent_input === 1, JSON.stringify(input));
  const gap = layoutShiftStats([shift(0, 0.1), shift(900, 0.1), shift(2000, 0.15)]);
  t.ok('cls: a gap of >= 1 s opens a new session window; standard = largest window', close(gap.standard, 0.2) && close(gap.strict, 0.35), JSON.stringify(gap));
  const cap = layoutShiftStats(Array.from({ length: 7 }, (_, i) => shift(i * 900, 0.1)));
  t.ok('cls: a session window closes 5 s after its first shift', close(cap.standard, 0.6) && close(cap.strict, 0.7), JSON.stringify(cap));
  const many = layoutShiftStats(['a', 'b', 'c', 'd', 'e', 'f'].map((n, i) => shift(i * 10, 0.01 * (i + 1), false, [move(n, i + 1)])));
  t.ok('cls: top 5 shifted elements, largest score first, with their largest move', many.top_sources.length === 5 && many.top_sources[0].node === 'f' && many.top_sources[4].node === 'b' && many.top_sources[0].max_dy === 6, JSON.stringify(many.top_sources));

  const windows = [
    { name: 'boot-settle', from: 100, to: 300 },
    { name: 'idle', from: 310, to: 800 },
    { name: 'cold:1:brief', from: 900, to: 1200 },
    { name: 'cold:2:auto', from: 2000, to: 2300 },
  ];
  const probe = { longTasks: [], longTaskError: null, layoutShiftError: null, layoutShifts: [shift(50, 0.01), shift(899.9, 0.02), shift(900, 0.04), shift(1500, 0.08), shift(2600, 0.16)] };
  const split = attributeLayoutShifts(probe, windows);
  t.ok('cls: first entry = every shift before the first key press (899.9 in, 900 out)', close(split.first_entry.strict, 0.03), JSON.stringify(split.first_entry));
  t.ok('cls: a switch owns its window and the harness gap after it', close(split.switches['cold:1:brief'].strict, 0.12) && close(split.switches['cold:2:auto'].strict, 0.16), JSON.stringify(split.switches));
  const blind = attributeLayoutShifts({ ...probe, layoutShiftError: 'layout-shift not supported' }, windows);
  t.ok('cls: an unavailable observer gives null, never a silent 0', blind.first_entry === null && Object.keys(blind.switches).length === 0 && blind.observer_error === 'layout-shift not supported');
  const [firstEntryCheck] = buildChecks([{
    label: 'W', ready: { ok: true, ms: 100 }, warm_boot: { ok: true, ms: 100 },
    boot: { encoded_bytes: 0, api_encoded_bytes: 0, asset_encoded_bytes: 0, ws_bytes_in: 0, settled: true },
    switches: { cold: [], warm: [] }, largest_response: { normal: { size: 0, url: '/' } }, long_tasks: { observer_error: null, after_ready: [] },
    console_errors: [], overflow: { max_px: 0, samples: [] }, layout_shift: { observer_error: 'layout-shift not supported', first_entry: null }, crashes: 0,
  }]).filter((c) => c.budget === 'layout_shift_first_entry');
  t.ok('cls: that null becomes a failing first-entry check carrying the observer error', !!firstEntryCheck && firstEntryCheck.pass === false && firstEntryCheck.value === null && firstEntryCheck.detail === 'layout-shift not supported', JSON.stringify(firstEntryCheck));

  const tasks = attributeLongTasks({ longTasks: [{ start: 99.9, duration: 60 }, { start: 100, duration: 70 }, { start: 400, duration: 55 }, { start: 850, duration: 51 }], longTaskError: null }, 100, windows);
  t.ok('long tasks: before ready / in a window (readyAt itself counts as after) / in a harness gap', tasks.before_ready === 1 && tasks.after_ready.length === 2 && tasks.after_ready[0].window === 'boot-settle' && tasks.after_ready[1].window === 'idle' && tasks.gaps.length === 1, JSON.stringify(tasks));
  const noTasks = attributeLongTasks({ longTasks: [], longTaskError: 'longtask not supported' }, 100, windows);
  t.ok('long tasks: an unavailable observer is reported, not counted as 0', noTasks.observer_error === 'longtask not supported' && noTasks.after_ready.length === 0);
}

// Background-refresh rules of the switch timing: /ws/v1 frame → signal (hello, next seq, skipped seq, unknown topic),
// and which requests of a switch window are background, with the window/frame-order and 5 s stream-down boundaries.
function backgroundRuleTests(t) {
  let seq = null;
  const feed = (msg) => {
    const r = streamSignal(msg, seq);
    seq = r.seq;
    return r.signal;
  };
  const hello = feed({ type: 'hello', seq: 5 });
  const inv = feed({ type: 'invalidate', topic: 'safety', snapshot_id: '0123456789abcdef', seq: 6 });
  const gap = feed({ type: 'invalidate', topic: 'safety', snapshot_id: '0123456789abcdef', seq: 8 });
  const unknown = feed({ type: 'invalidate', topic: 'quotes', snapshot_id: '0123456789abcdef', seq: 9 });
  const other = feed({ type: 'pong', seq: 10 });
  t.ok('stream: hello → resync, next seq → its topic, skipped seq → resync, unknown topic → resync, other frames → nothing', hello.reason === 'hello' && inv.kind === 'invalidate' && inv.topic === 'safety' && gap.reason === 'gap' && unknown.reason === 'unknown-topic' && other === null && seq === 9, JSON.stringify({ hello, inv, gap, unknown, other, seq }));

  const W = 1000;
  const sig = (at, kind, extra) => ({ at, kind, ...extra });
  const inWindow = [sig(1010, 'invalidate', { topic: 'safety' }), sig(1020, 'invalidate', { topic: 'symbols' })];
  const cases = [
    ['/api/v1/health', 1005, [], 0, 'health-poll'],
    ['/api/v1/safety', 1015, inWindow, 0, 'invalidate:safety'],
    ['/api/v1/safety', 1010, inWindow, 0, 'invalidate:safety'], // started in the same instant the frame arrived
    ['/api/v1/safety', 1009.9, inWindow, 0, null], // started before the frame
    ['/api/v1/safety', 1015, [sig(999.9, 'invalidate', { topic: 'safety' })], 0, null], // frame just before the window
    ['/api/v1/index-strip', 1015, inWindow, 0, null], // another topic's invalidate
    ['/api/v1/symbols/dictionary', 1025, inWindow, 0, 'invalidate:symbols'],
    ['/api/v1/symbols/search', 1025, inWindow, 0, 'invalidate:symbols'],
    ['/api/v1/index-strip', 1030, [sig(1001, 'resync', { reason: 'gap' })], 0, 'stream-resync:gap'],
    ['/api/v1/safety', 1030, [], STREAM_DOWN_MS, 'fallback-poll'],
    ['/api/v1/index-strip', 1030, [], STREAM_DOWN_MS - 1, null], // 1 ms short of the fallback threshold
    ['/api/v1/symbols/dictionary', 1030, [], STREAM_DOWN_MS, null], // the fallback poll covers safety and index-strip only
    ['/api/page/auto', 1015, inWindow, STREAM_DOWN_MS, null], // a page's own request always counts
  ];
  const wrong = cases.filter(([p, at, s, down, want]) => (classifyBackground(p, at, W, s, down)?.rule ?? null) !== want);
  t.ok('background rules: invalidate → its topic, inside the window and after the frame; resync → every topic; health poll; fallback from 5 s down; page requests always count', wrong.length === 0, JSON.stringify(wrong));
}

// Initial-JS and static-asset rules on synthetic request records: transfer size for server-compressed scripts, zlib
// gzip of the body otherwise (a null total, not 0, when a body cannot be read), the deskReady boundary, and static
// assets kept out of every budget.
async function initialJsTests(t) {
  const req = (o) => ({
    id: o.url, sid: 'page', respSid: 'page', session: 'page', phase: 'boot', type: 'Script', mime: 'text/javascript',
    finished: true, failed: null, endAt: 100, encoded: 0, headerBytes: 0, decoded: 0, contentEncoding: null, ...o,
  });
  const plan = initialJsPlan([
    req({ url: 'a.js', contentEncoding: 'br', encoded: 1300, headerBytes: 300, decoded: 5000 }),
    req({ url: 'b.js', encoded: 2300, headerBytes: 300, decoded: 2000 }),
    req({ url: 'c.js', contentEncoding: 'gzip', encoded: 900, headerBytes: 300, endAt: 100.1 }),
    req({ url: 'd.css', type: 'Stylesheet', mime: 'text/css', encoded: 5000 }),
    req({ url: 'e.js', phase: 'idle' }),
    req({ url: 'f.js', contentEncoding: 'identity', encoded: 800, headerBytes: 300, decoded: 500 }),
    req({ url: 'w.js', type: null, mime: 'application/javascript', contentEncoding: 'gzip', encoded: 700, headerBytes: 200, decoded: 3000 }),
  ], 100);
  const got = Object.fromEntries(plan.map((p) => [p.r.url, `${p.method}:${p.gzip_bytes}`]));
  const want = { 'a.js': 'transfer:1000', 'b.js': 'zlib-gzip:null', 'f.js': 'zlib-gzip:null', 'w.js': 'transfer:500' };
  t.ok('initial JS: compressed → transfer body, identity → zlib; arrival at deskReady counts, 0.1 ms later does not; CSS and post-boot scripts out', JSON.stringify(got) === JSON.stringify(want), JSON.stringify(got));

  const text = 'export const answer = 42;\n'.repeat(80);
  const fakeRec = (requests, bodies) => ({
    requests: new Map(requests.map((r) => [r.id, r])),
    short: (u) => u,
    cdp: {
      send: async (method, params) => {
        if (method !== 'Network.getResponseBody' || !bodies.has(params.requestId)) throw new Error('No resource with given identifier found');
        return { body: bodies.get(params.requestId), base64Encoded: false };
      },
    },
  });
  const read = await measureInitialJs(fakeRec([req({ url: 'a.js', contentEncoding: 'br', encoded: 1300, headerBytes: 300 }), req({ url: 'b.js', encoded: 2300, headerBytes: 300 })], new Map([['b.js', text]])), 100);
  const expectedB = zlib.gzipSync(Buffer.from(text)).length;
  t.ok('initial JS: identity body read over CDP and gzipped with zlib; total = transfer + zlib', read.total_gzip_bytes === 1000 + expectedB && read.methods.transfer === 1 && read.methods['zlib-gzip'] === 1, JSON.stringify(read));
  const lost = await measureInitialJs(fakeRec([req({ url: 'b.js', encoded: 2300, headerBytes: 300 })], new Map()), 100);
  t.ok('initial JS: an unreadable body leaves the total null (a failing check), never 0', lost.total_gzip_bytes === null && lost.errors.length === 1 && lost.scripts[0].method === 'unavailable', JSON.stringify(lost));

  const st = staticAssetSummary([
    req({ url: '/', type: 'Document', mime: 'text/html', encoded: 900, headerBytes: 200, decoded: 700 }),
    req({ url: '/f1.woff2', type: 'Font', mime: 'font/woff2', encoded: 30000, headerBytes: 200, decoded: 29800 }),
    req({ url: '/f2.woff2', type: 'Font', mime: 'font/woff2', encoded: 20000, headerBytes: 200, decoded: 19800 }),
    req({ url: '/api/x', type: 'Fetch', mime: 'application/json', encoded: 5000 }),
    req({ url: '/app.js', encoded: 9000 }),
    req({ url: '/late.css', type: 'Stylesheet', mime: 'text/css', encoded: 4000, phase: 'idle' }),
  ], (r) => r.url.startsWith('/api/'));
  t.ok('static assets: document and fonts recorded by type; /api, JS and post-boot requests left out; judged=false', st.judged === false && st.encoded_bytes === 50900 && st.by_type.Document.requests === 1 && st.by_type.Font.requests === 2 && st.by_type.Font.encoded_bytes === 50000 && !st.by_type.Fetch && !st.by_type.Script && !st.by_type.Stylesheet, JSON.stringify(st));
}

// Cleanup paths without a browser: the delete guard on both sides; the kill rules on stand-in processes — only an exact
// --user-data-dir=<marker> argument is a sweep candidate, and killVerified refuses every PID whose marker or identity
// does not hold (no fake or stale PID is ever killed); the deferred-removal helper; and on Windows the locked-directory
// case (a directory that is another process's cwd cannot be removed until it exits). Test directories are empty and
// removed with a non-recursive rmdir; stand-ins that must not be swept are ended through their own handles (rule a).
async function cleanupTests(t) {
  const tmp = os.tmpdir();
  const guard = (dir) => {
    try {
      assertOwnProfile(dir, tmp);
      return true;
    } catch {
      return false;
    }
  };
  t.ok('guard: <tmp>/desk-perf-chrome-XXXXXX (6 chars) is accepted', guard(path.join(tmp, 'desk-perf-chrome-AbC123')));
  t.ok('guard: 7-char suffix is refused', !guard(path.join(tmp, 'desk-perf-chrome-AbC1234')));
  t.ok('guard: nested path is refused', !guard(path.join(tmp, 'desk-perf-chrome-AbC123', 'Default')));
  t.ok('guard: same name under another parent is refused', !guard(path.join(tmp, 'x', 'desk-perf-chrome-AbC123')));
  t.ok('guard: other prefix is refused', !guard(path.join(tmp, 'desk-perf-chrom-AbC123')));

  const P = path.join(tmp, 'desk-perf-chrome-AbC123');
  const argCases = [
    [`chrome --type=renderer --user-data-dir=${P} --lang=ko`, true],
    [`chrome "--user-data-dir=${P}"`, true],
    [`chrome --user-data-dir="${P}" --x`, true],
    [`chrome --user-data-dir=${P}X`, false],
    [`chrome --user-data-dir=${P}${path.sep}Default`, false],
    [`chrome --note=${P}`, false],
    [`chrome x--user-data-dir=${P}`, false],
    [P, false],
  ];
  const argMiss = argCases.filter(([line, want]) => hasMarkerArg(line, P) !== want);
  t.ok('marker: only the whole --user-data-dir=<path> argument matches (longer path, nested path, other flag, bare path do not)', argMiss.length === 0, JSON.stringify(argMiss));
  t.ok('marker: case-folding only where paths are case-insensitive', hasMarkerArg(`c --user-data-dir=${P.toUpperCase()}`, P, true) && !hasMarkerArg(`c --user-data-dir=${P.toUpperCase()}`, P, false));

  const image = path.basename(process.execPath);
  const marker = fs.mkdtempSync(path.join(tmp, PROFILE_PREFIX));
  // '--' keeps node from parsing the marker as one of its own options (it would exit with "bad option")
  const standIn = (arg) => spawn(process.execPath, ['-e', 'setTimeout(() => {}, 60000)', '--', arg], { stdio: 'ignore', windowsHide: true });
  const running = (child) => child.exitCode === null && child.signalCode === null;
  const exact = standIn(`--user-data-dir=${marker}`);
  const exact2 = standIn(`--user-data-dir=${marker}`);
  const longer = standIn(`--user-data-dir=${marker}X`); // the marker path is only a prefix
  const other = standIn(`--note=${marker}`); // the marker path inside another flag
  await sleep(400);
  const found = findMarkedProcesses(marker, image);
  const foundPids = found.procs.map((p) => p.pid).sort((a, b) => a - b);
  t.ok('sweep: exactly the two stand-ins with the exact argument are candidates', found.ok && JSON.stringify(foundPids) === JSON.stringify([exact.pid, exact2.pid].sort((a, b) => a - b)), JSON.stringify({ found, exact: exact.pid, exact2: exact2.pid }));
  const identity = (pid) => found.procs.find((p) => p.pid === pid);
  const exactId = identity(exact.pid);
  const rejections = killVerified([
    { pid: other.pid, created: exactId ? exactId.created : '0' }, // no marker argument (a fake candidate)
    { pid: longer.pid, created: exactId ? exactId.created : '0' }, // marker only as a prefix
    { pid: exact2.pid, created: '0' }, // exact marker, stale identity: stands in for a recycled PID
    { pid: process.pid, created: '0' }, // this process
  ], marker);
  await sleep(500); // a wrongly killed stand-in would have reported its exit by now
  t.ok('killVerified: fake, prefix-only, stale-identity and own PIDs are all refused and stay alive', rejections.every((x) => x.result === 'mismatch') && [other, longer, exact2].every(running) && [other, longer, exact2].every((c) => pidAlive(c.pid)), JSON.stringify(rejections));
  const killed = killVerified([exactId, identity(exact2.pid)].filter(Boolean), marker);
  const ended = await waitUntil(() => !running(exact) && !running(exact2), 15000, 50);
  const after = findMarkedProcesses(marker, image);
  t.ok('killVerified: the two verified stand-ins are killed and the sweep comes back empty', killed.length === 2 && killed.every((x) => x.result === 'killed') && ended && after.ok && after.procs.length === 0, JSON.stringify({ killed, ended, after }));
  t.ok('killVerified: the unmarked stand-ins are still running afterwards', running(longer) && running(other));
  killOwnChild(longer); // rule (a): our own children, through their handles
  killOwnChild(other);
  await waitUntil(() => !running(longer) && !running(other), 15000, 50);
  fs.rmdirSync(marker);

  const own = fs.mkdtempSync(path.join(tmp, PROFILE_PREFIX));
  fs.mkdirSync(path.join(own, 'Default'));
  deferProfileRemoval(own, tmp);
  t.ok('helper: removes the temp profile it is handed', await waitUntil(() => !fs.existsSync(own), 30000, 100), own);
  const foreign = fs.mkdtempSync(path.join(tmp, 'desk-perf-guard-'));
  const refused = spawn(process.execPath, ['-e', DEFERRED_REMOVAL], { env: { ...process.env, DESK_PERF_PROFILE: foreign }, stdio: 'ignore', windowsHide: true });
  const refusedCode = await new Promise((resolve) => refused.once('exit', resolve));
  t.ok('helper: refuses a path outside its guard (exit 2) and leaves it untouched', refusedCode === 2 && fs.existsSync(foreign), `exit ${refusedCode}`);
  fs.rmdirSync(foreign);

  if (process.platform === 'win32') {
    const locked = fs.mkdtempSync(path.join(tmp, PROFILE_PREFIX));
    const holder = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 4000)'], { cwd: locked, stdio: 'ignore', windowsHide: true });
    await sleep(500);
    let immediate = null;
    try {
      immediate = removeProfileWithRetry(locked, tmp, 500) ? 'removed' : 'left';
    } catch (err) {
      immediate = err.code || err.message;
    }
    t.ok('locked profile: immediate removal is refused by the OS', LOCK_CODES.includes(immediate), immediate);
    deferProfileRemoval(locked, tmp);
    t.ok('locked profile: the helper removes it once the lock is released', await waitUntil(() => !fs.existsSync(locked), 30000, 250), locked);
    await waitUntil(() => holder.exitCode !== null, 10000, 100);
  }
}

function readReport(file) {
  return fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, 'utf8')) : null;
}

// Independent verification (does not trust the child's own cleanup record).
function verifyRun(t, tag, run, expectedExit, outDir, chromePath, widthCount) {
  const file = path.join(outDir, 'report.json');
  t.ok(`${tag}: exit code ${expectedExit}`, run.code === expectedExit && !run.timedOut, `got ${run.code}${run.timedOut ? ' (timed out)' : ''}\n${run.stderr.slice(-1500)}`);
  t.ok(`${tag}: --json prints exactly the report path`, run.stdout.trim() === file, JSON.stringify(run.stdout.trim()));
  const report = readReport(file);
  t.ok(`${tag}: report.json written`, !!report, file);
  const pid = report ? report.environment.chrome.pid : run.chrome && run.chrome.pid;
  const profileDir = report ? report.environment.chrome.profile_dir : run.chrome && run.chrome.profileDir;
  t.ok(`${tag}: private temp profile under os.tmpdir()`, !!profileDir && path.dirname(profileDir) === os.tmpdir() && PROFILE_RE.test(path.basename(profileDir)), profileDir);
  t.ok(`${tag}: DevTools port read from DevToolsActivePort`, !!report && Number.isInteger(report.environment.chrome.debug_port) && report.environment.chrome.debug_port > 0);
  t.ok(`${tag}: spawned Chrome pid ${pid} is gone`, !!pid && !pidAlive(pid), `pid ${pid} still answers`);
  const sweep = profileDir ? findMarkedProcesses(profileDir, path.basename(chromePath || '')) : { ok: false, pids: [], error: 'no profile path' };
  t.ok(`${tag}: no process carries the temp profile path`, sweep.ok && sweep.procs.length === 0, sweep.error || `pids ${sweep.procs.map((p) => p.pid).join(',')}`);
  t.ok(`${tag}: temp profile directory removed`, !!profileDir && !fs.existsSync(profileDir), profileDir);
  if (report) {
    t.ok(`${tag}: environment records Chrome version, date, base, widths`, /^\d+\.\d+/.test(report.environment.chrome.version || '') && !!report.environment.date_utc && !!report.environment.base_url && report.environment.widths.length === widthCount, JSON.stringify(report.environment.chrome.version));
  }
  return report;
}

function pngOk(file) {
  if (!fs.existsSync(file)) return false;
  const head = fs.readFileSync(file).subarray(0, 8);
  return head.equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]));
}

function checkPositive(t, report, outDir, stats) {
  if (!report) return;
  const failed = report.checks.filter((c) => c.applicable && !c.pass);
  t.ok('positive: verdict PASS, every applicable check passes', report.verdict === 'PASS' && failed.length === 0, failed.map((c) => `${c.budget} [${c.scope}] ${c.value}`).join('; ') || report.harness_error);
  t.ok('positive: two widths measured', report.results.length === 2);
  for (const r of report.results) {
    const tag = `positive ${r.label}`;
    t.ok(`${tag}: ready detected`, !!r.ready && r.ready.ok === true, r.ready && r.ready.reason);
    if (!r.ready || !r.ready.ok) continue;
    t.ok(`${tag}: ready not earlier than the page set it (>= 100 ms)`, r.ready.ms >= 100, `ready ${r.ready.ms}`);
    t.ok(`${tag}: 7 cold + 7 warm switches measured`, r.switches.cold.length === 7 && r.switches.warm.length === 7, `${r.switches.cold.length}/${r.switches.warm.length}`);
    t.ok(`${tag}: key 1 on the boot page is recorded as already active`, !!r.switches.cold[0] && r.switches.cold[0].noop === true);
    const real = [...r.switches.cold.slice(1), ...r.switches.warm];
    const broken = real.filter((s) => !(s.ok && s.settled && !s.noop && s.keydown_seen && s.visible_after.includes(s.page) && s.switch_ms !== null));
    t.ok(`${tag}: 13 real switches settled with the right page visible`, real.length === 13 && broken.length === 0, broken.map((s) => `${s.pass} ${s.page}: ${s.fail_reason}`).join('; '));
    for (const s of r.switches.cold.slice(1)) {
      const expected = Buffer.byteLength(selfTestPageBody(s.page));
      t.ok(`${tag}: cold ${s.page} API body bytes exact (${s.key % 2 === 1 ? 'Worker' : 'page'} fetch)`, s.bytes.api_requests === 1 && s.bytes.api_decoded_bytes === expected && s.page_data_bytes > expected, `requests ${s.bytes.api_requests} decoded ${s.bytes.api_decoded_bytes} expected ${expected} wire ${s.page_data_bytes}`);
    }
    const warmFetch = r.switches.warm.filter((s) => s.bytes.api_requests !== 0);
    t.ok(`${tag}: warm switches reuse page data (0 API requests)`, warmFetch.length === 0, warmFetch.map((s) => s.page).join(','));
    const urls = r.boot.list.map((x) => x.url);
    const wanted = ['/', '/assets/app.js', '/assets/worker.js', '/api/v1/safety', '/api/v1/big?bytes=1048576', '/api/page/brief'];
    t.ok(`${tag}: boot captured document, script, worker script and API calls (incl. the Worker's fetch)`, wanted.every((u) => urls.includes(u)), urls.join(' '));
    t.ok(`${tag}: API vs asset split (3 API, 3 assets)`, r.boot.api_requests === 3 && r.boot.asset_requests === 3, `api ${r.boot.api_requests} assets ${r.boot.asset_requests}`);
    const big = r.largest_response && r.largest_response.normal;
    t.ok(`${tag}: largest body is exactly 1 MiB (success boundary)`, !!big && big.size === MIB && big.decoded === MIB && big.url === '/api/v1/big?bytes=1048576', JSON.stringify(big));
    t.ok(`${tag}: compressed wire bytes far below the body`, !!big && big.encoded > 0 && big.encoded < 64 * KIB, JSON.stringify(big));
    const sentBig = stats.sent.get('/api/v1/big?bytes=1048576');
    const bigRow = r.boot.list.find((x) => x.url === '/api/v1/big?bytes=1048576');
    t.ok(`${tag}: boot API judged on the compressed transfer (Content-Encoding ${sentBig && sentBig.encoding})`, !!sentBig && !!sentBig.encoding && !!bigRow && bigRow.encoding === sentBig.encoding && r.boot.api_decoded_bytes > MIB && r.boot.api_encoded_bytes < 16 * KIB && report.checks.some((c) => c.budget === 'boot_api_bytes' && c.scope === r.label && c.value === r.boot.api_encoded_bytes && c.pass), JSON.stringify({ sentBig, bigRow, api: r.boot.api_encoded_bytes }));
    const js = r.initial_js;
    const app = js && js.scripts.find((s) => s.url === '/assets/app.js');
    const wk = js && js.scripts.find((s) => s.url === '/assets/worker.js');
    const sentApp = stats.sent.get('/assets/app.js');
    const workerGzip = zlib.gzipSync(Buffer.from(SELFTEST_WORKER, 'utf8')).length;
    t.ok(`${tag}: initial JS — app.js sent ${sentApp && sentApp.encoding} is counted at its transfer size`, !!app && !!sentApp && app.method === 'transfer' && app.encoding === sentApp.encoding && app.gzip_bytes === sentApp.wire, JSON.stringify({ app, sentApp }));
    t.ok(`${tag}: initial JS — identity worker.js is measured by zlib gzip of its body`, !!wk && wk.method === 'zlib-gzip' && wk.encoding === null && wk.gzip_bytes === workerGzip, JSON.stringify({ wk, workerGzip }));
    t.ok(`${tag}: initial JS total = the two scripts, and it is the judged value`, !!js && js.scripts.length === 2 && js.errors.length === 0 && js.total_gzip_bytes === app.gzip_bytes + wk.gzip_bytes && report.checks.some((c) => c.budget === 'initial_js_gzip_bytes' && c.scope === r.label && c.value === js.total_gzip_bytes && c.pass), JSON.stringify(js));
    const st = r.boot.static_assets;
    t.ok(`${tag}: static assets recorded by type and not judged`, !!st && st.judged === false && !!st.by_type.Document && st.by_type.Document.requests === 1 && !report.checks.some((c) => /static|boot_bytes/.test(c.budget)), JSON.stringify(st));
    t.ok(`${tag}: 100%-wide element gives 0 px overflow (success boundary)`, r.overflow.max_px === 0);
    t.ok(`${tag}: 25 ms task after ready is not a long task`, !!r.long_tasks && !r.long_tasks.observer_error && r.long_tasks.after_ready.length === 0, JSON.stringify(r.long_tasks));
    t.ok(`${tag}: console errors 0`, r.console_errors.length === 0, JSON.stringify(r.console_errors.slice(0, 3)));
    const ls = r.layout_shift;
    const shifted = [...r.switches.cold, ...r.switches.warm].filter((s) => !s.layout_shift || s.layout_shift.strict !== 0);
    t.ok(`${tag}: layout shift 0 at first entry and in all 14 switches (success boundary)`, !!ls && !ls.observer_error && !!ls.first_entry && ls.first_entry.strict === 0 && shifted.length === 0, JSON.stringify({ ls, shifted: shifted.map((s) => `${s.pass} ${s.page}`) }));
    t.ok(`${tag}: warm start measured after reload`, !!r.warm_boot && r.warm_boot.ok === true, r.warm_boot && r.warm_boot.reason);
    const shots = r.screenshots.filter((f) => f.includes('_cold-'));
    t.ok(`${tag}: one PNG screenshot per page`, shots.length === 7 && shots.every((f) => pngOk(path.join(outDir, f))), shots.join(','));
  }
}

function checkNegative(t, report, outDir) {
  if (!report) return;
  t.ok('negative: verdict NOT_READY', report.verdict === 'NOT_READY', report.verdict);
  for (const r of report.results) {
    t.ok(`negative ${r.label}: ready=false with a timeout reason`, !!r.ready && r.ready.ok === false && /^TIMEOUT/.test(r.ready.reason), JSON.stringify(r.ready));
    t.ok(`negative ${r.label}: no switch attempted`, r.switches.cold.length === 0 && r.switches.warm.length === 0);
    t.ok(`negative ${r.label}: not-ready screenshot saved`, pngOk(path.join(outDir, `${r.label}_not-ready.png`)));
  }
}

function checkDefects(t, report) {
  if (!report) return;
  t.ok('defects: verdict FAIL', report.verdict === 'FAIL', report.verdict);
  for (const r of report.results) {
    const tag = `defects ${r.label}`;
    const find = (budget, suffix) => report.checks.find((c) => c.budget === budget && c.scope === `${r.label}${suffix}`);
    const expect = (want, budget, suffix, predicate, why) => {
      const c = find(budget, suffix);
      t.ok(`${tag}: ${budget}${suffix} ${want ? 'passes' : 'fails'} — ${why}`, !!c && c.applicable && c.pass === want && predicate(c), c ? `value ${c.value} pass ${c.pass}` : 'check missing');
    };
    const pad = r.boot.list.find((x) => x.url === '/api/v1/pad?kib=640');
    expect(false, 'boot_api_bytes', '', (c) => c.value > 400 * KIB && c.value < 600 * KIB && !!pad && !!pad.encoding && pad.body > pad.encoded, '640 KiB /api/v1/pad sent br/gzip, judged on its ~480 KiB transfer; the 410 KiB static heavy.bin stays out');
    const heavy = r.initial_js && r.initial_js.scripts.find((s) => s.url === '/assets/heavy.js?kib=420');
    expect(false, 'initial_js_gzip_bytes', '', (c) => c.value > 250 * KIB && !!heavy && heavy.method === 'transfer' && !!heavy.encoding && heavy.gzip_bytes > 250 * KIB, '420 KiB script before ready, compressed transfer over 250 KiB');
    t.ok(`${tag}: the 410 KiB heavy.bin is recorded as a static asset`, !!r.boot.static_assets && !!r.boot.static_assets.by_type.Fetch && r.boot.static_assets.by_type.Fetch.encoded_bytes >= 410 * KIB, JSON.stringify(r.boot.static_assets));
    expect(false, 'single_response_bytes', '', (c) => c.value === MIB + 1, 'body 1 MiB + 1 byte (next failure boundary)');
    expect(true, 'single_response_exempt_bytes', '', (c) => c.value === 410 * KIB, '--allow-large /assets/heavy.bin applies the 2 MiB limit');
    expect(false, 'console_errors', '', () => ['console.error', 'exception', 'log.network'].every((k) => r.console_errors.some((e) => e.kind === k)), 'console.error + uncaught exception + 404 network log');
    expect(false, 'long_tasks_after_ready', '', (c) => c.value >= 1, '120 ms task after ready');
    expect(false, 'horizontal_overflow_px', '', (c) => c.value === 1, 'element 1 px wider than the viewport (next failure boundary)');
    expect(true, 'switch_cold_ms', ' auto', (c) => c.value >= 200, '200 ms cold switch is under 600 ms');
    expect(false, 'switch_warm_ms', ' auto', (c) => c.value >= 200, '200 ms warm switch is over 150 ms');
    expect(false, 'switch_cold_ms', ' account', (c) => c.value >= 700, '700 ms first visit is over 600 ms');
    expect(true, 'switch_warm_ms', ' account', (c) => c.value < 150, 'second visit is immediate');
    expect(false, 'page_data_bytes', ' system', (c) => c.value > 310 * KIB, '310 KiB page data');
    expect(true, 'page_data_bytes', ' auto', (c) => c.value < 300 * KIB, 'small page data');
    expect(false, 'switch_cold_ms', ' atlas', (c) => c.value === null, 'root never shown → switch timeout');
    expect(false, 'switch_warm_ms', ' atlas', (c) => c.value === null, 'root never shown → switch timeout');
    expect(true, 'first_screen_cold_ms', '', (c) => c.value >= 100, 'ready flag still set');
    t.ok(`${tag}: never-read 404 body is listed in unread_bodies and does not hold boot open`, r.boot.settled === true && r.boot.unread_bodies.some((u) => u.url === '/api/missing' && u.status === 404), JSON.stringify({ settled: r.boot.settled, unread: r.boot.unread_bodies }));
    // Chrome decides hadRecentInput: measured on Chrome 154/macOS it was false at 1440 but true at 390 (mobile
    // emulation) for this input-free shift, so only the gate's arithmetic is asserted, whichever way Chrome flags it.
    const firstEntry = r.layout_shift && r.layout_shift.first_entry;
    const consistent = (s) => s.shifts === 1 && (s.with_recent_input === 0 ? Math.abs(s.standard - s.strict) < 1e-12 : s.standard === 0);
    expect(false, 'layout_shift_first_entry', '', (c) => c.value > 0 && !!firstEntry && consistent(firstEntry) && firstEntry.top_sources.some((s) => s.node.includes('main#main') && s.max_dy === 60), '60 px banner pushed <main> down after ready; standard CLS agrees with Chrome\'s input flag');
    const autoCold = r.switches.cold.find((s) => s.page === 'auto');
    const autoShift = autoCold && autoCold.layout_shift;
    expect(false, 'layout_shift_switch', ' cold auto', (c) => c.value > 0 && !!autoShift && autoShift.standard === 0 && autoShift.with_recent_input > 0 && autoShift.top_sources.some((s) => s.node.includes('data-page=auto')), '40 px spacer ~250 ms after the key: hadRecentInput, standard CLS 0, only the strict sum fails it');
    expect(false, 'layout_shift_switch', ' warm auto', (c) => c.value > 0, 'the same spacer on the second visit');
    expect(true, 'layout_shift_switch', ' cold discover', (c) => c.value === 0, 'no shift (success boundary)');
  }
}

function checkServiceWorker(t, report) {
  if (!report) return;
  const r = report.results[0];
  t.ok('sw: verdict PASS — the registered service worker is attached, resumed and not left paused', report.verdict === 'PASS', report.harness_error || report.verdict);
  t.ok('sw: page measured (ready, 7 cold + 7 warm switches)', !!r && !!r.ready && r.ready.ok && r.switches.cold.length === 7 && r.switches.warm.length === 7, JSON.stringify(r && r.ready));
  t.ok('sw: service worker adopted through auto-attach, none uncaptured', !!r && r.attached_targets.some((a) => a.type === 'service_worker') && Array.isArray(r.uncaptured_workers) && r.uncaptured_workers.length === 0, JSON.stringify(r && { attached: r.attached_targets, uncaptured: r.uncaptured_workers }));
}

function checkBackground(t, report, outDir, stats) {
  if (!report) return;
  const r = report.results[0];
  if (!r || !r.ready || !r.ready.ok) {
    t.ok('bg: page measured', false, JSON.stringify(r && r.ready));
    return;
  }
  const warm = (page) => r.switches.warm.find((s) => s.page === page);
  const check = (page) => report.checks.find((c) => c.budget === 'switch_warm_ms' && c.scope === `${r.label} ${page}`);
  const failing = report.checks.filter((c) => c.applicable && !c.pass).map((c) => `${c.budget} ${c.scope}`).sort();
  t.ok('bg: verdict FAIL from exactly the two switches whose own requests are slow', report.verdict === 'FAIL' && JSON.stringify(failing) === JSON.stringify([`switch_warm_ms ${r.label} analysis`, `switch_warm_ms ${r.label} system`]), JSON.stringify(failing));
  const auto = warm('auto');
  const bg = auto && auto.background.find((b) => b.url.startsWith('/api/v1/safety'));
  t.ok('bg: warm auto passes while an invalidate made a 300 ms safety refresh inside its window, listed as background', !!auto && auto.ok && !!check('auto') && check('auto').pass && auto.switch_ms < 150 && !!bg && bg.rule === 'invalidate:safety' && bg.topic === 'safety' && bg.ms >= 250 && bg.start_ms >= 0 && bg.encoded > 0 && stats.pushes === 1, JSON.stringify({ auto: auto && { switch_ms: auto.switch_ms, background: auto.background }, pushes: stats.pushes }));
  const system = warm('system');
  t.ok('bg: warm system still fails — its own 300 ms page request counts', !!system && !!check('system') && check('system').pass === false && system.switch_ms >= 250 && system.background.length === 0, JSON.stringify(system && { switch_ms: system.switch_ms, background: system.background }));
  const analysis = warm('analysis');
  t.ok('bg: warm analysis still fails — an index-strip GET with no invalidate in its window is the switch\'s own', !!analysis && !!check('analysis') && check('analysis').pass === false && analysis.switch_ms >= 250 && analysis.background.length === 0 && analysis.bytes.list.some((x) => x.url === '/api/v1/index-strip?slow=300'), JSON.stringify(analysis && { switch_ms: analysis.switch_ms, background: analysis.background }));
  t.ok('bg: stream frames read (hello + invalidate), none unparsed', !!r.stream && r.stream.signals >= 2 && r.stream.unparsed_frames === 0 && stats.wsErrors.length === 0, JSON.stringify({ stream: r.stream, wsErrors: stats.wsErrors }));
}

function checkSharedWorker(t, report) {
  if (!report) return;
  const r = report.results[0];
  t.ok('shared: verdict HARNESS_ERROR because a SharedWorker is outside the capture', report.verdict === 'HARNESS_ERROR' && /shared_worker/.test(report.harness_error || ''), report.harness_error || report.verdict);
  t.ok('shared: page still measured (ready, 14 switches)', !!r && !!r.ready && r.ready.ok && r.switches.cold.length === 7 && r.switches.warm.length === 7);
  t.ok('shared: uncaptured worker listed with its script URL', !!r && Array.isArray(r.uncaptured_workers) && r.uncaptured_workers.some((w) => w.type === 'shared_worker' && w.url.endsWith('/assets/shared.js')), JSON.stringify(r && r.uncaptured_workers));
}

// Every gate run below is a child process against the in-process server; each needs Chrome.
async function browserRuns(t, cfg, outRoot) {
  const server = await startSelfTestServer();
  const base = `http://127.0.0.1:${server.port}`;
  const runs = [];
  try {
    const common = [...(cfg.chrome ? ['--chrome', cfg.chrome] : []), '--json', '--idle-ms', '500', '--widths', '1440x900,390x844'];
    const plan = [
      { tag: 'positive', exit: EXIT.PASS, widths: 2, args: ['--base', `${base}/`, '--ready-timeout', '5000', '--switch-timeout', '3000'], check: checkPositive },
      { tag: 'negative', exit: EXIT.NOT_READY, widths: 2, args: ['--base', `${base}/never`, '--ready-timeout', '2500', '--switch-timeout', '2000'], check: checkNegative },
      { tag: 'defects', exit: EXIT.BUDGET_FAIL, widths: 2, args: ['--base', `${base}/defects`, '--ready-timeout', '5000', '--switch-timeout', '1500', '--allow-large', '/assets/heavy.bin'], check: checkDefects },
      { tag: 'sw', exit: EXIT.PASS, widths: 1, args: ['--base', `${base}/sw`, '--ready-timeout', '5000', '--switch-timeout', '3000', '--widths', '390x844'], check: checkServiceWorker },
      { tag: 'shared', exit: EXIT.HARNESS_ERROR, widths: 1, args: ['--base', `${base}/shared`, '--ready-timeout', '5000', '--switch-timeout', '3000', '--widths', '390x844'], check: checkSharedWorker },
      { tag: 'bg', exit: EXIT.BUDGET_FAIL, widths: 1, args: ['--base', `${base}/bg`, '--ready-timeout', '5000', '--switch-timeout', '3000', '--widths', '390x844'], check: checkBackground },
    ];
    for (const item of plan) {
      const outDir = path.join(outRoot, item.tag);
      process.stderr.write(`self-test: ${item.tag} run → ${outDir}\n`);
      const run = await runChild([...common, ...item.args, '--out', outDir]);
      if (run.timedOut && run.chrome) {
        // runChild ended the gate child through its handle (rule a); its Chrome is now orphaned. The pid announced on
        // stderr is never killed as such: the announced profile must pass the own-profile guard, and only processes
        // carrying its exact argument are candidates for rule (b).
        try {
          assertOwnProfile(run.chrome.profileDir, os.tmpdir());
          const sweep = findMarkedProcesses(run.chrome.profileDir, path.basename(cfg.chrome || ''));
          if (sweep.ok) killVerified(sweep.procs, run.chrome.profileDir);
          removeProfileWithRetry(run.chrome.profileDir, os.tmpdir(), 20000);
        } catch (err) {
          if (LOCK_CODES.includes(err.code)) deferProfileRemoval(run.chrome.profileDir, os.tmpdir());
          t.ok(`${item.tag}: emergency cleanup of the timed-out run`, false, err.message);
        }
      }
      const report = verifyRun(t, item.tag, run, item.exit, outDir, cfg.chrome, item.widths);
      item.check(t, report, outDir, server.stats);
      const lines = run.stderr.split(/\r?\n/);
      const start = lines.findIndex((line) => line.startsWith('desk perf gate:'));
      const block = start < 0 ? [] : lines.slice(start).filter(Boolean);
      runs.push({ tag: item.tag, code: run.code, block, brief: block.filter((line) => /^(desk perf gate:|checks \d+|HARNESS ERROR|cleanup chrome)/.test(line)) });
    }
    t.ok('self-test server saw only GET/HEAD requests', server.stats.nonGet === 0, `non-GET ${server.stats.nonGet}`);
  } finally {
    await server.close();
  }
  return runs;
}

async function selfTest(cfg) {
  const t = new Tally();
  judgeTests(t);
  offlineMathTests(t);
  backgroundRuleTests(t);
  await initialJsTests(t);
  await cleanupTests(t);
  let runs = [];
  let outRoot = null;
  if (!cfg.offline) {
    outRoot = cfg.out || path.join(os.tmpdir(), 'desk-perf', `selftest-${stamp()}`);
    fs.mkdirSync(outRoot, { recursive: true });
    runs = await browserRuns(t, cfg, outRoot);
  }
  const failed = t.results.filter((x) => !x.pass);
  const positive = runs.find((r) => r.tag === 'positive');
  const lines = positive ? ['--- positive run summary (as printed by the gate) ---', ...positive.block, '---'] : [];
  lines.push(...runs.map((r) => `${r.tag}: exit ${r.code} | ${r.brief.join(' | ')}`));
  for (const f of failed) lines.push(`FAIL ${f.name}${f.detail ? `\n     ${f.detail.split('\n').join('\n     ')}` : ''}`);
  const scope = cfg.offline ? 'browser runs NOT EXECUTED (--offline)' : `out ${outRoot}`;
  lines.push(`self-test ${failed.length ? 'FAIL' : 'PASS'}: ${t.results.length - failed.length}/${t.results.length} assertions | ${scope}`);
  process.stdout.write(`${lines.join('\n')}\n`);
  return failed.length ? 1 : 0;
}

// ───────────────────────────── entry ─────────────────────────────

async function main() {
  let cfg;
  try {
    cfg = parseArgs(process.argv.slice(2));
  } catch (err) {
    if (!(err instanceof UsageError)) throw err;
    process.stderr.write(`perf-gate: ${err.message}\n${USAGE}`);
    return EXIT.HARNESS_ERROR;
  }
  if (cfg.help) {
    process.stdout.write(USAGE);
    return EXIT.PASS;
  }
  installExitCleanup();
  if (cfg.selfTest) return selfTest(cfg);
  cfg.out = cfg.out || path.join(os.tmpdir(), 'desk-perf', stamp());
  const log = (line) => process.stderr.write(`${line}\n`);
  const { report, file } = await runGate(cfg, log);
  const text = `${summaryLines(report, file).join('\n')}\n`;
  if (cfg.json) {
    process.stderr.write(text);
    process.stdout.write(`${file}\n`);
  } else {
    process.stdout.write(text);
  }
  return report.exit_code;
}

main().then(
  (code) => { process.exitCode = code; },
  (err) => {
    process.stderr.write(`perf-gate: harness error: ${err && err.stack ? err.stack : err}\n`);
    process.exitCode = EXIT.HARNESS_ERROR;
  },
);
