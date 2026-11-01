/**
 * §19 종목분석 가드 — Rust 생산자 골든(fixtures/analysis/golden, surface_analysis.rs)을 화면 가드가 그대로 읽는가, 그리고 계약이
 * 어긋나면(열 순서가 바뀐 봉 · 모르는 원천 상태) 추측하지 않고 멈추는가.
 */
import { describe, expect, it } from 'vitest';
import { fixtureInstrument } from '../fixtures/instrument';
import { ContractError } from './guard';
import { SECTIONS, instrumentPath, parseBot, parseChart, parseInstrument, parseOverview, parseQuick, type InstrumentRequest } from './instrument';
import { normalizeReasons } from './reason';

const MARKETS = [
  ['KR', '005930'],
  ['US', 'NVDA'],
] as const;

function golden(req: InstrumentRequest): unknown {
  const env = fixtureInstrument(req);
  expect(env, JSON.stringify(req)).not.toBeNull();
  return structuredClone(env);
}

describe('§19 골든 — 국장·미장 같은 깊이', () => {
  it('구 서버의 재무 비교 미제공은 0으로 채우지 않고 원 재무와 분리해 표시한다', () => {
    const wire = golden({ kind: 'overview', market: 'KR', symbol: '005930', section: 'financials' }) as { data: { body: Record<string, unknown> } };
    delete wire.data.body.comparison;
    const parsed = parseOverview(wire);
    if (parsed.data.content?.section !== 'financials') throw new Error('financials');
    expect(parsed.data.content.body.comparison.value).toBeNull();
    expect(parsed.data.content.body.comparison.health).toBeNull();
    expect(parsed.data.content.body.comparison.blank_reason).toContain('서버 판본');
    // 원 재무는 그대로 — SB-52 사유 객체만 응답 입구에서 문장(normalizeReasons).
    expect(parsed.data.content.body.periods.value).toEqual(normalizeReasons(structuredClone((wire.data.body.periods as { value: unknown }).value)));
  });
  it('연구 구획의 판단 권한(`authority`)은 서버가 실을 때만 옮기고, 옛 서버는 null — 화면이 만들지 않는다(정합 2)', () => {
    const wire = golden({ kind: 'overview', market: 'KR', symbol: '005930', section: 'flow' }) as { data: { body: Record<string, Record<string, unknown>> } };
    wire.data.body.short_interest.authority = 'CONTEXT_ONLY';
    delete wire.data.body.credit_balance.authority;
    const flow = parseOverview(wire);
    if (flow.data.content?.section !== 'flow') throw new Error('flow');
    expect(flow.data.content.body.short_interest.authority).toBe('CONTEXT_ONLY');
    expect(flow.data.content.body.credit_balance.authority).toBeNull();
    const ov = golden({ kind: 'overview', market: 'KR', symbol: '005930', section: 'overview' }) as { data: { body: Record<string, Record<string, unknown>> } };
    ov.data.body.metric_evaluations.authority = 'CONTEXT_ONLY';
    const parsed = parseOverview(ov);
    if (parsed.data.content?.section !== 'overview') throw new Error('overview');
    expect(parsed.data.content.body.metric_evaluations?.authority).toBe('CONTEXT_ONLY');
    delete ov.data.body.metric_evaluations.authority;
    const old = parseOverview(ov);
    if (old.data.content?.section !== 'overview') throw new Error('overview');
    expect(old.data.content.body.metric_evaluations?.authority).toBeNull();
  });
  it('분석 정본 7탭 · 차트 · 러너 사실 · P-01 이 두 시장 모두 가드를 통과한다', () => {
    for (const [market, symbol] of MARKETS) {
      for (const section of SECTIONS) {
        const env = parseOverview(golden({ kind: 'overview', market, symbol, section }));
        expect(env.data.content?.section).toBe(section);
        expect(env.data.analysis?.analysis_id).toMatch(/^analysis_/);
        expect(env.data.defects).toEqual([]);
      }
      const chart = parseChart(golden({ kind: 'chart', market, symbol }));
      expect(chart.data.bars?.length).toBeGreaterThan(0);
      expect(chart.data.timeframes.find((t) => t.tf === 'D1')?.available).toBe(true);
      expect(chart.data.completeness).toBe('COMPLETE');
      expect(chart.data.pending_months).toEqual([]);
      // 그 뒤 분봉이 없는 fixture: 진행 중 일봉은 붙지 않고 사유 코드가 온다(조용히 빠지지 않음).
      expect(chart.data.forming_last).toBe(false);
      expect(chart.data.forming_daily).toMatchObject({ state: 'NOT_APPENDED', reason: 'NO_MINUTES', trade_date: null });
      expect(chart.data.row_sources?.every((s) => s === 'LAKE')).toBe(true);
      const bot = parseBot(golden({ kind: 'bot', market, symbol }));
      expect(bot.data.tracked).toBe(true);
      expect(bot.data.scenario_cards[0]?.slot).toBe('A');
      // 러너가 아직 지지 존을 게시하지 않은 합성 상태 — 없음과 이유(값을 지어내지 않음).
      expect(bot.data.structure_zone?.status).toBe('NOT_READY');
      expect(bot.data.structure_zone?.anchor).toBeNull();
      expect(bot.data.structure_zone?.blank_reason).toContain('지지 존을 아직 게시하지 않음');
      const quick = parseQuick(golden({ kind: 'quick', market, symbol }));
      expect(quick.data.mini.bars?.length).toBeGreaterThan(0);
      expect(quick.data.mini.forming_last).toBe(false);
      expect(quick.data.header?.valuation.evidence_section).toBe('fundamentals');
      // 관계 상위 3 = 지도 명부의 소속 묶음마다 최대 3 — 명부에 없으면 null + 사유(빈 목록으로 "관계 없음"처럼 보이지 않게).
      if (quick.data.relations) {
        expect(quick.data.relations_blank_reason).toBeNull();
        for (const g of quick.data.relations.groups) expect(g.top.length).toBeLessThanOrEqual(3);
      } else {
        expect(quick.data.relations_blank_reason).toBeTruthy();
      }
    }
  });

  it('미장 공시는 접수 시각, 국장 DART 공시는 접수일만(시각을 지어내지 않음)', () => {
    const kr = parseOverview(golden({ kind: 'overview', market: 'KR', symbol: '005930', section: 'news' }));
    const us = parseOverview(golden({ kind: 'overview', market: 'US', symbol: 'NVDA', section: 'news' }));
    if (kr.data.content?.section !== 'news' || us.data.content?.section !== 'news') throw new Error('news');
    const dart = kr.data.content.body.disclosures.items[0];
    expect(dart.at).toBeNull();
    expect(dart.filed_date).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(us.data.content.body.disclosures.items[0].at).toMatch(/Z$/);
    // 뉴스는 기사 본문을 모으지 않아 해석이 없고 사유가 있다(미장 — 분석이 기사 행을 지님).
    const news = us.data.content.body.news.items[0];
    expect(news.interpretation).toBeNull();
    expect(news.blank_reason).toContain('기사 본문 미수집');
    // 국장은 분석에 기사를 남기지 않음(네이버 약관) — 판정 목록이 없는 옛 분석은 '없음'이 아니라 사유.
    expect(kr.data.content.body.news.items).toEqual([]);
    expect(kr.data.content.body.news.blank_reason).toContain('기사별 판정 목록이 없음');
  });

  it('뉴스 판정(news_activity)과 제목별 판정은 서버 값 그대로, 옛 서버(키 없음)는 null, 모르는 판정 어휘는 그 행만 결함으로', () => {
    const env = golden({ kind: 'overview', market: 'US', symbol: 'NVDA', section: 'news' }) as {
      data: { body: { news: { items: Record<string, unknown>[] }; news_activity?: unknown } };
    };
    // 옛 서버 = 키 없음(골든이 새 서버로 다시 떠져도 같은 경우를 만든다).
    const before = structuredClone(env);
    delete before.data.body.news_activity;
    for (const row of before.data.body.news.items) {
      delete row.tone;
      delete row.tone_terms;
    }
    const old = parseOverview(before);
    if (old.data.content?.section !== 'news') throw new Error('news');
    expect(old.data.content.body.news_activity).toBeNull();
    expect(old.data.content.body.news.items[0].tone).toBeUndefined();

    env.data.body.news.items[0].tone = 'BAD';
    env.data.body.news.items[0].tone_terms = ['유상증자'];
    env.data.body.news_activity = {
      value: {
        tone: 'BAD', tone_rule: 'news-tone.2026-10-18.1', as_of: '2026-10-18T06:00:00Z',
        window_start: '2026-09-28', window_end: '2026-10-17', recent_days: 5, base_days: 15,
        recent_items: 6, recent_good: 1, recent_bad: 4, recent_neutral: 1,
        base_items: 9, base_good: 3, base_bad: 2, base_neutral: 4,
        daily_counts: [{ date: '2026-10-17', items: 3, good: 0, bad: 2, neutral: 1 }],
        blank_reason: null,
      },
      evidence_section: 'news', health: 'HEALTHY', as_of: '2026-10-18T06:00:00Z', note: null, blank_reason: null,
    };
    const now = parseOverview(structuredClone(env));
    if (now.data.content?.section !== 'news') throw new Error('news');
    const act = now.data.content.body.news_activity;
    expect(act?.tone).toBe('BAD');
    expect(act?.recent).toEqual({ items: 6, good: 1, bad: 4, neutral: 1 });
    expect(act?.base.neutral).toBe(4);
    expect(act?.daily).toEqual([{ date: '2026-10-17', items: 3, good: 0, bad: 2, neutral: 1 }]);
    expect(now.data.content.body.news.items[0].tone).toBe('BAD');
    expect(now.data.content.body.news.items[0].tone_terms).toEqual(['유상증자']);

    // 판정 못 낸 구획은 값 null + 사유.
    const blank = structuredClone(env);
    blank.data.body.news_activity = {
      value: null, evidence_section: 'news', health: null, as_of: null, note: null, blank_reason: '최근 뉴스 수집분 없음',
    };
    const b = parseOverview(blank);
    if (b.data.content?.section !== 'news') throw new Error('news');
    expect(b.data.content.body.news_activity).toBeNull();
    expect(b.data.content.body.news_activity_blank_reason).toBe('최근 뉴스 수집분 없음');

    const rows = env.data.body.news.items.length;
    env.data.body.news.items[0].tone = 'BULLISH';
    env.data.body.news_activity = { ...(env.data.body.news_activity as object), value: { tone: 'BULLISH' } };
    expect(() => parseOverview(structuredClone(env))).toThrow(ContractError);
    delete env.data.body.news_activity;
    const bad = parseOverview(env);
    if (bad.data.content?.section !== 'news') throw new Error('news');
    expect(bad.data.content.body.news.items).toHaveLength(rows - 1);
    expect(bad.data.defects.some((d) => d.reason.includes('tone'))).toBe(true);
  });

  it('공시 판정 수(disclosures.tone_counts, 10-19 변경 4)는 서버 값 그대로 — 옛 서버(키 없음)는 null, 창 없음은 수 null + 사유', () => {
    const env = golden({ kind: 'overview', market: 'US', symbol: 'NVDA', section: 'news' }) as {
      data: { body: { disclosures: Record<string, unknown> & { items: Record<string, unknown>[] } } };
    };
    const old = structuredClone(env);
    delete old.data.body.disclosures.tone_counts;
    const o = parseOverview(old);
    if (o.data.content?.section !== 'news') throw new Error('news');
    expect(o.data.content.body.disclosure_tones).toBeNull();

    env.data.body.disclosures.tone_counts = {
      window_start: '2026-10-14', window_end: '2026-10-16', days: 3, good: 2, bad: 0, neutral: 1, undated: 0, unread: 1, blank_reason: null,
    };
    if (env.data.body.disclosures.items[0]) {
      env.data.body.disclosures.items[0].tone = 'BAD';
      env.data.body.disclosures.items[0].tone_terms = ['8-K Item 1.03'];
    }
    const n = parseOverview(structuredClone(env));
    if (n.data.content?.section !== 'news') throw new Error('news');
    expect(n.data.content.body.disclosure_tones).toEqual({
      window_start: '2026-10-14', window_end: '2026-10-16', days: 3, good: 2, bad: 0, neutral: 1, undated: 0, unread: 1, blank_reason: null,
    });
    if (env.data.body.disclosures.items[0]) expect(n.data.content.body.disclosures.items[0].tone).toBe('BAD');

    env.data.body.disclosures.tone_counts = {
      window_start: null, window_end: null, days: null, good: null, bad: null, neutral: null, undated: null, unread: null,
      blank_reason: '뉴스 판정 창 없음(NOT_IN_COVERAGE) — 같은 날들로 공시를 세지 않음',
    };
    const w = parseOverview(structuredClone(env));
    if (w.data.content?.section !== 'news') throw new Error('news');
    expect(w.data.content.body.disclosure_tones?.good).toBeNull();
    expect(w.data.content.body.disclosure_tones?.blank_reason).toContain('NOT_IN_COVERAGE');
  });

  it('§23 저장된 지평 점수·슬리브 · 국장 종목 수급(날짜와 함께) · 미장은 수급 공백 사유', () => {
    const kr = parseOverview(golden({ kind: 'overview', market: 'KR', symbol: '005930', section: 'overview' }));
    const us = parseOverview(golden({ kind: 'overview', market: 'US', symbol: 'NVDA', section: 'overview' }));
    if (kr.data.content?.section !== 'overview' || us.data.content?.section !== 'overview') throw new Error('overview');
    const k = kr.data.content.body;
    expect(k.horizon_scores?.scores.map((s) => s.horizon)).toEqual(['INTRADAY', 'SWING', 'LONG_TERM']);
    expect(k.horizon_scores?.aggregation_rule).toBe('NO_CROSS_HORIZON_OVERALL_SCORE');
    expect(k.sleeves?.map((s) => s.authority)).toEqual(['WATCH_ONLY', 'WATCH_ONLY', 'WATCH_ONLY']);
    expect(k.investor_latest?.date).toBe('2026-09-02');
    expect(k.gaps.map((g) => g.field)).not.toContain('horizon_decision_scores');
    const u = us.data.content.body;
    expect(u.investor_latest).toBeNull();
    expect(u.gaps.find((g) => g.field === 'investor_today')?.reason).toContain('공개 원천 없음');
    const flow = parseOverview(golden({ kind: 'overview', market: 'KR', symbol: '005930', section: 'flow' }));
    if (flow.data.content?.section !== 'flow') throw new Error('flow');
    expect(flow.data.content.body.investor_daily?.rows.length).toBe(4);
    expect(flow.data.content.body.investor_estimate?.basis).toContain('확정치 아님');
  });

  it('러너 유니버스 밖 종목은 빈 목록이 아니라 사유로 말한다', () => {
    const out = parseBot(golden({ kind: 'bot', market: 'KR', symbol: '035720' }));
    expect(out.data.tracked).toBe(false);
    expect(out.data.scenario_blank_reason).toContain('유니버스 밖');
    expect(out.data.structure_zone?.status).toBe('NOT_READY');
    expect(out.data.structure_zone?.blank_reason).toContain('유니버스 밖');
  });
});

