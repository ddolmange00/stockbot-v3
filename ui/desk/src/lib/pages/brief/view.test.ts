/**
 * 브리핑 화면 계산(view.ts · calendar.ts) — 값을 만들지 않고 거르기·시간 계산·문구 옮기기만 하는지.
 * 입력은 계산 경계를 드러내는 최소 행이다(계약 가드는 서버 골든으로 따로 검사한다).
 */
import { describe, expect, it } from 'vitest';
import type { CalendarRow, EventRow, SectionState } from '../../data/briefing';
import { calendarTitle, calendarValue, kstHm } from './calendar';
import {
  addDays,
  asOfText,
  basisLabel,
  byMarket,
  countByDate,
  dayLabel,
  flowCum,
  jsonText,
  krw100m,
  krwMillion,
  kshares,
  monthDates,
  monthGrid,
  outsideDays,
  ratioPct,
  remaining,
  sourcesLine,
  stateLine,
  shiftMonth,
  topRows,
  unknownMarketCount,
  unknownMarketNote,
  nextRelease,
} from './view';

const NOW = Date.parse('2026-09-24T01:00:00Z'); // KST 10:00

function state(patch: Partial<SectionState>): SectionState {
  return { status: null, health: null, error_code: null, as_of: null, as_of_date: null, as_of_basis: null, blank_reason: null, ...patch };
}

function cal(patch: Partial<CalendarRow> & Pick<CalendarRow, 'id' | 'date'>): CalendarRow {
  return {
    market: 'US',
    kind: 'MACRO',
    code: null,
    title: null,
    label: null,
    at: null,
    importance: null,
    expected: null,
    actual: null,
    unit: null,
    released_at: null,
    previous: null,
    interpretation: null,
    reaction: null,
    earnings: null,
    source: null,
    has_release_reading: null,
    blank_reason: null,
    ...patch,
  };
}

function ev(id: string, market: string | null): EventRow {
  return {
    id,
    type: 'DISCLOSURE',
    market,
    at: null,
    seen_at: null,
    date: null,
    filed_date: null,
    title: null,
    source: null,
    importance: null,
    classification: null,
    symbols: [],
    interpretation: null,
    provider_text: null,
    reaction: null,
    blank_reason: null,
  };
}

describe('구획 상태 한 줄(§15 state)', () => {
  it('LIVE = 정상 색 · 기준 시각과 경과(영문 as-of 없음 — 10-26)', () => {
    const line = stateLine(state({ health: 'LIVE', status: 'OBSERVED', as_of: '2026-09-24T00:58:00Z', as_of_basis: 'SECTION' }), NOW);
    expect(line.tone).toBe('ok');
    expect(line.text).toBe('실시간 · 09:58:00 (2분 전)');
  });

  it('as_of_basis = EXPORT_CUTOFF 면 관측 시각이 아니라 "생성 …"', () => {
    expect(asOfText('2026-09-24T00:58:00Z', 'EXPORT_CUTOFF', NOW)).toBe('생성 09:58:00 (2분 전)');
  });

  it('as-of 가 날짜뿐(as_of_date)이면 "기준일 …" — 나이를 만들지 않는다', () => {
    expect(stateLine(state({ health: 'LIVE', status: 'VALID', as_of_date: '2026-09-22', as_of_basis: 'SECTION' }), NOW).text).toBe('실시간 · 기준일 2026-09-22');
  });

  it('원천 여러 개 = 칸 말만(실시간 아닌 원천이 있으면 "<원천> 지연"), 색 = 가장 나쁜 원천, 툴팁 = 원천 수 · 원천마다 상태', () => {
    const line = sourcesLine(
      [
        ['a', state({ health: 'LIVE' })],
        ['b', state({ health: 'STALE', blank_reason: '낡음' })],
        ['c', state({ health: 'EMPTY' })],
      ],
      NOW,
      '3건',
    );
    expect(line).toEqual({ tone: 'warn', text: 'b 지연 · 3건', tip: '원천 1/3 실시간 · a: 실시간 · b: 지연 · 낡음 · c: 비어 있음' });
    expect(sourcesLine([['a', state({ health: 'LIVE' })]], NOW, '2건').text).toBe('2건');
    // 비어 있음 · 미지원 원천은 지연이 아니다 — 칸 말만.
    expect(sourcesLine([['a', state({ health: 'LIVE' })], ['b', state({ health: 'EMPTY' })]], NOW, '2건').text).toBe('2건');
    expect(sourcesLine([['a', state({ health: 'LIVE' })], ['b', state({ health: 'BROKEN' })]], NOW).text).toBe('b 오류');
    expect(sourcesLine([['a', state({ health: 'LIVE' })], ['b', state({ health: 'BROKEN' })]], NOW).tone).toBe('crit');
    expect(sourcesLine([['a', state({ health: 'LIVE' })]], NOW).tone).toBe('ok');
  });

  it('STALE·PARTIAL = 주의 색, 사유 원문을 붙인다 · BROKEN = 위험 색 · 모르면 흐리게', () => {
    const stale = stateLine(state({ health: 'STALE', blank_reason: '낡음' }), NOW);
    expect(stale).toMatchObject({ tone: 'warn', text: '지연 · 낡음' });
    expect(stateLine(state({ health: 'PARTIAL' }), NOW).tone).toBe('warn');
    expect(stateLine(state({ health: 'BROKEN', error_code: 'X' }), NOW).tone).toBe('crit');
    expect(stateLine(state({ health: null, status: 'VALID' }), NOW)).toMatchObject({ tone: 'muted', text: '정상' });
  });
});

