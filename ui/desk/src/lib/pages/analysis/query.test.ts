/**
 * 다시 받는 동안 절이 비지 않는다(정민님 10-19 "왜 나왔다가 안 나왔다") — InstrumentQuery 는 다시 받는 중 · 실패 · 본문 없는 응답에
 * 직전 봉투를 지우지 않고, 본문 있는 새 응답이 오면 바꿔 끼운다.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { InstrumentEnvelope } from '../../data/instrument';
import type { InstrumentOutcome } from '../../data/protocol';

const waiters: ((o: InstrumentOutcome) => void)[] = [];
vi.mock('../../data/client.svelte', () => ({
  requestInstrument: () => new Promise<InstrumentOutcome>((resolve) => waiters.push(resolve)),
}));

const { InstrumentQuery, keepOnRefetch } = await import('./query.svelte');

/** 본문 칸이 있는 봉투(`ui.instrument_overview.v1` 모양만 — 이 시험은 본문을 고르지 않는다). */
function env(content: unknown, blank: string | null = null): InstrumentEnvelope {
  return { schema: 'ui.instrument_overview.v1', data: { content, blank_reason: blank } } as unknown as InstrumentEnvelope;
}

async function answer(o: InstrumentOutcome): Promise<void> {
  await vi.waitFor(() => expect(waiters.length).toBeGreaterThan(0));
  waiters.shift()!(o);
  await Promise.resolve();
  await Promise.resolve();
}

afterEach(() => {
  waiters.length = 0;
});

describe('keepOnRefetch', () => {
  it('직전 본문이 있고 새 응답이 본문 없이 오면 직전 것 + 서버 사유, 그 밖은 새 것', () => {
    const old = env({ section: 'financials', body: 1 });
    expect(keepOnRefetch(old, env(null, '재무 세대 쓰는 중'))).toEqual({ env: old, stale: '재무 세대 쓰는 중' });
    const fresh = env({ section: 'financials', body: 2 });
    expect(keepOnRefetch(old, fresh)).toEqual({ env: fresh, stale: null });
    const empty = env(null, '분석 없음');
    expect(keepOnRefetch(null, empty)).toEqual({ env: empty, stale: null });
  });
});

describe('InstrumentQuery — 다시 받는 동안 직전 값을 둔다', () => {
  const req = { kind: 'overview' as const, market: 'US' as const, symbol: 'QTEST', section: 'financials' as const };

  it('받는 중 · 실패 · 본문 없는 응답에도 직전 봉투, 새 본문이 오면 바꿔 끼움', async () => {
    const q = new InstrumentQuery<typeof req>();
    q.set(req);
    const first = env({ section: 'financials', body: 'A' });
    await answer({ kind: 'ready', env: first });
    expect(q.state.env).toBe(first);

    // 다시 받는 중 — 직전 봉투 그대로, pending 만.
    q.reload(req);
    expect(q.state).toMatchObject({ env: first, pending: true });

    // 실패(제한 시간) — 직전 봉투 그대로, 실패만 든다.
    await answer({ kind: 'error', error: { kind: 'timeout', status: null, message: '20초 안에 응답이 없음', path: '/x', retrying: false } } as InstrumentOutcome);
    expect(q.state.env).toBe(first);
    expect(q.state.error?.message).toBe('20초 안에 응답이 없음');

    // 본문 없는 응답(새 세대 쓰는 중) — 직전 봉투 + 사유.
    q.reload(req);
    await answer({ kind: 'ready', env: env(null, '재무 세대 쓰는 중') });
    expect(q.state.env).toBe(first);
    expect(q.state.stale).toBe('재무 세대 쓰는 중');
    expect(q.state.error).toBeNull();

    // 새 본문 — 바꿔 끼우고 표지를 지운다.
    q.reload(req);
    const second = env({ section: 'financials', body: 'B' });
    await answer({ kind: 'ready', env: second });
    expect(q.state).toMatchObject({ env: second, pending: false, error: null, stale: null });
  });
});
