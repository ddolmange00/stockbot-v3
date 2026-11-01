/**
 * 사건 4단 해석(event.ts) — 원천 문장을 그대로 옮기는지(문장을 만들지 않음, D4) · 표기 규칙.
 * 입력 모양은 생산자(`rust/stock-host/src/surface_http/briefing.rs`)가 싣는 칸 모양이다:
 *   공시 = key_changes findings[](text) · meaning{text} · direction_risk null
 *   인물 = key_points[{point, topic}](가드가 key_changes 를 검사해 옮김) · meaning{text} · direction_risk{stance, stance_evidence, confirmation} ·
 *          사건 reaction{confirmation, axis_rows[{axis, label_ko, basis, p5, p30, gap}], blank_reason} — p5·p30 = 변화율(%, §15)
 *   지분 = key_changes 사실 객체 · meaning null · direction_risk null
 *   뉴스 = 해석 없음(null)
 * 생산자 골든의 실제 값으로 가드 → 4단을 도는 확인은 data/briefing.test.ts 에 있다. 여기는 표기 규칙만.
 */
import { describe, expect, it } from 'vitest';
import { parseNewsLate, type EventInterpretation, type EventReaction, type ReactionAxis } from '../../data/briefing';
import { axisBasisLine, axisLine, changeLines, directionLines, eventWhen, gapText, keyPointLines, lateLine, oneLine, steps } from './event';

function interp(patch: Partial<EventInterpretation>): EventInterpretation {
  return {
    what: null,
    key_changes: null,
    key_points: null,
    meaning: null,
    direction_risk: null,
    status: null,
    document_status: null,
    blank_reason: null,
    ...patch,
  };
}

function reaction(patch: Partial<EventReaction>): EventReaction {
  return { confirmation: null, axis_rows: [], blank_reason: null, rest: {}, ...patch };
}

function axis(patch: Partial<ReactionAxis>): ReactionAxis {
  return { axis: 'DXY', label_ko: null, basis: null, p5: null, p30: null, gap: null, source_note: null, ...patch };
}

describe('핵심 변화 칸', () => {
  it('공시 findings[] 는 각 항목의 text 원문, text 가 없으면 원문 JSON', () => {
    const findings = [
      { finding_id: 'F-1', category: 'CAPITAL', importance: 'HIGH', text: '유상증자 결정' },
      { finding_id: 'F-2', category: 'OTHER', importance: 'INFO' },
    ];
    expect(changeLines(findings)).toEqual(['유상증자 결정', '{"finding_id":"F-2","category":"OTHER","importance":"INFO"}']);
  });

  it('지분 사실 객체는 "키 값" 줄(값이 null 인 항목은 뺌)', () => {
    expect(changeLines({ report_type: '대량보유', ratio_after: 5.02, delta_ratio_pp: null })).toEqual(['report_type 대량보유', 'ratio_after 5.02']);
  });

  it('러너 지분 사실 키는 화면 말 · 거래 코드는 이름(원 코드) · 숫자 문자열은 천 단위만 묶음', () => {
    expect(changeLines({ shares_after: '173172', shares_change: '-1168', transaction_codes: 'S/Z', transaction_price: '20.5', relation: null })).toEqual([
      '거래 후 보유 주식 173,172',
      '변동 주식 −1,168',
      '거래 유형 장내·사적 매도(S) · Z',
      '거래 가격 20.5',
    ]);
  });

  it('인물 요지(key_points) = "topic — point"', () => {
    expect(keyPointLines([{ topic: '물가', point: '원문 요지 1' }, { topic: '고용', point: '원문 요지 2' }])).toEqual(['물가 — 원문 요지 1', '고용 — 원문 요지 2']);
  });

  it('없으면 빈 목록(사유는 해석 전체의 blank_reason)', () => {
    expect(changeLines(null)).toEqual([]);
    expect(changeLines(undefined)).toEqual([]);
    expect(keyPointLines([])).toEqual([]);
  });
});

