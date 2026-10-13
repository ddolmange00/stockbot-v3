/**
 * §16 러너 원천 가드 · 화면 계산.
 * 입력은 손으로 쓴 예제가 아니라 Rust 생산자 골든(rust/stock-host/tests/fixtures/runtime/golden — 실제 쓰기 경로로 채운 상태 폴더를
 * 읽기 전용 어댑터로 읽은 값)이다. 생산자 출력이 계약에서 벗어나면 여기서 먼저 깨진다.
 */
import { describe, expect, it } from 'vitest';
import { GOLDEN_RUNNER_RUST, fixtureRuntime, fixtureTopic } from '../fixtures/index';
import { contentFromDrawerKey, drawerKey } from '../shell/overlay.svelte';
import { decimalText, ladder, stations, untilText } from '../pages/auto/view';
import { ContractError, parseSafety } from './contracts';
import { RUNTIME_TOPICS, topicForWs } from './protocol';
import {
  CANDIDATE_STATES,
  ENTRY_STATES,
  NO_TRADE_REASONS,
  TERMINAL_REASONS,
  parseRuntimeAccount,
  parseRuntimeAuto,
  parseRuntimeDetail,
  parseRuntimeHealth,
  runtimePath,
  type RuntimeRequest,
} from './runtime';

// eslint 없는 테스트 전용 느슨한 모양 — 골든 복사본을 고쳐 가드가 거부하는지 본다.
type Loose = Record<string, any>;

const raw = (id: (typeof RUNTIME_TOPICS)[number]): Loose => structuredClone(fixtureTopic('a', id)) as Loose;

function contractPath(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof ContractError) return e.path;
    throw e;
  }
  throw new Error('ContractError 가 나지 않음');
}

// 세대 숫자는 여기 적지 않는다: 골든의 `expected_generation` 은 생산자(Rust `RUNTIME_SCHEMA_VERSION` ·
// `EXECUTION_SCHEMA_VERSION`)가 실어 보낸 값이고, 세대가 오르면 골든만 다시 만든다(13 → 14 때 하드코딩이 깨진 일의 재발 방지).
function expectedGeneration(db: string): number {
  const row = parseRuntimeHealth(raw('runtimeSystem')).data.generations.find((g) => g.db === db);
  if (!row) throw new Error(`runtime_system 골든에 ${db} 세대 행 없음`);
  return row.expected_generation;
}

