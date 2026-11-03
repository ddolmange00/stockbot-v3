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
      // 러너 기록 세대 29부터 미진입 기록 · 결정 테이프를 저장하지 않는다 — 모델에 그 칸이 없다.
      expect('no_trade' in d).toBe(false);
      expect('tape' in d).toBe(false);
      expect(d.waiting?.length).toBe(1);
      expect(d.positions?.length).toBe(1);
      expect(d.defects).toEqual([]);
      // 러너가 게시하지 않는 값은 서버가 공백으로 선언한다(화면이 만들지 않는다). 현재가·평가 손익은 세대 10부터
      // 러너 표시 평가(`current`·`valuation`)라 공백에서 빠졌다.
      // FIX-1025 공백 정리: 생산자가 없는 칸의 안내 문장(entry_band·sleeve_performance·watchdog)은 공백에 싣지 않는다 — 그리지 않는다.
      expect(d.gaps.map((g) => g.field)).not.toContain('entry_band');
      expect(d.gaps.map((g) => g.field)).not.toContain('sleeve_performance');
      expect(d.gaps.map((g) => g.field)).not.toContain('current_price');
      // DESK-1101-RUN P0-9: 목록 줄 = 누구 · 단계 · 진입선까지 거리 — 기준가 · 시나리오 · 평가 · 논지는 서랍(요청 때)의 것.
      expect(d.waiting?.[0].distance).not.toBeNull();
      const wire = raw(id).data;
      for (const gone of ['scenario', 'current', 'decision', 'order']) expect(gone in wire.waiting[0], gone).toBe(false);
      for (const gone of ['valuation', 'thesis', 'sidecar', 'management', 'zone', 'lines']) expect(gone in wire.positions[0], gone).toBe(false);
      // 2026-10-08 러너 진실 블록: 리스크 예산 · 오늘 실현 손익 · 논지가 공백에서 빠지고 값으로 온다.
      expect(d.gaps.map((g) => g.field)).not.toContain('risk_budget_used');
      expect(d.gaps.map((g) => g.field)).not.toContain('today_realized_pnl');
      expect(d.risk_budget?.currency).toBe(currency);
      expect(d.risk_budget?.basis).toBe('FROZEN_INITIAL_1R');
      expect(d.risk_budget?.reference.heat_warning_use).toBe('DISPLAY_ONLY');
      expect(d.risk_budget?.by_position).toHaveLength(1);
      // 10-28: 오늘 실현은 계좌 손익 묶음(`pnl`, 손익 화면과 같은 원장 재생)의 값.
      expect(d.pnl?.realized_today.sells).toBe(0);
      expect(d.pnl?.realized_today.amount).not.toBeNull(); // 매도 없는 날 = "0"(빈칸 아님)
      expect(d.pnl?.realized_today.label).toBe('오늘 실현');
      expect(d.positions?.[0].qty).not.toBe('');
    }
    // 골든의 sidecar = 러너가 쓴 ManageMemory(픽스처가 소유자 타입으로 만든 기록) — 논지는 그 기록 그대로, 포지션 서랍(P-03)이 싣는다.
    const lot = parseRuntimeAuto(raw('runtimeAutoKr')).data.positions?.[0];
    const drawer = parseRuntimeDetail('position', structuredClone(fixtureRuntime('a', { kind: 'position', id: lot?.position_id ?? '' })));
    if (drawer.schema !== 'ui.runtime_position.v1') throw new Error(drawer.schema);
    expect(drawer.data.position.thesis?.memory?.stage).toBe('INITIAL_RISK');
    expect(drawer.data.position.thesis?.memory?.entry_structure_lo).toBe('960');
  });

  it('계좌 · 시스템 · 요청 때 읽는 세 모델', () => {
    expect(parseRuntimeAccount(raw('runtimeAccountKr')).data.fills?.length).toBe(1);
    expect(parseRuntimeAccount(raw('runtimeAccountUs')).data.fills).toEqual([]);
    expect(parseRuntimeAccount(raw('runtimeAccountKr')).data.unexecuted_orders).toEqual([]);
    const health = parseRuntimeHealth(raw('runtimeSystem')).data;
    expect(health.services.map((s) => s.service)).toEqual(['STOCK_EXECD', 'STOCK_RUNTIME', 'STOCK_SURFACE']);
    expect(health.gaps.map((g) => g.field)).toContain('collector');
    const requests: RuntimeRequest[] = [
      { kind: 'lane', market: 'KR', lane: 'CLOSED', offset: 0, limit: 50 },
      { kind: 'candidate', id: 'KR:005930:W01@1.0.0:base-1:DAYS:1' },
      { kind: 'position', id: 'KR-ACCT-1:lot-kr-1' },
    ];
    for (const req of requests) {
      const golden = fixtureRuntime('a', req);
      expect(golden, req.kind).not.toBeNull();
      expect(parseRuntimeDetail(req.kind, structuredClone(golden)).schema).toMatch(/^ui\.runtime_/);
    }
  });

  it('계좌 손익 묶음(10-28) — 칸 이름 · 정의는 서버 글자, 모르는 값은 null + 사유(0 아님)', () => {
    for (const key of ['runtimeAccountKr', 'runtimeAccountUs'] as const) {
      const p = parseRuntimeAccount(raw(key)).data.pnl;
      expect(p, key).not.toBeNull();
      expect(p?.realized_today.label).toBe('오늘 실현');
      expect(p?.realized_since_opening.label).toBe('누적 실현');
      expect(p?.unrealized.label).toBe('평가손익');
      expect(p?.since_opening.base_label).toBe('개설 기준(증권사 개설 기록)');
      // 이 골든에는 증권사 잔고가 없다 — 평가손익 · 총평가금액은 빈칸 + 사유.
      expect(p?.unrealized.amount).toBeNull();
      expect(p?.unrealized.blank_reason).toBeTruthy();
      expect(p?.total_eval.amount).toBeNull();
      expect(p?.realized_today.amount).not.toBeNull();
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
    unread.data.pnl.realized_today = { ...unread.data.pnl.realized_today, amount: null, sells: null, blank_reason: '주문 실행 기록 없음' };
    const tr = parseRuntimeAuto(unread).data.pnl?.realized_today;
    expect(tr?.amount).toBeNull();
    expect(tr?.blank_reason).toBe('주문 실행 기록 없음');
    // 묶음 형식이 어긋나면 모델은 살리고 묶음만 null + 사유.
    const broken = raw('runtimeAutoKr');
    broken.data.pnl.realized_today.amount = 12;
    const bd = parseRuntimeAuto(broken).data;
    expect(bd.pnl).toBeNull();
    expect(bd.pnl_blank_reason).toContain('계좌 손익 묶음 형식 오류');
    const gate = raw('runtimeAutoKr');
    gate.data.risk_budget.reference.heat_warning_use = 'BLOCK_ENTRY';
    expect(contractPath(() => parseRuntimeAuto(gate))).toBe('$.data.risk_budget.reference.heat_warning_use');
    const old = raw('runtimeAutoKr');
    delete old.data.risk_budget;
    delete old.data.pnl;
    const d = parseRuntimeAuto(old).data;
    expect([d.risk_budget, d.pnl]).toEqual([null, null]);
    expect(d.pnl_blank_reason).toContain('옛 서버');
    // 논지 = 포지션 서랍(P-03)의 칸 — 옛 서버(칸 없음)는 null.
    const lotId = (raw('runtimeAutoKr').data.positions[0] as Loose).position_id as string;
    const drawer = (): Loose => structuredClone(fixtureRuntime('a', { kind: 'position', id: lotId })) as Loose;
    const thesisOf = (r: Loose) => {
      const env = parseRuntimeDetail('position', r);
      if (env.schema !== 'ui.runtime_position.v1') throw new Error(env.schema);
      return env.data.position.thesis;
    };
    const oldDrawer = drawer();
    delete oldDrawer.data.position.thesis;
    expect(thesisOf(oldDrawer)).toBeNull();
    // 관리 기록이 읽히면 그대로(단계·주시 레벨·후보 상태), 화면이 덧붙이지 않는다.
    const read = drawer();
    read.data.position.thesis = {
      basis: 'MANAGE_MEMORY',
      blank_reason: null,
      memory: { stage: 'TP1_LOCKED', starter: false, sessions_seen: 4, bars_held: 4, entry_date: '2023-11-10', high_water: '75000', atr_at_entry: '1500', target_at_entry: '80000', entry_structure_lo: '70000', below_streak: 0, risk_anchor: '71000', focus: [{ kind: 'HARD_STOP', level: '71000', since: null }], x_confirm: null, x_not_ready: null, x_exit: null, ladder_wait_sessions: null, working_exits: [], contradicted: false },
      scenario: { candidate_id: 'KR:005930:W01@1.0.0:base-1:DAYS:1', state: 'SCENARIO_READY', entry_state: null, terminal_reason: null, ended_at: null, scenario_revision: 2, pinned_revision: 1, blank_reason: null },
    };
    const th = thesisOf(read);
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

describe('주소 · 드로어 키', () => {
  it('요청 주소는 id 의 : 와 @ 를 인코딩한다', () => {
    expect(runtimePath({ kind: 'candidate', id: 'KR:005930:W01@1.0.0:base-1:DAYS:1' })).toBe(
      '/api/v1/runtime/candidate?id=KR%3A005930%3AW01%401.0.0%3Abase-1%3ADAYS%3A1',
    );
  });

  it('러너 드로어는 주소(?d=)로 복원된다 — 후보 id 의 : 를 포함해서', () => {
    for (const content of [
      { type: 'runtimeCandidate', id: 'KR:005930:W01@1.0.0:base-1:DAYS:1' },
      { type: 'runtimePosition', id: 'KR-ACCT-1:lot-kr-1' },
      { type: 'runtimeLane', market: 'US', lane: 'SCENARIO_READY:WATCH' },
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
    expect(s.find((x) => x.key === 'SCENARIO_READY:WATCH')?.label).toBe('대기');
    // 종결 사유가 늘면(LOT_CLOSED 2026-10-13) 골든·어휘와 함께 늘어난다 — 숫자를 박지 않는다.
    expect(s.filter((x) => x.terminal)).toHaveLength(TERMINAL_REASONS.length);
  });

  it('깔때기 = 서버 단계·기준 그대로(2026-09-29)', () => {
    const d = parseRuntimeAuto(raw('runtimeAutoKr')).data;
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
    // 포지션 서랍(P-03)의 로트 — 자동매매 목록 줄은 가격을 싣지 않는다(DESK-1101-RUN P0-9).
    const id = parseRuntimeAuto(raw('runtimeAutoKr')).data.positions?.[0].position_id ?? '';
    const env = parseRuntimeDetail('position', structuredClone(fixtureRuntime('a', { kind: 'position', id })));
    if (env.schema !== 'ui.runtime_position.v1') throw new Error(env.schema);
    const p = env.data.position;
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

describe('ui.runtime_account.v1 broker_book — 계좌 = 증권사 그대로(FIX-1025 E5)', () => {
  const book = (over: Loose = {}): Loose => ({
    account_id: 'KR_PAPER',
    currency: 'KRW',
    cash: {
      deposit: '1000000',
      orderable_cash: '900000',
      total_eval: null,
      total_eval_blank_reason: { code: 'UNJUDGEABLE', text: '미장 총평가금액은 비워 둠 — 통화 미확인(0 이 아님)', input: 'x', quality: '통화 미확인' },
      total_eval_as_of: '2026-10-25T06:00:00Z',
      as_of: '2026-10-25T06:00:00Z',
      quality: 'HEALTHY',
      source_tr: 'VTTC8434R',
      usable_now: true,
      blank_reason: null,
    },
    cash_blank_reason: null,
    holdings: [
      { symbol: '005930', name: '삼성전자', qty: 10, orderable_qty: null, orderable_qty_blank_reason: '증권사 잔고 응답이 이 종목의 주문가능수량 를 적지 않음', avg_price: '61000', price: '62000', purchase_amount: '610000', eval_amount: '620000', pnl: '10000', pnl_rate_pct: '1.64' },
    ],
    holdings_blank_reason: null,
    holdings_as_of: '2026-10-25T06:00:00Z',
    holdings_source_tr: 'VTTC8434R',
    day: { fees_today: '150', buy_amount_today: '610000', sell_amount_today: null, sell_amount_today_blank_reason: '집행기가 싣지 않음' },
    venue_state: 'ENABLED',
    file: null,
    file_blank_reason: '없음',
    ...over,
  });

  it('증권사 값은 글자 그대로 · 빈 칸은 null + 그 칸의 사유(0 아님)', () => {
    const env = raw('runtimeAccountKr');
    env.data.broker_book = book();
    env.data.broker_book_blank_reason = null;
    const b = parseRuntimeAccount(env).data.broker_book!;
    expect(b.cash?.deposit).toBe('1000000');
    expect(b.cash?.total_eval).toBeNull();
    expect(b.cash?.total_eval_blank_reason).toContain('통화 미확인');
    expect(b.holdings?.[0]).toMatchObject({ symbol: '005930', qty: 10, orderable_qty: null, pnl_rate_pct: '1.64' });
    expect(b.holdings?.[0].why.orderable_qty).toContain('주문가능수량');
    expect(b.day).toMatchObject({ fees_today: '150', sell_amount_today: null });
    expect(b.day.why.sell_amount_today).toBe('집행기가 싣지 않음');
  });

  it('옛 서버(블록 없음) · 빈 블록 · 형식 어긋남 — 계좌 모델은 살리고 사유', () => {
    const old = raw('runtimeAccountKr');
    delete old.data.broker_book;
    delete old.data.broker_book_blank_reason;
    expect(parseRuntimeAccount(old).data.broker_book_blank_reason).toContain('옛 서버');
    const empty = raw('runtimeAccountKr');
    empty.data.broker_book = null;
    empty.data.broker_book_blank_reason = '집행기 모의 거래처 상태 없음';
    expect(parseRuntimeAccount(empty).data).toMatchObject({ broker_book: null, broker_book_blank_reason: '집행기 모의 거래처 상태 없음' });
    const bad = raw('runtimeAccountKr');
    bad.data.broker_book = book({ day: null });
    bad.data.broker_book_blank_reason = null;
    const d = parseRuntimeAccount(bad).data;
    expect(d.broker_book).toBeNull();
    expect(d.broker_book_blank_reason).toContain('형식이 어긋남');
  });
});

describe('계좌 기록의 체결 없이 끝난 주문(10-28) — 상태별 수, 행 아님', () => {
  it('서버 수를 그대로 받고 · 그 전 서버(칸 없음)는 null · 모르는 상태는 계약 불일치', () => {
    const env = raw('runtimeAccountKr');
    env.data.unexecuted_orders = [{ state: 'REJECTED', count: 244, last_at: '2026-10-28T00:02:32.000000Z' }];
    expect(parseRuntimeAccount(env).data.unexecuted_orders).toEqual([{ state: 'REJECTED', count: 244, last_at: '2026-10-28T00:02:32.000000Z' }]);
    delete env.data.unexecuted_orders;
    expect(parseRuntimeAccount(env).data.unexecuted_orders).toBeNull();
    env.data.unexecuted_orders = [{ state: 'FILLED', count: 1, last_at: null }];
    expect(() => parseRuntimeAccount(env)).toThrow(ContractError);
  });
});