describe('반응 축 한 줄(§15 — p5·p30 = 변화율 %)', () => {
  it('"label_ko · +5분 p5% · +30분 p30%" — 부호는 +/−', () => {
    expect(axisLine(axis({ axis: 'US2Y', label_ko: '미국 2년물', p5: 0.0765, p30: -0.1033 }))).toBe('미국 2년물 · +5분 +0.0765% · +30분 −0.1033%');
  });

  it('값이 없는 사유(gap)가 있으면 "· 갭 사유" · 이름이 없으면 축 코드 · 값이 없으면 "—"(% 없음)', () => {
    expect(axisLine(axis({ axis: 'NQ', p5: null, p30: null, gap: '확인 창을 커버하는 봉 없음' }))).toBe('NQ · +5분 — · +30분 — · 갭 확인 창을 커버하는 봉 없음');
  });

  it('소수 넷째 자리까지(그 뒤는 반올림) · 0 은 부호 없음', () => {
    expect(axisLine(axis({ p5: 0, p30: 0.123456 }))).toBe('DXY · +5분 0% · +30분 +0.1235%');
  });

  it('축 근거 줄 = "label_ko: basis" 를 잇는다(근거 없는 축은 뺌) · 하나도 없으면 null', () => {
    const rows = [axis({ axis: 'US2Y', label_ko: '미국 2년물', basis: '수익률 방향 프록시(bp 아님)' }), axis({ axis: 'NQ', basis: null })];
    expect(axisBasisLine(rows)).toBe('미국 2년물: 수익률 방향 프록시(bp 아님)');
    expect(axisBasisLine([])).toBeNull();
    // 저장 반응의 멈춘 원천(서버 문장)은 축마다 같아도 한 번만.
    const note = '출처 Yahoo — 약관이 자동 수집을 금지해 멈춤';
    expect(axisBasisLine([axis({ axis: 'US2Y', label_ko: '미국 2년물', basis: 'b', source_note: note }), axis({ axis: 'DXY', basis: null, source_note: note })])).toBe(`미국 2년물: b · ${note}`);
  });
});

describe('방향·리스크 칸', () => {
  it('입장 · 근거(목록이면 항목마다) · 반응 = 확인 코드를 화면 말로(사전에 없으면 원문 코드 · 규칙이 만든 한국어 문장은 읽지 않는다)', () => {
    const direction = { stance: 'HAWKISH', stance_evidence: ['인용 1', '인용 2'], confirmation: 'CONFIRMED', confirmation_ko: '반응 일치' };
    expect(directionLines(direction)).toEqual(['입장 매파적', '근거 인용 1', '근거 인용 2', '판정 설명이 아직 없는 값']);
    expect(directionLines(null)).toEqual([]);
  });

  it('사건 반응 — 확인 코드 · 반응 축(행마다 한 줄) · 관측 불가 사유(blank_reason)', () => {
    const r = reaction({ confirmation: 'UNCONFIRMED', axis_rows: [axis({ axis: 'SOX', label_ko: '필라델피아 반도체', p5: -1.2, p30: null })] });
    expect(directionLines({ stance: 'NEGATIVE' }, r)).toEqual(['입장 부정', '판정 설명이 아직 없는 값', '반응 축 필라델피아 반도체 · +5분 −1.2% · +30분 —']);
    expect(directionLines(null, reaction({ blank_reason: '반응 창 경과 전' }))).toEqual(['반응 관측 불가 — 반응 창 경과 전']);
  });

  it('입장 칸의 확인 코드가 있으면 그것, 없으면 사건 반응의 확인 코드', () => {
    expect(directionLines({ confirmation: 'MIXED' }, reaction({ confirmation: 'RISK_CONFIRMED' }))).toEqual(['판정 설명이 아직 없는 값']);
    expect(directionLines({ stance: 'NEUTRAL' }, reaction({ confirmation: 'RISK_CONFIRMED' }))).toEqual(['입장 중립', '판정 위험 신호 확인']);
  });
});

describe('4단과 피드 한 줄', () => {
  it('뉴스(해석 null) = 4단 없음 · 한 줄 없음(화면은 사유 원문)', () => {
    expect(steps(null)).toEqual([]);
    expect(oneLine(null)).toBeNull();
  });

  it('4단 순서 = 무엇 → 핵심 변화 → 의미 → 방향·리스크, 빈 칸은 빈 줄 목록', () => {
    const s = steps(interp({ what: '제목', key_changes: [{ text: '변화' }], meaning: { text: '문서 요약', basis: 'DOCUMENT' } }));
    expect(s.map((x) => x.label)).toEqual(['무엇', '핵심 변화', '의미', '방향·리스크']);
    expect(s.map((x) => x.lines)).toEqual([['제목'], ['변화'], ['문서 요약'], []]);
  });

  it('인물은 핵심 변화 칸에 key_points 를 쓴다', () => {
    expect(steps(interp({ what: '제목', key_points: [{ topic: '금리 경로', point: '요지' }] }))[1]?.lines).toEqual(['금리 경로 — 요지']);
  });

  it('한 줄 = 무엇 뒤 세 칸의 첫 원문 줄을 잇는다 · 세 칸이 모두 비면 null', () => {
    expect(oneLine(interp({ what: '제목', key_points: [{ topic: '물가', point: '요점 1' }], direction_risk: { stance: 'DOVISH' } }))).toBe('물가 — 요점 1 → 입장 비둘기파적');
    expect(oneLine(interp({ what: '제목만', blank_reason: '원문 추출 사실 없음' }))).toBeNull();
  });
});

