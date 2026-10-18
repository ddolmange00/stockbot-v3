/**
 * 종목분석 재구성(2026-09-27) — 서버 겹침 값 · 분봉 행 · 지표 판정 블록 · 분석용 시나리오 가드, 그리고 공시 묶음·구획 값 정리.
 * 골든은 Rust 생산자(surface_analysis.rs)가 만든 것 그대로다.
 */
import { describe, expect, it } from 'vitest';
import type { EventRow } from '../../data/briefing';
import { ContractError } from '../../data/guard';
import { parseChart, parseOverview } from '../../data/instrument';
import { fixtureInstrument } from '../../fixtures/instrument';
import { groupDisclosures, metricValueText, missingCapabilities, missingCapability, priceText, readable } from './view';

const chartGolden = () => structuredClone(fixtureInstrument({ kind: 'chart', market: 'KR', symbol: '005930' })) as { data: Record<string, unknown> };

describe('차트 겹침 · 분봉', () => {
  it('골든 일봉의 겹침 배열은 봉과 같은 길이 — 창이 차지 않은 이동평균은 null(0 이 아님)', () => {
    const env = parseChart(chartGolden());
    const n = env.data.bars?.length ?? 0;
    expect(n).toBeGreaterThan(0);
    const o = env.data.overlays;
    expect(o?.rule_version).toMatch(/^chart-overlays\./);
    expect(o?.ma.map((m) => m.window)).toEqual([5, 20, 60, 120]);
    for (const m of o?.ma ?? []) expect(m.values).toHaveLength(n);
    expect(o?.ma[3].values.every((v) => v === null)).toBe(true);
    expect(o?.volume_profile?.bins).toBeNull();
    expect(o?.volume_profile?.blank_reason).toContain('60');
    // 지지·저항 존은 러너 미사용 관측 — 서버가 그렇게 밝힌다(범례가 그 문장 그대로).
    expect(o?.zones?.role).toBe('OBSERVE_ONLY');
    expect(o?.zones?.runner).toContain('러너 미사용');
    expect(env.data.timeframes.map((t) => t.tf)).toEqual(['D1', 'M5', 'M1', 'W1', 'MN1']);
  });

  it('겹침 배열 길이가 봉 수와 다르면 계약 불일치', () => {
    const raw = chartGolden();
    const o = raw.data.overlays as { change_pct: unknown[] };
    o.change_pct = o.change_pct.slice(1);
    expect(() => parseChart(raw)).toThrow(ContractError);
  });

  it('분봉 열(거래일 · 현지 분)은 시각을 봉에 싣고, 형식이 틀리면 거부', () => {
    const raw = chartGolden();
    raw.data.columns = ['trade_date', 'local_time', 'open', 'high', 'low', 'close', 'volume', 'turnover', 'quality'];
    raw.data.rows = [['2026-09-02', '09:05', '100', '101', '99', '100.5', 10, null, 'HEALTHY']];
    raw.data.overlays = null;
    const env = parseChart(raw);
    expect(env.data.bars?.[0]).toMatchObject({ date: '2026-09-02', time: '09:05', close: '100.5' });
    (raw.data.rows as unknown[][])[0][1] = '9시 5분';
    expect(() => parseChart(raw)).toThrow(ContractError);
  });

  it('분봉 거래량 기준은 서버 코드·글자 그대로 — 옛 서버(키 없음)·일봉은 null, 글자 없는 기준은 거부', () => {
    const daily = parseChart(chartGolden()).data;
    expect(daily.volume_bases).toBeNull();
    expect(daily.row_volume_basis).toBeNull();
    expect(daily.overlays?.volume_profile?.volume_bases).toBeNull();

    const raw = chartGolden();
    raw.data.columns = ['trade_date', 'local_time', 'open', 'high', 'low', 'close', 'volume', 'turnover', 'quality'];
    raw.data.rows = [
      ['2026-10-02', '15:59', '100', '101', '99', '100.5', 10, null, 'HEALTHY'],
      ['2026-10-02', '16:00', '100.5', '100.5', '100.5', '100.5', 7981514, null, 'HEALTHY'],
    ];
    raw.data.overlays = null;
    raw.data.row_volume_basis = ['EXCHANGE_PRINTS_ONLY', 'UNSTATED'];
    raw.data.volume_bases = [
      { code: 'EXCHANGE_PRINTS_ONLY', text: '거래소 체결만(장외 제외)' },
      { code: 'UNSTATED', text: '거래량 기준 미상(원천별 기준 미등록)' },
    ];
    const env = parseChart(raw).data;
    expect(env.row_volume_basis).toEqual(['EXCHANGE_PRINTS_ONLY', 'UNSTATED']);
    expect(env.volume_bases?.map((b) => b.text)).toEqual(['거래소 체결만(장외 제외)', '거래량 기준 미상(원천별 기준 미등록)']);
    delete raw.data.row_volume_basis;
    delete raw.data.volume_bases;
    expect(parseChart(raw).data.volume_bases).toBeNull();
    raw.data.volume_bases = [{ code: 'EXCHANGE_PRINTS_ONLY' }];
    expect(() => parseChart(raw)).toThrow(ContractError);

    const profiled = chartGolden();
    (profiled.data.overlays as { volume_profile: Record<string, unknown> }).volume_profile.volume_bases = [{ code: 'EXCHANGE_PRINTS_ONLY', text: '거래소 체결만(장외 제외)' }];
    expect(parseChart(profiled).data.overlays?.volume_profile?.volume_bases).toEqual([{ code: 'EXCHANGE_PRINTS_ONLY', text: '거래소 체결만(장외 제외)' }]);
  });
});

