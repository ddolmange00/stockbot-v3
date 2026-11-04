/**
 * 종목 상세 한 부품(시안 A+ · 정보 | AI 판단, 정민님 11-03) — 칸 글자(detailModel)와 서버 렌더(`svelte/server`) 화면 글:
 * 네 자리(보유 · 후보 · 관심 · 꿀종목)의 구획, AI 판단 탭(검수 있음 · 없음 — 규칙 진입 · 보유 중 새 셋업), 실적 칸의 빈 칸 사유 접기.
 * 값은 서버 견본(분석 골든 · 후보 장부 손 견본)에서만 — 화면이 값을 만들지 않는다.
 */
import { createRawSnippet } from 'svelte';
import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';
import { AI_SELECTION_DETAIL_KR, AI_SELECTION_KR } from '../../../fixtures/aiSelection';
import { fixtureInstrument, fixtureRuntime, goldenEnvelope } from '../../../fixtures/index';
import type { AiSelectionData, AiSelectionDetail } from '../../../data/aiSelection';
import type { AlertGroup } from '../../../data/alertFeed';
import { parseOverview, type EarningsEvents, type NewsBody, type OverviewData } from '../../../data/instrument';
import type { PortfolioRiskData } from '../../../data/portfolioRisk';
import { parseRuntimeDetail, type RuntimePortfolioData } from '../../../data/runtime';
import { say } from '../../../glossary';
import CandidateDetail from '../../auto/CandidateDetail.svelte';
import { setupText } from '../../auto/candidates';
import HoldingDetail from '../../auto/HoldingDetail.svelte';
import { holdingLines } from '../../auto/holdings';
import AiPane from './AiPane.svelte';
import { aiLink, earningsView, feedView, pickAi, targetView, todayBits, type SessionRead } from './detailModel';
import StockDetail from './StockDetail.svelte';
import { StockFacts } from './stockFacts.svelte';

type GoldenArg = Parameters<typeof goldenEnvelope>[3];
type Loose = Record<string, any>;
const NOW = Date.parse('2026-11-04T01:00:00Z');
const text = (h: string) => h.replace(/<!--[^>]*-->/g, '').replace(/<[^>]+>/g, ' ').replace(/&amp;/g, '&').replace(/&gt;/g, '>').replace(/&lt;/g, '<').replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/\s+/g, ' ');

// ── 견본 ──

function list(): AiSelectionData {
  return parseRuntimeDetail('aiSelection', structuredClone(goldenEnvelope('ui.ai_selection.v1', 'f1a0c3e5b7d91f21', '2026-11-02T13:00:00Z', AI_SELECTION_KR as unknown as GoldenArg))).data as AiSelectionData;
}
function detail(): AiSelectionDetail {
  return parseRuntimeDetail('aiSelectionDetail', structuredClone(goldenEnvelope('ui.ai_selection_detail.v1', 'f1a0c3e5b7d91f22', '2026-11-02T13:00:00Z', AI_SELECTION_DETAIL_KR as unknown as GoldenArg))).data as AiSelectionDetail;
}
/** 한 세션에 종목 하나를 물은 답(견본 장부에서 그 행만). */
function read(session: string, instrument: string | null, edit: (d: AiSelectionData) => void = () => {}): SessionRead {
  const d = list();
  const rows = instrument === null ? [] : d.rows.filter((r) => r.instrument_id === instrument);
  const out: AiSelectionData = { ...d, session, rows, absent: instrument === null ? null : d.absent, run_blank_reason: instrument === null ? `KR ${session} AI 선정 실행 기록 없음` : d.run_blank_reason };
  edit(out);
  return { session, data: out, error: null };
}

function overview(section: 'news' | 'consensus', edit: (raw: Loose) => void = () => {}): OverviewData {
  const raw = structuredClone(fixtureInstrument('a', { kind: 'overview', market: 'KR', symbol: '005930', section })) as Loose;
  edit(raw.data);
  return parseOverview(raw).data;
}
const news = (): NewsBody => {
  const d = overview('news');
  if (d.content?.section !== 'news') throw new Error('news golden');
  return d.content.body;
};