describe('생산자 골든은 §16 가드를 통과한다(두 시장 같은 깊이)', () => {
  it('자동매매 국장·미장 — 원천 RUNTIME · 세대 = 생산자 상수 · 레인은 커널 어휘 순서 · 자본은 그 시장 계좌만', () => {
    for (const [id, market, currency] of [
      ['runtimeAutoKr', 'KR', 'KRW'],
      ['runtimeAutoUs', 'US', 'USD'],
    ] as const) {
      const d = parseRuntimeAuto(raw(id)).data;
      expect(d.market).toBe(market);
      expect(d.runtime_source.kind).toBe('RUNTIME');
      expect(d.runtime_source.status).toBe('READY');
      const { runtime, execution } = d.runtime_source.deployments[0];
      expect(runtime.expected_generation).toBe(expectedGeneration('runtime.sqlite'));
      expect(execution.expected_generation).toBe(expectedGeneration('execution.sqlite'));
      expect(runtime.generation).toBe(runtime.expected_generation);
      expect(execution.generation).toBe(execution.expected_generation);
      expect(d.account?.currency).toBe(currency);
      expect(d.lanes?.open.map((l) => l.state)).toEqual(['DISCOVERED', 'OBSERVING', ...ENTRY_STATES.map(() => 'SCENARIO_READY')]);
      expect(d.lanes?.closed.map((l) => l.terminal_reason)).toEqual([...TERMINAL_REASONS]);
      expect(d.no_trade?.counts.map((c) => c.reason)).toEqual([...NO_TRADE_REASONS]);
      expect(d.waiting?.length).toBe(1);
      expect(d.positions?.length).toBe(1);
      expect(d.defects).toEqual([]);
      // 러너가 게시하지 않는 값은 서버가 공백으로 선언한다(화면이 만들지 않는다). 현재가·평가 손익은 세대 10부터
      // 러너 표시 평가(`current`·`valuation`)라 공백에서 빠졌다.
      expect(d.gaps.map((g) => g.field)).toEqual(expect.arrayContaining(['entry_band', 'sleeve_performance']));
      expect(d.gaps.map((g) => g.field)).not.toContain('current_price');
      expect(d.waiting?.[0].current).not.toBeNull();
      // 2026-10-08 러너 진실 블록: 리스크 예산 · 오늘 실현 손익 · 논지가 공백에서 빠지고 값으로 온다.
      expect(d.gaps.map((g) => g.field)).not.toContain('risk_budget_used');
      expect(d.gaps.map((g) => g.field)).not.toContain('today_realized_pnl');
      expect(d.risk_budget?.currency).toBe(currency);
      expect(d.risk_budget?.basis).toBe('FROZEN_INITIAL_1R');
      expect(d.risk_budget?.reference.heat_warning_use).toBe('DISPLAY_ONLY');
      expect(d.risk_budget?.by_position).toHaveLength(1);
      expect(d.today_realized?.sells).toBe(0);
      expect(d.today_realized?.amount).not.toBeNull(); // 매도 없는 날 = "0"(빈칸 아님)
      // 골든의 sidecar = 러너가 쓴 ManageMemory(픽스처가 소유자 타입으로 만든 기록) — 논지는 그 기록 그대로.
      expect(d.positions?.[0].thesis?.memory?.stage).toBe(market === 'KR' ? 'INITIAL_RISK' : 'TP1_LOCKED');
      expect(d.positions?.[0].thesis?.memory?.entry_structure_lo).toBe(market === 'KR' ? '960' : '40500');
    }
  });

  it('계좌 · 시스템 · 요청 때 읽는 네 모델', () => {
    expect(parseRuntimeAccount(raw('runtimeAccountKr')).data.fills?.length).toBe(1);
    expect(parseRuntimeAccount(raw('runtimeAccountUs')).data.fills).toEqual([]);
    const health = parseRuntimeHealth(raw('runtimeSystem')).data;
    expect(health.services.map((s) => s.service)).toEqual(['STOCK_EXECD', 'STOCK_RUNTIME', 'STOCK_SURFACE']);
    expect(health.gaps.map((g) => g.field)).toContain('collector');
    const requests: RuntimeRequest[] = [
      { kind: 'lane', market: 'KR', lane: 'CLOSED', offset: 0, limit: 50 },
      { kind: 'candidate', id: 'KR:005930:W01@1.0.0:base-1:DAYS:1' },
      { kind: 'position', id: 'KR-ACCT-1:lot-kr-1' },
      { kind: 'noTrade', market: 'US', reason: null, date: null, offset: 0, limit: 50 },
    ];
    for (const req of requests) {
      const golden = fixtureRuntime('a', req);
      expect(golden, req.kind).not.toBeNull();
      expect(parseRuntimeDetail(req.kind, structuredClone(golden)).schema).toMatch(/^ui\.runtime_/);
    }
  });

  it('주제 topic 이름 = 서버 hub 의 이름(runtime_auto_kr · … · runtime_system)', () => {
    expect(topicForWs('runtime_auto_kr')).toBe('runtimeAutoKr');
    expect(topicForWs('runtime_account_us')).toBe('runtimeAccountUs');
    expect(topicForWs('runtime_system')).toBe('runtimeSystem');
  });
});

