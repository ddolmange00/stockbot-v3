/**
 * 종목 로고(§21.2) — 서버가 저장한 이미지(`GET /api/v1/atlas/logo`)를 필요한 것만 받아 한 번 래스터화해 둔다.
 * 그래프 행 `logo` 가 참인 종목, 화면에서 원이 충분히 클 때만 요청한다(동시 `MAX_INFLIGHT`). 실패·없음은 기억해 다시 묻지 않는다.
 * SVG 도 64px 캔버스 한 장으로 바꿔 두므로 그릴 때는 비트맵 한 번(`drawImage`)뿐이다.
 */
import { logoPath, type AtlasMarket } from '../../data/atlas';

const SIZE = 64;
const MAX_INFLIGHT = 6;

type Entry = { state: 'queued' } | { state: 'loading' } | { state: 'ready'; bitmap: HTMLCanvasElement } | { state: 'none' };

const cache = new Map<string, Entry>();
const queue: { key: string; market: AtlasMarket; code: string }[] = [];
let inflight = 0;
let listener: (() => void) | null = null;

/** 새 로고가 준비되면 부를 함수(캔버스 다시 그리기) — 한 캔버스만 듣는다. */
export function onLogoReady(fn: (() => void) | null): void {
  listener = fn;
}

function pump(): void {
  while (inflight < MAX_INFLIGHT && queue.length) {
    const job = queue.pop();
    if (!job) break;
    const entry = cache.get(job.key);
    if (!entry || entry.state !== 'queued') continue;
    cache.set(job.key, { state: 'loading' });
    inflight += 1;
    const img = new Image();
    img.decoding = 'async';
    const done = (bitmap: HTMLCanvasElement | null) => {
      inflight -= 1;
      cache.set(job.key, bitmap ? { state: 'ready', bitmap } : { state: 'none' });
      if (bitmap) listener?.();
      pump();
    };
    img.onload = () => {
      try {
        const c = document.createElement('canvas');
        c.width = SIZE;
        c.height = SIZE;
        const ctx = c.getContext('2d');
        if (!ctx) return done(null);
        ctx.drawImage(img, 0, 0, SIZE, SIZE);
        done(c);
      } catch {
        done(null);
      }
    };
    img.onerror = () => done(null);
    img.src = logoPath(job.market, job.code);
  }
}

/** 준비된 로고(없으면 null) — 처음 물으면 대기열에 넣는다(나중에 물은 것 먼저: 지금 화면에 보이는 것). */
export function logoFor(market: AtlasMarket, code: string): HTMLCanvasElement | null {
  const key = `${market}:${code}`;
  const entry = cache.get(key);
  if (entry?.state === 'ready') return entry.bitmap;
  if (entry) return null;
  if (typeof document === 'undefined') return null;
  cache.set(key, { state: 'queued' });
  queue.push({ key, market, code });
  pump();
  return null;
}

/** 이번 프레임에 보이지 않게 된 대기(시작 전)는 버린다 — 멀리 이동한 뒤 옛 요청이 줄을 막지 않게. */
export function dropQueued(keep: Set<string>): void {
  for (let i = queue.length - 1; i >= 0; i--) {
    if (!keep.has(queue[i].key)) {
      cache.delete(queue[i].key);
      queue.splice(i, 1);
    }
  }
}
