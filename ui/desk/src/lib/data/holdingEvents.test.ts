/**
 * STR-9 보유 일정 가드 · 브리핑 표지. 입력 = Rust 생산자 골든(`rust/stock-host/tests/surface_holding_events.rs` — 실제 쓰기 경로로 채운
 * 러너 상태 폴더 + 수집 캐시를 읽기 전용 어댑터로 읽은 값). 생산자 출력이 계약에서 벗어나면 여기서 먼저 깨진다.
 */
import { describe, expect, it } from 'vitest';
import { GOLDEN_HOLDING_EVENTS, fixtureRuntime, goldenEnvelope, RUNTIME_GOLDEN_NOW } from '../fixtures/index';
import { holdingEventsView } from '../pages/brief/holdingEvents';
import { ContractError } from './guard';
import { parseHoldingEvents } from './holdingEvents';
import { parseRuntimeDetail, runtimePath } from './runtime';

// eslint 없는 테스트 전용 느슨한 모양 — 골든 복사본을 고쳐 가드가 거부하는지 본다.
type Loose = Record<string, any>;

const env = (golden: (typeof GOLDEN_HOLDING_EVENTS)[keyof typeof GOLDEN_HOLDING_EVENTS]): Loose =>
  structuredClone(goldenEnvelope('ui.runtime_holding_events.v1', 'f1a0c3e5b7d91d09', RUNTIME_GOLDEN_NOW, golden)) as Loose;

describe('생산자 골든은 가드를 통과한다', () => {
  it('국장 서비스 중 — 러너 로트 1 · 오늘 실적(패턴) · 거래정지 행 · 배당락 = 원장 부족(PARTIAL) · 재평가 = 원천 없음', () => {
    const d = parseHoldingEvents(env(GOLDEN_HOLDING_EVENTS.kr)).data;
    expect(d.holdings_status).toBe('SERVING');
    expect(d.holdings?.map((h) => h.symbol)).toEqual(['005930']);
    expect(d.earnings_today).toEqual(['005930']);
    expect(d.axes.trading_halt.rows?.[0].symbol).toBe('005930');
    // DAT-13: 배당락은 기업행위 원장을 읽는다 — 골든 세계엔 원장·KR 달력이 없어 PARTIAL + 사유(빈 '배당 없음' 아님).
    expect(d.axes.ex_dividend.status).toBe('PARTIAL');
    expect(d.axes.ex_dividend.blank_reason).toContain('배당 원장 행 없음');
    expect(d.axes.accumulate_review.status).toBe('ABSENT');
    expect(d.defects).toEqual([]);
  });

  it('러너가 멈추면 보유는 null(모름) — 빈 목록이 아니고 축 행도 null', () => {
    const d = parseHoldingEvents(env(GOLDEN_HOLDING_EVENTS.krStopped)).data;
    expect(d.holdings_status).toBe('RUNTIME_NOT_SERVING');
    expect(d.holdings).toBeNull();
    expect(d.symbols).toBeNull();
    expect(d.earnings_today).toBeNull();
    expect(d.axes.earnings.status).toBe('NOT_READY');
    expect(d.axes.earnings.rows).toBeNull();
  });

  it('요청 경로 · FIXTURE 두 시장', () => {
    expect(runtimePath({ kind: 'holdingEvents', market: 'US' })).toBe('/api/v1/runtime/holding-events?market=US');
    for (const market of ['KR', 'US'] as const) {
      const parsed = parseRuntimeDetail('holdingEvents', structuredClone(fixtureRuntime('a', { kind: 'holdingEvents', market })));
      expect(parsed.schema).toBe('ui.runtime_holding_events.v1');
    }
  });
});

