/**
 * 세션 리포트 읽기 규칙(reports.ts) — 생산자 골든(색인 · 09-23 장중 2차 본문 · facts 한 구간)으로:
 * 기본 날짜·종류·차수, 새 리포트가 와도 읽던 리포트 유지, [더보기] 요청 모양 = 실제 요청(서버 기본 50행씩 · 보이는 수부터),
 * 페이지 누적, 본문이 바뀐 뒤 도착한 옛 응답 버림(경합), 전체 수를 모를 때의 [더보기], AI 해설 판정(서버 필드만).
 */
import { describe, expect, it } from 'vitest';
import {
  parseReportFacts,
  parseSessionReport,
  parseSessionReportIndex,
  type ReportFact,
  type ReportIndexDate,
  type SessionReportData,
} from '../../data/briefing';
import type { FetchError } from '../../data/protocol';
import { fixtureFacts, fixtureReport, fixtureTopic } from '../../fixtures/index';
import { FactsBook, aiVerdict, appendPage, defaultKind, factKey, hasMore, nextFactsRequest, refusalReason, resolveReportView, shownCount } from './reports';

type Loose = Record<string, any>;

const dates = (): ReportIndexDate[] => parseSessionReportIndex(structuredClone(fixtureTopic('a', 'sessionReports'))).data.dates;
const report = (): SessionReportData => parseSessionReport(structuredClone(fixtureReport('a', { date: '2026-09-23', kind: 'INTRADAY', sequence: null }))).data!;
const listFact = (r: SessionReportData): ReportFact => r.sections.find((s) => s.name === 'scenario_changes')!.facts[0]!;
const NO_PICK = { date: null, kind: null, sequence: null };

describe('기본 날짜 · 종류 · 차수', () => {
  it('종류 = 그 날 데이터 컷오프가 가장 늦은 리포트(09-23 = 장중 02:30 > 장전 전날 23:20), 없으면 장전', () => {
    const d = dates();
    expect(defaultKind(d.find((x) => x.session_date === '2026-09-23') ?? null)).toBe('INTRADAY');
    expect(defaultKind(d.find((x) => x.session_date === '2026-09-22') ?? null)).toBe('POSTMARKET');
    expect(defaultKind(null)).toBe('PREMARKET');
  });

  it('날짜 = 브리핑 기준일(색인에 있으면) · 차수 = 그 날·종류의 마지막', () => {
    const v = resolveReportView(dates(), NO_PICK, null, '2026-09-23');
    expect(v).toMatchObject({ date: '2026-09-23', kind: 'INTRADAY', sequence: 2, newer: null });
    expect(resolveReportView(dates(), NO_PICK, null, '2026-01-01').date).toBe('2026-09-23');
  });

  it('읽던 리포트(1차)를 유지하고 새 차수(2차)는 알림으로만 — 사용자가 고르면 그것', () => {
    const pin = { date: '2026-09-23', kind: 'INTRADAY' as const, sequence: 1 };
    expect(resolveReportView(dates(), NO_PICK, pin, '2026-09-23')).toMatchObject({ kind: 'INTRADAY', sequence: 1, newer: 2 });
    expect(resolveReportView(dates(), { date: '2026-09-23', kind: 'INTRADAY', sequence: 2 }, pin, '2026-09-23')).toMatchObject({ sequence: 2, newer: null });
  });

  it('더 늦은 컷오프의 다른 종류가 도착해도 읽던 종류를 유지한다', () => {
    const d = dates();
    const day = d.find((x) => x.session_date === '2026-09-23')!;
    // 장마감 리포트가 새로 색인에 들어온 경우(색인 모양 그대로, 컷오프만 더 늦게).
    day.kinds.POSTMARKET = [{ sequence: 1, briefing_id: 'later', data_cutoff: '2026-09-23T07:40:00.000000Z', bytes: null }];
    expect(defaultKind(day)).toBe('POSTMARKET');
    const pin = { date: '2026-09-23', kind: 'INTRADAY' as const, sequence: 2 };
    expect(resolveReportView(d, NO_PICK, pin, '2026-09-23')).toMatchObject({ kind: 'INTRADAY', sequence: 2 });
    expect(resolveReportView(d, NO_PICK, null, '2026-09-23').kind).toBe('POSTMARKET');
  });
});