describe('지표 판정(metric_evaluations.v1)', () => {
  it('골든 개요는 판정 블록을 싣고, 표본이 모자라면 판정 없이 사유(0·빈 값 아님)', () => {
    const env = parseOverview(structuredClone(fixtureInstrument({ kind: 'overview', market: 'KR', symbol: '005930', section: 'overview' })));
    const body = env.data.content?.section === 'overview' ? env.data.content.body : null;
    const per = body?.metric_evaluations?.metrics.find((m) => m.metric === 'per');
    expect(per?.value).toBeTypeOf('number');
    expect(per?.sector?.status).toBe('NOT_READY');
    expect(per?.sector?.verdict).toBeNull();
    expect(per?.sector?.blank_reason).toContain('최소');
  });

  it('값 표기는 단위대로(배 · % · 억 원 · $B)', () => {
    expect(metricValueText(13.78, 'x')).toBe('13.8배');
    expect(metricValueText(7.07, 'pct')).toBe('7.1%');
    expect(metricValueText(119_700_000_000, 'KRW')).toBe('1,197억 원');
    expect(metricValueText(264_437_715_363, 'USD')).toBe('$264.4B');
    expect(metricValueText(null, 'x')).toBe('—');
    expect(priceText('95.7800')).toBe('95.78');
    expect(priceText('14030')).toBe('14,030');
    // 표시 자릿수 — 1 이상은 둘째 자리, 1 미만은 넷째 자리(2026-10-11 승인). 값은 그대로, 화면 글자만.
    expect(priceText('229.3182')).toBe('229.32');
    expect(priceText('-163.8953')).toBe('−163.90');
    expect(priceText('0.123456')).toBe('0.1235');
  });
});

describe('공시 묶음 · 구획 값 정리', () => {
  const ev = (id: string, date: string, title: string, digest: string | null = null): EventRow =>
    ({ id, type: 'DISCLOSURE', date, filed_date: date, title, classification: null, interpretation: digest ? { meaning: { text: digest } } : null }) as unknown as EventRow;

  it('같은 날 같은 제목은 한 줄, 요지는 묶음의 첫 요지', () => {
    const groups = groupDisclosures([ev('a', '2026-09-02', '6-K'), ev('b', '2026-09-02', '6-K', '배당 결정'), ev('c', '2026-09-01', '6-K')]);
    expect(groups.map((g) => [g.date, g.items.length, g.digest])).toEqual([
      ['2026-09-02', 2, '배당 결정'],
      ['2026-09-01', 1, null],
    ]);
  });

  it('리비전·원천 키는 출처로 빼고, 빈 칸은 버리고, 시각은 KST', () => {
    const { value, sources } = readable({ source_revision: 'finra_1', as_of: '2026-09-08T21:17:52Z', rows: [], ratio: 1.1, note: null });
    expect(value).toEqual({ ratio: 1.1 });
    expect(sources).toEqual(['원천 리비전 finra_1', '기준 시각 09.09 06:17']);
  });
});

