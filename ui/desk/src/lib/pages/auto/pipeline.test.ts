/** 진행 단계 머리 · 빈 표의 장전 흐름(O-23 — 정민님 11-04 08:00 "응답없음이 아니라 … n시n분에 후보 스캔 예정, 스캔중") — 읽는 중 · 지연 · 스캔 전 · 스캔 중 · AI 예정. */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../../fixtures/index';
import type { AiSelectionData } from '../../data/aiSelection';
import { parseRuntimeDetail } from '../../data/runtime';
import { emptyReason, feedLine, pipelineLine, SLOW_AFTER_MS } from './pipeline';

/** 2026-11-04 KST `h:m` 의 UTC 문자열. */
const kst = (h: number, m: number, s = 0) => new Date(Date.UTC(2026, 10, 3, h + 24 - 9, m, s)).toISOString().replace('.000Z', '.000000Z');
const ms = (h: number, m: number, s = 0) => Date.parse(kst(h, m, s));

type Step = Record<string, unknown>;
const step = (name: 'SCAN' | 'AI' | 'BATCH', state: string, extra: Step = {}): Step => ({
  step: name,
  state,
  scheduled: [],
  schedule_why: null,
  next_at: null,
  started_at: null,
  done_at: null,
  detail: null,
  status: null,
  rule: null,
  why: null,
  ...extra,
});

/** 견본 장부에 `pipeline` · `atr_book` 을 얹어 가드를 지나게 한다(서버 모양 그대로). */
function ledger(steps: Step[], cards = 65, atr: string | null = 'READY'): AiSelectionData {
  const raw = structuredClone(fixtureRuntime('a', { kind: 'aiSelection', market: 'KR' })) as { data: Record<string, unknown> };
  raw.data.session = '2026-11-04';
  raw.data.pipeline = { session: '2026-11-04', steps, cards: { rows: cards, first_at: kst(-8, 10), last_at: kst(-4, 0) } };
  raw.data.atr_book = atr === null ? null : { status: atr, as_of: null, built_in_ms: null, since: null, why: atr === 'BUILDING' ? 'ATR 계산 중 — KR 일봉 세대가 바뀌어 ATR 장부를 다시 만드는 중' : null };
  return parseRuntimeDetail('aiSelection', raw).data as AiSelectionData;
}

const BEFORE = [
  step('SCAN', 'BEFORE', { scheduled: [kst(8, 15), kst(9, 20)], next_at: kst(8, 15) }),
  step('AI', 'BEFORE', { scheduled: [kst(8, 33)], next_at: kst(8, 33) }),
  step('BATCH', 'BEFORE', { scheduled: [kst(8, 45)], rule: '정규장 개장 15분 전(러너 KR_BATCH_LEAD_NS)' }),
];

describe('feedLine — 장부를 기다리는 동안', () => {
  it('첫 읽기 = 읽는 중 · n초, 10초가 넘거나 실패하면 서버 응답 지연 · 자동 재시도(맨 "응답 없음" 아님)', () => {
    const t0 = ms(8, 0);
    expect(feedLine({ pending: true, waitingSince: t0, error: null, retryAt: null }, t0 + 4_200)).toEqual({ tone: 'muted', text: '읽는 중 · 4초', tip: expect.any(String) });
    const slow = feedLine({ pending: true, waitingSince: t0, error: null, retryAt: null }, t0 + SLOW_AFTER_MS + 2_000);
    expect(slow?.tone).toBe('warn');
    expect(slow?.text).toBe('서버 응답 지연 — 12초째 · 다시 읽는 중');
    const failed = feedLine(
      { pending: false, waitingSince: t0, error: { kind: 'timeout', status: null, message: '제한 시간 10초 초과 — 응답 없음', path: '/api/v1/ai/selection?market=KR', retrying: false }, retryAt: t0 + 15_000 },
      t0 + 11_000,
    );
    expect(failed?.text).toBe('서버 응답 지연 — 11초째 · 자동 재시도 4초 뒤');
    expect(failed?.text).not.toContain('응답 없음');
    expect(failed?.tip).toContain('제한 시간 10초 초과');
    // 답을 받으면 기다림이 없다.
    expect(feedLine({ pending: false, waitingSince: null, error: null, retryAt: null }, t0)).toBeNull();
  });
});

