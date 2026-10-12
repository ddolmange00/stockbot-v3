/**
 * §24 해석 생산자 결합 — Rust 골든(`rust/stock-host/tests/fixtures/semantic/golden/*`, `surface_semantic.rs` 가 실제 Python 생산자
 * 출력 파일로 만든 `data`·`files`)을 §14 봉투에 싸서 가드·화면 함수에 통과시킨다(손으로 쓴 예제 없음).
 * 검사하는 것: 새 칸(원문 추출 사실 · 선언 규칙 · 시장 목록 · 발표 읽기)을 가드가 받아들이는지, 방향·리스크 줄이 생산자 라벨을 그대로
 * 앞세우는지, 시장 탭이 생산자가 선언한 시장으로만 거르는지, 사실 줄이 원문 표기·위치를 그대로 옮기는지.
 */
import { describe, expect, it } from 'vitest';
import calendarGolden from '../../../../../rust/stock-host/tests/fixtures/semantic/golden/calendar_semantic_now_a.json';
import eventsGolden from '../../../../../rust/stock-host/tests/fixtures/semantic/golden/event_radar_semantic_now_a.json';
import newsKrGolden from '../../../../../rust/stock-host/tests/fixtures/semantic/golden/instrument_news_semantic_kr.json';
import newsUsGolden from '../../../../../rust/stock-host/tests/fixtures/semantic/golden/instrument_news_semantic_us.json';
import { directionLines, factLines, steps } from '../pages/brief/event';
import { byMarket, unknownMarketCount } from '../pages/brief/view';
import { parseCalendar, parseEventRadar } from './briefing';
import { parseOverview } from './instrument';

interface Golden {
  data: unknown;
  files: { name: string; path: string; status: string; blank_reason: string | null }[];
}

const LABEL = 'AI 해석 — 매매 판단 아님';

function envelope(schema: string, id: string, golden: Golden) {
  return {
    schema,
    snapshot_id: id,
    generated_at: '2026-09-23T03:02:00Z',
    source: { kind: 'LEGACY_IMPORT', files: golden.files.map((f) => ({ ...f, mtime: null })) },
    data: golden.data,
  };
}

const events = parseEventRadar(envelope('ui.event_radar.v1', 'e23a000000000001', eventsGolden as Golden)).data;
const calendar = parseCalendar(envelope('ui.calendar.v1', 'e23a000000000002', calendarGolden as Golden)).data;

describe('§24 사건 결합 — 공시·뉴스·인물', () => {
  it('가드가 새 칸을 받아들이고 결함 행이 없다', () => {
    expect(events.row_defects).toEqual([]);
    expect(events.items.length).toBeGreaterThan(0);
  });

  it('공시 4단 = 원문 사실 · 원문 AI 요약 · 라벨 붙은 방향·리스크(생산자 문장 그대로)', () => {
    // 브리핑 사건 레이더의 공시 원천(구 Python 관심종목 공시 수집)은 퇴역 — 공시 사건 없이 원천 상태가 사유를 말한다.
    expect(events.items.some((e) => e.type === 'DISCLOSURE')).toBe(false);
    expect(events.sources.find(([n]) => n === 'watchlist_disclosures')?.[1].health).toBe('RETIRED_PRODUCER');
    // 공시 결합은 종목분석 공시 탭(살아 있는 원천)에서 본다 — 같은 해석 생산자, 같은 화면 함수.
    const news = parseOverview(envelope('ui.instrument_overview.v1', 'e23a000000000003', newsKrGolden as Golden));
    if (news.data.content?.section !== 'news') throw new Error('news');
    const dart = news.data.content.body.disclosures.items.find((e) => e.id === 'DISC:KR:20260724000625')!;
    expect(dart.importance).toBe('MEDIUM');
    expect(dart.importance_rule?.rule_version).toBe('disclosure_importance.v1');
    const lines = directionLines(dart.interpretation!.direction_risk);
    expect(lines[0]).toBe(LABEL);
    // 방향 = 보정 분류(Ollaya)의 라벨 + 서버가 준 확신도·기준 그대로.
    expect(lines).toContain('AI 분류 — 매매 판단 아님 · 방향 긍정적 (확신도 0.92 · 기준 0.70)');
    // 기준 미달 = 서버 값 "판단 보류".
    const a1 = events.items.find((e) => e.type === 'NEWS' && e.source?.url === 'https://news.example.com/a1')!;
    expect(directionLines(a1.interpretation!.direction_risk)).toContain('AI 분류 — 매매 판단 아님 · 방향 판단 보류 (확신도 0.55 · 기준 0.70)');
    // 인물 어조도 분류 라벨(생성 해설의 입장이 아니다).
    const figure = events.items.find((e) => e.type === 'FIGURE')!;
    expect(directionLines(figure.interpretation!.direction_risk)[0]).toBe('AI 분류 — 매매 판단 아님 · 어조 중립 (확신도 0.81 · 기준 0.70)');
    expect(lines.some((l) => l.startsWith('위험 '))).toBe(true);
    expect(steps(dart.interpretation)[2]?.lines.length).toBe(1);
    const facts = factLines(dart.interpretation!.facts);
    expect(facts.length).toBeGreaterThan(0);
    // 원문 표기 그대로 + 근거 위치(블록·글자 범위).
    expect(facts[0]?.where).toMatch(/block:\d+ · \d+–\d+자$/);
    expect(dart.at).toBeNull(); // DART 는 접수일만
  });

  it('뉴스 = 본문 기반 해석 · 선언 중요도 · 처음 본 시각(생산자) · 거부 사유 원문', () => {
    const a1 = events.items.find((e) => e.type === 'NEWS' && e.source?.url === 'https://news.example.com/a1')!;
    expect(a1.importance).toBe('HIGH');
    expect(a1.seen_at_basis).toBe('SEMANTIC_PRODUCER_FIRST_SEEN');
    expect(a1.interpretation?.meaning?.basis).toBe('DOCUMENT');
    expect(a1.symbols.map((s) => s.code)).toContain('005930');
    const a2 = events.items.find((e) => e.type === 'NEWS' && e.source?.url === 'https://news.example.com/a2')!;
    expect(a2.interpretation).toBeNull();
    expect(a2.blank_reason).toContain('robots.txt');
  });

  it('인물 = 발신처 등록부의 시장 — 국장·미장 탭 모두에 보이고 "시장 미상"으로 빠지지 않는다', () => {
    const figures = events.items.filter((e) => e.type === 'FIGURE');
    expect(figures.length).toBeGreaterThan(0);
    for (const f of figures) expect(f.markets).toEqual(['US', 'KR']);
    expect(byMarket(figures, 'KR')).toHaveLength(figures.length);
    expect(byMarket(figures, 'US')).toHaveLength(figures.length);
    expect(unknownMarketCount(byMarket(figures, 'KR'))).toBe(0);
  });
});

