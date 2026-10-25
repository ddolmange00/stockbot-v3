/**
 * §15 브리핑 조회 모델 가드 — Rust 생산자 골든(`rust/stock-host/tests/fixtures/legacy/golden/*`)을 §14 봉투에 싸서
 * 가드에 통과시킨다(손으로 쓴 예제 없음). 생산자 출력이 바뀌면 여기가 먼저 깨진다.
 * 검사하는 것: 가드가 받아들이는지 · null 을 빈 목록으로 바꾸지 않는지 · 서버 순서·선별을 그대로 두는지 · 사유 원문을 보존하는지.
 */
import { describe, expect, it } from 'vitest';
import candidatesFullB from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/candidates_full_now_b.json';
import { GOLDEN_NOW, fixtureTopic, goldenEnvelope } from '../fixtures/index';
import { flowCum, flowUnitNotes, krw100m, krwMillion, kshares, stateLine, topRows, unknownMarketCount, unknownMarketNote } from '../pages/brief/view';
import { calendarInterp } from '../pages/brief/calendar';
import { axisBasisLine, steps } from '../pages/brief/event';
import {
  parseAutomation,
  parseBriefing,
  parseCalendar,
  parseCandidates,
  parseEventRadar,
  parseSectorFlow,
} from './briefing';
import { ContractError } from './contracts';
import { BRIEF_TOPICS } from './protocol';

type Loose = Record<string, any>;
const raw = (id: Parameters<typeof fixtureTopic>[1]): Loose => structuredClone(fixtureTopic('a', id)) as Loose;
const NOW_A = Date.parse(GOLDEN_NOW.a);

describe('골든 = 변형 now_a 만(§15 브리핑)', () => {
  it('브리핑 주제 8개(§15 7 + DAT-22 시장 맥락) 모두 now_a 골든이 있고, now_b 는 없다(화면은 "FIXTURE 골든 없음")', () => {
    for (const id of BRIEF_TOPICS) {
      expect(fixtureTopic('a', id), id).not.toBeNull();
      expect(fixtureTopic('b', id), id).toBeNull();
    }
  });
});