const US_EVENTS: Loose = {
  today: '2026-11-03',
  read_day: '2026-11-01',
  read_at: '2026-11-01T22:00:00.000000Z',
  stale: false,
  stale_after_days: 10,
  produced_at: '2026-11-04T00:00:00.000000Z',
  source_problem: null,
  source_problem_blank_reason: { code: 'NOT_APPLICABLE', text: '원천 모두 읽음' },
  next: { date: '2026-11-05', days: 2, hour: 'BMO', hour_text: '장전', source: 'FINNHUB_CALENDAR', estimated: false, fiscal: '2026Q3', eps_estimate: 1.2345, revenue_estimate: 54e9, detail: null, detail_blank_reason: { code: 'NOT_APPLICABLE', text: 'x' } },
  upcoming: [],
  revisions: [
    { read_day: '2026-10-25', eps_estimate: 1.2, revenue_estimate: null },
    { read_day: '2026-11-01', eps_estimate: 1.2345, revenue_estimate: 54e9 },
  ],
  reported: [{ period: '2026-07-31', actual: 1.1, estimate: 1.0, surprise_pct: 10.0 }],
  reported_at: '2026-11-01T22:00:00.000000Z',
};
const KR_ESTIMATED: Loose = {
  today: '2026-11-04',
  read_day: '2026-11-04',
  read_at: '2026-11-04T00:00:00.000000Z',
  stale: false,
  stale_after_days: 3,
  source_problem: null,
  next: {
    date: '2026-11-14',
    days: 10,
    hour: 'UNKNOWN',
    hour_text: '시각 미정',
    source: 'KR_PERIODIC_PATTERN',
    estimated: true,
    fiscal: null,
    eps_estimate: null,
    eps_estimate_blank_reason: { code: 'NOT_APPLICABLE', text: 'KR_PERIODIC_PATTERN 일정은 컨센서스를 싣지 않음 (Finnhub 미장 일정만)' },
    revenue_estimate: null,
    revenue_estimate_blank_reason: { code: 'NOT_APPLICABLE', text: 'KR_PERIODIC_PATTERN 일정은 컨센서스를 싣지 않음 (Finnhub 미장 일정만)' },
    detail: '분기보고서',
  },
  upcoming: [],
  revisions: [],
  reported: [],
  reported_at: null,
  reported_at_blank_reason: { code: 'NOT_APPLICABLE', text: '국장 일정 파일은 지난 분기 서프라이즈를 싣지 않음 (미장 Finnhub 만)' },
};
const events = (raw: Loose): EarningsEvents => overview('consensus', (d) => (d.earnings_events = structuredClone(raw))).earnings_events!;

function heldLine() {
  const p = parseRuntimeDetail('portfolio', fixtureRuntime('a', { kind: 'portfolio', market: 'KR' })).data as RuntimePortfolioData;
  const risk = parseRuntimeDetail('portfolioRisk', fixtureRuntime('a', { kind: 'portfolioRisk', market: 'KR' })).data as PortfolioRiskData;
  const h = structuredClone(p.holdings![0]);
  h.held = true;
  h.thesis = { ...(h.thesis ?? {}), memory: { ...(h.thesis?.memory ?? {}), entry_date: '2026-10-26', sessions_seen: 6, high_water: h.avg_price } } as unknown as typeof h.thesis;
  return holdingLines([h], risk, null, { risk: null, board: '시나리오 보드 받는 중' }, NOW)[0];
}

function seeded(entryDay: string | null, reads: SessionRead[], extra: { consensus?: OverviewData; detail?: AiSelectionDetail | null } = {}): StockFacts {
  return new StockFacts().seed(
    { market: 'KR', symbol: '005930', entryDay },
    {
      news: { value: news(), pending: false, error: null },
      consensus: { value: extra.consensus ?? overview('consensus', (d) => (d.earnings_events = structuredClone(KR_ESTIMATED))), pending: false, error: null },
      reads,
      detail: { value: extra.detail ?? null, pending: false, error: null },
    },
  );
}

// ── 칸 글자 ──

