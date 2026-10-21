/**
 * 셋업 검색(`/discover/setups`, plan/UI.md §5.3 셋업 · STR-31 §6) — 요약·거름은 서버 facets 건수 그대로(화면이 세지 않음),
 * 행 순서·값은 서버 그대로, 코드는 용어집 문장, 요청 주소와 견본 거름.
 */
import { describe, expect, it } from 'vitest';
import { detailPath } from '../../data/scenarioRequest';
import {
  RUNNER_GATE_NOT_JUDGED,
  RUNNER_GATE_STATUSES,
  RUNNER_LEVELS_BLANK,
  SETUP_BUCKETS,
  SETUP_ELIGIBILITY,
  SETUP_STATES,
  parseSetupScreen,
} from '../../data/setups';
import { fixtureSetups } from '../../fixtures';
import { term } from '../../glossary';
import { PAGES } from '../../nav';
import { NO_FILTERS, activeFilters, analysisHref, filterOptions, rowView, runnerSourceLine, runnerTarget, summaryLine } from './setupScreen';

const kr = () => parseSetupScreen(fixtureSetups('a', { kind: 'setups', market: 'KR', ...NO_FILTERS })).data;

describe('요약 · 거름', () => {
  it('맨 위 한 줄 = 원형별 · 버킷별 · 러너 보유(서버 건수 그대로)', () => {
    expect(summaryLine(kr())).toBe('원형 — 돌파 2 · 눌림 2 · 지지 2 / 버킷 — 준비 4 · 관찰 2 / 러너 — 러너 후보 있음 3 · 러너 후보 없음 3');
  });

  it('거름 선택지 = 서버 값 + 건수, 말은 용어집 문장', () => {
    expect(filterOptions(kr(), 'timing')).toEqual([
      { value: 'T2', label: '장중 진입선 돌파 2' },
      { value: 'T4', label: '진입선 지정가 대기 3' },
      { value: 'T5', label: '신호봉 고가 돌파 1' },
    ]);
    expect(filterOptions(kr(), 'setup').map((o) => o.label)).toContain('하락추세 지지선 분할 매수 2');
  });

  it('걸린 거름을 사람 말로(0행 사유)', () => {
    expect(activeFilters(NO_FILTERS)).toBeNull();
    expect(activeFilters({ ...NO_FILTERS, timing: 'T4', bucket: 'WATCH' })).toBe('타이밍 진입선 지정가 대기 · 버킷 관찰');
  });

  it('미장 견본 = 0행 · 요약 없음 · gap 사유', () => {
    const us = parseSetupScreen(fixtureSetups('a', { kind: 'setups', market: 'US', ...NO_FILTERS })).data;
    expect(us.rows).toEqual([]);
    // 러너 facet 이 null(기록 못 읽음) — 요약은 건수가 없는 까닭을, 러너 기록 줄이 사유를 낸다(F1)
    expect(summaryLine(us)).toBe('러너 — 러너 기록을 읽지 못해 건수 없음');
    expect(runnerSourceLine(us)).toBe('러너 기록 준비 안 됨 — runtime.sqlite 를 열지 못함 · 러너 칸은 이 사유로 비어 있음');
    expect(runnerSourceLine(kr())).toBeNull();
    expect(us.gaps[0].reason).toContain('미장 셋업 스캔 실행 없음');
  });
});