describe('ui.briefing.v1', () => {
  const env = parseBriefing(raw('briefing'));

  it('머리줄 = 기준일·기준·as-of, 기준일보다 이전 원천은 생산자 판정 그대로', () => {
    const h = env.data.header;
    expect(h.session_date).toBe('2026-09-22');
    expect(h.basis).toBe('LATEST_COMPLETED_KR_SESSION');
    expect(h.stale_sources).toEqual([{ section: 'sector_flow', source_date: '2026-09-19', session_date: '2026-09-22' }]);
    expect(h.state?.as_of_basis).toBe('EXPORT_CUTOFF');
  });

  it('갭 예보 = 승인 모델 없음 — 값 null · 구획 상태·사유 원문', () => {
    const g = env.data.gap_forecast;
    expect(g.forecast_pct).toBeNull();
    expect(g.state).toMatchObject({ status: 'UNAVAILABLE_NO_APPROVED_MODEL', health: 'UNSUPPORTED', error_code: 'SECTION_UNSUPPORTED' });
    expect(g.state.blank_reason).toBeTruthy();
    expect(g.inputs_used).toEqual(['us_futures']);
    expect(g.excluded_inputs).toEqual([['kr_night_futures', '야간선물 세션 종료']]);
  });

  it('갭 예보 새 칸(대상 세션 · 구간 수준 · 검증 한 줄 · 모델 · 입력 행)은 골든에 null 로 있고 가드가 그대로 둔다', () => {
    const g = env.data.gap_forecast;
    expect([g.target_session, g.interval_level, g.validation_summary, g.model]).toEqual([null, null, null, null]);
    expect(g.inputs).toEqual([{ name: 'us_futures', feature_value: 0.2, weight: 0.5, source: null, as_of: null, sessions: [] }]);
  });

  it('walk-forward 스냅샷 = 서버 값 그대로(화면은 계산하지 않는다)', () => {
    const b = raw('briefing');
    const summary = '과거 250세션 순차 검증(2025-10-10~2026-10-23) · 평균 오차 1.19%p(무예측 1.57%p 대비 -24%) · 방향 적중 81%(갭 0.2% 초과 234세션) · 80% 구간 적중 79% · 2차 명세 C2';
    Object.assign(b.data.gap_forecast, {
      forecast_pct: 0.277456,
      interval_low: -1.470565,
      interval_high: 1.997031,
      prob_gap_up: 0.6,
      target_session: '2026-10-26',
      interval_level: 0.8,
      validation_summary: summary,
      model: { round: 2, spec: 'C2', estimator: 'ridge', band: '예보 + s × 표준화 잔차', n_train: 2529, walk_forward_window: { first: '2025-10-10', last: '2026-10-23', n: 250 } },
      inputs_used: {
        spy_pre: { feature_value: -0.533385, return_pct: -0.533385, weight: 0.774251, source: 'SPY 시가 갭(직전 종가→시가, 미장 일봉)', as_of: '2026-10-24T11:39:43.929438Z', sessions: ['2026-10-23'] },
        semis_post: { feature_value: 1.021304, weight: 0.366956, source: '미 반도체 7종 장중 평균(시가→종가, 미장 일봉)', sessions: ['2026-10-23'] },
      },
    });
    const g = parseBriefing(b).data.gap_forecast;
    expect([g.forecast_pct, g.interval_low, g.interval_high, g.prob_gap_up, g.interval_level]).toEqual([0.277456, -1.470565, 1.997031, 0.6, 0.8]);
    expect(g.target_session).toBe('2026-10-26');
    expect(g.validation_summary).toBe(summary);
    expect(g.model).toEqual({ round: 2, spec: 'C2', estimator: 'ridge', band: '예보 + s × 표준화 잔차', n_train: 2529, window_first: '2025-10-10', window_last: '2026-10-23', window_n: 250 });
    // 서버 순서 그대로 · 원천 문장 · 기록 시각 원문
    expect(g.inputs?.map((r) => [r.name, r.feature_value, r.weight, r.source, r.as_of, r.sessions])).toEqual([
      ['spy_pre', -0.533385, 0.774251, 'SPY 시가 갭(직전 종가→시가, 미장 일봉)', '2026-10-24T11:39:43.929438Z', ['2026-10-23']],
      ['semis_post', 1.021304, 0.366956, '미 반도체 7종 장중 평균(시가→종가, 미장 일봉)', null, ['2026-10-23']],
    ]);
    expect(g.inputs_used).toEqual(['spy_pre', 'semis_post']);
  });

  it('구획 as-of 는 export 시각 기준으로 구분된다(머리줄 구획)', () => {
    expect(env.data.header.state?.as_of_basis).toBe('EXPORT_CUTOFF');
    expect(stateLine(env.data.header.state!, NOW_A).text).toBe('실시간 · export 시각 기준 12:00:00 (1분 전)');
  });

  it('외부 = 두 구획 각자 상태(맥락 신호 · 제품 AI 요약은 퇴역 생산자와 함께 지움 — FIX-1021 B6)', () => {
    const x = env.data.external;
    expect([x.night_products, x.position_consensus].map((p) => p.state.health)).toEqual(['LIVE', 'LIVE']);
    expect(x.night_products).not.toHaveProperty('gdr');
    // 토큰화 시장(Bybit 원천, 약관상 퇴출 2026-10-18)·맥락 신호·제품 AI 요약은 가드가 읽지 않는다.
    expect(x).not.toHaveProperty('tokenized_markets');
    expect(x).not.toHaveProperty('context_signals');
    expect(x).not.toHaveProperty('products_ai');
  });

  it('필수 필드가 빠지면 계약 불일치(가드는 채워 넣지 않는다)', () => {
    const broken = raw('briefing');
    delete broken.data.gap_forecast;
    expect(() => parseBriefing(broken)).toThrow(ContractError);
  });
});