describe('② 늦은 기사 표지(서버 late, 규칙 news-late) — 표지와 수치만', () => {
  const sessions = [
    { date: '2026-10-12', lag: 1, max_move_pct: 8, max_move_pct_blank_reason: null, atr_pct: 3, atr_pct_blank_reason: null, reacted: true },
    { date: '2026-10-13', lag: 0, max_move_pct: null, max_move_pct_blank_reason: '이 세션의 분봉이 lake 에 없음', atr_pct: 3, atr_pct_blank_reason: null, reacted: false },
  ];
  const base = { rule: 'news-late.2026-10-13.1', session: '2026-10-12', reaction_at: '2026-10-12T01:01:00Z', max_move_pct: 8, atr_pct: 3, sessions };
  it('늦은 기사 · 반응 앞 기사 · 반응 없음 · 사유', () => {
    const late = lateLine({ ...base, mark: 'LATE_ARTICLE', lag_sessions: 1, gap_min: 1469 }, null)!;
    expect(late.text).toBe('늦은 기사 — 전 세션 반응(8% · ATR 3%) 1일 0시간 뒤 게시');
    expect(late.late).toBe(true);
    expect(late.tip).toContain('2026-10-13(게시 세션) 최대 이 세션의 분봉이 lake 에 없음');
    const ahead = lateLine({ ...base, mark: 'AHEAD_OF_REACTION', lag_sessions: 0, gap_min: -12 }, null)!;
    expect(ahead.text).toBe('반응 앞 기사 — 게시 12분 뒤 반응(8% · ATR 3%)');
    const none = lateLine({ ...base, mark: 'NO_REACTION', lag_sessions: null, gap_min: null, session: null, reaction_at: null, max_move_pct: null, atr_pct: null }, null)!;
    expect(none.text).toContain('가격 반응 없음');
    expect(lateLine(null, '게시 시각 없음')).toEqual({ text: '가격 반응 표지 없음', tip: '게시 시각 없음', late: false });
    expect(lateLine(undefined, null)).toBeNull();
    expect(gapText(75)).toBe('1시간 15분');
  });
  it('파서 — late 칸이 있을 때만 읽는다', () => {
    const late = parseNewsLate({ ...base, mark: 'LATE_ARTICLE', lag_sessions: 1, gap_min: 1469 }, '$.late')!;
    expect(late.sessions[1].max_move_pct_blank_reason).toBe('이 세션의 분봉이 lake 에 없음');
    expect(() => parseNewsLate({ ...base, mark: 'MAYBE' }, '$.late')).toThrow();
  });
});

describe('eventWhen — 사건 시각 한 형식(초 없음, 11-01 화면 검수: "09.23 11:20:00" 과 "2026-09-23" 이 한 표에 섞임)', () => {
  const now = Date.parse('2026-09-23T03:00:00Z'); // KST 09.23 12:00
  it('시각 → 오늘은 HH:MM, 다른 날은 MM.DD HH:MM — 초 없음', () => {
    expect(eventWhen({ at: '2026-09-23T02:20:00Z', date: '2026-09-23', filed_date: null }, now)).toBe('11:20');
    expect(eventWhen({ at: '2026-09-22T07:05:09Z', date: '2026-09-22', filed_date: null }, now)).toBe('09.22 16:05');
  });
  it('날짜만 → MM.DD, 제출일만 → 제출 MM.DD, 없으면 그 말', () => {
    expect(eventWhen({ at: null, date: '2026-09-23', filed_date: null }, now)).toBe('09.23');
    expect(eventWhen({ at: null, date: null, filed_date: '2026-09-21' }, now)).toBe('제출 09.21');
    expect(eventWhen({ at: null, date: null, filed_date: null }, now)).toBe('시각 없음');
  });
  it('날짜 먼저(인물 · 기관 발표 줄)', () => {
    expect(eventWhen({ at: '2026-09-22T07:05:09Z', date: '2026-09-22', filed_date: null }, now, true)).toBe('09.22');
  });
});