describe('실적 네 칸(earnings_events)', () => {
  it('미장 — 다음 실적 · D-n · 장전 · EPS · 매출, 지난 서프라이즈 · 추정치 수정은 서버 값 그대로', () => {
    const v = earningsView(events(US_EVENTS), null);
    expect(v.cells.map((c) => [c.label, c.value, c.sub ?? null])).toEqual([
      ['다음 실적', '11-05', 'D-2'],
      ['시점', '장전', null],
      ['EPS 예상', '1.2345', null],
      ['매출 예상', '$54.00B', null],
    ]);
    expect(v.basis).toBe('Finnhub 실적 일정 · 11-01 읽음');
    expect(v.history).toEqual(['EPS 서프라이즈 최근 1분기 +10.0%', 'EPS 추정 1.2 → 1.2345 (10-25 → 11-01 · 2회 읽음)']);
    expect(v.blanks).toBeNull();
  });

  it('O-17b 지난 반응 위험 · 규칙 기대치 — 서버 말 그대로 한 줄씩(관문 아님), 반응 없음은 사유 줄', () => {
    const raw = structuredClone(US_EVENTS);
    raw.expectation = {
      reaction_risk: { gap_downs: 2, measured: 4, p_big_gap_down_pct: 20.8, words: '지난 실적 반응 4번 중 −1 ATR 이하 2번 · 측정상 다음 반응 −1.5 ATR 이하 확률 20.8 %' },
      reactions: [],
      change_20d_pct: 3.2,
      rule_expectation: { weak: true, verdict: '규칙 기대치 약함', reasons: ['발표 전 20세션 주가 +3.2 %'] },
      sector_season: '같은 업종(SIC 36) 이번 시즌(2026-10-01부터) 2곳 발표 · 반응 평균 -0.20 ATR',
    };
    const v = earningsView(events(raw), null);
    expect(v.history.slice(2)).toEqual([
      '지난 실적 반응 4번 중 −1 ATR 이하 2번 · 측정상 다음 반응 −1.5 ATR 이하 확률 20.8 %',
      '규칙 기대치 약함 — 발표 전 20세션 주가 +3.2 %',
      '같은 업종(SIC 36) 이번 시즌(2026-10-01부터) 2곳 발표 · 반응 평균 -0.20 ATR',
    ]);
    const none = structuredClone(US_EVENTS);
    none.expectation = {
      reaction_risk: null,
      reaction_risk_blank_reason: { code: 'NOT_APPLICABLE', text: '일봉 없음 (canonical lake D1)' },
      reactions: [],
      change_20d_pct: null,
      rule_expectation: { weak: null, verdict: '규칙 기대치 판단 재료 없음', reasons: [] },
      sector_season: null,
      sector_season_blank_reason: { code: 'NOT_APPLICABLE', text: 'SECTOR_UNCLASSIFIED 이 종목의 업종 분류가 없음' },
    };
    const w = earningsView(events(none), null);
    expect(w.history.slice(2)).toEqual(['규칙 기대치 판단 재료 없음']);
    expect(w.blanks).toBe('지난 실적 반응: 일봉 없음 (canonical lake D1) / 같은 업종 이번 시즌: SECTOR_UNCLASSIFIED 이 종목의 업종 분류가 없음');
  });

  it('국장 추정 일정 — 빈 칸은 "—", 같은 사유는 한 줄로 접는다(칸마다 되풀이하지 않음)', () => {
    const v = earningsView(events(KR_ESTIMATED), null);
    expect(v.cells.map((c) => [c.label, c.value, c.sub ?? null])).toEqual([
      ['다음 실적', '11-14', '추정 · D-10'],
      ['시점', null, null],
      ['EPS 예상', null, null],
      ['매출 예상', null, null],
    ]);
    expect(v.cells.slice(1).every((c) => c.why === '—')).toBe(true);
    expect(v.blanks).toBe(
      '시점: 추정 날짜 — 발표 시각 없음 / EPS 예상 · 매출 예상: KR_PERIODIC_PATTERN 일정은 컨센서스를 싣지 않음 (Finnhub 미장 일정만) / 지난 분기 서프라이즈: 국장 일정 파일은 지난 분기 서프라이즈를 싣지 않음 (미장 Finnhub 만)',
    );
    expect(v.basis).toBe('정기보고서 제출 패턴 추정 · 11-04 읽음');
  });

  it('파일 없음 · 옛 서버 — 네 칸 모두 "—", 사유는 서버 말(실적이 없다는 뜻이 아님)', () => {
    const missing = overview('consensus', (d) => {
      d.earnings_events = null;
      d.earnings_events_blank_reason = { code: 'NOT_READY', text: '실적 일정 파일 없음 — desk-collect 의 earnings_events 첫 실행 전 (실적이 없다는 뜻이 아님)' };
    });
    const v = earningsView(missing.earnings_events, missing.earnings_events_blank_reason);
    expect(v.cells.every((c) => c.value === null)).toBe(true);
    expect(v.blanks).toBe('실적 일정: 실적 일정 파일 없음 — desk-collect 의 earnings_events 첫 실행 전 (실적이 없다는 뜻이 아님)');
    const old = overview('consensus', (d) => {
      delete d.earnings_events;
      delete d.earnings_events_blank_reason;
    });
    expect(old.earnings_events).toBeUndefined();
    expect(earningsView(old.earnings_events, old.earnings_events_blank_reason).blanks).toBe('실적 일정: 이 서버 판본은 실적 일정 칸을 싣지 않음');
  });
});