describe('ui.sector_flow.v1', () => {
  const env = parseSectorFlow(raw('sectorFlow'));

  it('수급 구획의 as-of 가 날짜뿐이면 "기준일 …"(나이 없음)', () => {
    const f = env.data.flows;
    expect(f.state.as_of).toBeNull();
    expect(f.state.as_of_date).toBe('2026-09-22');
    expect(stateLine(f.state, NOW_A).text).toBe('실시간 · 기준일 2026-09-22');
    expect(f.boards?.map((b) => b.board)).toEqual(['KOSPI', 'KOSDAQ']);
  });

  it('미장 수급 = null + 사유(화면 "미지원") — FINRA 공매도 거래량은 수급이 아닌 별도 축(§23)', () => {
    expect(env.data.us_flows).toBeNull();
    expect(env.data.us_flows_blank_reason).toContain('미장 투자자 유형별 순매수 공개 원천 없음');
    const sv = env.data.us_short_volume;
    expect(sv?.status).toBe('OK');
    expect(sv?.basis).toContain('투자자 유형별 순매수가 아니다');
    expect(sv?.sectors).toBeNull();
    expect(sv?.sectors_blank_reason).not.toBeNull();
  });

  it('국장 시장 투자자 수급(§23) = 정산된 날만 · 금액 백만원 · 수량 천주(서버가 TR 단위로 검증)', () => {
    const im = env.data.investor_market;
    expect(im?.status).toBe('OK');
    expect([im?.value_unit, im?.value_unit_verified, im?.qty_unit, im?.qty_unit_verified]).toEqual(['KRW_MILLION', true, 'THOUSAND_SHARES', true]);
    expect(im?.unit_note).toContain('전 종목 합');
    expect(im?.boards.map((b) => b.board)).toEqual(['KOSPI', 'KOSDAQ']);
    const last = im!.boards[0]!.rows.at(-1)!;
    expect(last.date).toBe(im?.through_session);
    // 백만원 → 억(자리만 옮김): 147,000 백만원 = 1,470억 · −28,000 = −280억 · −119,000 = −1,190억.
    expect([last.foreign_net_value, last.institution_net_value, last.individual_net_value].map((v) => krwMillion(v!))).toEqual(['+1,470억', '−280억', '−1,190억']);
  });

  it('국장 시장 수급 읽기(서버 문장 · 숫자) — 누가 사고 팔았나 · 20세션 대비 규모 · 설명 전용', () => {
    const rd = env.data.investor_market?.reading;
    expect(rd?.rule).toBe('kr-market-flow-reading.2026-10-25.1');
    expect(rd?.authority).toBe('EXPLANATION_ONLY');
    expect(rd?.boards.map((b) => b.board)).toEqual(['KOSPI', 'KOSDAQ']);
    const kospi = rd!.boards[0]!;
    expect(kospi.session).toBe('2026-09-02');
    expect(kospi.text).toContain('외국인 +1,470억 순매수(20세션 하루 평균 규모의 3.7배 · 2세션 연속 · 20세션 중 가장 큰 순매수)');
    expect(kospi.text).toContain('기관 −280억 순매도 · 개인 −1,190억 순매도');
    expect(env.data.investor_market?.reading_blank_reason).toBeNull();
  });

  it('미장 섹터 = 실시간·일간 두 축을 따로(합치지 않음) · 결합 거부 사유는 원문 그대로', () => {
    expect(env.data.us_sectors.live.rows?.map((r) => r.symbol)).toEqual(['XLK', 'XLE']);
    expect(env.data.us_sectors.daily.rows?.length).toBe(2);
    // 수급 분석(analysis) · 국장 강도(kr_rs)는 퇴역 생산자와 함께 지웠다(FIX-1021 B6) — 가드가 읽지 않는다.
    expect(env.data).not.toHaveProperty('analysis');
    expect(env.data).not.toHaveProperty('kr_rs');
  });

  it('구획 목록이 null 이면 null 로 둔다(빈 목록으로 바꾸지 않음)', () => {
    const gone = raw('sectorFlow');
    gone.data.flows.boards = null;
    const parsed = parseSectorFlow(gone);
    expect(parsed.data.flows.boards).toBeNull();
  });

  describe('D 수급 — 금액 합은 서버 unit · unit_verified 로만 억 표기 · 강도 z 와 수량 합은 그 정의대로(§15 flows, FIX-1025)', () => {
    const boards = env.data.flows.boards!;
    const cellsOf = (bs: typeof boards) => bs.map((b) => [flowCum(b.foreign_cum5_krw!, b.unit, b.unit_verified), flowCum(b.foreign_cum20_krw!, b.unit, b.unit_verified)]);

    it('외국인 5·20일 = 시장 합계 순매수 금액 합(원, 검증) → 억 · 정확한 원 값은 툴팁', () => {
      expect(env.data.flows.source_contract).toBe('kis_market_investor(FHPTJ04040000)');
      expect(boards.map((b) => [b.board, b.unit, b.unit_verified, b.amount_session])).toEqual([
        ['KOSPI', 'KRW', true, '2026-09-02'],
        ['KOSDAQ', 'KRW', true, '2026-09-02'],
      ]);
      expect(boards.every((b) => b.unit_basis?.includes('전 종목 합'))).toBe(true);
      const cells = cellsOf(boards);
      expect(cells.map((row) => row.map((c) => c.text))).toEqual([
        ['+1,925억', '+2,135억'],
        ['+1,925억', '+2,135억'],
      ]);
      expect(cells[0]![0]!.exact).toBe('+192,500,000,000원');
      expect(cells.flat().every((c) => c.state === 'ok')).toBe(true);
      expect(boards.map((b) => [b.institution_cum5_krw, b.institution_cum20_krw])).toEqual([
        [-21e9, -21e9],
        [-21e9, -21e9],
      ]);
    });

    it('강도 = 순매수 수량 20일 z(그대로) + 정의 문장 · 수량 합 = 천주(이름이 _krw 였던 생산자 값)', () => {
      expect(boards.map((b) => [b.foreign_net_z20, b.inst_net_z20])).toEqual([
        [1.25, -0.4],
        [-0.3, 0.2],
      ]);
      expect(boards.every((b) => b.z_basis?.includes('순매수 수량(천주) 20거래일 z-점수'))).toBe(true);
      expect(boards.map((b) => [b.foreign_cum5_kshares, b.foreign_cum20_kshares, b.qty_unit, b.qty_unit_verified])).toEqual([
        [61529, 153239, 'THOUSAND_SHARES', true],
        [-26437, 113523, 'THOUSAND_SHARES', true],
      ]);
      expect(kshares(boards[0]!.foreign_cum5_kshares!)).toBe('+61,529천주');
    });

    it('검증 전 KRW · 그 밖의 단위 문자열 = 숫자 그대로("억" 없음 — 2026-09-24 "−0억" 결함)', () => {
      const v = boards[0]!.foreign_cum5_krw!;
      expect(flowCum(v, 'KRW', true)).toEqual({ text: krw100m(v), exact: '+192,500,000,000원', state: 'ok' });
      expect(flowCum(v, 'KRW', false)).toEqual({ text: '+192,500,000,000', exact: '+192,500,000,000', state: 'unverified' });
      expect(flowCum(v, 'SHARES', true)).toEqual({ text: '+192,500,000,000', exact: '+192,500,000,000', state: 'unknown' });
    });

    it('값이 없는 칸 = null + 서버 칸 사유(cell_reasons) — 0 으로 바꾸지 않음', () => {
      const gone = raw('sectorFlow');
      const why = '시장 투자자 순매수 금액 없음 — 국장 시장 투자자 수급 자료 없음(장 마감 수급 수집 작업이 아직 돌지 않음)';
      for (const b of gone.data.flows.boards) {
        for (const k of ['foreign_cum5_krw', 'foreign_cum20_krw']) {
          b[k] = null;
          b[`${k}_blank_reason`] = why;
        }
      }
      const parsed = parseSectorFlow(gone).data.flows.boards!;
      const b = parsed[0]!;
      expect([b.foreign_cum5_krw, b.cell_reasons.foreign_cum5_krw, b.cell_reasons.foreign_cum20_krw]).toEqual([null, why, why]);
      // 시장 합계가 없으면 서버는 unit_verified false — 숫자가 없으니 "숫자 그대로" 단위 알림도 없다(칸 사유만).
      for (const row of gone.data.flows.boards) row.unit_verified = false;
      expect(flowUnitNotes(parseSectorFlow(gone).data.flows.boards!)).toEqual([]);
      // 금액이 있는데 검증 전이면 알림 한 줄(보드 이름 · 서버 사유).
      const unverified = raw('sectorFlow');
      for (const row of unverified.data.flows.boards) row.unit_verified = false;
      expect(flowUnitNotes(parseSectorFlow(unverified).data.flows.boards!).map((n) => [n.state, n.boards])).toEqual([['unverified', 'KOSPI · KOSDAQ']]);
      expect(flowUnitNotes(boards)).toEqual([]);
    });

    it('unit · unit_verified 키가 없는 보드는 그 행만 형식 결함(서버 계약 필드)', () => {
      const old = raw('sectorFlow');
      delete old.data.flows.boards[1].unit_verified;
      const parsed = parseSectorFlow(old);
      expect(parsed.data.flows.boards?.map((b) => b.board)).toEqual(['KOSPI']);
      expect(parsed.data.row_defects.map((d) => [d.list, d.id])).toEqual([['$.data.flows.boards', 'KOSDAQ']]);
    });
  });
});