describe('모르는 값은 null 로 남는다(0·빈 목록으로 바꾸지 않음)', () => {
  it('NOT_READY 의 구획 = null + 사유 — 가드는 그대로 둔다', () => {
    const r = raw('runtimeAutoKr');
    r.data.runtime_source.status = 'NOT_READY';
    r.data.runtime_source.blank_reason = 'runtime.sqlite 세대 8 — 이 표면은 세대 9 만 읽음';
    for (const key of ['lanes', 'waiting', 'observing', 'no_trade', 'positions', 'account']) r.data[key] = null;
    const d = parseRuntimeAuto(r).data;
    expect(d.lanes).toBeNull();
    expect(d.waiting).toBeNull();
    expect(d.positions).toBeNull();
    expect(d.account).toBeNull();
  });

  it('원천 종류가 RUNTIME 이 아니거나 금액이 숫자로 오면 계약 불일치', () => {
    const wrongKind = raw('runtimeAutoUs');
    wrongKind.data.runtime_source.kind = 'LEGACY_IMPORT';
    expect(contractPath(() => parseRuntimeAuto(wrongKind))).toBe('$.data.runtime_source.kind');
    const numeric = raw('runtimeAccountKr');
    numeric.data.account.cash = 9969950;
    expect(contractPath(() => parseRuntimeAccount(numeric))).toBe('$.data.account.cash');
    const noGaps = raw('runtimeAutoKr');
    delete noGaps.data.gaps;
    expect(contractPath(() => parseRuntimeAuto(noGaps))).toBe('$.data.gaps');
  });

  it('러너 진실 블록 — 못 읽은 실현 손익은 null(0 아님), heat 기준선을 판정으로 보내면 거부, 옛 서버는 null', () => {
    const unread = raw('runtimeAutoKr');
    unread.data.today_realized = { ...unread.data.today_realized, amount: null, sells: null, unapplied: null, blank_reason: '주문 실행 기록 없음' };
    const tr = parseRuntimeAuto(unread).data.today_realized;
    expect(tr?.amount).toBeNull();
    expect(tr?.blank_reason).toBe('주문 실행 기록 없음');
    const gate = raw('runtimeAutoKr');
    gate.data.risk_budget.reference.heat_warning_use = 'BLOCK_ENTRY';
    expect(contractPath(() => parseRuntimeAuto(gate))).toBe('$.data.risk_budget.reference.heat_warning_use');
    const old = raw('runtimeAutoKr');
    delete old.data.risk_budget;
    delete old.data.today_realized;
    delete old.data.positions[0].thesis;
    const d = parseRuntimeAuto(old).data;
    expect([d.risk_budget, d.today_realized, d.positions?.[0].thesis]).toEqual([null, null, null]);
    // 관리 기록이 읽히면 그대로(단계·주시 레벨·후보 상태), 화면이 덧붙이지 않는다.
    const read = raw('runtimeAutoKr');
    read.data.positions[0].thesis = {
      basis: 'MANAGE_MEMORY',
      blank_reason: null,
      memory: { stage: 'TP1_LOCKED', starter: false, sessions_seen: 4, bars_held: 4, entry_date: '2023-11-10', high_water: '75000', atr_at_entry: '1500', target_at_entry: '80000', entry_structure_lo: '70000', below_streak: 0, risk_anchor: '71000', focus: [{ kind: 'HARD_STOP', level: '71000', since: null }], x_confirm: null, x_not_ready: null, x_exit: null, ladder_wait_sessions: null, working_exits: [], contradicted: false },
      scenario: { candidate_id: 'KR:005930:W01@1.0.0:base-1:DAYS:1', state: 'SCENARIO_READY', entry_state: null, terminal_reason: null, ended_at: null, scenario_revision: 2, pinned_revision: 1, blank_reason: null },
    };
    const th = parseRuntimeAuto(read).data.positions?.[0].thesis;
    expect(th?.memory?.stage).toBe('TP1_LOCKED');
    expect(th?.memory?.focus).toEqual([{ kind: 'HARD_STOP', level: '71000', since: null }]);
    expect([th?.scenario?.scenario_revision, th?.scenario?.pinned_revision]).toEqual([2, 1]);
  });

  it('계약 밖 상태의 행 하나는 그 행만 빠지고 사유가 남는다', () => {
    const r = raw('runtimeAutoKr');
    r.data.waiting.push({ ...r.data.waiting[0], candidate_id: 'bad', state: 'WATCHING' });
    const d = parseRuntimeAuto(r).data;
    expect(d.waiting?.map((w) => w.candidate_id)).not.toContain('bad');
    expect(d.defects).toHaveLength(1);
    expect(d.defects[0].id).toBe('bad');
    expect(CANDIDATE_STATES).not.toContain('WATCHING');
  });
});

