/**
 * 구조 렌더러의 순수 부분(value.ts) — 형태 분류 · 스칼라 서식 · 표 열.
 * 입력 = Rust 생산자 골든 `session_report_intraday_latest.json`(리포트 본문)과 `session_report_facts_page.json`([더보기] 한 구간)의
 * 실제 값 모양: 중첩 객체(본문 · ai) · 객체 배열(구획 목록 · 시나리오 전이 목록) · 스칼라 배열(빠진 능력) · 빈 배열(사실 없는 구획) · null.
 * 골든에 없는 모양(긴 소수 · 큰 정수)만 계산한 값으로 서식 규칙을 본다.
 */
import { describe, expect, it } from 'vitest';
import factsPage from '../../../../../../rust/stock-host/tests/fixtures/legacy/golden/session_report_facts_page.json';
import report from '../../../../../../rust/stock-host/tests/fixtures/legacy/golden/session_report_intraday_latest.json';
import { cellLabel, cellReason, containerLabel, formatScalar, isRecord, reasonOf, shapeOf, silentEntry, tableColumns } from './value';

type Loose = Record<string, any>;
const data = report.data as Loose;
const section = (name: string): Loose => (data.sections as Loose[]).find((s) => s.name === name)!;
const fact = (sectionName: string, label: string): unknown => (section(sectionName).facts as Loose[]).find((f) => f.label === label)!.value;

describe('형태 분류(shapeOf)', () => {
  it('리포트 본문 = 중첩 객체 — 키는 생산자 순서 그대로, ai 는 객체, 구획 목록은 객체 배열(표 — 식별 열 name 먼저)', () => {
    const shape = shapeOf(data);
    expect(shape.kind).toBe('object');
    if (shape.kind !== 'object') return;
    expect(shape.entries.map(([k]) => k)).toEqual(Object.keys(data));
    expect(shapeOf(data.ai).kind).toBe('object');
    const sections = shapeOf(data.sections);
    expect(sections.kind).toBe('table');
    if (sections.kind === 'table') expect(sections.columns).toEqual(['name', 'facts', 'health', 'missing_capabilities']);
  });

  it('사실 값: 스칼라 객체(시장 맥락) = 키/값 · 객체 배열(시나리오 전이 50행) = 표(식별 열 symbol 먼저, 나머지는 처음 나온 순서)', () => {
    const ctx = shapeOf(fact('breadth', 'market_context'));
    expect(ctx).toEqual({ kind: 'object', entries: [['advance_ratio', 0.54], ['asof_session', '2026-09-22']] });
    const events = shapeOf(fact('scenario_changes', 'scenario_transition_events'));
    expect(events.kind).toBe('table');
    if (events.kind !== 'table') return;
    expect(events.columns).toEqual(['symbol', 'event', 'n']);
    expect(events.rows.length).toBe(50);
  });

  it('스칼라 배열(빠진 능력) = 이어 쓰는 목록 · 빈 배열(사실 없는 구획) = 빈 목록 · null = 스칼라', () => {
    expect(shapeOf(section('flows').missing_capabilities)).toEqual({ kind: 'list', items: ['KR_INVESTOR_FLOW_INTRADAY'] });
    expect(shapeOf(section('flows').facts)).toEqual({ kind: 'empty-array' });
    expect(shapeOf(data.ai.blank_reason)).toEqual({ kind: 'scalar', value: null });
  });

  it('객체와 스칼라가 섞인 배열 = 항목 목록(mixed) — 표로 만들지 않는다', () => {
    expect(shapeOf([data.ai, data.kind]).kind).toBe('mixed');
  });
});

describe('표 열 = 키 합집합(식별 열 먼저, 나머지는 처음 나온 순서)', () => {
  it('[더보기]로 붙인 facts 페이지 행도 같은 열 — 값 50행 + 골든 페이지(전체 120 중 100번부터 20행)', () => {
    const page = factsPage.data.values as Loose[];
    expect([factsPage.data.offset, factsPage.data.total_count, page.length]).toEqual([100, 120, 20]);
    const rows = [...(fact('scenario_changes', 'scenario_transition_events') as Loose[]), ...page];
    expect(rows.length).toBe(70);
    expect(tableColumns(rows)).toEqual(['symbol', 'event', 'n']);
  });

  it('키가 다른 행이 섞이면 식별 열(symbol 등) 먼저, 나머지는 처음 나온 순서로 합친다', () => {
    const ctx = fact('breadth', 'market_context') as Loose;
    const first = (fact('scenario_changes', 'scenario_transition_events') as Loose[])[0];
    expect(tableColumns([ctx, first, ctx])).toEqual(['symbol', 'advance_ratio', 'asof_session', 'event', 'n']);
  });
});