describe('ui.calendar.v1', () => {
  const env = parseCalendar(raw('calendar'));

  it('중요도는 전부 null(생산자 미제공 — 화면은 계약 공백 칸) · 오늘 = 서버 today_kst', () => {
    expect(env.data.rows.length).toBe(11);
    expect(env.data.rows.every((r) => r.importance === null)).toBe(true);
    expect(env.data.today_kst).toBe('2026-09-23');
    expect(env.data.rows.filter((r) => r.date === env.data.today_kst).map((r) => r.id)).toEqual(['US:EARN:NOPE:2026-09-23']);
  });

  it('발표 시각의 KST 날짜가 행 날짜(서버) — 화면은 date 로만 거른다', () => {
    const fomc = env.data.rows.find((r) => r.id === 'US:FED:FOMC:2026-09-23');
    expect(fomc?.at).toBe('2026-09-23T18:00:00.000000Z');
    expect(fomc?.date).toBe('2026-09-24');
  });

  it('해석 칸 = 결정론 해석의 코드·수치만(규칙 문장 summary · counter_case 는 서버가 싣지 않는다) — 아는 코드는 사전 말, 모르는 코드는 원문', () => {
    const cpi = env.data.rows.find((r) => r.id === 'US:BLS:CPI:2026-09-11')!;
    expect(cpi.interpretation && Object.keys(cpi.interpretation).sort()).toEqual(['confirmation', 'policy_version', 'reaction_quality', 'revision', 'surprise', 'what_changed']);
    // 골든의 코드(ACTUAL_ABOVE_CONSENSUS · CONFIRMED)는 실데이터 어휘 밖이라 사전에 없다 — 코드 글자 대신 "설명이 아직 없는 값"(FIX-1025 E13).
    expect(calendarInterp(cpi)).toBe('설명이 아직 없는 값 · 예상과의 차 0.1 · 설명이 아직 없는 값');
    expect(calendarInterp({ ...cpi, interpretation: { ...cpi.interpretation, what_changed: 'MATCHED_CONSENSUS', confirmation: 'CONFIRMED_RISK_OFF' } })).toBe(
      '예상 부합 · 예상과의 차 0.1 · 위험회피 확인',
    );
  });

  it('원천 절의 구획 상태 4개(칸 머리 "원천 n/m 실시간")', () => {
    expect(env.data.source_states.map(([name, s]) => `${name}:${s.health}`)).toEqual(['kr_earnings:LIVE', 'kr_macro:LIVE', 'macro_analysis:LIVE', 'us:LIVE']);
  });

  it('https 가 아닌 원문 주소 = 그 행만 형식 결함(모델 전체를 거부하지 않음) — 사유 원문과 행 id 를 남긴다', () => {
    const bad = raw('calendar');
    bad.data.rows[0].source.url = 'http://www.bls.gov/cpi/';
    const parsed = parseCalendar(bad);
    expect(parsed.data.rows.length).toBe(10);
    expect(parsed.data.rows.some((r) => r.id === 'US:BLS:CPI:2026-09-11')).toBe(false);
    expect(parsed.data.row_defects).toHaveLength(1);
    expect(parsed.data.row_defects[0]).toMatchObject({ list: '$.data.rows', index: 0, id: 'US:BLS:CPI:2026-09-11' });
    expect(parsed.data.row_defects[0]?.reason).toContain('https 주소');
    expect(env.data.row_defects).toEqual([]);
  });

  it('응답 1MB 상한으로 잘린 목록(`<키>_truncated` · `<키>_total_count`)은 소리 없이 줄지 않고 알림으로 남는다', () => {
    expect(env.data.list_cuts).toEqual([]);
    const cut = raw('calendar');
    Object.assign(cut.data, { rows_truncated: true, rows_total_count: 3000 });
    expect(parseCalendar(cut).data.list_cuts).toEqual([{ list: '$.data.rows', total_count: 3000, shown: 11 }]);
    cut.data.rows_truncated = 'yes';
    expect(() => parseCalendar(cut)).toThrow(ContractError);
  });

  it('행 목록 자체가 배열이 아니면 행 결함이 아니라 계약 불일치(모델 오류)', () => {
    const bad = raw('calendar');
    bad.data.rows = { not: 'a list' };
    expect(() => parseCalendar(bad)).toThrow(ContractError);
  });
});