describe('[더보기] — facts 페이지', () => {
  it('요청 모양 = 실제 요청: 보이는 수부터 서버 기본 50행 — 두 번째 [더보기](100)가 facts 골든의 요청과 같다', () => {
    const r = report();
    const fact = listFact(r);
    const first = nextFactsRequest(r, 'scenario_changes', fact, null);
    expect(first).toEqual({ date: '2026-09-23', kind: 'INTRADAY', sequence: 2, section: 'scenario_changes', label: 'scenario_transition_events', offset: 50, limit: 50 });
    expect(fixtureFacts('a', first!)).toBeNull();
    // 첫 페이지를 받은 뒤(값의 내용은 요청 모양과 무관 — 개수만 본다).
    const afterFirst = { values: new Array<unknown>(50).fill(null), total: 120, done: false, loading: false, error: null, refusal: null };
    const second = nextFactsRequest(r, 'scenario_changes', fact, afterFirst);
    expect(second).toMatchObject({ offset: 100, limit: 50 });
    expect(fixtureFacts('a', second!)).not.toBeNull();
  });

  it('페이지를 이어 붙이고, 전체에 닿으면 [더보기]를 거둔다', () => {
    const r = report();
    const fact = listFact(r);
    const afterFirst = { values: new Array<unknown>(50).fill(null), total: 120, done: false, loading: false, error: null, refusal: null };
    const req = nextFactsRequest(r, 'scenario_changes', fact, afterFirst)!;
    const page = parseReportFacts(structuredClone(fixtureFacts('a', req))).data!;
    const next = appendPage(afterFirst, page, req)!;
    expect(next.values.length).toBe(70);
    expect(shownCount(fact, next)).toBe(120);
    expect(next.done).toBe(true);
    expect(hasMore(fact, next)).toBe(false);
    expect(hasMore(fact, null)).toBe(true);
  });

  it('요청한 구간이 아닌 페이지(옛 응답·순서 뒤바뀜)는 버린다', () => {
    const r = report();
    const fact = listFact(r);
    const page = parseReportFacts(structuredClone(fixtureFacts('a', { ...nextFactsRequest(r, 'scenario_changes', fact, null)!, offset: 100 }))).data!;
    expect(appendPage(null, page, nextFactsRequest(r, 'scenario_changes', fact, null)!)).toBeNull();
  });

  it('경합: 본문이 바뀐 뒤(reset) 도착한 옛 응답은 버린다 — 새 본문의 상태가 섞이지 않는다', () => {
    const r = report();
    const fact = listFact(r);
    const key = factKey('scenario_changes', fact.label);
    const book = new FactsBook();
    const req = { ...nextFactsRequest(r, 'scenario_changes', fact, null)!, offset: 100 };
    const token = book.begin(key)!;
    expect(book.get(key)?.loading).toBe(true);
    book.reset();
    const page = parseReportFacts(structuredClone(fixtureFacts('a', req))).data;
    expect(book.settle(key, token, req, { kind: 'ready', data: page, refusal: null })).toBe(false);
    expect(book.get(key)).toBeNull();
  });

  it('받는 중에는 같은 목록을 또 요청하지 않고, 실패·서버 거부(data null)는 그 목록 자리에 사유로 남는다', () => {
    const book = new FactsBook();
    const key = factKey('s', 'l');
    const req = { date: '2026-09-23', kind: 'INTRADAY' as const, sequence: 2, section: 's', label: 'l', offset: 50, limit: 50 };
    const token = book.begin(key)!;
    expect(book.begin(key)).toBeNull();
    const error: FetchError = { kind: 'timeout', status: null, message: '제한 시간 10초 초과 — 응답 없음', path: '/x', retrying: false };
    expect(book.settle(key, token, req, { kind: 'error', error })).toBe(true);
    expect(book.get(key)).toMatchObject({ loading: false, error });
    const again = book.begin(key)!;
    expect(book.settle(key, again, req, { kind: 'ready', data: null, refusal: 'corrupt market brief' })).toBe(true);
    expect(book.get(key)).toMatchObject({ loading: false, refusal: 'corrupt market brief' });
  });

  it('truncated=true 인데 total_count 가 null 이어도 [더보기] — 마지막 페이지(요청보다 적게 옴)에서 멈춘다', () => {
    const r = report();
    const fact: ReportFact = { ...listFact(r), total_count: null, truncated: true };
    expect(hasMore(fact, null)).toBe(true);
    const req = { ...nextFactsRequest(r, 'scenario_changes', fact, null)!, offset: 100 };
    const page = parseReportFacts(structuredClone(fixtureFacts('a', req))).data!;
    const last = appendPage({ values: new Array<unknown>(50).fill(null), total: null, done: false, loading: false, error: null, refusal: null }, { ...page, total_count: null }, req)!;
    expect(last.done).toBe(true);
    expect(hasMore(fact, last)).toBe(false);
  });
});

describe('AI 해설 — 서버 판정만(화면은 날짜를 비교하지 않음)', () => {
  it('본문 없음 · 서버 필드 없음(반영 전) · 가능(골든) · 불가(서버 사유 원문)', () => {
    expect(aiVerdict(null)).toMatchObject({ show: false, server: false });
    const r = report();
    expect(aiVerdict(r)).toEqual({ show: true });
    expect(aiVerdict({ ...r, ai: null })).toMatchObject({ show: false, server: false });
    expect(aiVerdict({ ...r, ai: { available: false, kst_date: '2026-09-23', blank_reason: '해석 날짜가 리포트 날짜와 다름' } })).toEqual({
      show: false,
      reason: '해석 날짜가 리포트 날짜와 다름',
      server: true,
    });
  });

  it('본문 거부 사유 = 봉투 파일 목록의 blank_reason 원문', () => {
    const env = structuredClone(fixtureReport('a', { date: '2026-09-23', kind: 'INTRADAY', sequence: 2 })) as Loose;
    env.source.files[0].blank_reason = 'corrupt market brief';
    expect(refusalReason(parseSessionReport(env).source.files)).toBe('corrupt market brief');
    expect(refusalReason([])).toBeNull();
  });
});