describe('시장 거르기 — 행의 market 으로만', () => {
  it('국장·미장 = market 일치 행 + 시장 미상·국장미장 밖 시장 행(숨길 통합 탭이 없다 — 2026-10-12), 순서 유지', () => {
    const rows = [ev('a', 'KR'), ev('b', 'US'), ev('c', null), ev('e', 'EUR')];
    expect(byMarket(rows, 'KR').map((r) => r.id)).toEqual(['a', 'c', 'e']);
    expect(byMarket(rows, 'US').map((r) => r.id)).toEqual(['b', 'c', 'e']);
  });

  it('핵심 5 = 서버 id 순서 그대로, 응답에 없는 id 는 빠진다', () => {
    const items = [ev('x', 'KR'), ev('y', 'US'), ev('z', 'KR')];
    expect(topRows(items, ['z', 'x', 'gone', 'y'], 'KR').map((r) => r.id)).toEqual(['z', 'x']);
    expect(topRows(items, ['z', 'x', 'y'], 'US').map((r) => r.id)).toEqual(['y']);
  });

  it('시장 미상(market null) 행은 두 탭 모두에 실리고 그 수를 알린다(소리 없이 섞지 않는다)', () => {
    const rows = [ev('a', 'KR'), ev('b', null), ev('c', null), ev('d', 'US')];
    expect(unknownMarketCount(byMarket(rows, 'KR'))).toBe(2);
    expect(unknownMarketCount(byMarket(rows, 'US'))).toBe(2);
    expect(unknownMarketNote(2)).toBe('시장 값 없는 행 2건 — 두 탭 모두에 실림');
    expect(unknownMarketNote(0)).toBeNull();
  });

  it('as_of 근거 이름표 — 서버 어휘는 화면 말로, 모르는 값은 원문', () => {
    expect(basisLabel('EXPORT_CUTOFF')).toBe('export 시각 기준');
    expect(basisLabel('FILE_MTIME')).toBe('파일 수정 시각');
    expect(basisLabel('NEW_BASIS')).toBe('설명이 아직 없는 값');
    expect(basisLabel(null)).toBeNull();
  });
});

describe('월 달력 · 오늘 일정 · 다음 발표', () => {
  it('그 달의 날짜 전부 · 일요일 시작 격자(앞뒤 빈 칸 null, 7의 배수) · 달 넘기기(해 넘김 포함), 이름표는 요일까지', () => {
    expect(monthDates('2026-09').length).toBe(30);
    expect(monthDates('2026-02').length).toBe(28);
    const grid = monthGrid('2026-09');
    // 2026-09-01 은 화요일 — 앞 빈 칸 2개(일·월).
    expect(grid.slice(0, 3)).toEqual([null, null, '2026-09-01']);
    expect(grid.length % 7).toBe(0);
    expect(grid.filter((d) => d !== null).length).toBe(30);
    expect(shiftMonth('2026-12', 1)).toBe('2027-01');
    expect(shiftMonth('2026-01', -1)).toBe('2025-12');
    expect(addDays('2026-02-28', 1)).toBe('2026-03-01');
    expect(dayLabel('2026-09-24')).toBe('09.24 (목)');
  });

  it('날짜별 건수는 행의 date 로만 세고, 보이는 달 밖(날짜 없음 포함) 행은 따로 센다', () => {
    const rows = [
      cal({ id: '1', date: '2026-09-24' }),
      cal({ id: '2', date: '2026-09-24' }),
      cal({ id: '3', date: '2026-09-17' }),
      cal({ id: '4', date: '2026-10-02' }),
      cal({ id: '5', date: null }),
    ];
    const days = monthDates('2026-09');
    const counts = countByDate(rows, days);
    expect(counts[23]).toBe(2);
    expect(counts[16]).toBe(1);
    expect(counts.reduce((a, b) => a + b, 0)).toBe(3);
    expect(outsideDays(rows, days)).toBe(2);
  });

  it('다음 발표 = 발표 시각이 지금 뒤인 첫 행(서버 순서), 시각 없는 행은 셀 수 없다', () => {
    const rows = [
      cal({ id: 'past', date: '2026-09-24', at: '2026-09-24T00:30:00Z' }),
      cal({ id: 'dateonly', date: '2026-09-24' }),
      cal({ id: 'n1', date: '2026-09-24', at: '2026-09-24T01:30:00Z' }),
      cal({ id: 'n2', date: '2026-09-24', at: '2026-09-24T03:00:00Z' }),
      cal({ id: 'n3', date: '2026-09-24', at: '2026-09-24T12:30:00Z' }),
      cal({ id: 'n4', date: '2026-09-24', at: '2026-09-24T13:00:00Z' }),
    ];
    expect(nextRelease(rows, NOW)).toEqual({ row: rows[2], at: '2026-09-24T01:30:00Z' });
    expect(nextRelease(rows.slice(0, 2), NOW)).toBeNull();
  });

  it('남은 시간 문구', () => {
    expect(remaining('2026-09-24T01:00:45Z', NOW)).toBe('45초');
    expect(remaining('2026-09-24T01:12:34Z', NOW)).toBe('12분 34초');
    expect(remaining('2026-09-24T03:05:00Z', NOW)).toBe('2시간 5분');
    expect(remaining('2026-09-24T00:59:00Z', NOW)).toBe('지남');
  });
});