describe('ui.safety.v1 runner — Rust 러너 판정', () => {
  it('Rust 러너 블록(골든)은 원천·수명 상태·배포별 판정을 싣고, legacy 골든은 원천 없음(null)', () => {
    const legacy = structuredClone(fixtureTopic('a', 'safety')) as Loose;
    expect(parseSafety(legacy).data.runner?.source).toBeNull();
    const rust = structuredClone(fixtureTopic('a', 'safety')) as Loose;
    rust.data.runner = structuredClone(GOLDEN_RUNNER_RUST);
    const runner = parseSafety(rust).data.runner;
    expect(runner?.source).toBe('RUST_RUNTIME');
    expect(runner?.alive).toBe(true);
    expect(runner?.watchdog_verdict).toBeNull();
    expect(runner?.deployments).toHaveLength(1);
  });
});

describe('결정 근거(decision_evidence) — 러너가 결정 링크에 남긴 것을 그대로', () => {
  const CANDIDATE: RuntimeRequest = { kind: 'candidate', id: 'KR:005930:W01@1.0.0:base-1:DAYS:1' };
  const POSITION: RuntimeRequest = { kind: 'position', id: 'KR-ACCT-1:lot-kr-1' };
  const golden = (req: RuntimeRequest): Loose => structuredClone(fixtureRuntime('a', req)) as Loose;
  const evidenceOf = (req: RuntimeRequest, value: Loose = golden(req)) => {
    const env = parseRuntimeDetail(req.kind, value);
    if (env.schema !== 'ui.runtime_candidate.v1' && env.schema !== 'ui.runtime_position.v1') throw new Error(env.schema);
    return env.data.decision_evidence;
  };

  it('계좌(실행 장소)별 묶음 · 최신 순 · 표지는 값이 아니라 상태 · 시장 기록은 루트에만', () => {
    const ev = evidenceOf(CANDIDATE);
    expect(ev.groups.map((g) => [g.account_id, g.venue_kind])).toEqual([['KR-ACCT-1', 'SHADOW']]);
    const links = ev.groups[0].links;
    expect(links.map((l) => l.engine_delivery_seq)).toEqual([7, 6, 5, 4, 3, 2, 1]);
    const capital = links.find((l) => l.kind === 'CAPITAL_DECISION');
    expect(capital?.numbers?.find((n) => n.label === 'final_mult')).toMatchObject({ value: '1.080000', state: null, subject: null });
    expect(capital?.numbers?.find((n) => n.label === 'overheat_mult_not_ready')).toMatchObject({ state: 'NOT_READY', subject: 'overheat_mult' });
    expect(capital?.numbers?.find((n) => n.label === 'vi_unobserved')).toMatchObject({ state: 'UNOBSERVED', subject: 'vi' });
    // 원핫 label 은 범주, `_absent_<사유>` 표지는 사유를 단 상태 — 값이 아니다.
    expect(capital?.numbers?.find((n) => n.label === 'regime_sideways')).toMatchObject({ category: 'SIDEWAYS', subject: 'regime', state: null });
    expect(capital?.numbers?.find((n) => n.label === 'supports_absent_no_key_levels')).toMatchObject({ state: 'ABSENT', subject: 'supports', reason: 'NO_KEY_LEVELS' });
    expect(capital?.numbers?.find((n) => n.label === 'realized_vol_annual_pct')).toMatchObject({ value: '10.0000', state: null, category: null });
    expect(capital?.market_fact_ids).toBeNull();
    const root = links[links.length - 1];
    expect(root.root).toBe(true);
    expect(root.market_fact_ids).toHaveLength(1);
    expect(ev.gaps.map((g) => g.field)).toEqual(['axis_inputs_before', 'session_activity', 'vi_state', 'fact_values']);
    // 포지션 = 그 진입의 결정 트리(나중 시나리오 개정은 빠짐).
    expect(evidenceOf(POSITION).groups[0].links.map((l) => l.kind)).toEqual([
      'ENTRY_PM_INTENT',
      'ORDER_INTENT',
      'CAPITAL_DECISION',
      'ENTRY_PM_INTENT',
      'SCENARIO_REVISION',
      'CANDIDATE_TRANSITION',
    ]);
  });

  it('항목을 못 읽은 링크는 numbers null + 결함 그대로(빈 목록으로 바꾸지 않음) · 계약 밖 표지 상태는 거부', () => {
    const broken = golden(CANDIDATE);
    const link = broken.data.decision_evidence.groups[0].links[0];
    link.numbers = null;
    link.defects = ['item_json 을 결정 항목으로 읽지 못함 — x'];
    const read = evidenceOf(CANDIDATE, broken).groups[0].links[0];
    expect(read.numbers).toBeNull();
    expect(read.defects).toEqual(['item_json 을 결정 항목으로 읽지 못함 — x']);

    const odd = golden(CANDIDATE);
    const capital = odd.data.decision_evidence.groups[0].links.find((l: Loose) => l.kind === 'CAPITAL_DECISION');
    capital.numbers.find((n: Loose) => n.label === 'vi_unobserved').state = 'MAYBE';
    expect(contractPath(() => evidenceOf(CANDIDATE, odd))).toMatch(/decision_evidence\.groups\[0\]\.links\[\d+\]\.numbers\[\d+\]\.state$/);

    // 옛 서버(reason·category 키 없음) = null — 짐작하지 않는다.
    const old = golden(CANDIDATE);
    const oldCapital = old.data.decision_evidence.groups[0].links.find((l: Loose) => l.kind === 'CAPITAL_DECISION');
    for (const n of oldCapital.numbers) {
      delete n.reason;
      delete n.category;
    }
    const read2 = evidenceOf(CANDIDATE, old).groups[0].links.find((l) => l.kind === 'CAPITAL_DECISION');
    expect(read2?.numbers?.every((n) => n.reason === null && n.category === null)).toBe(true);
  });
});

