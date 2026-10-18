/**
 * §15 브리핑 조회 모델 가드 — Rust 생산자 골든(`rust/stock-host/tests/fixtures/legacy/golden/*`)을 §14 봉투에 싸서
 * 가드에 통과시킨다(손으로 쓴 예제 없음). 생산자 출력이 바뀌면 여기가 먼저 깨진다.
 * 검사하는 것: 가드가 받아들이는지 · null 을 빈 목록으로 바꾸지 않는지 · 서버 순서·선별을 그대로 두는지 · 사유 원문을 보존하는지.
 */
import { describe, expect, it } from 'vitest';
import candidatesFullB from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/candidates_full_now_b.json';
import { FIXTURE_REPORT_SCOPE, GOLDEN_NOW, fixtureFacts, fixtureReport, fixtureTopic, goldenEnvelope } from '../fixtures/index';
import { flowCum, krw100m, stateLine, topRows, unknownMarketCount, unknownMarketNote } from '../pages/brief/view';
import { calendarInterp } from '../pages/brief/calendar';
import { axisBasisLine, steps } from '../pages/brief/event';
import {
  parseAutomation,
  parseBriefing,
  parseCalendar,
  parseCandidates,
  parseEventRadar,
  parseReportFacts,
  parseSectorFlow,
  parseSessionReport,
  parseSessionReportIndex,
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

  it('세션 요약 = 구 Python 해석(동결 구획) — 생산자 퇴역 상태 · 컷오프 시각을 관측 시각으로 쓰지 않는다', () => {
    const s = env.data.session_summary;
    expect(s.ai?.kst_date).toBe('2026-09-23');
    expect(s.state?.health).toBe('RETIRED_PRODUCER');
    expect(s.state?.as_of).toBeNull();
    expect(stateLine(s.state!, NOW_A).text).toContain('생산자 퇴역');
  });

  it('구획 as-of 는 export 시각 기준으로 구분된다(머리줄 구획)', () => {
    expect(env.data.header.state?.as_of_basis).toBe('EXPORT_CUTOFF');
    expect(stateLine(env.data.header.state!, NOW_A).text).toBe('실시간 · export 시각 기준 12:00:00 (1분 전)');
  });

  it('외부 = 세 구획 각자 상태 · 제품 AI 요약', () => {
    const x = env.data.external;
    // 맥락 신호(external_context_features)는 구 Python export 동결 구획 — 생산자 퇴역.
    expect([x.night_products, x.position_consensus, x.context_signals].map((p) => p.state.health)).toEqual(['LIVE', 'LIVE', 'RETIRED_PRODUCER']);
    expect(x.night_products).not.toHaveProperty('gdr');
    // 토큰화 시장(Bybit 원천, 약관상 퇴출 2026-10-18)은 가드가 읽지 않는다.
    expect(x).not.toHaveProperty('tokenized_markets');
    expect(x.context_signals.top.length).toBe(6);
    expect(x.products_ai.external_products_summary).toBeTruthy();
  });

  it('필수 필드가 빠지면 계약 불일치(가드는 채워 넣지 않는다)', () => {
    const broken = raw('briefing');
    delete broken.data.session_summary.status;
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

  it('국장 시장 투자자 수급(§23) = 정산된 날만 · 단위 미검증 표기', () => {
    const im = env.data.investor_market;
    expect(im?.status).toBe('OK');
    expect(im?.qty_unit_verified).toBe(false);
    expect(im?.boards.map((b) => b.board)).toEqual(['KOSPI', 'KOSDAQ']);
    expect(im?.boards[0].rows.at(-1)?.date).toBe(im?.through_session);
  });

  it('미장 섹터 = 실시간·일간 두 축을 따로(합치지 않음) · 결합 거부 사유는 원문 그대로', () => {
    expect(env.data.us_sectors.live.rows?.map((r) => r.symbol)).toEqual(['XLK', 'XLE']);
    expect(env.data.us_sectors.daily.rows?.length).toBe(2);
    // 수급 분석은 구 Python 스캔 동결 구획 — 상태는 생산자 퇴역, 생산자 오류 코드·사유 원문은 그대로.
    expect(env.data.analysis.state).toMatchObject({ health: 'RETIRED_PRODUCER', error_code: 'SECTION_SOURCE_DATE_MISMATCH' });
    expect(env.data.analysis.state.blank_reason).toContain('같은 세션의 강세·괴리로 해석하지 않습니다');
  });

  it('구획 목록이 null 이면 null 로 둔다(빈 목록으로 바꾸지 않음)', () => {
    const gone = raw('sectorFlow');
    gone.data.kr_rs.sectors = null;
    gone.data.flows.boards = null;
    const parsed = parseSectorFlow(gone);
    expect(parsed.data.kr_rs.sectors).toBeNull();
    expect(parsed.data.flows.boards).toBeNull();
  });

  describe('D 외국인 누적 — 필드 이름(_krw)이 아니라 서버 unit · unit_verified 로만 표기(§15 flows)', () => {
    const boards = env.data.flows.boards!;
    const cellsOf = (bs: typeof boards) => bs.map((b) => [flowCum(b.foreign_cum5_krw!, b.unit, b.unit_verified), flowCum(b.foreign_cum20_krw!, b.unit, b.unit_verified)]);

    it('KIS 시장 투자자 원천 = 주식 수(SHARES) + 근거 원문, 규모(1주/1천주) 미검증 — "주"·"억" 없이 숫자 그대로 + 사유 원문', () => {
      expect(env.data.flows.source_contract).toBe('kis_market_investor(FHPTJ04040000)');
      expect(boards.map((b) => [b.board, b.unit, b.unit_basis, b.unit_verified])).toEqual([
        ['KOSPI', 'SHARES', 'PRODUCER_DOC kis_market_investor_flow.py', false],
        ['KOSDAQ', 'SHARES', 'PRODUCER_DOC kis_market_investor_flow.py', false],
      ]);
      expect(boards.every((b) => b.unit_verified_reason?.includes('미대조'))).toBe(true);
      const cells = cellsOf(boards);
      expect(cells.map((row) => row.map((c) => c.text))).toEqual([
        ['+61,529', '+153,239'],
        ['−26,437', '+113,523'],
      ]);
      expect(cells.flat().every((c) => c.state === 'unverified')).toBe(true);
      // 20일 z-score 는 단위가 없어 그대로(가드가 바꾸지 않는다).
      expect(boards.map((b) => [b.foreign_net_z20, b.inst_net_z20])).toEqual([
        [1.25, -0.4],
        [-0.3, 0.2],
      ]);
    });

    it('검증된 SHARES 면 주(만·억 단위로 줄이고 정확한 값은 툴팁)', () => {
      const verified = raw('sectorFlow');
      for (const b of verified.data.flows.boards) b.unit_verified = true;
      const cells = cellsOf(parseSectorFlow(verified).data.flows.boards!);
      expect(cells.map((row) => row.map((c) => c.text))).toEqual([
        ['+6.2만주', '+15.3만주'],
        ['−2.6만주', '+11.4만주'],
      ]);
      expect(cells[0]![0]!.exact).toBe('+61,529주');
      expect(cells.flat().every((c) => c.state === 'ok')).toBe(true);
    });

    it('억 환산은 unit == KRW 이고 검증됐을 때만 — 검증 전 KRW · 그 밖의 단위 문자열은 숫자 그대로', () => {
      const v = boards[0]!.foreign_cum5_krw!;
      expect(flowCum(v, 'KRW', true)).toEqual({ text: krw100m(v), exact: '+61,529원', state: 'ok' });
      expect(flowCum(v, 'KRW', false)).toEqual({ text: '+61,529', exact: '+61,529', state: 'unverified' });
      expect(flowCum(v, 'KRW_MILLION', true)).toEqual({ text: '+61,529', exact: '+61,529', state: 'unknown' });
    });

    it('unit null = 숫자 그대로 · 단위 미상(사유는 서버 unit_verified_reason · 보드 행 blank_reason)', () => {
      const unknown = raw('sectorFlow');
      const why = '필드명은 krw 이나 단위 미상 — 수급 원천(source_contract) 표기 없음';
      for (const b of unknown.data.flows.boards) {
        b.unit = null;
        b.unit_basis = null;
        b.unit_verified_reason = why;
        b.blank_reason = why;
      }
      const b = parseSectorFlow(unknown).data.flows.boards![0]!;
      expect([b.unit_verified_reason, b.blank_reason]).toEqual([why, why]);
      expect(flowCum(b.foreign_cum5_krw!, b.unit, b.unit_verified)).toEqual({ text: '+61,529', exact: '+61,529', state: 'unknown' });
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
    // 골든의 코드(ACTUAL_ABOVE_CONSENSUS · CONFIRMED)는 실데이터 어휘 밖이라 사전에 없다 — 숨기지 않고 원문.
    expect(calendarInterp(cpi)).toBe('ACTUAL_ABOVE_CONSENSUS · 예상과의 차 0.1 · CONFIRMED');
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

  it('뉴스 = 해석 null + 사유 원문 · AI 메모는 4단 밖(제목 기반)', () => {
    const news = env.data.items.find((e) => e.type === 'NEWS');
    expect(news?.interpretation).toBeNull();
    expect(news?.blank_reason).toContain('기사 본문 미수집');
    expect(news?.ai_note?.basis).toBe('TITLE_ONLY');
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

  it('지분 = 시장별 오늘(현지 날짜) 건수·마지막 제출일 + 합계 · 원천 구획 상태 6개(지분은 시장별 생산자 파일)', () => {
    const o = env.data.ownership!;
    expect([o.today_count, o.latest_filed_date, o.latest_day_count]).toEqual([3, '2026-09-23', 2]);
    expect(o.by_market?.KR).toMatchObject({ today: '2026-09-23', today_count: 2, latest_filed_date: '2026-09-23', complete_through: '2026-09-22' });
    expect(o.by_market?.US).toMatchObject({ today: '2026-09-22', today_count: 1, latest_filed_date: '2026-09-22', blank_reason: null });
    expect(o.by_market?.KR?.blank_reason).toContain('PARTIAL');
    expect(env.data.sources.length).toBe(6);
    expect(env.data.sources.find(([n]) => n === 'kr_ownership_events')?.[1].health).toBe('PARTIAL');
    // 지분 행의 중요도 = 생산자 선언 규칙(뉴스와 달리 값이 있다).
    expect(env.data.items.find((e) => e.id === 'DART:20260923900002')?.importance).toBe('HIGH');
    expect(env.data.items.find((e) => e.id === 'SEC:0000000009-26-000001')?.market).toBe('US');
  });
});

describe('ui.automation.v1 · ui.candidate_row.v1', () => {
  it('자동매매 요약 = 시장별 보유·대기·오늘 체결 + 사유 원문(골든 자리표시 mtime 은 null) — 국장 보유·대기는 퇴역 생산자라 null', () => {
    const env = parseAutomation(raw('automation'));
    expect(env.data.markets.KR).toMatchObject({ holding_count: null, waiting_count: null, today_fill_count: 3 });
    expect(env.data.markets.KR?.blank_reason).toContain('생산자 퇴역');
    expect(env.data.markets.US?.as_of).toBeNull();
    expect(env.data.markets.US?.today_fill_count).toBe(0);
    expect(env.data.markets.US?.blank_reason).toContain('체결 원장 파티션 없음');
  });

  it('as_of 근거(국장 export 시각 기준 · 미장 파일 수정 시각)와, 개수를 모르는 레인은 0 이 아니라 null + 생산자 선언(§15 검수 반영)', () => {
    const env = parseAutomation(raw('automation'));
    const kr = env.data.markets.KR!;
    expect(kr.as_of_basis).toBe('EXPORT_CUTOFF');
    expect(env.data.markets.US?.as_of_basis).toBe('FILE_MTIME');
    // 국장 레인은 퇴역 생산자 — 개수를 모르면 0 이 아니라 null.
    expect(kr.lane_counts).toBeNull();
    expect(kr.lane_status).toBeNull();
    // lane_status 가 없는 생산자(서버 반영 전)도 받는다.
    const older = raw('automation');
    delete older.data.markets.US.lane_status;
    expect(parseAutomation(older).data.markets.US?.lane_status).toBeNull();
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

describe('세션 리포트 — 색인 → 본문 → facts 페이지', () => {
  it('색인 = 날짜 오름차순 · 종류별 차수 · 파일 결함은 errors(골든 자리표시 크기는 null)', () => {
    const env = parseSessionReportIndex(raw('sessionReports'));
    expect(env.data.dates.map((d) => d.session_date)).toEqual(['2026-09-22', '2026-09-23']);
    expect(env.data.dates[1]?.kinds.INTRADAY.map((e) => e.sequence)).toEqual([1, 2]);
    expect(env.data.dates[1]?.kinds.POSTMARKET).toEqual([]);
    expect(env.data.dates[0]?.kinds.POSTMARKET[0]?.bytes).toBeNull();
    expect(env.data.errors.length).toBe(1);
  });

  it('본문 = 차수를 비우면 마지막(골든 = 09-23 장중 2차) · 목록 50행 + 전체 수 · 빠진 능력', () => {
    const env = parseSessionReport(structuredClone(fixtureReport('a', { date: '2026-09-23', kind: 'INTRADAY', sequence: null })));
    const data = env.data!;
    expect(data.sequence).toBe(2);
    const fact = data.sections.find((s) => s.name === 'scenario_changes')?.facts[0];
    expect(fact).toMatchObject({ label: 'scenario_transition_events', total_count: 120, truncated: true });
    expect(Array.isArray(fact?.value) ? fact.value.length : -1).toBe(50);
    expect(data.sections.find((s) => s.name === 'flows')?.missing_capabilities).toEqual(['KR_INVESTOR_FLOW_INTRADAY']);
    expect(fixtureReport('a', { date: '2026-09-23', kind: 'PREMARKET', sequence: null })).toBeNull();
  });

  it('facts 페이지 = 요청 구간의 값들 + 전체 수(골든 구간 하나뿐 — 다른 구간은 null)', () => {
    const req = { date: '2026-09-23', kind: 'INTRADAY' as const, sequence: 2, section: 'scenario_changes', label: 'scenario_transition_events', offset: 100, limit: 50 };
    const env = parseReportFacts(structuredClone(fixtureFacts('a', req)));
    expect(env.data).toMatchObject({ offset: 100, limit: 50, total_count: 120 });
    expect(env.data?.values.length).toBe(20);
    expect(fixtureFacts('a', { ...req, offset: 50, limit: 200 })).toBeNull();
    expect(FIXTURE_REPORT_SCOPE).toContain('offset 100');
  });

  it('본문을 거부한 리포트(data null)는 가드가 받아들이고 사유는 봉투 파일 목록에', () => {
    const refused = structuredClone(fixtureReport('a', { date: '2026-09-23', kind: 'INTRADAY', sequence: 2 })) as Loose;
    refused.data = null;
    refused.source.files[0].status = 'UNREADABLE';
    refused.source.files[0].blank_reason = 'corrupt market brief';
    const env = parseSessionReport(refused);
    expect(env.data).toBeNull();
    expect(env.source.files[0]?.blank_reason).toBe('corrupt market brief');
  });

  it('facts 페이지도 본문 거부(data null + UNREADABLE)를 계약 불일치가 아니라 서버 사유로 받는다', () => {
    const req = { date: '2026-09-23', kind: 'INTRADAY' as const, sequence: 2, section: 'scenario_changes', label: 'scenario_transition_events', offset: 100, limit: 50 };
    const refused = structuredClone(fixtureFacts('a', req)) as Loose;
    refused.data = null;
    refused.source.files[0].status = 'UNREADABLE';
    refused.source.files[0].blank_reason = 'corrupt market brief: sections';
    const env = parseReportFacts(refused);
    expect(env.data).toBeNull();
    expect(env.source.files[0]?.status).toBe('UNREADABLE');
  });

  it('본문의 AI 해설 판정(ai{available, kst_date, blank_reason})은 서버 필드 — 골든 = 09-23 해석이 09-23 리포트 옆에 붙음', () => {
    const body = structuredClone(fixtureReport('a', { date: '2026-09-23', kind: 'INTRADAY', sequence: null })) as Loose;
    expect(parseSessionReport(body).data?.ai).toEqual({ available: true, kst_date: '2026-09-23', blank_reason: null });
    delete body.data.ai;
    expect(parseSessionReport(body).data?.ai).toBeNull();
    body.data.ai = { available: 'yes', kst_date: null };
    expect(() => parseSessionReport(body)).toThrow(ContractError);
  });
});