describe('캘린더 행 문구 — 받은 값 그대로(환산 없음)', () => {
  it('이름 = 제목 → 이름표 → 지표 사전 이름 → 코드 → id', () => {
    expect(calendarTitle(cal({ id: 'US:CB:DURABLE_GOODS', date: '2026-10-27', code: 'DURABLE_GOODS' }))).toBe('내구재 주문(속보)');
    expect(calendarTitle(cal({ id: 'US:CENSUS:NEW_HOME_SALES:2026-10-27', date: '2026-10-27', code: 'NEW_HOME_SALES', title: 'NEW_HOME_SALES' }))).toBe('신규 주택 판매');
    expect(calendarTitle(cal({ id: 'X:NOPE', date: '2026-09-24', code: 'NOT_IN_GLOSSARY_XYZ' }))).toBe('NOT_IN_GLOSSARY_XYZ');
    expect(calendarTitle(cal({ id: 'US:BLS:CPI', date: '2026-09-24' }))).toBe('US:BLS:CPI');
  });

  it('예상 → 발표, 발표 전이면 예상만, 둘 다 없으면 —', () => {
    const expected = { survey_consensus: 0.3, consensus_source: null, consensus_captured_at: null, model_nowcast: 0.4, model_nowcast_source: null, model_nowcast_as_of: null };
    expect(calendarValue(cal({ id: 'a', date: '2026-09-24', expected, actual: 0.5, unit: '%' }))).toBe('0.3 % → 0.5 %');
    expect(calendarValue(cal({ id: 'a', date: '2026-09-24', expected, unit: '%' }))).toBe('예상 0.3 %');
    expect(calendarValue(cal({ id: 'a', date: '2026-09-24' }))).toBe('—');
  });

  it('시각은 KST', () => {
    expect(kstHm('2026-09-24T12:30:00Z')).toBe('21:30');
  });
});

describe('표시 형식', () => {
  it('원 → 억·조 표기(값은 그대로): 1조 이상 소수 둘째 · 1억 이상 억 반올림 · 1억 미만 소수 둘째(−0억 없음)', () => {
    // 2026-10-23 KOSPI 실값(백만원 → 원): 외국인 하루 −971,662 · 20일 −27,137,909 · 기관 +867,704 · 개인 +32,302.
    expect(krw100m(-971_662e6)).toBe('−9,717억');
    expect(krw100m(-27_137_909e6)).toBe('−27.14조');
    expect(krw100m(867_704e6)).toBe('+8,677억');
    expect(krw100m(32_302e6)).toBe('+323억');
    expect(krw100m(123_450_000_000)).toBe('+1,235억');
    expect(krw100m(-25e6)).toBe('−0.25억');
    expect(krw100m(-1e5)).toBe('0억');
    expect(krw100m(0)).toBe('0억');
    expect(krwMillion(-41_302)).toBe('−413억');
    expect(kshares(-16_318)).toBe('−16,318천주');
  });

  it('금액 합 = 검증된 KRW 만 억 표기 · 검증 전·다른 단위 = 숫자 그대로', () => {
    expect(flowCum(-712_046e6, 'KRW', true)).toEqual({ text: '−7,120억', exact: '−712,046,000,000원', state: 'ok' });
    expect(flowCum(-712_046e6, 'KRW', false)).toEqual({ text: '−712,046,000,000', exact: '−712,046,000,000', state: 'unverified' });
    expect(flowCum(-123_456_789, 'SHARES', true).state).toBe('unknown');
    expect(flowCum(0, null, null)).toEqual({ text: '0', exact: '0', state: 'unknown' });
  });

  it('0~1 비율 → 백분율 한 자리(P-07 수급 coverage = covered_count / symbol_count)', () => {
    expect(ratioPct(25 / 28)).toBe('89.3%');
    expect(ratioPct(1)).toBe('100.0%');
    expect(ratioPct(0)).toBe('0.0%');
  });

  it('형식 미정 JSON 은 원문(원시 값 그대로, 객체·목록은 JSON)', () => {
    expect(jsonText(null)).toBe('—');
    expect(jsonText('텍스트')).toBe('텍스트');
    expect(jsonText({ n: 1 })).toBe('{"n":1}');
    expect(jsonText([1, 2])).toBe('[1,2]');
    expect(jsonText({ a: 'xxxxxxxxxx' }, 8)).toBe('{"a":"xx…');
  });
});