describe('오늘 줄 · 목표가 · 공시 · 기사', () => {
  const alert = (at: string, kind: string): AlertGroup =>
    ({ key: `${kind}:${at}`, tier: 1, tier_code: 'HOLDING_PROTECTION', kind, market: 'KR', symbol: '005930', count: 1, first_at: at, last_at: at, muted: false, members: [{ text: '손절선 68,000 까지 1.2%' }] }) as unknown as AlertGroup;

  it('실적 당일은 굵게 + EPS · 매출, 오늘 알림만(시장 현지 날짜), 뉴스 판정은 서버 최근 창', () => {
    const today = events({ ...US_EVENTS, next: { ...US_EVENTS.next, days: 0, date: '2026-11-03' } });
    const bits = todayBits({
      lead: [{ text: '진입가까지 −1.57%' }],
      earnings: today,
      alerts: [alert('2026-11-03T23:12:00Z', 'NEAR_STOP'), alert('2026-11-01T02:00:00Z', 'FILING')],
      activity: {
        tone: 'GOOD',
        tone_rule: 'news-tone.v1',
        as_of: null,
        window_start: null,
        window_end: null,
        recent_days: 3,
        base_days: 60,
        recent: { items: 4, good: 3, bad: 0, neutral: 1 },
        base: { items: 40, good: 10, bad: 5, neutral: 25 },
        daily: [],
        blank_reason: null,
      },
      activityWhy: null,
      day: '2026-11-04',
      dayOf: (iso) => new Date(Date.parse(iso) + 9 * 3_600_000).toISOString().slice(0, 10),
      nowMs: NOW,
    });
    expect(bits[0].text).toBe('진입가까지 −1.57%');
    expect(bits[1]).toMatchObject({ text: '실적 오늘 장전', strong: true });
    expect(bits[2].text).toBe('EPS 예상 1.2345 · 매출 예상 $54.00B');
    expect(bits.filter((b) => b.text.startsWith('손절선 근처'))).toHaveLength(1);
    expect(bits.find((b) => b.text.startsWith('손절선 근처'))!.tone).toBe('down');
    expect(bits.some((b) => b.text.startsWith('공시'))).toBe(false);
    expect(bits.at(-1)).toMatchObject({ text: '뉴스 최근 3일 호재', tone: 'up', hint: '호재 3 · 악재 0 · 중립 1' });
  });

  it('국장 목표가 = 평균 · 중앙 · 현재가 대비(산수만), 미장 = 추천 수', () => {
    const c = overview('consensus');
    const block = c.content?.section === 'consensus' ? c.content.body.consensus : null;
    const t = targetView(block, 'KR', '70000');
    expect(t.label).toBe('목표가');
    if (t.main) {
      expect(t.main).toMatch(/^평균 [\d,]+/);
      expect(t.vs?.text).toMatch(/^현재가 대비 [+−]\d+\.\d%$/);
    } else expect(t.why).toBeTruthy();
    const us = targetView({ value: { recommendations: [{ period: '2026-10-01', strong_buy: 12, buy: 32, hold: 12, sell: 0, strong_sell: 1 }] }, evidence_section: 'consensus', health: 'LIVE', as_of: null, note: null, blank_reason: null, authority: 'CONTEXT_ONLY' }, 'US', '150');
    expect(us.label).toBe('의견');
    expect(us.main).toBe(`${say('recommendation', 'strong_buy')} 12 · ${say('recommendation', 'buy')} 32 · ${say('recommendation', 'hold')} 12 · ${say('recommendation', 'sell')} 0 · ${say('recommendation', 'strong_sell')} 1`);
    expect(targetView(null, 'US', null).why).toBe('서버가 컨센서스 구획을 싣지 않음');
  });

  it('O-26 — 서버가 가격 기준이 바뀐 목표가를 요약에서 뺐으면 그 수를 적고, 평균은 서버 값 그대로', () => {
    const blk = (value: Record<string, unknown>) => ({ value, evidence_section: 'consensus', health: 'LIVE', as_of: null, note: null, blank_reason: null, authority: 'CONTEXT_ONLY' }) as Parameters<typeof targetView>[0];
    const op = { firm: 'KB', opinion: 'BUY', target_price: 220000, date: '2026-05-26', basis_moved_ratio: 0.4007 };
    const t = targetView(blk({ target_price_avg: 28000, target_price_median: 28000, target_price_sample: 2, target_basis_moved_count: 1, opinions: [op] }), 'KR', '21100');
    expect(t.main).toBe('평균 28,000 · 중앙 28,000');
    expect(t.sub).toContain('가격 기준 바뀐 목표가 1곳 제외(분할 · 증자 전 의견)');
    // 남은 목표가가 없으면(평균 없음) 의견 수 줄 아래에 같은 말.
    const none = targetView(blk({ target_price_avg: null, firm_count: 1, target_basis_moved_count: 1, opinions: [op] }), 'KR', '21100');
    expect(none.main).toMatch(/^1곳/);
    expect(none.sub).toBe('가격 기준 바뀐 목표가 1곳 제외(분할 · 증자 전 의견)');
    expect(targetView(blk({ target_price_avg: 28000, target_basis_moved_count: 0, opinions: [op] }), 'KR', '21100').sub).not.toContain('기준 바뀐');
  });

  it('공시 앞 3 + 기사 앞 5 를 한 목록으로(최근 먼저), 나머지는 더 보기', () => {
    const n = news();
    const f = feedView(n, 'KR', NOW);
    expect(f.first.length).toBe(Math.min(3, n.disclosures.items.length) + Math.min(5, n.news.items.length));
    expect(f.rest.length).toBe(Math.max(0, n.disclosures.items.length - 3) + Math.max(0, n.news.items.length - 5));
    const at = f.first.map((x) => x.at ?? '');
    expect([...at].sort().reverse()).toEqual(at);
    expect(f.first.filter((x) => x.kind === 'DART').length).toBe(Math.min(3, n.disclosures.items.length));
    expect(feedView(null, 'KR', NOW).first).toEqual([]);
  });

  it('O-30c — 폴이 읽은 주당 현금 대가를 공시 제목 뒤에 서버 값 그대로(분석 페이지 공시 목록과 같은 문장)', () => {
    const n = news();
    const row = n.disclosures.items[0];
    if (!row) throw new Error('news golden has a disclosure');
    const withKernel = (kernel: Record<string, unknown> | null) => ({
      ...n,
      disclosures: { ...n.disclosures, items: [{ ...row, kernel: kernel as typeof row.kernel }] },
    });
    const base = { category: 'DELISTING', reversed: false, effects: ['BLOCKS_ENTRY'] };
    const out = feedView(withKernel({ ...base, cash_per_share: '61.20', cash_merger: false }), 'US', NOW).first[0];
    expect(out.title).toMatch(/ · 주당 현금 \$61\.20$/);
    const merger = feedView(withKernel({ ...base, cash_per_share: '61.20', cash_merger: true }), 'US', NOW).first[0];
    expect(merger.title).toMatch(/ · 현금 합병 계약 \$61\.20 — 진행 중이면 진입 제외$/);
    const none = feedView(withKernel({ ...base, cash_per_share: null }), 'US', NOW).first[0];
    expect(none.title).not.toContain('$');
  });
});