describe('빠진 능력 이름(생산자 missing_capabilities)', () => {
  it('근거 구획 · 기업 정보 칸은 그 이름, 밸류에이션 · 피오트로스키 코드는 레지스트리 사유, 모르는 코드는 원문', () => {
    expect(missingCapability('price_bars')).toEqual({ label: '가격 봉', detail: null });
    expect(missingCapability('sector').label).toBe('섹터 분류');
    const close = missingCapability('valuation_completed_close');
    expect(close.label).toBe('완료 일봉 종가 없음 — 밸류에이션 안 만듦');
    expect(close.detail).toContain('완료 일봉 종가');
    expect(missingCapability('piotroski_requires_two_annual_reports').label).toBe('피오트로스키 — 연간 재무 두 해 없음');
    expect(missingCapability('no_such_capability')).toEqual({ label: '사전에 없는 빠진 능력', detail: '생산자 원문 no_such_capability' });
    // 네이버 K1 정리 표지 — 문장으로, 원 표지는 툴팁. 정리 시각은 KST 날짜(UTC 15시 넘으면 다음 날).
    const marker = 'news_purged:NAVER_K1_21D:count=12:at=2026-10-18T20:20:05Z';
    expect(missingCapability(marker)).toEqual({ label: '뉴스 기사 12건 정리됨 — 네이버 약관상 21일 보관 기한 지남(2026-10-19)', detail: marker });
    // 모르는 정리 규칙은 규칙 이름을 그대로, 시각이 읽히지 않으면 원문 시각.
    expect(missingCapability('news_purged:OTHER_7D:count=1:at=later').label).toBe('뉴스 기사 1건 정리됨 — 보관 규칙 OTHER_7D(later)');
    // fields 가 붙은 표지(선택 칸) — 기사가 있으면 기사 수, 정리한 칸은 툴팁.
    const withFields = 'news_purged:NAVER_K1_21D:count=4:fields=news.4,evidence_members.4,news_activity.4:at=2026-10-18T20:20:05Z';
    expect(missingCapability(withFields).label).toBe('뉴스 기사 4건 정리됨 — 네이버 약관상 21일 보관 기한 지남(2026-10-19)');
    expect(missingCapability(withFields).detail).toContain('정리한 칸 news 4, evidence_members 4, news_activity 4');
    // 기사 0건 · 판정 기록만 정리 = 판정 기록 정리.
    expect(missingCapability('news_purged:NAVER_K1_21D:count=0:fields=news_activity.3:at=2026-10-18T20:20:05Z').label).toBe(
      '뉴스 판정 기록 정리됨 — 네이버 약관상 21일 보관 기한 지남(2026-10-19)',
    );
    // 표지 여럿 = 가장 최근 하나 + 이전 정리 수, 다른 빠진 능력은 그대로.
    const lines = missingCapabilities(['price_bars', 'news_purged:NAVER_K1_21D:count=2:at=2026-10-10T20:20:00Z', marker]);
    expect(lines.map((l) => l.label)).toEqual(['가격 봉', '뉴스 기사 12건 정리됨 — 네이버 약관상 21일 보관 기한 지남(2026-10-19) (이전 정리 1번)']);
    // 형식이 다르면 표지가 아님 — 원 코드 그대로.
    expect(missingCapability('news_purged:NAVER_K1_21D')).toEqual({ label: '사전에 없는 빠진 능력', detail: '생산자 원문 news_purged:NAVER_K1_21D' });
  });
});