describe('ui.event_radar.v1', () => {
  const env = parseEventRadar(raw('eventRadar'));

  it('핵심 5 = 서버 top5 순서 그대로, 시장 거르기는 행의 market 으로만 — 빠지는 시장 미상(인물) 사건은 건수로 알린다', () => {
    // 관심종목 공시(구 Python 수집) 퇴역 — 공시 사건이 없어 핵심 5 는 인물 원문뿐.
    const ids = env.data.top5;
    expect(ids).toEqual(['FIGURE:p-high', 'FIGURE:p-medium']);
    expect(env.data.items.some((e) => e.type === 'DISCLOSURE')).toBe(false);
    // 인물 원문 2건(market null)은 통합 탭이 없어진 뒤(2026-10-12) 두 탭 모두에 실리고 그 수를 알린다(§15 화면 규칙).
    const kr = topRows(env.data.items, ids, 'KR');
    const us = topRows(env.data.items, ids, 'US');
    expect(kr.map((e) => e.id)).toEqual(ids);
    expect(us.map((e) => e.id)).toEqual(ids);
    expect(kr.filter((e) => e.market === null).map((e) => e.id)).toEqual(['FIGURE:p-high', 'FIGURE:p-medium']);
    expect(unknownMarketNote(unknownMarketCount(kr))).toBe('시장 값 없는 행 2건 — 두 탭 모두에 실림');
    expect(unknownMarketNote(unknownMarketCount(us))).toBe('시장 값 없는 행 2건 — 두 탭 모두에 실림');
  });

  it('뉴스 행 = 서버 제목 판정(종목분석 뉴스 탭 규칙) 호재 · 악재 · 중립과 그 사전 말', () => {
    const toned = env.data.items.filter((e) => e.tone !== undefined);
    expect(toned.length).toBe(4);
    expect(toned.every((e) => e.type === 'NEWS')).toBe(true);
    const good = toned.filter((e) => e.tone === 'GOOD');
    expect(good.map((e) => e.tone_terms)).toEqual([['rally']]);
    expect(toned.filter((e) => e.tone === 'NEUTRAL').every((e) => e.tone_terms?.length === 0)).toBe(true);
  });

  it('top5 에 items 에 없는 id 가 오면 계약 불일치', () => {
    const bad = raw('eventRadar');
    bad.data.top5[0] = 'DART:none';
    expect(() => parseEventRadar(bad)).toThrow(ContractError);
  });

  it('형식 결함 사건 = 그 행만 빠지고 사유가 남는다 — top5 가 가리켜도 모델은 받아들인다(핵심 5 에서 그 사건만 빠짐)', () => {
    const bad = raw('eventRadar');
    const i = (bad.data.items as Loose[]).findIndex((e) => e.id === 'FIGURE:p-high');
    bad.data.items[i].at = '2026-09-23 10:00:00';
    const parsed = parseEventRadar(bad);
    expect(parsed.data.items.some((e) => e.id === 'FIGURE:p-high')).toBe(false);
    expect(parsed.data.row_defects.map((d) => d.id)).toEqual(['FIGURE:p-high']);
    expect(parsed.data.top5).toEqual(env.data.top5);
    expect(topRows(parsed.data.items, parsed.data.top5, 'KR').map((e) => e.id)).not.toContain('FIGURE:p-high');
  });

  it('뉴스 = 해석 null + 사유 원문(제목 기반 AI 메모는 퇴역 생산자와 함께 지움)', () => {
    const news = env.data.items.find((e) => e.type === 'NEWS');
    expect(news?.interpretation).toBeNull();
    expect(news?.blank_reason).toContain('기사 본문 미수집');
    expect(news).not.toHaveProperty('ai_note');
  });

  it('4단 = 원천 문장 그대로(공시 findings text · 인물 key_points · 입장·반응 확인 · 지분 사실)', () => {
    const byId = (id: string) => env.data.items.find((e) => e.id === id)?.interpretation ?? null;
    // 인물 핵심 변화 = key_points `{point, topic}` → "topic — point"(원문 JSON 아님) · 방향 줄 = 입장 · 근거(반응 없음).
    const high = env.data.items.find((e) => e.id === 'FIGURE:p-high')!;
    expect(high.interpretation?.key_points).toEqual([
      { topic: '물가', point: '관세 25%' },
      { topic: '기타', point: '시행일 미정' },
    ]);
    expect(high.reaction).toBeNull();
    expect(steps(high.interpretation, high.reaction).map((s) => s.lines)).toEqual([
      ['Tariffs on chips'],
      ['물가 — 관세 25%', '기타 — 시행일 미정'],
      ['반도체 관세 언급(원문 실독).'],
      ['입장 판단 불가', '근거 관세 발언 — 통화정책 톤을 판정할 원문 근거가 없음'],
    ]);
    expect(steps(byId('DART:20260923900001'))[1]?.lines).toContain('변동 주식 1,000');
  });

  it('인물 반응 = 확인 코드 · 반응 축 "label_ko · +5분 p5% · +30분 p30%"(§15 변화율) — 규칙 문장(confirmation_ko)은 서버가 싣지 않는다', () => {
    const medium = env.data.items.find((e) => e.id === 'FIGURE:p-medium')!;
    const r = medium.reaction!;
    expect(r.confirmation).toBe('POSITIVE_CONFIRMED');
    expect(r.axis_rows.map((a) => a.axis)).toEqual(['US2Y', 'DXY', 'NQ', 'USDKRW']);
    // 방향·리스크 칸에 그린 것 밖의 원문 칸만 따로(모달 "영향 종목 · 반응"), 규칙 문장 키는 없다.
    expect(Object.keys(r.rest).sort()).toEqual(['as_of', 'intraday_status', 'kr_next_session', 'policy_version']);
    expect(steps(medium.interpretation, r)[3]?.lines).toEqual([
      '판정 긍정 반응 확인',
      '반응 축 미국 2년물 · +5분 −0.0102% · +30분 −0.0305%',
      '반응 축 달러지수 · +5분 −0.012% · +30분 −0.041%',
      '반응 축 나스닥 · +5분 +0.08% · +30분 +0.21%',
      '반응 축 원/달러 · +5분 — · +30분 — · 갭 확인 창(+30분)을 커버하는 봉 없음',
    ]);
    // 축 근거 원문(모달) — US2Y 는 수익률 방향 대리값(bp 아님).
    expect(axisBasisLine(r.axis_rows)).toContain('미국 2년물: ZT=F 2년물 국채선물 가격 %변화 부호반전 — 수익률 방향 프록시(bp 아님)');
  });

  it('인물 요지 · 반응 축 가드 — 모르는 추가 키는 받고, 모양이 틀린 항목만 행 결함(사건은 남는다)', () => {
    const bent = raw('eventRadar');
    const items = bent.data.items as Loose[];
    const high = items.find((e) => e.id === 'FIGURE:p-high')!;
    const medium = items.find((e) => e.id === 'FIGURE:p-medium')!;
    high.interpretation.key_changes[0].extra = '추가 키';
    high.interpretation.key_changes.push('문자열 요지');
    medium.reaction.axis_rows[0].extra = 1;
    delete medium.reaction.axis_rows[1].p30;
    const parsed = parseEventRadar(bent);
    const h = parsed.data.items.find((e) => e.id === 'FIGURE:p-high')!;
    const m = parsed.data.items.find((e) => e.id === 'FIGURE:p-medium')!;
    expect(h.interpretation?.key_points).toEqual([
      { topic: '물가', point: '관세 25%' },
      { topic: '기타', point: '시행일 미정' },
    ]);
    expect(m.reaction?.axis_rows.map((a) => a.axis)).toEqual(['US2Y', 'NQ', 'USDKRW']);
    expect(parsed.data.row_defects.map((d) => [d.list, d.id])).toEqual([
      [`$.data.items[${items.indexOf(high)}].interpretation.key_changes`, null],
      [`$.data.items[${items.indexOf(medium)}].reaction.axis_rows`, 'DXY'],
    ]);
  });

  it('지분 = 시장별 오늘(현지 날짜) 건수·마지막 제출일 + 합계 · 원천 구획 상태 5개(지분은 시장별 생산자 파일 · 관심종목 공시 원천은 FIX-1021 B6 에서 지움)', () => {
    const o = env.data.ownership!;
    expect([o.today_count, o.latest_filed_date, o.latest_day_count]).toEqual([3, '2026-09-23', 2]);
    expect(o.by_market?.KR).toMatchObject({ today: '2026-09-23', today_count: 2, latest_filed_date: '2026-09-23', complete_through: '2026-09-22' });
    expect(o.by_market?.US).toMatchObject({ today: '2026-09-22', today_count: 1, latest_filed_date: '2026-09-22', blank_reason: null });
    expect(o.by_market?.KR?.blank_reason).toContain('PARTIAL');
    expect(env.data.sources.length).toBe(5);
    expect(env.data.sources.find(([n]) => n === 'kr_ownership_events')?.[1].health).toBe('PARTIAL');
    // 지분 행의 중요도 = 생산자 선언 규칙(뉴스와 달리 값이 있다).
    expect(env.data.items.find((e) => e.id === 'DART:20260923900002')?.importance).toBe('HIGH');
    expect(env.data.items.find((e) => e.id === 'SEC:0000000009-26-000001')?.market).toBe('US');
  });
});