describe('스칼라 서식(formatScalar)', () => {
  it('숫자 = 원문 그대로 보이면 툴팁 없음(0.54 · 정수 n)', () => {
    expect(formatScalar(0.54)).toEqual({ kind: 'number', text: '0.54', exact: null, long: false });
    expect(formatScalar(factsPage.data.total_count)).toEqual({ kind: 'number', text: '120', exact: null, long: false });
  });

  it('소수는 최대 4자리 — 반올림했으면 원값을 툴팁에(긴 소수 = 실데이터 P-07 수급 확보 25 / 업종 28)', () => {
    expect(formatScalar(25 / 28)).toEqual({ kind: 'number', text: '0.8929', exact: '0.8928571428571429', long: false });
  });

  it('자릿수 구분 · 음수는 − 기호(값은 그대로 — 툴팁 없음)', () => {
    expect(formatScalar(1_532_239).text).toBe('1,532,239');
    expect(formatScalar(1_532_239).exact).toBeNull();
    expect(formatScalar(-0.0102)).toEqual({ kind: 'number', text: '−0.0102', exact: null, long: false });
  });

  it('null = "—"(원문 null 은 툴팁) · bool = 예/아니오(원문은 툴팁) · 문자열 = 원문 그대로 · 사전에 있는 코드는 화면 말', () => {
    expect(formatScalar(data.ai.blank_reason)).toEqual({ kind: 'null', text: '—', exact: 'null', long: false });
    expect(formatScalar(section('scenario_changes').facts[0].truncated)).toEqual({ kind: 'bool', text: '예', exact: 'true', long: false });
    expect(formatScalar(false)).toEqual({ kind: 'bool', text: '아니오', exact: 'false', long: false });
    expect(formatScalar('WATCHING')).toEqual({ kind: 'string', text: '관찰', exact: '원 코드 WATCHING', long: false });
    expect(formatScalar('NOT_A_KNOWN_CODE')).toEqual({ kind: 'string', text: 'NOT_A_KNOWN_CODE', exact: null, long: false });
    expect(formatScalar(data.briefing_id)).toEqual({ kind: 'string', text: 'brief_20260923_intraday_2', exact: null, long: false });
  });

  it('긴 문장만 표 칸에서 줄바꿈(long) — 공백 없는 긴 경로·식별자는 끊지 않는다', () => {
    const path = (report.files as Loose[])[0].path as string;
    expect(path.length).toBeGreaterThan(32);
    expect(formatScalar(path).long).toBe(false);
    const sentence = `${data.briefing_id} ${data.previous_brief_id} ${data.supersedes_brief_id}`;
    expect(formatScalar(sentence)).toEqual({ kind: 'string', text: sentence, exact: null, long: true });
  });
});

describe('펼침 단추 글자', () => {
  it('객체 "자세히 · n항목" · 배열 "목록 · n건" · 표 칸 "n항목" · "n건" · 스칼라는 없음', () => {
    const ctx = fact('breadth', 'market_context');
    const events = fact('scenario_changes', 'scenario_transition_events');
    expect(isRecord(ctx)).toBe(true);
    expect(containerLabel(ctx)).toBe('자세히 · 2항목');
    expect(containerLabel(events)).toBe('목록 · 50건');
    expect(cellLabel(ctx)).toBe('2항목');
    expect(cellLabel(events)).toBe('50건');
    expect(containerLabel(data.kind)).toBeNull();
  });
});

describe('원시 표기 대신 사람 말', () => {
  it('RFC3339 시각은 KST 짧은 글자, 원문은 툴팁 — 날짜만인 값·일반 글은 그대로', () => {
    expect(formatScalar('2026-09-23T06:31:31.522512+00:00')).toEqual({
      kind: 'string',
      text: '09.23 15:31',
      exact: '원문 2026-09-23T06:31:31.522512+00:00',
      long: false,
    });
    expect(formatScalar('2026-09-23T15:31:00Z').text).toBe('09.24 00:31');
    expect(formatScalar('2026-09-23').text).toBe('2026-09-23');
    expect(formatScalar('').text).toBe('—');
  });

  it('값 없는 사유 칸만 조용히 뺀다(사유가 있으면 보인다)', () => {
    expect(silentEntry('blank_reason', null)).toBe(true);
    expect(silentEntry('suspect_reason', null)).toBe(true);
    expect(silentEntry('blank_reason', '원천 없음')).toBe(false);
    expect(silentEntry('current', null)).toBe(false);
  });

  it('SB-52 칸 사유는 그 칸에 붙는다 — 짝 칸이 있는 사유 열·행은 따로 보이지 않는다', () => {
    const keys = new Set(['eps', 'eps_blank_reason', 'orphan_blank_reason', 'blank_reason']);
    expect(reasonOf('eps_blank_reason', keys)).toBe('eps');
    expect(reasonOf('orphan_blank_reason', keys)).toBeNull();
    expect(reasonOf('blank_reason', keys)).toBeNull();
    expect(reasonOf('eps', keys)).toBeNull();
    expect(cellReason({ eps: null, eps_blank_reason: '발표 전' }, 'eps')).toBe('발표 전');
    expect(cellReason({ eps: null }, 'eps')).toBeNull();
    const rows = [{ symbol: 'A', eps: null, eps_blank_reason: '발표 전' }, { symbol: 'B', eps: 1.2 }];
    expect(tableColumns(rows)).toEqual(['symbol', 'eps']);
  });
});