describe('행', () => {
  it('서버 순서 그대로, 값은 서버, 코드는 용어집 문장', () => {
    const rows = kr().rows.map(rowView);
    expect(rows.map((r) => r.code)).toEqual(['005930', '000660', '035720', '003490', '064290', '000100']);
    expect(rows[0]).toMatchObject({
      name: '삼성전자',
      setup: '박스 돌파',
      timing: '장중 진입선 돌파',
      kind: '돌파 · 스윙 돌파(S04)',
      bucket: '준비',
      levels: '277,000 / 268,000 / 263,500',
      dist: '0.17 ATR',
      rank: '2',
      runner: '진입 감시',
    });
    expect(rows[2]).toMatchObject({ setup: '하락추세 지지선 분할 매수', rank: '—', runner: null, gate: null, excluded: '러너 유니버스 밖' });
    // 적격(관문 통과)은 표지가 아니라 관문 줄로만 — 화면이 적격을 꾸미지 않음.
    expect(rows[0]).toMatchObject({ gate: '러너 관문 통과', excluded: null });
    expect(rows[2].excludedTip).toContain('배포 설정에 없는 종목');
    expect(rows[2].excludedTip).toContain('러너 관문 — 러너 유니버스 밖 종목 — 러너 관문에 오르지 않음');
  });

  it('러너 관문 — 제외는 러너 사유(용어집)와 원문, 판정 없음은 까닭, 같은 말을 두 번 쓰지 않는다', () => {
    const rows = kr().rows.map(rowView);
    expect(rows[4]).toMatchObject({ gate: '러너 관문 제외 · 거래소 지정 종목', excluded: null, runner: null });
    expect(rows[4].excludedTip).toContain('러너 원문: INVEST_WARNING observed at 1791758595721750100');
    expect(rows[4].excludedTip).not.toContain('러너 관문 제외 — 러너가 이 세션에');
    expect(rows[1]).toMatchObject({ gate: '러너 관문 판정 없음', excluded: null });
    expect(rows[1].excludedTip).toContain('판정 불가 — 러너가 이 세션에 이 종목을 관문에 올리지 않음(신호 없음)');
    expect(rows[1].excludedTip).toContain('이 종목 신호가 관문에 오지 않음');
  });

  it('러너 H vs 검색식 H — 러너 값은 서버 문자열 그대로(자리 구분만), 수로 다른 칸만 표지', () => {
    const rows = kr().rows.map(rowView);
    // 003490 C5 (10-08 실데이터): 검색식 29759.4230 · 러너 29750 틱 반올림
    expect(rows[3].levels).toBe('31,200 / 30,300 / 29,759.423');
    expect(rows[3].runnerLevels).toEqual([
      { tag: 'E', text: '31,200', scan: '31,200', differs: false },
      { tag: 'X', text: '30,300', scan: '30,300', differs: false },
      { tag: 'H', text: '29,750', scan: '29,759.423', differs: true },
    ]);
    // 표기만 다른 같은 값(263500 · 263500.0000)은 다르지 않다
    expect(rows[0].runnerLevels?.some((l) => l.differs)).toBe(false);
    // 러너 후보가 없으면 null, 시나리오 전이면 빈 목록 + 까닭
    expect(rows[1].runnerLevels).toBeNull();
    expect(rows[5]).toMatchObject({ runnerLevels: [], runnerLevelsBlank: '러너 시나리오 전 — 러너 가격 아직 없음' });
    // 관찰 행은 같은 종목이 관문을 통과해도 후보 모양 아님(02 6c642ff3) — 관문 줄과 표지를 함께
    expect(rows[5]).toMatchObject({ gate: '러너 관문 통과', excluded: '후보 모양 아님', gateLine: '후보 모양 아님 · 러너 관문 통과(종목)' });
    // 막는 표지가 없으면 관문 결과만 · 관문 제외는 한 번만
    expect(rows[0].gateLine).toBe('러너 관문 통과');
    expect(rows[4].gateLine).toBe('러너 관문 제외 · 거래소 지정 종목');
    expect(rows[2].gateLine).toBe('러너 유니버스 밖');
  });

  it('행 → 종목분석 차트 탭(쿼리 없이 — 강조는 setupFocus 가 넘긴다)', () => {
    expect(analysisHref('KR', kr().rows[0])).toBe('/analysis/KR/005930/chart');
    expect(analysisHref('KR', { ...kr().rows[0], symbol: null })).toBeNull();
  });

  it('러너 후보 → 그 후보 서랍(후보 id — 스캔 목록·시장과 무관), 러너 후보가 없으면 null', () => {
    const [held, none] = kr().rows;
    expect(runnerTarget(held)).toEqual({ type: 'runtimeCandidate', id: 'cand:S04_SWING_BREAKOUT:005930:1791000000000000000' });
    expect(runnerTarget(none)).toBeNull();
  });
});

describe('요청 · 견본 · 탭', () => {
  it('주소 = /api/v1/setups?market= + 걸린 거름만(순서 고정)', () => {
    expect(detailPath({ kind: 'setups', market: 'KR', ...NO_FILTERS })).toBe('/api/v1/setups?market=KR');
    expect(detailPath({ kind: 'setups', market: 'US', setup: 'A2_BOX_BREAKOUT', timing: null, archetype: null, bucket: 'READY' })).toBe(
      '/api/v1/setups?market=US&setup=A2_BOX_BREAKOUT&bucket=READY',
    );
  });

  it('견본은 서버처럼 행에 거름을 걸고 facets 건수는 그대로 둔다', () => {
    const t4 = parseSetupScreen(fixtureSetups('a', { kind: 'setups', market: 'KR', ...NO_FILTERS, timing: 'T4' })).data;
    expect(t4.rows.map((r) => r.symbol)).toEqual(['000660', '035720', '000100']);
    expect(t4.facets.timing.find((f) => f.value === 'T2')?.count).toBe(2);
  });

  it('옛 시장 후보 서브탭의 자리(2026-10-21 정보구조 v2) — 셋업 = 자동매매 첫 탭, 관심 · 회사 순위 = 종목 하위', () => {
    expect(PAGES.find((p) => p.id === 'auto')?.tabs[0]).toEqual({ id: 'setups', label: '셋업' });
    expect(PAGES.find((p) => p.id === 'stock')?.tabs.map((t) => [t.id, t.label])).toEqual([
      ['analysis', '종목분석'],
      ['watch', '관심종목'],
      ['screener', '종목 발굴'],
    ]);
  });
});

describe('용어집', () => {
  it('계약 값마다 제 사전의 문장이 있다(상태 · 버킷 · 러너 · 견본 facets 값)', () => {
    const missing = [
      ...SETUP_STATES.map((v) => ['setupState', v] as const),
      ...SETUP_BUCKETS.map((v) => ['setupBucket', v] as const),
      ...(['HELD', 'NONE'] as const).map((v) => ['setupRunner', v] as const),
      ...SETUP_ELIGIBILITY.map((v) => ['setupEligibility', v] as const),
      ...SETUP_ELIGIBILITY.map((v) => ['setupEligibilityShort', v] as const),
      ...RUNNER_GATE_STATUSES.map((v) => ['runnerGateStatus', v] as const),
      ...RUNNER_GATE_NOT_JUDGED.map((v) => ['runnerGateNotJudged', v] as const),
      ...RUNNER_LEVELS_BLANK.map((v) => ['runnerLevelsBlank', v] as const),
      ...(['BELOW_MARKET_CAP', 'BELOW_LIQUIDITY', 'DESIGNATED', 'NOT_READY'] as const).map((v) => ['runnerObsCode', v] as const),
      ...kr().facets.setup.map((f) => ['setup', f.value] as const),
      ...kr().facets.timing.map((f) => ['setupTiming', f.value] as const),
      ...kr().facets.archetype.map((f) => ['setupArchetype', f.value] as const),
    ].filter(([d, v]) => !term(d, v)?.known);
    expect(missing).toEqual([]);
  });
});