describe('주소 · 드로어 키', () => {
  it('요청 주소는 id 의 : 와 @ 를 인코딩한다', () => {
    expect(runtimePath({ kind: 'candidate', id: 'KR:005930:W01@1.0.0:base-1:DAYS:1' })).toBe(
      '/api/v1/runtime/candidate?id=KR%3A005930%3AW01%401.0.0%3Abase-1%3ADAYS%3A1',
    );
    expect(runtimePath({ kind: 'noTrade', market: 'KR', reason: 'CAPITAL_DENY', date: '2026-09-28', offset: 50, limit: 50 })).toBe(
      '/api/v1/runtime/no-trade?market=KR&reason=CAPITAL_DENY&date=2026-09-28&offset=50&limit=50',
    );
  });

  it('러너 드로어는 주소(?d=)로 복원된다 — 후보 id 의 : 를 포함해서', () => {
    for (const content of [
      { type: 'runtimeCandidate', id: 'KR:005930:W01@1.0.0:base-1:DAYS:1' },
      { type: 'runtimePosition', id: 'KR-ACCT-1:lot-kr-1' },
      { type: 'runtimeLane', market: 'US', lane: 'SCENARIO_READY:WATCH' },
      { type: 'runtimeNoTrade', market: 'KR', reason: null },
      { type: 'runtimeNoTrade', market: 'US', reason: 'DATA_NOT_READY' },
    ] as const) {
      const key = drawerKey(content);
      expect(key).not.toBeNull();
      expect(contentFromDrawerKey(key as string)).toEqual(content);
    }
    expect(contentFromDrawerKey('rl:JP:CLOSED')).toBeNull();
  });
});