describe('AI 판단 고르기(pickAi)', () => {
  it('보유 — 진입 세션엔 실행 없음, 뒤 세션의 새 셋업 검수를 맥락과 함께(HMM 꼴)', () => {
    const reads = [read('2026-11-04', null), read('2026-11-03', '018670'), read('2026-10-26', null)];
    const p = pickAi(reads, { pending: false, held: true, entryDay: '2026-10-26' });
    expect(p.kind).toBe('review');
    if (p.kind !== 'review') return;
    expect(p.session).toBe('2026-11-03');
    expect(p.setup.key).toBe('018670|PB_PULL');
    expect(p.context).toBe(`보유 중 새 셋업 검수(${setupText(p.setup)} · 진입 252,000) — 지금 로트(10-26 진입)는 AI 검수 없음`);
    expect(p.history.map((h) => [h.session, h.verdict])).toEqual([
      ['11-04', '없음'],
      ['11-03', '최종 1위 · 높음'],
      ['10-26', '없음'],
    ]);
    expect(p.history[2].line).toBe('진입 세션 · KR 2026-10-26 AI 선정 실행 기록 없음');
    expect(aiLink(p, null)).toMatchObject({ ctx: '새 셋업', verdict: 'AI 최종 1위', conf: '신뢰 높음', line: '20일선 지지 재확인, 기관 5일 순매수 전환' });
  });

  it('보유 — 검수 없이 규칙 진입이면 서버 말 그대로(SHOP 꼴)', () => {
    const rule = (d: AiSelectionData) => {
      d.rows = d.rows.map((r) => ({ ...r, setups: r.setups.map((s, i) => (i === 0 ? { ...s, ai: null, rule_entry: true, observe: { code: 'AI_NOT_REVIEWED', text: '이 셋업은 AI 검수 기록 없음 — 규칙대로 진행' } } : { ...s, ai: null })), lead: null, ai: null }));
    };
    const later = (d: AiSelectionData) => {
      d.rows = d.rows.map((r) => ({ ...r, setups: r.setups.map((s) => ({ ...s, ai: null, rule_entry: false, observe: { code: 'STOCK_GRADE_NOT_SA', text: '종목 등급 B — AI 검수는 S·A 종목만' } })), lead: null, ai: null }));
    };
    const reads = [read('2026-11-03', '018670', later), read('2026-11-02', '018670', rule)];
    const p = pickAi(reads, { pending: false, held: true, entryDay: '2026-11-02' });
    expect(p.kind).toBe('none');
    if (p.kind !== 'none') return;
    expect(p.head).toBe('AI 판정 없이 규칙 진입');
    expect(p.mark).toBe('규칙 진입');
    expect(p.lines.map((l) => `${l.k} ${l.t}`)).toEqual(['11-02 진입 이 셋업은 AI 검수 기록 없음 — 규칙대로 진행', '11-03 종목 등급 B — AI 검수는 S·A 종목만']);
    expect(p.history.map((h) => h.verdict)).toEqual(['없음', '규칙']);
    expect(aiLink(p, null)).toMatchObject({ verdict: 'AI 판정 없이 규칙 진입', mark: '규칙 진입' });
  });

  it('후보 — 화면이 고른 세션 · 셋업을 앞세운다, 받는 중이면 pending', () => {
    const reads = [read('2026-11-03', '018670')];
    const p = pickAi(reads, { pending: false, held: false, entryDay: null, prefer: { session: '2026-11-03', setupKey: '018670|PB_PULL' } });
    expect(p.kind === 'review' && p.context === null && p.setup.key === '018670|PB_PULL').toBe(true);
    expect(pickAi([], { pending: true, held: false, entryDay: null }).kind).toBe('pending');
  });

  it('후보 — 화면이 가진 행 · 셋업이면 세션 답을 기다리지 않는다(이력만 뒤따름 · 못 받으면 그 까닭)', () => {
    const row = list().rows.find((r) => r.instrument_id === '018670')!;
    const prefer = { session: '2026-11-03', setupKey: '018670|PB_PULL', row, setup: row.setups.find((s) => s.key === '018670|PB_PULL')! };
    const waiting = pickAi([], { pending: true, held: false, entryDay: null, prefer });
    expect(waiting.kind === 'review' && waiting.historyNote === '이력 받는 중' && waiting.history.length === 0).toBe(true);
    expect(aiLink(waiting, null)).toMatchObject({ verdict: 'AI 최종 1위', conf: '신뢰 높음' });
    const failed = pickAi([], { pending: false, held: false, entryDay: null, prefer, error: '제한 시간 10초 초과 — 응답 없음' });
    expect(failed.kind === 'review' && failed.historyNote).toBe('이력을 받지 못함 — 제한 시간 10초 초과 — 응답 없음');
    expect(pickAi([], { pending: false, held: false, entryDay: null, error: '제한 시간 10초 초과 — 응답 없음' })).toEqual({ kind: 'error', text: '제한 시간 10초 초과 — 응답 없음' });
  });

  it('검수를 못 찾았는데 못 읽은 세션이 있으면 "판정 없음"이 아니라 못 읽었다고', () => {
    const reads: SessionRead[] = [read('2026-11-04', null), { session: '2026-10-26', data: null, error: '제한 시간 10초 초과 — 응답 없음' }];
    expect(pickAi(reads, { pending: false, held: true, entryDay: '2026-10-26' })).toEqual({ kind: 'error', text: '10-26 세션 AI 판정을 읽지 못함 — 제한 시간 10초 초과 — 응답 없음' });
    // 검수가 있으면 그 검수(못 읽은 세션은 이력에 "못 읽음").
    const p = pickAi([read('2026-11-03', '018670'), { session: '2026-10-26', data: null, error: '응답 없음' }], { pending: false, held: true, entryDay: '2026-10-26' });
    expect(p.kind === 'review' && p.history.map((h) => h.verdict)).toEqual(['최종 1위 · 높음', '못 읽음']);
    expect(p.kind === 'review' && p.context?.endsWith('— 지금 로트(10-26 진입)의 진입 세션은 읽지 못함')).toBe(true);
  });
});