describe('ui.automation.v1 · ui.candidate_row.v1', () => {
  it('자동매매 요약 = 시장별 오늘 체결 + 사유 원문(골든 자리표시 mtime 은 null) — 보유·대기·레인은 화면이 읽지 않음(국장은 서버에서 지움)', () => {
    const env = parseAutomation(raw('automation'));
    expect(env.data.markets.KR).toMatchObject({ today_fill_count: 3 });
    expect(env.data.markets.KR).not.toHaveProperty('holding_count');
    expect(env.data.markets.US?.as_of).toBeNull();
    expect(env.data.markets.US?.today_fill_count).toBe(0);
    expect(env.data.markets.US?.blank_reason).toContain('체결 원장 파티션 없음');
  });

  it('as_of 근거(국장 export 시각 기준 · 미장 파일 수정 시각)', () => {
    const env = parseAutomation(raw('automation'));
    expect(env.data.markets.KR?.as_of_basis).toBe('EXPORT_CUTOFF');
    expect(env.data.markets.US?.as_of_basis).toBe('FILE_MTIME');
  });

  it('후보 top5 = 시장 칸은 러너 블록뿐(③ — 구 표시 스캔의 스캔·깔때기·행·사유 없음) · 빌더 골든은 러너 블록 전이라 null', () => {
    const env = parseCandidates(raw('candidates'));
    for (const m of ['KR', 'US'] as const) {
      const c = env.data.markets[m]!;
      // 빌더 골든에는 러너 블록이 없다(서버 materializer 가 붙인다) — 키가 없으면 null.
      expect(c.runner).toBeNull();
      expect(c.row_defects).toEqual([]);
      expect(Object.keys(c)).toEqual(['runner', 'row_defects']);
    }
  });

  it('러너 블록 = 서버 순서(최근 발굴 먼저) 그대로 · top5 자르기는 전체 수와 함께 · 행마다 등급·화면 문서', () => {
    // 같은 러너 블록을 싣는 §17 골든의 runner 를 ③ 서버 모양(markets{KR:{runner}})으로 옮긴다 — 손으로 값을 쓰지 않는다.
    const block = structuredClone((fixtureTopic('a', 'discoverKr') as Loose).data.runner) as Loose;
    const runner = {
      runtime_source: block.runtime_source,
      lanes: block.lanes,
      rows: block.rows.slice(0, 2),
      blank_reason: block.blank_reason,
      order: 'DISCOVERED_DESC',
      rows_total_count: 3,
      rows_truncated: true,
    };
    const env = parseCandidates(goldenEnvelope('ui.candidate_row.v1', 'f1a0c3e5b7d90a0c', GOLDEN_NOW.a, { data: { view: 'top5', markets: { KR: { runner }, US: {} } }, files: [] } as never));
    const kr = env.data.markets.KR!.runner!;
    expect(kr.order).toBe('DISCOVERED_DESC');
    expect(kr.rows?.map((r) => r.symbol)).toEqual(['111111', '000660']);
    expect(kr.rows_total_count).toBe(3);
    for (const r of kr.rows ?? []) expect(r.candidate_grade === null || ['graded', 'screen', 'absent'].includes(r.candidate_grade.kind)).toBe(true);
    expect(env.data.markets.US!.runner).toBeNull();
  });

  it('후보 전체(view=full, now_b)도 같은 가드', () => {
    const env = parseCandidates(goldenEnvelope('ui.candidate_row.v1', 'f1a0c3e5b7d90b0b', GOLDEN_NOW.b, candidatesFullB));
    expect(env.data.markets.KR?.runner).toBeNull();
    expect(env.data.markets.US?.runner).toBeNull();
  });
});
