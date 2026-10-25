/**
 * I 세션 요약 — 탭(통합·국장·미장)마다 다른 브리핑, 단계(장전·장중·장마감) 선택, 서버 지연 판정 그대로.
 * 입력 = Rust 생산자 골든(`briefing_now_a` · `session_briefs_now_b`, 원천은 Python 생산자가 만든 `sources/session_briefs`).
 */
import { describe, expect, it } from 'vitest';
import sessionBriefsB from '../../../../../../rust/stock-host/tests/fixtures/legacy/golden/session_briefs_now_b.json';
import { parseBriefing } from '../../data/briefing';
import { ContractError } from '../../data/contracts';
import { parseSessionBriefs, type BriefFact } from '../../data/sessionBriefs';
import { fixtureTopic } from '../../fixtures/index';
import { caveatShown, citation, currentBrief, marketCode, proseNumbers, summaryView } from './sessionBrief';

const briefs = parseBriefing(structuredClone(fixtureTopic('a', 'briefing'))).data.session_briefs;

describe('세션 요약 = 탭마다 그 시장의 브리핑', () => {
  it('국장·미장의 머리 문장이 서로 다르다(같은 글을 두 탭에 돌려 쓰지 않는다 — 통합 없음 2026-10-12)', () => {
    const heads = (['KR', 'US'] as const).map((m) => summaryView(briefs, m, null).entry?.brief?.headline?.text);
    expect(heads.every((h) => typeof h === 'string' && h.length > 0)).toBe(true);
    expect(new Set(heads).size).toBe(2);
    expect(marketCode('KR')).toBe('KR');
    expect(marketCode('US')).toBe('US');
  });

  it('기본 단계 = 서버 default_phase, 세션일은 시장 현지 날짜', () => {
    const kr = summaryView(briefs, 'KR', null);
    const us = summaryView(briefs, 'US', null);
    expect([kr.phase, kr.block.session_date]).toEqual(['INTRADAY', '2026-09-23']);
    expect([us.phase, us.block.session_date]).toEqual(['CLOSE', '2026-09-22']);
    expect(kr.tone).toBe('ok');
    // 화면 글자 = 단계 이름만(10-26), 세션일 · 거래소 · 입력 기준 · 원천 수는 툴팁.
    expect(kr.metaText).toBe('장중');
    expect(kr.metaTip).toBe('장중 · 세션 2026-09-23(한국거래소 달력 · KST) · 입력 기준 2026-09-23T01:55:00.000000Z · 없는 원천 1');
    expect(us.metaTip.startsWith('장마감 · 세션 2026-09-22(뉴욕증권거래소 달력 · ET)')).toBe(true);
    expect(kr.entry?.brief?.header.absent_inputs).toEqual(['국장 러너(섀도)']);
  });

  it('국장 탭은 국장 입력이 주제이고 미장은 입력 구획으로만 온다', () => {
    const brief = summaryView(briefs, 'KR', null).entry!.brief!;
    const roles = Object.fromEntries(brief.inputs.map((i) => [i.input, i.role]));
    expect(roles.kr_index).toBe('PRIMARY');
    expect(roles.us_index).toBe('INPUT');
    expect(roles.us_news).toBeUndefined();
  });

  it('단계를 고르면 그 단계 — 지난 단계는 서버가 지연으로 판정, 없는 단계는 사유 원문', () => {
    const pre = summaryView(briefs, 'KR', 'PRE');
    expect(pre.phase).toBe('PRE');
    expect(pre.entry?.brief?.stale).toBe(true);
    expect(pre.entry?.brief?.stale_reason).toContain('09:00:00 KST');
    expect(pre.tone).toBe('warn');
    const close = summaryView(briefs, 'KR', 'CLOSE');
    expect(close.entry?.status).toBe('MISSING');
    expect(close.entry?.brief).toBeNull();
    expect(close.entry?.blank_reason).toBeTruthy();
    expect(close.options.map((o) => o.label)).toEqual(['장전', '장중', '장마감·없음']);
  });

  it('LLM 이 없던 장전 = 해설 없음 + 사유 + 입력 공백(화면이 문장을 짓지 않는다)', () => {
    const brief = summaryView(briefs, 'KR', 'PRE').entry!.brief!;
    expect(brief.status).toBe('LLM_UNAVAILABLE');
    expect(brief.headline).toBeNull();
    expect(brief.sections).toEqual([]);
    expect(brief.status_reason).toContain('ollama');
    expect(brief.gaps.length).toBeGreaterThan(0);
    expect(summaryView(briefs, 'KR', 'PRE').metaTip).toMatch(/^장전 · 세션 2026-09-23\(한국거래소 달력 · KST\) · .* · AI 해설 없음 · 지연$/);
    expect(summaryView(briefs, 'KR', 'PRE').metaText).toBe('장전 · 지난 단계');
  });

  it('인용 사실 = 서버 값·단위·기준 그대로(숫자는 자릿수 구분만)', () => {
    const brief = summaryView(briefs, 'KR', null).entry!.brief!;
    const fact = brief.sections.find((s) => s.input === 'kr_index')!.facts[0];
    expect(citation(fact)).toEqual({ label: 'KOSPI 현재', value: '3,451 pt', basis: '장중 실시간' });
  });

  it('옛 판 러너 사실(코드 열쇠 객체·목록)은 원문 JSON 이 아니라 글로', () => {
    const base: BriefFact = { fact_id: 'kr_runner.open_candidates', input: 'kr_runner', label: '살아 있는 후보(단계별)', value: null, unit: null, basis: 'OBSERVED', as_of: null, as_of_date: null, source: 'runtime.sqlite' };
    expect(citation({ ...base, value: { OBSERVING: 2, SCENARIO_READY: 90 }, unit: '건' }).value).toBe('관찰 2건 · 셋업 준비 90건');
    expect(citation({ ...base, value: { OPEN: ['005930', '000660'] }, unit: null }).value).toBe('보유 005930, 000660');
    expect(citation({ ...base, value: { STRUCTURE_LOST: 1 }, unit: '건' }).value).toBe('구조 이탈 1건');
    expect(citation({ ...base, value: ['005930', '000660'], unit: null }).value).toBe('005930, 000660');
  });

  it('now_b = 모든 브리핑이 다음 단계를 넘겨 지연', () => {
    const later = parseSessionBriefs(sessionBriefsB.data, '$.data');
    for (const code of ['ALL', 'KR', 'US'] as const) {
      for (const entry of Object.values(later.markets[code].phases)) {
        if (entry.brief) expect(entry.brief.stale, `${code} ${entry.brief.phase}`).toBe(true);
      }
    }
  });

  it('지금 세션의 해설만 화면에 — 세션일이 다르거나 · 세션을 모르거나 · 해설 문단이 없으면 null(10-26 09-28 요약이 오늘 것처럼 서던 것)', () => {
    const kr = summaryView(briefs, 'KR', null);
    expect(currentBrief(kr, '2026-09-23')?.headline?.text).toBe(kr.entry?.brief?.headline?.text);
    expect(currentBrief(kr, '2026-10-26')).toBeNull();
    expect(currentBrief(kr, null)).toBeNull();
    // LLM 없던 장전(해설 없음)은 같은 세션이어도 서지 않는다.
    expect(currentBrief(summaryView(briefs, 'KR', 'PRE'), '2026-09-23')).toBeNull();
    // 없는 단계(MISSING)도.
    expect(currentBrief(summaryView(briefs, 'KR', 'CLOSE'), '2026-09-23')).toBeNull();
  });

  it('숫자 = 데스크 자릿수 — 인용 사실 소수는 둘째 자리, 해설 글 속 4자리 소수도 둘째 자리(정수 · 날짜는 그대로)', () => {
    const base: BriefFact = { fact_id: 'us_index.spy_chg', input: 'us_index', label: 'S&P500(SPY) 전일 대비', value: 0.5435, unit: '%', basis: 'SESSION_CLOSE', as_of: null, as_of_date: null, source: null };
    expect(citation(base).value).toBe('0.54%');
    expect(citation({ ...base, value: 50.9273, unit: '점' }).value).toBe('50.93 점');
    expect(citation({ ...base, value: 1269369, unit: '백만원' }).value).toBe('1,269,369 백만원');
    expect(citation({ ...base, label: null }).label).toBe('');
    expect(proseNumbers('S&P500이 0.5435% 상승한 771.35 달러, 공포·탐욕 50.9273점')).toBe('S&P500이 0.54% 상승한 771.35 달러, 공포·탐욕 50.93점');
    expect(proseNumbers('운송장비 -10.8003% · 2026.09.28 · 판 1.2.3 · 7,080.9234pt')).toBe('운송장비 -10.80% · 2026.09.28 · 판 1.2.3 · 7,080.92pt');
  });

  it('유의점이 빠진 입력을 되읊는 문장이면 그리지 않는다', () => {
    expect(caveatShown('미장 지수(ETF)·시장 폭 항목에 대한 정보가 없습니다.')).toBeNull();
    expect(caveatShown('FOMC 결과 발표 전 변동성 확대에 유의')).toBe('FOMC 결과 발표 전 변동성 확대에 유의');
    expect(caveatShown(null)).toBeNull();
  });

  it('계약 위반(단계 칸 누락)은 모델 오류로 막는다', () => {
    const broken = structuredClone(sessionBriefsB.data) as { markets: { KR: { phases: Record<string, unknown> } } };
    delete broken.markets.KR.phases.INTRADAY;
    expect(() => parseSessionBriefs(broken, '$.data')).toThrow(ContractError);
  });
});