// ── 화면 ──

describe('AI 판단 탭(AiPane)', () => {
  it('검수 있음 — 판정 · 신뢰 · 근거 · 반대 근거 · 위험 · 조정(검사 못 넘음 → 기록만) · PM 메모 · 이력, 근거 id 없음', () => {
    const reads = [read('2026-11-03', '018670')];
    const pick = pickAi(reads, { pending: false, held: false, entryDay: null, prefer: { session: '2026-11-03', setupKey: '018670|PB_PULL' } });
    const t = text(render(AiPane, { props: { pick, detail: { value: detail(), pending: false, error: null } } }).body);
    for (const h of ['판정 · 신뢰', '근거', '반대 근거', '위험', '조정', '지켜볼 조건', 'PM 메모', '이력']) expect(t).toContain(h);
    expect(t).toContain('최종 후보 1위');
    expect(t).toContain('신뢰 높음');
    expect(t).toContain('봇과 같은 판단');
    expect(t).toContain('20일선 지지 재확인, 기관 5일 순매수 전환');
    expect(t).toContain('실적 발표 · D-9:');
    expect(t).toContain('AI 조정 있음');
    expect(t).toContain('230,000 → 228,500');
    expect(t).toContain('검사 못 넘음: 진입−무효선 11,000 < 1.00 ATR (12,000)');
    expect(t).toContain('기록만 — 공장 규칙 검사를 통과하지 못해 적용하지 않음');
    expect(t).toContain('가장 손익비가 좋습니다.');
    expect(t).toContain('AI 가 읽지 못한 자료 1건');
    expect(t).not.toMatch(/F\d{2,}|fact_id|SETUP\b/);
  });

  it('검수 없음 — 서버 말 · 검수 기록 없음 한 줄 · 이력', () => {
    const p = pickAi([read('2026-11-04', null)], { pending: false, held: false, entryDay: null });
    const t = text(render(AiPane, { props: { pick: p, detail: { value: null, pending: false, error: null } } }).body);
    expect(t).toContain('AI 판정 없음');
    expect(t).toContain('KR 2026-11-04 AI 선정 실행 기록 없음');
    expect(t).toContain('근거 · 반대 근거 · 위험 · 조정 · 지켜볼 조건 · PM 메모: 검수 기록 없음');
    expect(t).toContain('이력');
  });
});