describe('화면 계산 — 표기와 배치만', () => {
  it('10진 문자열은 자릿수만 구분한다(반올림·부동소수 변환 없음)', () => {
    expect(decimalText('20000000')).toBe('20,000,000');
    expect(decimalText('-15000.25')).toBe('−15,000.25');
    expect(decimalText('0.000001')).toBe('0.000001');
    expect(decimalText('123456789012345678.99')).toBe('123,456,789,012,345,678.99');
  });

  it('노선도 역 = 서버 순서 그대로(열린 7 + 종결 = 종결 사유 수), 이름만 사전', () => {
    const lanes = parseRuntimeAuto(raw('runtimeAutoKr')).data.lanes;
    if (!lanes) throw new Error('lanes');
    const s = stations(lanes);
    expect(s.map((x) => x.key)).toEqual([
      'DISCOVERED',
      'OBSERVING',
      ...ENTRY_STATES.map((e) => `SCENARIO_READY:${e}`),
      ...TERMINAL_REASONS.map((t) => `CLOSED:${t}`),
    ]);
    expect(s.find((x) => x.key === 'SCENARIO_READY:WATCH')?.label).toBe('진입 감시');
    // 종결 사유가 늘면(LOT_CLOSED 2026-10-13) 골든·어휘와 함께 늘어난다 — 숫자를 박지 않는다.
    expect(s.filter((x) => x.terminal)).toHaveLength(TERMINAL_REASONS.length);
  });

  it('미진입 = 후보별 마지막 판정 · 날짜별 사유 수, 깔때기 = 서버 단계·기준 그대로(2026-09-29)', () => {
    const d = parseRuntimeAuto(raw('runtimeAutoKr')).data;
    const nt = d.no_trade;
    if (!nt) throw new Error('no_trade');
    expect(nt.by_candidate.map((r) => [r.symbol, r.reasons, r.verdicts, r.open, r.state])).toEqual([['005930', ['ENTRY_NOT_TRIGGERED'], 1, true, 'SCENARIO_READY']]);
    expect(nt.by_date[0].reasons.filter((r) => r.count > 0)).toEqual([{ reason: 'ENTRY_NOT_TRIGGERED', count: 1 }]);
    expect(nt.window_days).toBe(32);
    expect(d.funnel?.stages.map((s) => [s.stage, s.basis])).toEqual([
      ['CANDIDATES', 'OPEN_NOW'],
      ['SCENARIO_READY', 'OPEN_NOW'],
      ['ARMED', 'OPEN_NOW'],
      ['TRIGGERED', 'OPEN_NOW'],
      ['ORDERS_WAITING', 'OPEN_NOW'],
      ['ORDERS_TODAY', 'TODAY'],
      ['FILLS_TODAY', 'TODAY'],
    ]);
  });

  it('가격 사다리 = 포지션이 가진 가격만, 위치는 최소·최대 사이 비율', () => {
    const p = parseRuntimeAuto(raw('runtimeAutoKr')).data.positions?.[0];
    if (!p) throw new Error('position');
    const marks = ladder(p);
    expect(marks.map((m) => m.key)).toEqual(['initial_stop', 'stop', 'avg']);
    expect(marks.find((m) => m.key === 'avg')?.pos).toBe(1);
    expect(marks.find((m) => m.key === 'stop')?.pos).toBe(0);
  });

  it('만료까지 = 받은 만료 시각 − 지금(지난 만료는 판정하지 않고 "지남"만)', () => {
    const at = Date.parse('2026-09-28T01:00:00Z');
    expect(untilText('2026-09-28T03:30:00Z', at)).toBe('2시간 30분 남음');
    expect(untilText('2026-09-27T00:00:00Z', at)).toBe('만료 시각 지남');
    expect(untilText(null, at)).toBe('—');
  });
});