describe('§19 가드 — 어긋나면 멈춘다', () => {
  it('진행봉 지표 null과 서버 완료 입력 receipt를 그대로 보존한다', () => {
    const env = golden({ kind: 'chart', market: 'KR', symbol: '005930' }) as { data: { rows: unknown[][]; overlays: Record<string, unknown> } };
    const size = env.data.rows.length;
    const basis = { schema_version: 'chart_overlay_basis.v1', role: 'INDEPENDENT_CHART_GEOMETRY', analysis_link: 'NOT_LINKED', completed_count: size - 1, excluded: [{ input_index: size - 1, reason: 'INCOMPLETE_BAR_OR_PERIOD' }] };
    env.data.overlays = { ...env.data.overlays, input_basis: basis, change_pct: Array(size).fill(null) };
    const out = parseChart(env);
    expect(out.data.overlays?.input_basis).toEqual(basis);
    expect(out.data.overlays?.change_pct.at(-1)).toBeNull();
    // Removing optional metadata from an older backend must remain absence.
    delete env.data.overlays.input_basis;
    expect(parseChart(env).data.overlays?.input_basis).toBeNull();
  });

  it('진행 중 일봉(forming_daily) — 서버 상태·사유를 그대로, 옛 서버(키 없음)는 null, 모르는 상태는 거부', () => {
    const env = golden({ kind: 'chart', market: 'KR', symbol: '005930' }) as { data: Record<string, unknown> };
    const forming = { state: 'APPENDED', reason: null, text: '진행 중 일봉 2026-09-03 — 정규장 분봉 12개(09:00–09:11)를 묶음 · 그날 일봉 커밋 전', trade_date: '2026-09-03', minutes: 12, first_minute: '09:00', last_minute: '09:11' };
    const out = parseChart({ ...env, data: { ...env.data, forming_last: true, forming_daily: { ...forming, rule: 'r', skipped_days: [] } } });
    expect(out.data.forming_last).toBe(true);
    expect(out.data.forming_daily).toEqual(forming);
    const cut = parseChart({ ...env, data: { ...env.data, forming_daily: { ...forming, state: 'NOT_APPENDED', reason: 'EX_DATE_AFTER_DAILY_VIEW', text: '기업행위 효력일 이후 세션' } } });
    expect(cut.data.forming_daily?.reason).toBe('EX_DATE_AFTER_DAILY_VIEW');
    const old: Record<string, unknown> = { ...env.data };
    delete old.forming_daily;
    expect(parseChart({ ...env, data: old }).data.forming_daily).toBeNull();
    expect(() => parseChart({ ...env, data: { ...env.data, forming_daily: { ...forming, state: 'MAYBE' } } })).toThrow();
  });

  it('CVD 창 — 서버 봉 값 · 누적 캔들 그대로, 구간(spans)의 까닭은 봉마다, 옛 서버(키 없음)는 null, 길이가 다르면 거부', () => {
    const env = golden({ kind: 'chart', market: 'KR', symbol: '005930' }) as { data: { rows: unknown[][]; overlays: Record<string, unknown> } };
    const n = env.data.rows.length;
    const fill = <T,>(v: T) => Array.from({ length: n }, () => v);
    env.data.overlays = {
      ...env.data.overlays,
      cvd: {
        rule_version: 'chart-cvd.2026-10-18.1',
        kernel_rule: 'volume-delta.2026-10-18.1',
        period: 'MONTH',
        basis: [null, ...fill('APPROX').slice(1, n - 1), 'MEASURED'],
        resolution: [null, ...fill('M1').slice(1, n - 1), 'S1'],
        buy: [null, ...fill(5).slice(1)],
        sell: [null, ...fill(2).slice(1)],
        other: [null, ...fill(0).slice(1)],
        delta: [null, ...fill(3).slice(1)],
        cvd: [null, ...fill([0, 5, 0, 3]).slice(1)],
        fresh: [false, ...fill(true).slice(1)],
        coverage_ppm: [null, ...fill(null).slice(1, n - 1), 1_000_000],
        spans: [
          { from: 0, to: 0, basis: null, resolution: null, cause: 'NO_LOWER_TIMEFRAME', blank_reason: { code: 'NOT_READY', text: '이 세션의 분봉 델타 없음' } },
          { from: 1, to: n - 2, basis: 'APPROX', resolution: 'M1', cause: 'NO_FLOW_SOURCE', measured_blank_reason: { code: 'NOT_APPLICABLE', text: '실측 봉 없음(근사만)' } },
          { from: n - 1, to: n - 1, basis: 'MEASURED', resolution: 'S1' },
        ],
        counts: { measured: 1, approx: n - 2, blank: 1 },
      },
    };
    const cvd = parseChart(env).data.overlays?.cvd;
    expect(cvd?.period).toBe('MONTH');
    expect(cvd?.bars[0]).toMatchObject({ basis: null, candle: null, why: '이 세션의 분봉 델타 없음', cause: 'NO_LOWER_TIMEFRAME' });
    expect(cvd?.bars[1]).toMatchObject({ basis: 'APPROX', delta: 3, candle: [0, 5, 0, 3], fresh: true, why: '실측 봉 없음(근사만)' });
    expect(cvd?.bars[n - 1]).toMatchObject({ basis: 'MEASURED', resolution: 'S1', coverage_ppm: 1_000_000, why: null });
    (env.data.overlays.cvd as { delta: unknown[] }).delta.pop();
    expect(() => parseChart(env)).toThrow();
    delete env.data.overlays.cvd;
    expect(parseChart(env).data.overlays?.cvd).toBeNull();
  });

  it('지수 이동평균·차트 패턴은 골든 그대로, 옛 서버(키 없음)는 빈 목록·null', () => {
    const env = golden({ kind: 'chart', market: 'US', symbol: 'NVDA' }) as { data: { rows: unknown[][]; overlays: Record<string, unknown> } };
    const out = parseChart(env).data.overlays;
    expect(out?.ema.map((m) => m.window)).toEqual([8, 14, 21, 55]);
    expect(out?.ema.every((m) => m.values.length === env.data.rows.length)).toBe(true);
    expect(out?.patterns?.role).toBe('OBSERVE_ONLY');
    expect(out?.patterns?.items).toEqual([]);
    delete env.data.overlays.ema;
    delete env.data.overlays.patterns;
    const old = parseChart(env).data.overlays;
    expect(old?.ema).toEqual([]);
    expect(old?.patterns).toBeNull();
  });

  it('가격 기준(DAT-13 뷰)·단절은 서버 값 그대로, 옛 서버(키 없음)는 null·빈 목록, 모르는 기준 코드는 거부', () => {
    for (const [market, symbol] of MARKETS) {
      const out = parseChart(golden({ kind: 'chart', market, symbol })).data;
      expect(out.price_basis?.code).toBe('RAW_NO_ACTION');
      expect(out.price_basis?.text).toContain('원가 그대로');
      expect(out.cuts).toEqual([]);
      expect(out.applied_actions).toEqual([]);
      expect(out.factor_revision).toBeNull();
    }
    const env = golden({ kind: 'chart', market: 'US', symbol: 'NVDA' }) as { data: Record<string, unknown> };
    env.data.price_basis = {
      code: 'BACK_ADJUSTED', text: '수정주가', policy: 'BACK_ADJUSTED', rule: 'price-policy.2026-10-04.5', as_of: '2026-10-10T06:00:00.000000Z',
      lookahead_risk: false, migrated_volume_unverified: true, overlay_from: '2026-09-01', blank_reason: null,
    };
    env.data.factor_revision = 'adj1:abc';
    env.data.applied_actions = [{ kind: 'SPLIT', ex_date: '2025-11-17', price_factor: '1/10', status: 'SINGLE_SOURCE', sources: ['massive_ca'] }];
    env.data.cuts = [{ trade_date: '2026-09-01', reason: 'ACTION_WITHOUT_FACTOR', text: '계수 없는 기업행위', action_kind: 'REVERSE_SPLIT', ex_date: '2026-09-01', status: 'CONFLICTED' }];
    const back = parseChart(env).data;
    expect(back.price_basis?.code).toBe('BACK_ADJUSTED');
    expect(back.price_basis?.overlay_from).toBe('2026-09-01');
    expect(back.applied_actions).toEqual([{ kind: 'SPLIT', ex_date: '2025-11-17', price_factor: '1/10', status: 'SINGLE_SOURCE' }]);
    expect(back.cuts).toEqual([{ trade_date: '2026-09-01', row_ts: null, reason: 'ACTION_WITHOUT_FACTOR', text: '계수 없는 기업행위', action_kind: 'REVERSE_SPLIT', ex_date: '2026-09-01' }]);
    // 옛 서버: 칸이 없으면 기준 미표기(null) — 원가로 단정하지 않는다.
    for (const key of ['price_basis', 'factor_revision', 'applied_actions', 'cuts', 'cuts_blank_reason']) delete env.data[key];
    const old = parseChart(env).data;
    expect(old.price_basis).toBeNull();
    expect(old.cuts).toBeNull();
    expect(old.applied_actions).toEqual([]);
    expect(old.bars?.length).toBeGreaterThan(0);
    env.data.price_basis = { code: 'GUESSED' };
    expect(() => parseInstrument('chart', env)).toThrow(ContractError);
  });

  it('큰 하루 변동 표지(break_marks)는 서버 값 그대로 — 검증 대기는 판정 없음, 검증된 것은 근거째, 옛 서버(키 없음)는 null', () => {
    for (const [market, symbol] of MARKETS) {
      expect(parseChart(golden({ kind: 'chart', market, symbol })).data.break_marks).toEqual([]);
    }
    const env = golden({ kind: 'chart', market: 'US', symbol: 'NVDA' }) as { data: Record<string, unknown> };
    const verdict = {
      verdict: 'REAL_MOVE', verdict_id: 'US:US-000000038:2026-06-02:r0', evidence_url: 'https://www.axios.com/abvx', evidence_kind: 'news',
      evidence_summary: 'Abivax fell 44%', confidence: 'HIGH', checker: 'fact-check batch A', checked_at: '2026-10-10T08:32:00.000000Z', id_resolved_at: 'SESSION',
    };
    env.data.break_marks = [
      { trade_date: '2026-06-02', status: 'PENDING_VERIFICATION', text: '검증 대기', close_ratio: 0.559, verdict: null },
      { trade_date: '2026-06-03', row_ts: 1780493400, status: 'VERIFIED_REAL_MOVE', text: '검증됨', close_ratio: 0.5, verdict },
    ];
    const out = parseChart(env).data.break_marks;
    expect(out?.[0]).toEqual({ trade_date: '2026-06-02', row_ts: null, status: 'PENDING_VERIFICATION', text: '검증 대기', close_ratio: 0.559, verdict: null });
    expect(out?.[1].verdict).toEqual(verdict);
    expect(out?.[1].row_ts).toBe(1780493400);
    delete env.data.break_marks;
    expect(parseChart(env).data.break_marks).toBeNull();
    env.data.break_marks = [{ trade_date: '2026-06-02', status: 'PENDING_VERIFICATION', verdict: { verdict_id: 'x' } }];
    expect(() => parseInstrument('chart', env)).toThrow(ContractError);
  });

  it('분봉 넘기기(before·has_older·older_cursor)와 단절의 row_ts 는 서버 값 그대로, 옛 서버(키 없음)는 null, 요청 주소에 before', () => {
    const env = golden({ kind: 'chart', market: 'KR', symbol: '005930' }) as { data: Record<string, unknown> };
    env.data.tf = 'M1';
    env.data.columns = ['trade_date', 'local_time', 'open', 'high', 'low', 'close', 'volume', 'turnover', 'quality'];
    env.data.rows = [
      ['2026-10-08', '09:00', '61000', '61100', '60900', '61000', 100, null, 'HEALTHY'],
      ['2026-10-08', '09:01', '61000', '61200', '61000', '61100', 120, null, 'HEALTHY'],
    ];
    env.data.row_ts = [1_759_881_600, 1_759_881_660];
    env.data.overlays = null;
    env.data.before = 1_759_900_000;
    env.data.has_older = true;
    env.data.older_cursor = 1_759_881_600;
    env.data.cuts = [{ trade_date: '2026-10-08', row_ts: 1_759_881_660, reason: 'EX_DATE_AFTER_DAILY_VIEW', text: '효력일 이후', action_kind: 'SPLIT', ex_date: '2026-10-08', status: 'SINGLE_SOURCE' }];
    const out = parseChart(env).data;
    expect(out.bars?.map((b) => b.time)).toEqual(['09:00', '09:01']);
    expect(out.before).toBe(1_759_900_000);
    expect(out.has_older).toBe(true);
    expect(out.older_cursor).toBe(1_759_881_600);
    expect(out.cuts?.[0].row_ts).toBe(1_759_881_660);
    for (const key of ['before', 'has_older', 'older_cursor']) delete env.data[key];
    delete (env.data.cuts as Record<string, unknown>[])[0].row_ts;
    const old = parseChart(env).data;
    expect(old.has_older).toBeNull();
    expect(old.older_cursor).toBeNull();
    expect(old.before).toBeNull();
    expect(old.cuts?.[0].row_ts).toBeNull();
    env.data.has_older = 'yes';
    expect(() => parseInstrument('chart', env)).toThrow(ContractError);
    expect(instrumentPath({ kind: 'chart', market: 'KR', symbol: '005930', tf: 'M1', before: 1_759_881_600 })).toBe('/api/v1/instrument/chart?market=KR&symbol=005930&tf=M1&before=1759881600');
    expect(instrumentPath({ kind: 'chart', market: 'KR', symbol: '005930', before: 1_759_881_600 })).toBe('/api/v1/instrument/chart?market=KR&symbol=005930&before=1759881600');
    expect(instrumentPath({ kind: 'chart', market: 'KR', symbol: '005930' })).toBe('/api/v1/instrument/chart?market=KR&symbol=005930');
  });

  it('일·주·월봉도 넘긴다 — 서버 일봉의 row_ts(쪽 자리)·has_older·older_cursor 를 그대로, 주봉 요청 주소에 before', () => {
    const env = golden({ kind: 'chart', market: 'KR', symbol: '005930' }) as { data: Record<string, unknown> };
    const out = parseChart(env).data;
    expect(out.tf).toBe('D1');
    expect(out.row_ts?.length).toBe(out.bars?.length);
    expect(out.has_older).toBe(false);
    expect(out.older_cursor).toBeNull();
    expect(out.before).toBeNull();
    env.data.has_older = true;
    env.data.older_cursor = (env.data.row_ts as number[])[0];
    expect(parseChart(env).data.older_cursor).toBe((env.data.row_ts as number[])[0]);
    expect(instrumentPath({ kind: 'chart', market: 'US', symbol: 'AAPL', tf: 'W1', before: 1_400_000_000 })).toBe('/api/v1/instrument/chart?market=US&symbol=AAPL&tf=W1&before=1400000000');
  });

  it('봉 열 순서가 바뀌면 계약 불일치(화면이 열을 추측하지 않음)', () => {
    const env = golden({ kind: 'chart', market: 'KR', symbol: '005930' }) as { data: { columns: string[] } };
    env.data.columns = ['trade_date', 'close', 'high', 'low', 'open', 'volume', 'turnover', 'quality'];
    expect(() => parseInstrument('chart', env)).toThrow(ContractError);
  });

  it('가격이 10진 문자열이 아니면(수로 반올림된 값) 거부', () => {
    const env = golden({ kind: 'chart', market: 'US', symbol: 'NVDA' }) as { data: { rows: unknown[][] } };
    env.data.rows[0][4] = 229.21;
    expect(() => parseInstrument('chart', env)).toThrow(ContractError);
  });

  it('러너 원천 상태가 계약 어휘 밖이면 거부', () => {
    const env = golden({ kind: 'bot', market: 'US', symbol: 'NVDA' }) as { data: { runtime_source: { status: string } } };
    env.data.runtime_source.status = 'MAYBE';
    expect(() => parseInstrument('bot', env)).toThrow(ContractError);
  });
});