describe('네 자리 — 같은 부품, 자리 칸만 다름', () => {
  const snippet = (html: string) => createRawSnippet(() => ({ render: () => html }));

  it('보유 — 네 칸 · 축 | 위험 다섯 · 두 열 · 보유 기록 · 소식 · AI 한 줄 · 단추', () => {
    const l = heldLine();
    const facts = seeded('2026-10-26', [read('2026-11-04', null), read('2026-11-03', '018670'), read('2026-10-26', null)], { detail: detail() });
    const t = text(render(HoldingDetail, { props: { market: 'KR', line: l, pos: null, posWhy: '위험 예산에 이 로트 없음', facts, onposition: () => {} } }).body);
    for (const h of ['수량', '평단', '현재가', '평가금액', '손절 시 손실', '진입 위험', '걸린 주문 포함 위험', 'R 배수', '손절까지', '비중', '보유 기록', '진입일', '소식', '다음 실적', '공시 · 기사', '포지션 창', '종목 분석']) expect(t).toContain(h);
    expect(t).toContain('정보');
    expect(t).toContain('AI 판단');
    expect(t).toContain('새 셋업');
    expect(t).toContain('AI 최종 1위');
    expect(t).toContain('11-14');
    expect(t).toContain('추정 · D-10');
  });

  it('후보 — 진입까지 · 네 칸(진입 지정가 · 현재가 · 종목 · 카드 · AI 최종) · 축 | 후보 사실 · 근거(셋업 카드 · 종목 등급 · 러너) · 소식', () => {
    const row = list().rows.find((r) => r.instrument_id === '018670')!;
    const facts = seeded(null, [read('2026-11-03', '018670')]);
    const t = text(render(CandidateDetail, { props: { market: 'KR', row, session: '2026-11-03', facts, preset: detail() } }).body);
    for (const h of ['진입까지', '진입 지정가', '현재가', '종목 · 카드', 'AI 최종', 'ATR 거리', '셋업 점수', '손절폭', '손익비', '강점', '셋업 카드 A', '종목 등급', '러너', '소식', '종목분석']) expect(t).toContain(h);
    expect(t).toContain('252,000');
    expect(t).toContain('AI 최종 1위');
    expect(t).not.toContain('AI 해석');
  });

  it('관심 · 꿀종목 — 머리 · 오늘 줄 · 자리 칸 · 소식 · AI 판단(후보였던 세션 검수 없음 = 서버 말)', () => {
    for (const place of ['interest', 'honey'] as const) {
      const facts = seeded(null, [read('2026-11-04', null)]);
      const t = text(
        render(StockDetail, {
          props: {
            market: 'KR',
            symbol: '005930',
            place,
            phone: true,
            head: { name: '삼성전자', code: '005930', sub: place === 'interest' ? '관심 1번째' : '반도체', big: { text: place === 'interest' ? '70,000' : 'S · 0.86' }, small: null },
            facts,
            top: snippet(`<dl><div><dt>${place === 'interest' ? '봇 좌표' : 'S 누적'}</dt><dd>x</dd></div></dl>`),
            acts: snippet('<button type="button">종목 화면 열기</button>'),
          },
        }).body,
      );
      expect(t).toContain('삼성전자');
      expect(t).toContain(place === 'interest' ? '봇 좌표' : 'S 누적');
      expect(t).toContain('AI 판정 없음');
      expect(t).toContain('KR 2026-11-04 AI 선정 실행 기록 없음');
      expect(t).toContain('소식');
      expect(t).toContain('종목 화면 열기');
    }
  });
});