describe('계약 밖 값은 거부하거나 그 행만 뺀다', () => {
  it('모르는 보유 판독 상태 · 모르는 축 상태 = 모델 거부', () => {
    const a = env(GOLDEN_HOLDING_EVENTS.kr);
    a.data.holdings_status = 'MAYBE';
    expect(() => parseHoldingEvents(a)).toThrow(ContractError);
    const b = env(GOLDEN_HOLDING_EVENTS.kr);
    b.data.axes.earnings.status = 'OK';
    expect(() => parseHoldingEvents(b)).toThrow(ContractError);
  });

  it('날짜가 아닌 실적 행은 행 결함 — 나머지는 남는다', () => {
    const a = env(GOLDEN_HOLDING_EVENTS.kr);
    a.data.axes.earnings.rows.push({ symbol: '000660', date: '곧', basis: 'pattern', estimated: true, n_samples: 3, deadline: null });
    const d = parseHoldingEvents(a).data;
    expect(d.axes.earnings.rows?.map((r) => r.symbol)).toEqual(['005930']);
    expect(d.defects[0].list).toBe('$.data.axes.earnings.rows');
    expect(d.defects[0].id).toBe('000660');
  });
});

describe('브리핑 G 보유 일정 표지 — 서버 값만 옮긴다', () => {
  it('국장: 종목 옆 = 오늘 실적(추정) · 거래정지, 원천 없는 축은 사유를 모은 표지 하나', () => {
    const v = holdingEventsView(parseHoldingEvents(env(GOLDEN_HOLDING_EVENTS.kr)).data);
    if (v.state !== 'ready') throw new Error('ready 기대');
    expect(v.tags.get('005930')?.map((t) => t.text)).toEqual(['오늘 실적(추정)', '거래정지']);
    expect(v.notes.map((n) => n.axis)).toEqual(['ex_dividend', 'accumulate_review']);
    expect(v.notes[0].line).toContain('배당 원장 행 없음');
    expect(v.tone).toBe('warn'); // 배당락 PARTIAL(원장 부족) = 주의 — 원천 없음(ABSENT)만일 때는 muted
  });

  it('법정 기한 행은 오늘 실적이 아니라 다가오는 기한으로 — 지난 날짜는 싣지 않는다', () => {
    const a = env(GOLDEN_HOLDING_EVENTS.kr);
    a.data.earnings_today = [];
    a.data.axes.earnings.rows = [
      { symbol: '005930', date: '2023-11-01', basis: 'pattern', estimated: true, n_samples: 8, deadline: null },
      { symbol: '005930', date: '2023-11-29', basis: 'statutory', estimated: false, n_samples: null, deadline: '2023-11-29' },
    ];
    const v = holdingEventsView(parseHoldingEvents(a).data);
    if (v.state !== 'ready') throw new Error('ready 기대');
    expect(v.tags.get('005930')?.map((t) => t.text)).toEqual(['실적 11-29(법정 기한)', '거래정지']);
  });

  it('러너가 멈추면 표지 대신 서버 사유 한 줄 · 낡은 축은 경고 톤', () => {
    const stopped = holdingEventsView(parseHoldingEvents(env(GOLDEN_HOLDING_EVENTS.krStopped)).data);
    expect(stopped.state).toBe('unread');
    if (stopped.state === 'unread') expect(stopped.reason).toContain('러너 미가동');
    const a = env(GOLDEN_HOLDING_EVENTS.kr);
    a.data.axes.earnings.status = 'STALE';
    a.data.axes.earnings.blank_reason = '실적 캘린더 기준일 2023-11-10 — 3일 넘게 갱신되지 않음';
    const v = holdingEventsView(parseHoldingEvents(a).data);
    if (v.state !== 'ready') throw new Error('ready 기대');
    expect(v.tone).toBe('warn');
    expect(v.notes.find((n) => n.axis === 'earnings')?.line).toBe('실적일 지연 — 실적 캘린더 기준일 2023-11-10 — 3일 넘게 갱신되지 않음');
  });

  it('미장: 보유 0 — 표지 없음, 미지원·원천 없음 축은 사유로', () => {
    const v = holdingEventsView(parseHoldingEvents(env(GOLDEN_HOLDING_EVENTS.us)).data);
    if (v.state !== 'ready') throw new Error('ready 기대');
    expect(v.tags.size).toBe(0);
    expect(v.notes.map((n) => n.status)).toEqual(['EMPTY', 'UNSUPPORTED', 'UNSUPPORTED', 'ABSENT', 'ABSENT']);
  });
});