describe('§24 일정 결합 — 선언 중요도 · 예상치 출처 · 발표 읽기(구조 값)', () => {
  it('모든 행에 중요도(선언 규칙) — 화면은 계약 공백 칸 대신 값을 보인다', () => {
    expect(calendar.row_defects).toEqual([]);
    expect(calendar.rows.every((r) => r.importance !== null)).toBe(true);
    expect(calendar.rows.find((r) => r.id === 'US:FED:FOMC:2026-09-23')?.importance).toBe('CRITICAL');
  });

  it('발표 읽기 = 코드·수치·반응 행이 문자열이 아니라 구조로', () => {
    const cpi = calendar.rows.find((r) => r.id === 'US:BLS:CPI:2026-09-11')!;
    const reading = cpi.release_reading as Record<string, any>;
    expect(reading.status).toBe('OBSERVED');
    expect(reading.codes.what_changed).toBe('ABOVE_CONSENSUS');
    expect(typeof reading.numbers.actual).toBe('number');
    const nq = (reading.reactions as any[]).find((r) => r.axis === 'NQ');
    expect(nq.windows).toEqual([
      { minutes: 5, change_pct: -0.21 },
      { minutes: 30, change_pct: 0.34 },
    ]);
    expect(reading.explanation.label).toBe(LABEL);
  });

  it('국장 예상치 = 원천 없음을 말한다(채우지 않음)', () => {
    const kr = calendar.rows.find((r) => r.id === 'KR:KOSTAT:CPI:2026-10-02')!;
    expect(kr.expected).toBeNull();
    expect(kr.expectation_source?.status).toBe('NO_SOURCE');
    expect(kr.blank_reason).toContain('예상치 없음 — 국장 지표의 설문 예상치');
  });
});

describe('§24 종목분석 공시·뉴스 탭 — 두 시장 같은 깊이', () => {
  for (const [market, golden] of [
    ['KR', newsKrGolden],
    ['US', newsUsGolden],
  ] as const) {
    it(`${market} — 가드 통과 · 원문 AI 해석 라벨 · 사실 줄`, () => {
      const env = parseOverview(envelope('ui.instrument_overview.v1', market === 'KR' ? 'e23a000000000003' : 'e23a000000000004', golden as Golden));
      if (env.data.content?.section !== 'news') throw new Error('news');
      const items = env.data.content.body.disclosures.items;
      // 생성 해설(라벨)이 있는 공시 — 해설 없이 분류만 있는 공시(중요도 INFO)는 라벨이 없다.
      const read = items.find((i) => typeof i.interpretation?.direction_risk?.label === 'string');
      expect(read).toBeDefined();
      expect(directionLines(read!.interpretation!.direction_risk)[0]).toBe(LABEL);
      expect(factLines(read!.interpretation!.facts).length).toBeGreaterThan(0);
      expect(env.data.defects).toEqual([]);
    });
  }
});