describe('pipelineLine — 진행 단계 머리', () => {
  it('08:00 장전 = 준비 카드 · 오늘(11-04) 후보 스캔 전 · 08:15 스캔 예정 · AI 선정 08:33 예정 · 장전 주문 08:45', () => {
    const d = ledger(BEFORE);
    const parts = pipelineLine(d, '2026-11-04', ms(8, 0));
    expect(parts.map((p) => p.text)).toEqual(['준비 카드 65', '오늘(11-04) 후보 스캔 전 · 08:15 스캔 예정', 'AI 선정 08:33 예정', '장전 주문 08:45']);
    // 다른 날 보는 세션은 "MM-DD 세션".
    expect(pipelineLine(d, '2026-11-03', ms(8, 0))[1].text).toBe('11-04 세션 후보 스캔 전 · 08:15 스캔 예정');
  });

  it('스캔 중(08:15 시작 · 끝난 단계) · AI 도는 중 · 끝난 뒤 시각', () => {
    const scanning = ledger([step('SCAN', 'RUNNING', { scheduled: [kst(8, 15)], started_at: kst(8, 15, 1), detail: '4b options_chain 끝남' }), BEFORE[1], BEFORE[2]]);
    const s = pipelineLine(scanning, '2026-11-04', ms(8, 18)).find((p) => p.key === 'SCAN');
    expect(s).toMatchObject({ text: '후보 스캔 중 (08:15 시작 · 4b options_chain 끝남)', tone: 'run' });
    const ai = ledger([step('SCAN', 'DONE', { done_at: kst(8, 27) }), step('AI', 'RUNNING', { started_at: kst(8, 33) }), BEFORE[2]]);
    const parts = pipelineLine(ai, '2026-11-04', ms(8, 35));
    expect(parts.map((p) => p.text)).toEqual(['후보 스캔 08:27 끝남', 'AI 선정 중 (08:33 시작)', '장전 주문 08:45']);
    const missed = ledger([step('SCAN', 'DONE', { done_at: kst(8, 27) }), step('AI', 'NOT_RUN', { scheduled: [kst(8, 33)] }), step('BATCH', 'DONE', { scheduled: [kst(8, 45)] })]);
    expect(pipelineLine(missed, '2026-11-04', ms(9, 0)).map((p) => p.text)).toEqual(['후보 스캔 08:27 끝남', 'AI 선정 08:33 예정이었으나 실행 기록 없음', '장전 주문 08:45 지남']);
  });

  it('옛 서버(pipeline 없음) = 머리 줄 없음', () => {
    const raw = structuredClone(fixtureRuntime('a', { kind: 'aiSelection', market: 'KR' })) as { data: Record<string, unknown> };
    const d = parseRuntimeDetail('aiSelection', raw).data as AiSelectionData;
    expect(d.pipeline).toBeNull();
    expect(d.atr_book).toBeNull();
    expect(pipelineLine(d, '2026-11-04', ms(8, 0))).toEqual([]);
  });
});

describe('emptyReason — 후보 표가 비었을 때', () => {
  it('ATR 장부를 만드는 중이면 그것, 스캔 전이면 스캔 예정 · AI 예정, 다 끝났으면 평소 말(null)', () => {
    expect(emptyReason(ledger(BEFORE, 0, 'BUILDING'), 'CAND', '2026-11-04', ms(8, 0))).toContain('ATR 계산 중');
    expect(emptyReason(ledger(BEFORE, 0), 'CAND', '2026-11-04', ms(8, 0))).toBe('오늘(11-04) 후보 스캔 전 · 08:15 스캔 예정 · AI 선정 08:33 예정');
    const scanning = ledger([step('SCAN', 'RUNNING', { started_at: kst(8, 15) }), BEFORE[1], BEFORE[2]], 0);
    expect(emptyReason(scanning, 'WATCH', '2026-11-04', ms(8, 20))).toBe('후보 스캔 중 (08:15 시작) · AI 선정 08:33 예정');
    const done = ledger([step('SCAN', 'DONE', { done_at: kst(8, 27) }), step('AI', 'DONE', { done_at: kst(8, 41), status: 'COMPLETE' }), BEFORE[2]], 0);
    expect(emptyReason(done, 'CAND', '2026-11-04', ms(9, 0))).toBeNull();
  });
});
