/**
 * §17 시장 후보 가드 · 화면 계산(가상 스크롤 창 · 면 필터 드롭다운 · 변화율 칸 · 비교 바구니).
 * 입력은 Rust 생산자 골든(rust/stock-host/tests/fixtures/discover/golden — stage-1 export + 단계 4 생산자 열 + 실제 쓰기 경로로 채운
 * 러너 상태 폴더)이다. 생산자 출력이 계약에서 벗어나면 여기서 먼저 깨진다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { COMPARE_MAX, filterRows, gradeScoreText, pctText, rowKey, setFacet, toggleCompare, toggleFacet, virtualWindow } from '../pages/discover/view';
import { ContractError } from './contracts';
import { parseDiscover, parseScreener, parseWatchlist, type ScanRow } from './discover';
import { DISCOVER_TOPICS, topicForWs } from './protocol';

type Loose = Record<string, any>;

const raw = (id: (typeof DISCOVER_TOPICS)[number]): Loose => structuredClone(fixtureTopic('a', id)) as Loose;

function contractPath(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof ContractError) return e.path;
    throw e;
  }
  throw new Error('ContractError 가 나지 않음');
}

describe('생산자 골든은 §17 가드를 통과한다(두 시장 같은 깊이)', () => {
  it('후보 국장·미장 — 표시 스캔 퇴역 · 러너 발굴 · 토글 수 · 서버 공백', () => {
    const kr = parseDiscover(raw('discoverKr')).data;
    const us = parseDiscover(raw('discoverUs')).data;
    expect(kr.market).toBe('KR');
    expect(us.market).toBe('US');
    expect(kr.counts).toEqual(us.counts);
    // 표시 스캔은 두 시장 모두 퇴역(국장 = 구 Python 스캔 동결본) — 스캔 행·깔때기·면 없이 사유, 후보는 러너 발굴 블록.
    for (const d of [kr, us]) {
      expect(d.scan).toBeNull();
      expect(d.rows).toBeNull();
      expect(d.facets).toBeNull();
      expect(d.rows_blank_reason).toContain('러너 발굴');
      expect(d.gaps.map((g) => g.field)).toEqual(expect.arrayContaining(['scan']));
    }
    expect(kr.counts.KR).toEqual({ scan: null, runner: 3 });
    expect(kr.runner.runtime_source.status).toBe('READY');
    expect(kr.runner.rows?.find((c) => c.symbol === '005930')?.state).toBe('SCENARIO_READY');
    expect(us.runner.rows?.map((c) => c.symbol)).toEqual(['AAPL']);
    expect(us.core.status).toBe('PRESENT');
    expect(kr.core.status).toBe('MISSING');
    expect(kr.core.rows).toBeNull();
    // P-09 의 60일 일봉·밸류에이션·최근 이벤트는 칸마다 ui.symbol_quick.v1 이 채운다 — 후보 모델은 더 공백으로 선언하지 않는다.
    for (const d of [kr, us]) expect(d.gaps.map((g) => g.field).filter((f) => f.startsWith('compare_'))).toEqual([]);
    expect(kr.row_defects).toEqual([]);
  });

  it('관심종목 · 검색식 — 퇴역 생산자는 null + 사유, 미장 영수증은 사유', () => {
    // 관심종목 목록은 퇴역 생산자(구 Python) — 행·건수 null + 사유(러너 후보가 어디 있는지), 구획 상태도 퇴역.
    const w = parseWatchlist(raw('watchlist')).data;
    expect(w.rows).toBeNull();
    expect(w.counts).toBeNull();
    expect(w.rows_blank_reason).toContain('러너 블록');
    expect(w.state.health).toBe('RETIRED_PRODUCER');
    const s = parseScreener(raw('screener')).data;
    // 국장 검색식 영수증도 퇴역 스캔의 산출물 — null + 사유.
    expect(s.markets.KR.receipts).toBeNull();
    expect(s.markets.KR.receipts_blank_reason).toContain('구 Python 국장 표시 스캔');
    expect(s.markets.US.receipts).toBeNull();
    expect(s.markets.US.receipts_blank_reason).toBeTruthy();
    expect(s.markets.US.factor_screen?.rows.length).toBe(2);
  });

  it('꿀종목 4조건 = 서버 커널 판정 그대로 · 등급 없음은 null · 미장 스냅샷 없음은 사유', () => {
    const s = parseScreener(raw('screener')).data;
    const g = s.markets.KR.hidden_gem!;
    expect(g.decision_date).toBe('2026-09-23');
    expect(g.counts.undecided).toBe(1);
    expect(g.rows[0]).toMatchObject({ code: '005930', grade: null, met: 1 });
    expect(g.rows[0].conditions.catalyst.verdict).toBe('MET');
    expect(g.rows[0].conditions.chart.notes[0]).toContain('러너가 완료 일봉으로 판정');
    expect(g.open_rulings.length).toBe(7);
    expect(g.unsupported.map(([k]) => k)).toEqual(['holdings']);
    expect(s.markets.US.hidden_gem).toBeNull();
    expect(s.markets.US.hidden_gem_blank_reason).toContain('ingest_acc_inputs --market US');
  });

  it('WS 주제 이름 = 서버 topic', () => {
    expect(topicForWs('discover_kr')).toBe('discoverKr');
    expect(topicForWs('discover_us')).toBe('discoverUs');
    expect(topicForWs('watchlist')).toBe('watchlist');
    expect(topicForWs('screener')).toBe('screener');
  });
});

describe('가드는 계약 밖 값을 거부하고, 행 결함은 그 행만 뺀다', () => {
  // (스캔 행의 러너 조인 결함 가드 — 스캔 행을 내는 생산자가 퇴역해 골든에 행이 없다. 가드 코드는 그대로.)

  it('시장이 KR·US 밖이면 모델 오류', () => {
    const r = raw('discoverUs');
    r.data.market = 'JP';
    expect(contractPath(() => parseDiscover(r))).toBe('$.data.market');
  });

  it('스캔 원천이 없으면 rows null 그대로(빈 목록으로 바꾸지 않음)', () => {
    const r = raw('discoverKr');
    r.data.rows = null;
    r.data.facets = null;
    expect(parseDiscover(r).data.rows).toBeNull();
  });
});

describe('화면 계산 — 값을 만들지 않는다', () => {
  // 순수 화면 함수의 단위 시험 — 스캔 행을 내던 생산자가 퇴역해 골든에 행이 없어, 형식이 맞는 행을 여기서 만든다.
  const scanRow = (over: Partial<ScanRow>): ScanRow => ({
    display_rank: null, rank: null, symbol: null, name: null, market: 'KR', sector: null, board: null, grade: null,
    scores: { context: null, swing: null, intraday: null }, scan_strategy: null, scan_strategies: [], entry_strategy: null,
    playbook: null, candidate_types: [], candidate_origin: null, style: null, sector_rs_flag: null, key_levels: null,
    do_not_chase_above: null, current_price: null, current_price_asof: null, current_price_stale: null, current_price_basis: null,
    current_price_date: null, industry: null, reference_price: { value: null, basis: 'SCAN_PRICE', as_of: null }, change: null,
    level_distance_atr: null, thesis: null, invalidation: [], match: null, missing_capabilities: [], risk_flags: [],
    candidate_id: null, scan_run_id: null, watchlisted: null, runner: null, blank_reason: null,
    ...over,
  });
  const grade = (g: string) => ({ grade: g, axes_hit: [], axes_missing: [], basis: null });
  const rows = (): ScanRow[] => [
    scanRow({ display_rank: 1, symbol: '005930', grade: grade('B'), scan_strategy: 'PULLBACK_TREND', match: { status: 'VALID', outcomes: [] }, scores: { context: 88.2, swing: null, intraday: null } }),
    scanRow({ display_rank: 2, symbol: '000660', grade: grade('B'), scan_strategy: 'PULLBACK_TREND', match: { status: 'UNSUPPORTED', outcomes: [] } }),
    scanRow({ display_rank: 3, symbol: '035720', grade: grade('C'), scan_strategy: 'BREAKOUT', match: { status: 'VALID', outcomes: [] } }),
    scanRow({ display_rank: 4, symbol: '123456', scan_strategy: 'BREAKOUT', scores: { context: 70, swing: null, intraday: null } }),
  ];

  it('가상 스크롤: 보이는 행 + 위아래 여유만 그린다(218행 → 30행 안쪽)', () => {
    const w = virtualWindow(0, 600, 60, 218, 8);
    expect(w).toEqual({ start: 0, end: 19, offset: 0, total: 218 * 60 });
    const mid = virtualWindow(6000, 600, 60, 218, 8);
    expect(mid.start).toBe(92);
    expect(mid.end - mid.start).toBeLessThanOrEqual(30);
    expect(mid.offset).toBe(92 * 60);
    // 범위를 넘은 스크롤·빈 목록에도 창은 목록 안.
    const past = virtualWindow(1e9, 600, 60, 25, 8);
    expect(past.end).toBe(25);
    expect(virtualWindow(0, 600, 60, 0, 8)).toEqual({ start: 0, end: 0, offset: 0, total: 0 });
  });

  it('면 필터: 순서를 지키며 빼기만 하고, 같은 칩을 다시 누르면 풀린다', () => {
    const all = rows();
    const sel = toggleFacet({}, 'grade', 'B');
    const kept = filterRows(all, sel, 'KR');
    expect(kept.every((r) => r.grade?.grade === 'B')).toBe(true);
    expect(kept.map((r) => r.display_rank)).toEqual(all.filter((r) => r.grade?.grade === 'B').map((r) => r.display_rank));
    expect(filterRows(all, toggleFacet(sel, 'grade', 'B'), 'KR')).toEqual(all);
    // 값 없음(null)도 고를 수 있다.
    expect(filterRows(all, toggleFacet({}, 'grade', null), 'KR').every((r) => r.grade?.grade == null)).toBe(true);
  });

  it('드롭다운: 한 칸에 코드 하나(값 없음 포함), 전체로 되돌리면 그 칸은 거르지 않는다', () => {
    const all = rows();
    const sel = setFacet({}, 'scan_strategy', all[0].scan_strategy);
    const kept = filterRows(all, sel, 'KR');
    expect(kept.length).toBeGreaterThan(0);
    expect(kept.every((r) => r.scan_strategy === all[0].scan_strategy)).toBe(true);
    expect(filterRows(all, setFacet(sel, 'scan_strategy', undefined), 'KR')).toEqual(all);
    const status = all[0].match?.status ?? null;
    expect(filterRows(all, setFacet({}, 'match_status', status), 'KR').every((r) => (r.match?.status ?? null) === status)).toBe(true);
  });

  it('목록 칸: 등급+점수 한 칸 · 변화율은 서버 % 그대로(없으면 사유와 "—")', () => {
    for (const r of rows()) {
      expect(gradeScoreText(r)).toBe(`${r.grade?.grade ?? '—'} ${r.scores.context === null ? '—' : r.scores.context.toFixed(1)}`);
    }
    expect(pctText(null)).toBe('—');
    expect(pctText(7.9231)).toBe('+7.92%');
    expect(pctText(-0.5)).toBe('−0.50%');
  });

  it('비교 바구니: 최대 3, 같은 행은 빼기', () => {
    const keys = rows().slice(0, 4).map(rowKey);
    let basket: string[] = [];
    for (const k of keys) basket = toggleCompare(basket, k);
    expect(basket).toEqual(keys.slice(0, COMPARE_MAX));
    expect(toggleCompare(basket, keys[1])).toEqual([keys[0], keys[2]]);
  });
});
