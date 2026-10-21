/**
 * 주제 재조회 최소 간격(2026-10-22 데스크 "응답 없음" — 머티리얼라이저가 패스(~2.7초)마다 모든 주제를 다시 게시하고 Worker 가
 * invalidate 마다 곧바로 다시 받아, 자동매매 US 1MB · KR 0.55MB · 계좌 · 시스템을 2.7초마다 내려받고 파싱했다).
 *
 * 규칙
 * - 한 주제의 재조회는 마지막 시작에서 `gapMs` 안에 다시 시작하지 않는다. 그 사이 온 invalidate 는 하나로 모아 간격이 차는
 *   순간 한 번 받는다(버리지 않는다 — 마지막 값이 늦게라도 반드시 온다).
 * - 간격이 지났으면 곧바로 받는다(첫 조회 · 오래 조용하던 주제는 늦추지 않는다).
 * - 무거운 러너 주제(자동매매 · 계좌 · 시스템)는 `RUNTIME_TOPIC_GAP_MS`, 그 밖은 `TOPIC_GAP_MS`.
 */

/** 보통 주제의 최소 재조회 간격(ms). */
export const TOPIC_GAP_MS = 2_000;
/** 러너 주제(자동매매 KR/US · 계좌 · 시스템 — 0.5~1MB)의 최소 재조회 간격(ms). */
export const RUNTIME_TOPIC_GAP_MS = 5_000;

export interface GateClock {
  now: () => number;
  setTimer: (run: () => void, ms: number) => unknown;
  clearTimer: (handle: unknown) => void;
}

const realClock: GateClock = {
  now: () => Date.now(),
  setTimer: (run, ms) => setTimeout(run, ms),
  clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
};

export class RefetchGate<K extends string> {
  private readonly startedAt = new Map<K, number>();
  private readonly pending = new Map<K, unknown>();

  constructor(
    private readonly gapOf: (key: K) => number,
    private readonly clock: GateClock = realClock,
  ) {}

  /** `key` 를 받으라는 요청 — 간격이 지났으면 지금 `run`, 아니면 간격이 차는 순간 한 번(이미 예약돼 있으면 그대로). */
  request(key: K, run: () => void): 'now' | 'deferred' | 'coalesced' {
    if (this.pending.has(key)) return 'coalesced';
    const last = this.startedAt.get(key);
    const wait = last === undefined ? 0 : last + this.gapOf(key) - this.clock.now();
    if (wait <= 0) {
      this.startedAt.set(key, this.clock.now());
      run();
      return 'now';
    }
    const handle = this.clock.setTimer(() => {
      this.pending.delete(key);
      this.startedAt.set(key, this.clock.now());
      run();
    }, wait);
    this.pending.set(key, handle);
    return 'deferred';
  }

  /** 간격과 상관없이 지금 받는 조회(화면의 [다시] · 새 연결의 전 주제 재검증)를 알린다 — 예약된 것은 지운다. */
  started(key: K): void {
    const handle = this.pending.get(key);
    if (handle !== undefined) {
      this.clock.clearTimer(handle);
      this.pending.delete(key);
    }
    this.startedAt.set(key, this.clock.now());
  }
}
