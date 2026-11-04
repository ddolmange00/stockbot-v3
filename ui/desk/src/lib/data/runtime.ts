/**
 * plan/UI.md §16 러너 원천 조회 모델 v1(`source.kind = "RUNTIME"`) — 타입과 런타임 가드.
 *
 * 규칙(§14·§15 가드와 같다)
 * - §16 에 적힌 필드만 통과시키고 모르는 필드는 버린다. 값을 모르면 백엔드가 `null` + 같은 객체(또는 형제 키 `*_blank_reason`)의
 *   사유를 보낸다 — 가드는 null 을 0·빈 목록으로 바꾸지 않는다(NOT_READY 의 구획은 null 이다).
 * - 금액·가격·수량은 서버가 원 정수·scale 을 10진 문자열로 보낸다(`"20000000"`, `"15000.25"`) — 가드는 형식만 보고 숫자로
 *   바꾸지 않는다(부동소수 반올림 없음). 표시는 format.ts `decimalText`.
 * - 러너 문서 원문(관리 메모 `sidecar` · 경보 증거 · 사다리)은 형식 미정 — JSON 그대로, 화면은 구조 렌더러로만.
 * - 생산자 행을 그대로 넘기는 목록은 행마다 검사해 결함 행만 뺀다(`lenientList` — 행 하나가 모델 전체를 깨지 않게).
 */
import {
  blankReasonRequired,
  boolOrNull,
  date,
  dateOrNull,
  fail,
  has,
  intOrNull,
  jsonObjectOrNull,
  lenientList,
  list,
  listCut,
  listFocus,
  looseId,
  nullableObj,
  num,
  numOrNull,
  obj,
  oneOf,
  oneOfOrNull,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  time,
  timeOrNull,
  type Envelope,
  type JsonObject,
  type ListCut,
  type ListFocus,
  type Obj,
  type RowDefect,
} from './guard';
import { reasonSentence } from './reason';
import { parseAccountPnl, parsePnlRow, type AccountPnl, type PnlHolding } from './accountPnl';
import { parseScoreCard, type ScoreCard } from './scoreCard';
import { parseLotLines, type LotLines } from './lotLines';
import { parseCandidateGradeOpt, parseCause, type CandidateGrade, type ReasonCause } from './candidateGrade';
import {
  parseAccountValuation,
  parseCombined,
  parseDistance,
  parseExecutionMode,
  parseFx,
  parseHeartbeat,
  parseLotValuation,
  parseMark,
  type AccountValuation,
  type CombinedBlock,
  type DistanceBlock,
  type ExecutionModeBlock,
  type FxBlock,
  type HeartbeatRow,
  type LotValuation,
  type MarkBlock,
} from './valuation';
import { parseHoldingEvents, type HoldingEventsEnvelope } from './holdingEvents';
import { parseRuntimeGates, type GatesEnvelope } from './runtimeGates';
import { parsePortfolioRisk, type PortfolioRiskEnvelope } from './portfolioRisk';
import { parseRuntimePnl, type PnlEnvelope } from './runtimePnl';
import { parseScenarioBoard, type ScenarioBoardEnvelope } from './scenarioBoard';
import { parseAiSelection, parseAiSelectionDetail, type AiSelectionDetailEnvelope, type AiSelectionEnvelope } from './aiSelection';
import { parseAiMeasure, parseAiSpend, type AiMeasureEnvelope, type AiSpendEnvelope } from './aiGateOutcome';
import { parseStrategies, type StrategiesEnvelope } from './strategies';

export const RUNTIME_SCHEMA = {
  auto: 'ui.runtime_auto.v1',
  account: 'ui.runtime_account.v1',
  health: 'ui.runtime_health.v1',
  lane: 'ui.runtime_lane.v1',
  candidate: 'ui.runtime_candidate.v1',
  position: 'ui.runtime_position.v1',
  /** §18 자동매매 · 포트폴리오(요청 때 읽음). */
  portfolio: 'ui.runtime_portfolio.v1',
  /** 러너 보유 종목에 걸린 일정(STR-9 — 요청 때 읽음, `holdingEvents.ts`). */
  holdingEvents: 'ui.runtime_holding_events.v1',
  /** 러너 게이트 미리보기 지금(정합 5 — 요청 때 읽음, `runtimeGates.ts`). */
  gates: 'ui.runtime_gates.v1',
  /** DESK-1018 C3 포트 위험(섹터 노출 · 베타 · 상관 · 오늘 손익 — 요청 때 읽음, `portfolioRisk.ts`). */
  portfolioRisk: 'ui.portfolio_risk.v1',
  /** DESK-1018 C7 시나리오 보드(열린 시나리오·로트 전부 — 요청 때 읽음, `scenarioBoard.ts`). */
  scenarioBoard: 'ui.scenario_board.v1',
  /** 계좌 손익 — 일 · 주 · 월 · 개설 이후 · 곡선(요청 때 읽음, `runtimePnl.ts` — 정민님 2026-10-27 수익 탭). */
  pnl: 'ui.runtime_pnl.v1',
  /** 자동매매 › 후보 — 세션 후보와 AI 최종 선정 · 한 후보의 검수(요청 때 읽음, `aiSelection.ts` — DESK-1101 §5-4). */
  aiSelection: 'ui.ai_selection.v1',
  aiSelectionDetail: 'ui.ai_selection_detail.v1',
  /** 자동매매 › 수익 'AI 관문 성과' — AI 선정 판정의 3 · 5 · 10세션 성과(요청 때 읽음, `aiGateOutcome.ts` — DESK-1101 §4-9). */
  aiMeasure: 'ui.ai_measure.v1',
  /** 시스템 › 상태 — AI 선정 오늘 · 이번 달 사용액과 시장별 마지막 실행(요청 때 읽음, `aiGateOutcome.ts` — §4-12). */
  aiSpend: 'ui.ai_spend.v1',
  /** 자동매매 › 전략 — 배포된 패키지 · 규칙 문장 · 전략별 보유(요청 때 읽음, `strategies.ts` — DESK-1101 §5-7). */
  strategies: 'ui.strategies.v1',
} as const;

export const MARKETS = ['KR', 'US'] as const;
export type RuntimeMarket = (typeof MARKETS)[number];

/** 커널 어휘(§16 — 서버가 이 순서로 싣는다. 화면은 순서를 바꾸지 않는다). */
export const CANDIDATE_STATES = ['DISCOVERED', 'OBSERVING', 'SCENARIO_READY', 'CLOSED'] as const;
export const ENTRY_STATES = ['WATCH', 'ARMED', 'TRIGGERED', 'ORDER_PENDING', 'ACTIVE'] as const;
export const TERMINAL_REASONS = ['HORIZON_EXPIRED', 'STRUCTURE_LOST', 'EVIDENCE_STALE', 'THESIS_INVALIDATED', 'GRADE_DEMOTED', 'SUPERSEDED', 'LOT_CLOSED'] as const;
export const NO_TRADE_REASONS = [
  'DATA_NOT_READY',
  'FAMILY_MISMATCH',
  'ENTRY_NOT_TRIGGERED',
  'SAFETY_DENY',
  'CAPITAL_DENY',
  'LIQUIDITY_DENY',
  'EXPIRED',
  'COMPETING_OPPORTUNITY',
  'THESIS_INVALIDATED',
] as const;
export const SOURCE_STATUSES = ['READY', 'NOT_READY', 'NOT_CONFIGURED'] as const;
const FILE_STATUSES = ['OK', 'MISSING', 'UNREADABLE', 'STALE'] as const;

export type CandidateState = (typeof CANDIDATE_STATES)[number];
export type EntryStateCode = (typeof ENTRY_STATES)[number];
export type TerminalReason = (typeof TERMINAL_REASONS)[number];
export type NoTradeReason = (typeof NO_TRADE_REASONS)[number];

// ─────────────────────────────── 공통 부품 ───────────────────────────────

const DECIMAL = /^-?\d+(?:\.\d+)?$/;

/** 서버 10진 문자열(금액·가격·수량). 숫자로 바꾸지 않는다. */
export function decimal(value: unknown, path: string): string {
  const s = str(value, path);
  if (!DECIMAL.test(s)) fail(path, '10진 문자열', value);
  return s;
}

export function decimalOrNull(value: unknown, path: string): string | null {
  if (value === null) return null;
  return decimal(value, path);
}

function strList(value: unknown, path: string): string[] {
  return list(value, path, (v, p) => str(v, p));
}

export interface RuntimeDb {
  status: (typeof FILE_STATUSES)[number];
  generation: number | null;
  expected_generation: number;
  blank_reason: string | null;
}

export interface RuntimeDeployment {
  state_dir: string;
  markets: string[];
  runtime: RuntimeDb;
  execution: RuntimeDb;
}

/** 공통 머리 — 원천 종류 · as-of · 읽은 세대(§16). */
export interface RuntimeSource {
  kind: 'RUNTIME';
  status: (typeof SOURCE_STATUSES)[number];
  blank_reason: string | null;
  as_of: string | null;
  as_of_basis: string;
  as_of_blank_reason: string | null;
  deployments: RuntimeDeployment[];
}

function parseDb(value: unknown, path: string): RuntimeDb {
  const o = obj(value, path);
  return {
    status: oneOf(has(o, 'status', path), `${path}.status`, FILE_STATUSES),
    generation: intOrNull(has(o, 'generation', path), `${path}.generation`),
    expected_generation: num(has(o, 'expected_generation', path), `${path}.expected_generation`),
    blank_reason: blankReasonRequired(o, path),
  };
}

export function parseRuntimeSource(value: unknown, path: string): RuntimeSource {
  const o = obj(value, path);
  const kind = has(o, 'kind', path);
  if (kind !== 'RUNTIME') fail(`${path}.kind`, '"RUNTIME"', kind);
  return {
    kind: 'RUNTIME',
    status: oneOf(has(o, 'status', path), `${path}.status`, SOURCE_STATUSES),
    blank_reason: blankReasonRequired(o, path),
    as_of: timeOrNull(has(o, 'as_of', path), `${path}.as_of`),
    as_of_basis: str(has(o, 'as_of_basis', path), `${path}.as_of_basis`),
    as_of_blank_reason: strOrNull(has(o, 'as_of_blank_reason', path), `${path}.as_of_blank_reason`),
    deployments: list(has(o, 'deployments', path), `${path}.deployments`, (d, p) => {
      const dO = obj(d, p);
      return {
        state_dir: str(has(dO, 'state_dir', p), `${p}.state_dir`),
        markets: strList(has(dO, 'markets', p), `${p}.markets`),
        runtime: parseDb(has(dO, 'runtime', p), `${p}.runtime`),
        execution: parseDb(has(dO, 'execution', p), `${p}.execution`),
      };
    }),
  };
}

/** 계약 공백(서버가 선언 — 화면이 만들지 않는다). */
export interface Gap {
  field: string;
  reason: string;
}

function parseGaps(value: unknown, path: string): Gap[] {
  return list(value, path, (g, p) => {
    const o = obj(g, p);
    return { field: str(has(o, 'field', p), `${p}.field`), reason: str(has(o, 'reason', p), `${p}.reason`) };
  });
}

/** 서버가 소유 타입으로 읽지 못해 뺀 행(러너 DB 행 결함). */
export interface ServerDefect {
  table: string;
  key: string;
  reason: string;
}

function parseServerDefects(value: unknown, path: string): ServerDefect[] {
  return list(value, path, (d, p) => {
    const o = obj(d, p);
    return {
      table: str(has(o, 'table', p), `${p}.table`),
      key: str(has(o, 'key', p), `${p}.key`),
      reason: str(has(o, 'reason', p), `${p}.reason`),
    };
  });
}

// ─────────────────────────────── 행 ───────────────────────────────

export interface RuntimeAccount {
  account_id: string;
  currency: string;
  scale: number;
  opening: string;
  cash: string;
  reserved: string;
  deployed: string;
  open_fee_basis: string;
  accrued_fee: string;
  realized_pnl: string;
  revision: number;
}

export function parseAccount(value: unknown, path: string): RuntimeAccount | null {
  return nullableObj(value, path, (o, p) => ({
    account_id: str(has(o, 'account_id', p), `${p}.account_id`),
    currency: str(has(o, 'currency', p), `${p}.currency`),
    scale: num(has(o, 'scale', p), `${p}.scale`),
    opening: decimal(has(o, 'opening', p), `${p}.opening`),
    cash: decimal(has(o, 'cash', p), `${p}.cash`),
    reserved: decimal(has(o, 'reserved', p), `${p}.reserved`),
    deployed: decimal(has(o, 'deployed', p), `${p}.deployed`),
    open_fee_basis: decimal(has(o, 'open_fee_basis', p), `${p}.open_fee_basis`),
    accrued_fee: decimal(has(o, 'accrued_fee', p), `${p}.accrued_fee`),
    realized_pnl: decimal(has(o, 'realized_pnl', p), `${p}.realized_pnl`),
    revision: num(has(o, 'revision', p), `${p}.revision`),
  }));
}

export interface RuntimeControl {
  /** 러너 자신의 판독(§22 `ControlView`) — UNREADABLE 이면 값들은 null 이고 러너는 킬이 켜진 것으로 취급한다. */
  state: 'ABSENT' | 'CLEAR' | 'ENGAGED' | 'UNREADABLE' | null;
  kill: { engaged: boolean | null; reason: string | null; actor: string | null; engaged_at: string | null };
  paused: boolean | null;
  reconcile_requested: boolean | null;
  revision: number | null;
  updated_at: string | null;
  blank_reason: string | null;
}

function parseControl(value: unknown, path: string): RuntimeControl | null {
  return nullableObj(value, path, (o, p) => {
    const k = obj(has(o, 'kill', p), `${p}.kill`);
    const kp = `${p}.kill`;
    return {
      state: oneOfOrNull(opt(o, 'state'), `${p}.state`, ['ABSENT', 'CLEAR', 'ENGAGED', 'UNREADABLE'] as const),
      kill: {
        engaged: boolOrNull(has(k, 'engaged', kp), `${kp}.engaged`),
        reason: strOrNull(has(k, 'reason', kp), `${kp}.reason`),
        actor: strOrNull(has(k, 'actor', kp), `${kp}.actor`),
        engaged_at: timeOrNull(has(k, 'engaged_at', kp), `${kp}.engaged_at`),
      },
      paused: boolOrNull(has(o, 'paused', p), `${p}.paused`),
      reconcile_requested: boolOrNull(has(o, 'reconcile_requested', p), `${p}.reconcile_requested`),
      revision: intOrNull(has(o, 'revision', p), `${p}.revision`),
      updated_at: timeOrNull(has(o, 'updated_at', p), `${p}.updated_at`),
      blank_reason: blankReasonRequired(o, p),
    };
  });
}

export interface Scenario {
  scenario_id: string;
  revision: number;
  entry: string;
  /** 하드 손절 H(X/H 모형) 또는 그 시나리오의 손절. */
  stop: string | null;
  target: string | null;
  /** 무효선 X — 시나리오가 얼린 구조 레벨(STRATEGY §4-1, X/H 모형이면 `stop` 은 H). 옛 서버·X 없는 모형이면 null. */
  structure_floor: string | null;
  wait_label: string;
  expiry_at: string | null;
  market_sentence: string;
  entry_opportunities: string[];
  invalidation: { kind: string; spec: string }[];
  policy_version: string;
}

export interface CandidateRow {
  candidate_id: string;
  instrument_id: string;
  market: string | null;
  symbol: string | null;
  name: string | null;
  strategy_id: string;
  strategy_version: string;
  structural_scope: string;
  horizon: string;
  discovery_axis: string;
  state: CandidateState;
  entry_state: EntryStateCode | null;
  revision: number;
  created_at: string | null;
  observing_at: string | null;
  ready_at: string | null;
  last_step_at: string | null;
  decision: { at: string | null; read: string } | null;
  last_why_not: string | null;
  order: { intent_id: string; at: string | null } | null;
  family: { family: string; at: string | null } | null;
  scenario: Scenario | null;
  terminal_reason: TerminalReason | null;
  ended_at: string | null;
  blank_reason: string | null;
  /** 러너 기준가(세대 10 표시 평가) — 옛 모델이면 null. */
  current: MarkBlock | null;
  /** 시나리오 진입·손절·목표까지 러너 기준가로 잰 거리 — 옛 모델이면 null. */
  distance: DistanceBlock | null;
  /** STR-32 §2 플레이북(PB-PULL · PB-BRK …) — 러너가 아직 내지 않으면 null(옛 서버 포함, 화면은 계약 공백). */
  playbook: string | null;
}

export function parseCandidateRow(value: unknown, path: string): CandidateRow {
  const o = obj(value, path);
  return {
    candidate_id: str(has(o, 'candidate_id', path), `${path}.candidate_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    market: strOrNull(has(o, 'market', path), `${path}.market`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    strategy_id: str(has(o, 'strategy_id', path), `${path}.strategy_id`),
    strategy_version: str(has(o, 'strategy_version', path), `${path}.strategy_version`),
    structural_scope: str(has(o, 'structural_scope', path), `${path}.structural_scope`),
    horizon: str(has(o, 'horizon', path), `${path}.horizon`),
    discovery_axis: str(has(o, 'discovery_axis', path), `${path}.discovery_axis`),
    state: oneOf(has(o, 'state', path), `${path}.state`, CANDIDATE_STATES),
    entry_state: oneOfOrNull(has(o, 'entry_state', path), `${path}.entry_state`, ENTRY_STATES),
    revision: num(has(o, 'revision', path), `${path}.revision`),
    created_at: timeOrNull(has(o, 'created_at', path), `${path}.created_at`),
    observing_at: timeOrNull(has(o, 'observing_at', path), `${path}.observing_at`),
    ready_at: timeOrNull(has(o, 'ready_at', path), `${path}.ready_at`),
    last_step_at: timeOrNull(has(o, 'last_step_at', path), `${path}.last_step_at`),
    decision: nullableObj(has(o, 'decision', path), `${path}.decision`, (d, p) => ({
      at: timeOrNull(has(d, 'at', p), `${p}.at`),
      read: str(has(d, 'read', p), `${p}.read`),
    })),
    last_why_not: strOrNull(has(o, 'last_why_not', path), `${path}.last_why_not`),
    order: nullableObj(has(o, 'order', path), `${path}.order`, (d, p) => ({
      intent_id: str(has(d, 'intent_id', p), `${p}.intent_id`),
      at: timeOrNull(has(d, 'at', p), `${p}.at`),
    })),
    family: nullableObj(has(o, 'family', path), `${path}.family`, (d, p) => ({
      family: str(has(d, 'family', p), `${p}.family`),
      at: timeOrNull(has(d, 'at', p), `${p}.at`),
    })),
    scenario: nullableObj(has(o, 'scenario', path), `${path}.scenario`, (s, p) => ({
      scenario_id: str(has(s, 'scenario_id', p), `${p}.scenario_id`),
      revision: num(has(s, 'revision', p), `${p}.revision`),
      entry: decimal(has(s, 'entry', p), `${p}.entry`),
      stop: decimalOrNull(has(s, 'stop', p), `${p}.stop`),
      target: decimalOrNull(has(s, 'target', p), `${p}.target`),
      structure_floor: decimalOrNull(opt(s, 'structure_floor'), `${p}.structure_floor`),
      wait_label: str(has(s, 'wait_label', p), `${p}.wait_label`),
      expiry_at: timeOrNull(has(s, 'expiry_at', p), `${p}.expiry_at`),
      market_sentence: str(has(s, 'market_sentence', p), `${p}.market_sentence`),
      entry_opportunities: strList(has(s, 'entry_opportunities', p), `${p}.entry_opportunities`),
      invalidation: list(has(s, 'invalidation', p), `${p}.invalidation`, (i, ip) => {
        const io = obj(i, ip);
        return { kind: str(has(io, 'kind', ip), `${ip}.kind`), spec: str(has(io, 'spec', ip), `${ip}.spec`) };
      }),
      policy_version: str(has(s, 'policy_version', p), `${p}.policy_version`),
    })),
    terminal_reason: oneOfOrNull(has(o, 'terminal_reason', path), `${path}.terminal_reason`, TERMINAL_REASONS),
    ended_at: timeOrNull(has(o, 'ended_at', path), `${path}.ended_at`),
    blank_reason: blankReasonRequired(o, path),
    current: parseMark(opt(o, 'current'), `${path}.current`),
    distance: parseDistance(opt(o, 'distance'), `${path}.distance`),
    playbook: strOrNull(opt(o, 'playbook'), `${path}.playbook`),
  };
}

export interface PositionRow {
  position_id: string;
  account_id: string;
  lot_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  strategy: string;
  package_version: string;
  scenario_id: string;
  scenario_revision: number;
  entry_decision_id: string;
  qty: string;
  avg_price: string;
  cost_basis: string;
  stop: string | null;
  initial_stop: string | null;
  /** FLOW-1018 §1-7 TP1 guard(리듀서) — 절반 몫의 손절선. TP1 전 · Waived · Deferred = null + 사유. 옛 서버 = null(사유도 없음). */
  tp1_guard: Tp1Guard | null;
  tp1_guard_blank_reason: string | null;
  /** 러너가 얼린 TP1 · TP2 선과 `pm.tp1` 상태(ManageMemory::tp_lines) — 체결 뒤 첫 판정 봉 전 = null + 사유. */
  tp_lines: TpLines | null;
  tp_lines_blank_reason: string | null;
  /**
   * 관리 프로필 · 강한 저항대 판단 · 단타 급등 · 장중 과열 봉 · 재매수 대기(FLOW-1018 §1-7 '프로필', 러너 `ManageMemory::profile_facts`,
   * 표시 전용 — 판단은 이 칸을 읽지 않는다). 옛 서버(칸 없음) = null · 사유 null, 기록을 못 읽음 = null + 사유.
   */
  management: Management | null;
  management_blank_reason: string | null;
  /**
   * T1.7 자본 행위 재기준 알림(manage_hold_record, 최신 먼저) — 사람의 익절선이 새 기준가로 옮겨졌거나 지워짐(`HUMAN_TP_REBASED`) ·
   * 값을 못 매겨 지운 관리 기억(`PM_REBASE_MEMORY_DROPPED`). 요청형 모델(P-03 · 포트폴리오)만 — 그 밖 · 옛 서버 = null.
   */
  rebase_notes: RebaseNote[] | null;
  rebase_notes_blank_reason: string | null;
  /** 로트가 진입 때 얼린 무효선 X(종가 기준) — 옛 서버·X 를 얼리지 않은 로트는 null(사유 = `x_blank_reason`). */
  x: string | null;
  x_blank_reason: string | null;
  /**
   * OVERHAUL-1103 O-27: 로트의 패키지가 이 시장에서 무효선 X 종가 이탈을 판정하는가 — false = 미장 T4 눌림·재시험 새 판(S03S 1.10.0 · S09 1.11.0 ·
   * S12 1.7.0 · S04R 1.9.0)의 미장 로트: 무효선 없음, 손절선 H 로만 나감(`x` 는 다리 바닥으로만 남음). 옛 서버 = null · 사유 null, 패키지를 못 읽음 = null + 사유.
   */
  x_close_break?: boolean | null;
  x_close_break_note?: string | null;
  x_close_break_blank_reason?: string | null;
  /** 실보유(수량 > 0, 서버 — 검수 G-07 ec eb0a278fa). 옛 서버면 null — 화면은 수량 0 으로만 가른다. */
  held: boolean | null;
  /** held = false 일 때 서버 문장(진입 대기 · 진입 매수 결과 미확인 …). */
  not_held_reason: string | null;
  initial_risk_1r: string;
  per_share_risk: string | null;
  mark: string | null;
  phase: string;
  sleeve: string;
  kill: string;
  protection_due_at: string | null;
  exit_orders: number;
  /** LIVE-12 — 리듀서가 이 로트에 반영한 기업행동(재기준) — 상태 `PROVISIONAL`(브로커 보유 수량 대기)·`CONFIRMED`. 옛 서버 = 빈 목록. */
  capital_actions: CapitalAction[];
  applied_cursor: number;
  row_version: number;
  updated_at: string | null;
  sidecar: JsonObject | null;
  blank_reason: string | null;
  /** P-03 만(요청 때 읽은 원문). */
  ladder: unknown;
  exit_order_list: unknown;
  fill_ledger: unknown;
  /** 러너 표시 평가(세대 10) — 평가액·평가 손익·R 배수. 옛 모델이면 null. */
  valuation: LotValuation | null;
  /** 러너 관리 기록(ManageMemory)과 이 로트를 연 후보 기록의 투영 — 옛 서버면 null. */
  thesis: Thesis | null;
  /**
   * §15 지금의 시나리오 개정(서버 — plan/UI.md §18): 존 기계 기록의 개정(`ZONE_MACHINE`), 기록이 아직 없으면 진입 핀의 개정
   * (`ENTRY_PIN`, `scenario_revision` 과 같음). 옛 서버 = null(칸 자체가 없음).
   */
  scenario_revision_now: number | null;
  scenario_revision_now_basis: 'ZONE_MACHINE' | 'ENTRY_PIN' | null;
  scenario_revision_now_blank_reason: string | null;
  /** §15 로트의 존 기계 기록(c2 SB-74 B) — 기록이 없으면 null + `zone_blank_reason`. */
  zone: PositionZone | null;
  zone_blank_reason: string | null;
  /** §15 최근 플레이북 손절 상향(러너 테이프) — 요청형 모델(P-03 · 포트폴리오)만, 자동매매 Z5 는 칸이 없다(null). */
  last_raise: LastRaise | null;
  last_raise_blank_reason: string | null;
  /** §15 진입을 크기 잡은 플레이북 점수카드(P-03 만 — 로트의 진입 결정 트리) — 없으면 null + 서버 사유. */
  score_card: ScoreCard | null;
  score_card_blank_reason: string | null;
  /** 로트의 줄(T2 계약 10-19 — 차수 · 손절 줄 · 익절 줄 · 무효 · 본절가 · 다 나가면). 그 전 서버는 null. */
  lines: LotLines | null;
  lines_blank_reason: string | null;
}

/** §15 존 기계의 띠 하나(af CONFLUENCE 사실 — id·세기는 사실이 실었을 때만). */
export interface ZoneBand {
  lo: string;
  hi: string;
  id: string | null;
  strength_milli: number | null;
  broke_at: string | null;
  broke_at_blank_reason: string | null;
}

/** §15 로트의 존 기계 기록(`ManageMemory::zone`) — 판정은 러너, 화면은 표시만. */
export interface PositionZone {
  rev: number;
  /** 지금의 무효선 X(돌파 뒤 = 돌파 띠 하단 − 버퍼). */
  x: string | null;
  /** X − 진입 쿠션 = 개정이 계획한 하드 손절(걸린 손절은 행의 `stop`). */
  h: string | null;
  support: ZoneBand | null;
  support_blank_reason: string | null;
  watch: ZoneBand | null;
  watch_blank_reason: string | null;
  last: ZoneBand | null;
  last_blank_reason: string | null;
  retested: boolean;
  pending_add: string | null;
  pending_add_blank_reason: string | null;
  m5_close_over_hi: boolean | null;
  /** 지켜보는 띠에 그 지켜보기가 시작된 뒤 닿았는가(거부 판정은 닿아야 한다, de A5). 옛 서버 = null(칸 없음). */
  touched: boolean | null;
  /** 행동 없이 기록만 한 마지막 존 사건의 코드(`zoneNoted` 사전) — 없으면 null + 서버 사유. */
  noted: string | null;
  noted_blank_reason: string | null;
  /** 로트의 최근 존 개정 링크(러너 테이프 `SCENARIO_REVISION`) — 진입 시나리오 그대로면 null + 서버 사유. */
  revision_link: string | null;
  revision_link_blank_reason: string | null;
}

/** §15 최근 플레이북 손절 상향 — 사유 코드(`pm_reason` 사전), 변형이 제안한 가격, 존 기계 상향이면 그 존. */
export interface LastRaise {
  code: string;
  decided_at: string | null;
  link_id: string;
  level: string | null;
  level_blank_reason: string | null;
  zone: { rev: string | null; lo: string | null; hi: string | null; x: string | null; m5_close_over_hi: boolean | null } | null;
}

// ── 러너 진실 블록(2026-10-08, plan/UI.md §16 · §18) ──

export interface RiskBudgetPosition {
  position_id: string;
  instrument_id: string;
  frozen_1r: string | null;
  committed_risk: string | null;
  at_stop_risk: string | null;
  blank_reason: string | null;
}

/** 리스크 예산 — 열린 로트의 동결 1R 합 ÷ 플래너 자본 기준(원가). heat 6% 는 표시 기준선(판정 아님). */
export interface RiskBudget {
  currency: string;
  basis: string;
  positions: number;
  positions_without_1r: number;
  used: string | null;
  used_bp: number | null;
  committed_risk: string | null;
  committed_risk_bp: number | null;
  at_stop_risk: string | null;
  at_stop_risk_bp: number | null;
  capital_base: string | null;
  capital_base_basis: string | null;
  reference: { per_name_1r_bp: number | null; per_name_1r_rule: string | null; heat_warning_bp: number | null; heat_warning_use: 'DISPLAY_ONLY'; source: string | null };
  by_position: RiskBudgetPosition[];
  blank_reason: string | null;
}

export function parseRiskBudget(value: unknown, path: string): RiskBudget | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const r = obj(has(o, 'reference', path), `${path}.reference`);
  const rp = `${path}.reference`;
  return {
    currency: str(has(o, 'currency', path), `${path}.currency`),
    basis: str(has(o, 'basis', path), `${path}.basis`),
    positions: num(has(o, 'positions', path), `${path}.positions`),
    positions_without_1r: num(has(o, 'positions_without_1r', path), `${path}.positions_without_1r`),
    used: decimalOrNull(has(o, 'used', path), `${path}.used`),
    used_bp: intOrNull(has(o, 'used_bp', path), `${path}.used_bp`),
    committed_risk: decimalOrNull(has(o, 'committed_risk', path), `${path}.committed_risk`),
    committed_risk_bp: intOrNull(has(o, 'committed_risk_bp', path), `${path}.committed_risk_bp`),
    at_stop_risk: decimalOrNull(has(o, 'at_stop_risk', path), `${path}.at_stop_risk`),
    at_stop_risk_bp: intOrNull(has(o, 'at_stop_risk_bp', path), `${path}.at_stop_risk_bp`),
    capital_base: decimalOrNull(has(o, 'capital_base', path), `${path}.capital_base`),
    capital_base_basis: strOrNull(opt(o, 'capital_base_basis'), `${path}.capital_base_basis`),
    reference: {
      per_name_1r_bp: intOrNull(opt(r, 'per_name_1r_bp'), `${rp}.per_name_1r_bp`),
      per_name_1r_rule: strOrNull(opt(r, 'per_name_1r_rule'), `${rp}.per_name_1r_rule`),
      heat_warning_bp: intOrNull(opt(r, 'heat_warning_bp'), `${rp}.heat_warning_bp`),
      // 기준선은 표시 전용 — 다른 용도가 오면 계약 위반으로 멈춘다(판정으로 쓰지 않는다).
      heat_warning_use: oneOf(has(r, 'heat_warning_use', rp), `${rp}.heat_warning_use`, ['DISPLAY_ONLY'] as const),
      source: strOrNull(opt(r, 'source'), `${rp}.source`),
    },
    by_position: list(has(o, 'by_position', path), `${path}.by_position`, (v, bp) => {
      const b = obj(v, bp);
      return {
        position_id: str(has(b, 'position_id', bp), `${bp}.position_id`),
        instrument_id: str(has(b, 'instrument_id', bp), `${bp}.instrument_id`),
        frozen_1r: decimalOrNull(opt(b, 'frozen_1r'), `${bp}.frozen_1r`),
        committed_risk: decimalOrNull(opt(b, 'committed_risk'), `${bp}.committed_risk`),
        at_stop_risk: decimalOrNull(opt(b, 'at_stop_risk'), `${bp}.at_stop_risk`),
        blank_reason: strOrNull(opt(b, 'blank_reason'), `${bp}.blank_reason`),
      };
    }),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
  };
}

/**
 * 계좌 손익 묶음(서버 `pnl`, 2026-10-28 — `accountPnl.ts`) — 형식이 어긋나도 모델은 살리고 묶음만 null + 사유. 옛 서버(칸 없음) = null +
 * 사유.
 */
export function parsePnlOf(o: Obj, path: string): { pnl: AccountPnl | null; pnl_blank_reason: string | null } {
  if (!Object.prototype.hasOwnProperty.call(o, 'pnl')) return { pnl: null, pnl_blank_reason: '서버가 계좌 손익 묶음을 싣지 않음 — 옛 서버' };
  const why = strOrNull(opt(o, 'pnl_blank_reason') ?? null, `${path}.pnl_blank_reason`);
  try {
    const pnl = parseAccountPnl(opt(o, 'pnl'), `${path}.pnl`);
    return { pnl, pnl_blank_reason: pnl === null ? (why ?? '계좌 손익 묶음 없음') : null };
  } catch (e) {
    return { pnl: null, pnl_blank_reason: `계좌 손익 묶음 형식 오류 — ${e instanceof Error ? e.message : String(e)}` };
  }
}

/** 로트의 기업행동 재기준 한 건(LIVE-12, 러너 리듀서 상태 그대로). */
export interface CapitalAction {
  action_id: string;
  revision: number;
  ex_date: string;
  qty_factor: string;
  price_factor: string;
  qty_before: string | null;
  expected_qty: string | null;
  fraction_rem: number | null;
  removed_cost: string | null;
  status: string;
  corrections: number;
}

function parseCapitalAction(v: unknown, p: string): CapitalAction {
  const o = obj(v, p);
  return {
    action_id: str(has(o, 'action_id', p), `${p}.action_id`),
    revision: num(has(o, 'revision', p), `${p}.revision`),
    ex_date: str(has(o, 'ex_date', p), `${p}.ex_date`),
    qty_factor: str(has(o, 'qty_factor', p), `${p}.qty_factor`),
    price_factor: str(has(o, 'price_factor', p), `${p}.price_factor`),
    qty_before: decimalOrNull(opt(o, 'qty_before'), `${p}.qty_before`),
    expected_qty: decimalOrNull(opt(o, 'expected_qty'), `${p}.expected_qty`),
    fraction_rem: intOrNull(opt(o, 'fraction_rem'), `${p}.fraction_rem`),
    removed_cost: decimalOrNull(opt(o, 'removed_cost'), `${p}.removed_cost`),
    status: str(has(o, 'status', p), `${p}.status`),
    corrections: num(has(o, 'corrections', p), `${p}.corrections`),
  };
}

export interface ThesisMemory {
  stage: string | null;
  starter: boolean | null;
  sessions_seen: number | null;
  bars_held: number | null;
  entry_date: string | null;
  high_water: string | null;
  atr_at_entry: string | null;
  target_at_entry: string | null;
  entry_structure_lo: string | null;
  below_streak: number | null;
  risk_anchor: string | null;
  focus: { kind: string; level: string | null; since: string | null }[];
  x_confirm: { date: string | null; closes_before: number | null; broken: boolean | null; price: string | null; actual_close: string | null } | null;
  x_not_ready: string | null;
  x_exit: string | null;
  ladder_wait_sessions: number | null;
  /** §4-1 재무장 — 사다리 leg 마다 보낸 거래일·취소로 끝난 시각(러너 관리 기록 그대로). 옛 서버 = 빈 목록. */
  ladder_legs: { intent_id: string; sent_on: string | null; ended_at: string | null }[];
  /** leg 를 두는 시한(시나리오 Horizon, 진입 때 고정). */
  ladder_horizon: string | null;
  /** 재무장이 끝난 사유 코드(`KILL` · `SCENARIO_CLOSED`) — 없으면 null. */
  rearm_off: string | null;
  /** LIVE-12 — 기업행동 반영 거절(경보), 반영 안 된 기업행동 의심 시작 시각. 옛 서버 = null. */
  ca_refused: boolean | null;
  ca_suspect_since: string | null;
  working_exits: unknown;
  contradicted: boolean | null;
}

export interface ThesisScenario {
  candidate_id: string;
  state: string | null;
  entry_state: string | null;
  terminal_reason: string | null;
  ended_at: string | null;
  scenario_revision: number | null;
  pinned_revision: number | null;
  blank_reason: string | null;
}

/** 로트의 논지 — 러너 관리 기록 그대로(판정을 새로 만들지 않음). memory null = sidecar 를 못 읽음(사유). */
export interface Thesis {
  memory: ThesisMemory | null;
  scenario: ThesisScenario | null;
  basis: string;
  blank_reason: string | null;
}

const boolish = (v: unknown, p: string): boolean | null => {
  if (v === null || v === undefined) return null;
  if (typeof v !== 'boolean') fail(p, 'boolean', v);
  return v;
};

export function parseThesis(value: unknown, path: string): Thesis | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const m = opt(o, 'memory');
  const sc = opt(o, 'scenario');
  const mp = `${path}.memory`;
  const sp = `${path}.scenario`;
  return {
    basis: str(has(o, 'basis', path), `${path}.basis`),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    memory:
      m === null
        ? null
        : (() => {
            const x = obj(m, mp);
            const xc = opt(x, 'x_confirm');
            return {
              stage: strOrNull(opt(x, 'stage'), `${mp}.stage`),
              starter: boolish(opt(x, 'starter'), `${mp}.starter`),
              sessions_seen: intOrNull(opt(x, 'sessions_seen'), `${mp}.sessions_seen`),
              bars_held: intOrNull(opt(x, 'bars_held'), `${mp}.bars_held`),
              entry_date: strOrNull(opt(x, 'entry_date'), `${mp}.entry_date`),
              high_water: decimalOrNull(opt(x, 'high_water'), `${mp}.high_water`),
              atr_at_entry: decimalOrNull(opt(x, 'atr_at_entry'), `${mp}.atr_at_entry`),
              target_at_entry: decimalOrNull(opt(x, 'target_at_entry'), `${mp}.target_at_entry`),
              entry_structure_lo: decimalOrNull(opt(x, 'entry_structure_lo'), `${mp}.entry_structure_lo`),
              below_streak: intOrNull(opt(x, 'below_streak'), `${mp}.below_streak`),
              risk_anchor: decimalOrNull(opt(x, 'risk_anchor'), `${mp}.risk_anchor`),
              focus: list(opt(x, 'focus') ?? [], `${mp}.focus`, (f, fp) => {
                const fo = obj(f, fp);
                return {
                  kind: str(has(fo, 'kind', fp), `${fp}.kind`),
                  level: decimalOrNull(opt(fo, 'level'), `${fp}.level`),
                  since: timeOrNull(opt(fo, 'since'), `${fp}.since`),
                };
              }),
              x_confirm:
                xc === null
                  ? null
                  : (() => {
                      const c = obj(xc, `${mp}.x_confirm`);
                      const cp = `${mp}.x_confirm`;
                      return {
                        date: strOrNull(opt(c, 'date'), `${cp}.date`),
                        closes_before: intOrNull(opt(c, 'closes_before'), `${cp}.closes_before`),
                        broken: boolish(opt(c, 'broken'), `${cp}.broken`),
                        price: decimalOrNull(opt(c, 'price'), `${cp}.price`),
                        actual_close: decimalOrNull(opt(c, 'actual_close'), `${cp}.actual_close`),
                      };
                    })(),
              x_not_ready: strOrNull(opt(x, 'x_not_ready'), `${mp}.x_not_ready`),
              x_exit: strOrNull(opt(x, 'x_exit'), `${mp}.x_exit`),
              ladder_wait_sessions: intOrNull(opt(x, 'ladder_wait_sessions'), `${mp}.ladder_wait_sessions`),
              ladder_legs: list(opt(x, 'ladder_legs') ?? [], `${mp}.ladder_legs`, (l, lp) => {
                const lo = obj(l, lp);
                return {
                  intent_id: str(has(lo, 'intent_id', lp), `${lp}.intent_id`),
                  sent_on: strOrNull(opt(lo, 'sent_on'), `${lp}.sent_on`),
                  ended_at: timeOrNull(opt(lo, 'ended_at'), `${lp}.ended_at`),
                };
              }),
              ladder_horizon: timeOrNull(opt(x, 'ladder_horizon'), `${mp}.ladder_horizon`),
              rearm_off: strOrNull(opt(x, 'rearm_off'), `${mp}.rearm_off`),
              ca_refused: boolish(opt(x, 'ca_refused'), `${mp}.ca_refused`),
              ca_suspect_since: timeOrNull(opt(x, 'ca_suspect_since'), `${mp}.ca_suspect_since`),
              working_exits: opt(x, 'working_exits'),
              contradicted: boolish(opt(x, 'contradicted'), `${mp}.contradicted`),
            };
          })(),
    scenario:
      sc === null
        ? null
        : (() => {
            const x = obj(sc, sp);
            return {
              candidate_id: str(has(x, 'candidate_id', sp), `${sp}.candidate_id`),
              state: strOrNull(opt(x, 'state'), `${sp}.state`),
              entry_state: strOrNull(opt(x, 'entry_state'), `${sp}.entry_state`),
              terminal_reason: strOrNull(opt(x, 'terminal_reason'), `${sp}.terminal_reason`),
              ended_at: timeOrNull(opt(x, 'ended_at'), `${sp}.ended_at`),
              scenario_revision: intOrNull(opt(x, 'scenario_revision'), `${sp}.scenario_revision`),
              pinned_revision: intOrNull(opt(x, 'pinned_revision'), `${sp}.pinned_revision`),
              blank_reason: strOrNull(opt(x, 'blank_reason'), `${sp}.blank_reason`),
            };
          })(),
  };
}

export function parseZoneBand(value: unknown, path: string): ZoneBand | null {
  return nullableObj(value, path, (o, p) => ({
    lo: decimal(has(o, 'lo', p), `${p}.lo`),
    hi: decimal(has(o, 'hi', p), `${p}.hi`),
    id: strOrNull(opt(o, 'id'), `${p}.id`),
    strength_milli: intOrNull(opt(o, 'strength_milli'), `${p}.strength_milli`),
    broke_at: timeOrNull(opt(o, 'broke_at'), `${p}.broke_at`),
    broke_at_blank_reason: strOrNull(opt(o, 'broke_at_blank_reason'), `${p}.broke_at_blank_reason`),
  }));
}

function parsePositionZone(value: unknown, path: string): PositionZone | null {
  return nullableObj(value, path, (o, p) => ({
    rev: num(has(o, 'rev', p), `${p}.rev`),
    x: decimalOrNull(opt(o, 'x'), `${p}.x`),
    h: decimalOrNull(opt(o, 'h'), `${p}.h`),
    support: parseZoneBand(opt(o, 'support'), `${p}.support`),
    support_blank_reason: strOrNull(opt(o, 'support_blank_reason'), `${p}.support_blank_reason`),
    watch: parseZoneBand(opt(o, 'watch'), `${p}.watch`),
    watch_blank_reason: strOrNull(opt(o, 'watch_blank_reason'), `${p}.watch_blank_reason`),
    last: parseZoneBand(opt(o, 'last'), `${p}.last`),
    last_blank_reason: strOrNull(opt(o, 'last_blank_reason'), `${p}.last_blank_reason`),
    retested: boolOrNull(opt(o, 'retested'), `${p}.retested`) ?? false,
    pending_add: strOrNull(opt(o, 'pending_add'), `${p}.pending_add`),
    pending_add_blank_reason: strOrNull(opt(o, 'pending_add_blank_reason'), `${p}.pending_add_blank_reason`),
    m5_close_over_hi: boolOrNull(opt(o, 'm5_close_over_hi'), `${p}.m5_close_over_hi`),
    touched: boolOrNull(opt(o, 'touched'), `${p}.touched`),
    noted: strOrNull(opt(o, 'noted'), `${p}.noted`),
    noted_blank_reason: strOrNull(opt(o, 'noted_blank_reason'), `${p}.noted_blank_reason`),
    revision_link: strOrNull(opt(o, 'revision_link'), `${p}.revision_link`),
    revision_link_blank_reason: strOrNull(opt(o, 'revision_link_blank_reason'), `${p}.revision_link_blank_reason`),
  }));
}

function parseLastRaise(value: unknown, path: string): LastRaise | null {
  return nullableObj(value, path, (o, p) => ({
    code: str(has(o, 'code', p), `${p}.code`),
    decided_at: timeOrNull(opt(o, 'decided_at'), `${p}.decided_at`),
    link_id: str(has(o, 'link_id', p), `${p}.link_id`),
    level: decimalOrNull(opt(o, 'level'), `${p}.level`),
    level_blank_reason: strOrNull(opt(o, 'level_blank_reason'), `${p}.level_blank_reason`),
    zone: nullableObj(opt(o, 'zone'), `${p}.zone`, (z, zp) => ({
      rev: decimalOrNull(opt(z, 'rev'), `${zp}.rev`),
      lo: decimalOrNull(opt(z, 'lo'), `${zp}.lo`),
      hi: decimalOrNull(opt(z, 'hi'), `${zp}.hi`),
      x: decimalOrNull(opt(z, 'x'), `${zp}.x`),
      m5_close_over_hi: boolOrNull(opt(z, 'm5_close_over_hi'), `${zp}.m5_close_over_hi`),
    })),
  }));
}

export interface RebaseNote {
  code: string;
  decided_at: string | null;
  /** 관리가 남긴 문장(행위 id · 옮기기 전후 가격 · 지운 기억) — 없으면 null + 사유. */
  text: string | null;
  text_blank_reason: string | null;
}

function parseRebaseNote(value: unknown, path: string): RebaseNote {
  const o = obj(value, path);
  return {
    code: str(has(o, 'code', path), `${path}.code`),
    decided_at: timeOrNull(has(o, 'decided_at', path), `${path}.decided_at`),
    text: strOrNull(has(o, 'text', path), `${path}.text`),
    text_blank_reason: strOrNull(opt(o, 'text_blank_reason') ?? null, `${path}.text_blank_reason`),
  };
}

/** TP1 guard — 절반 몫(`qty`)의 손절선(`line`)과 그 몫의 보호 매도(`order`, 이탈 전 = null + 사유). */
export interface Tp1Guard {
  qty: string;
  line: string;
  order: string | null;
  order_blank_reason: string | null;
}

/** TP1 · TP2 선(서버 값 그대로). 선을 못 그렸으면(Waived) 가격 · 근거가 null + 사유(`why`). */
export interface TpLines {
  /** `pm.tp1` 상태 철자(Set · Deferred · Guarded · Waived) — 말은 용어집 judgeState `pm.tp1.<상태>`. */
  state: string;
  tp1: string | null;
  tp2: string | null;
  tp1_basis: string | null;
  tp2_basis: string | null;
  /** `PM_TP1_GUARD_COVERS_LOT` — 다른 매도로 보유가 guard 수량 이하, guard 선이 남은 전부의 손절. */
  covers_lot: boolean;
  why: Readonly<Record<string, string>>;
}

/** 관리 프로필(러너 `ProfileMemory`) — 단타 · 스윙, 미정(등급 없이 시작, 스윙 규칙으로 관리 — 첫 등급이 한 번 정함). */
export interface MgmtProfile {
  profile: 'DAY' | 'SWING';
  /** 셋업 계열(BREAKOUT · PULLBACK · ACCUMULATION · ADVERSE_ABSORB). */
  family: string;
  grade: string | null;
  /** 등급 없음의 원인(STORY_COVERAGE_LOW · STORY_NOT_SUPPLIED · STORY_RUN_STALE · STORY_NO_KNOWN_ITEM · HUMAN_LOT …). */
  grade_cause: string | null;
  story_ppm: number | null;
  story_session: string | null;
  /** FIRST_BAR · LATE · HUMAN_LOT. */
  source: string;
  set_at: string | null;
  promoted_at: string | null;
  undecided: boolean;
  decided_at: string | null;
  /** 첫 등급이 단타로 정해 안 나간 사다리 다리를 거둘 차례. */
  legs_due: boolean;
}

export const BAND_VERDICTS = ['BREAKOUT', 'REJECTION', 'UNCLEAR', 'AWAY', 'UNJUDGED', 'PENDING'] as const;
export const BAND_BASES = ['CVD', 'VOLUME', 'TOD_RVOL'] as const;

/** 강한 저항대에 견준 마지막 봉(러너 `BandJudged`) — 판정과 그 확인. */
export interface BandJudged {
  verdict: (typeof BAND_VERDICTS)[number];
  tf: string;
  basis: (typeof BAND_BASES)[number] | null;
  /** CVD(와 시간대 거래량)가 정하지 못한 까닭 — 러너 코드 그대로(쉼표로 이음, 말은 용어집 bandWhy). */
  why: string | null;
  bar_end: string | null;
  close: string;
  lo: string;
  hi: string;
  volume: number;
  volume_mean: number | null;
  cvd_delta: number | null;
}

export interface MgmtBand {
  /** 판단 중인 띠(에피소드가 열려 있을 때). */
  watch: { lo: string; hi: string; strength_milli: number; id: string | null; tf: string; touched_end: string | null; unclear: boolean; judged: number } | null;
  last: BandJudged | null;
  /** 돌파한 띠의 하단(다시 저항으로 판단하지 않음). */
  passed: string[];
  passed_ids: string[];
  /** 스윙 돌파 — 손절을 올린 선. */
  breakout_floor: string | null;
  reject_due: boolean;
  half_due: boolean;
  half_taken: boolean;
}

export interface Management {
  profile: MgmtProfile | null;
  profile_blank_reason: string | null;
  band: MgmtBand | null;
  band_blank_reason: string | null;
  day_surge: { at: string | null; close: string; prior_close: string; base: string | null; atr: string; part_taken: boolean } | null;
  day_surge_blank_reason: string | null;
  day_climax: { bar_end: string | null; low: string; atr: string; volume: number; expected: number; basis: string; at: string | null } | null;
  day_climax_blank_reason: string | null;
  rebuy: {
    exit_price: string;
    exit_day: string;
    until_day: string;
    support_lo: string | null;
    support_hi: string | null;
    /** SUPPORT_BAND · PROTECTED_ZONE. */
    support_source: string | null;
    floor: string | null;
    grade: string;
    band_lo: string;
    band_hi: string;
    armed_at: string | null;
  } | null;
  rebuy_blank_reason: string | null;
}

/** 러너가 기록하는 경우에만 있는 칸(없으면 빠짐) — 있으면 그 꼴. */
function flag(o: Obj, k: string, p: string): boolean {
  const v = opt(o, k);
  if (v === null) return false;
  if (typeof v !== 'boolean') fail(`${p}.${k}`, 'boolean', v);
  return v;
}

export function parseManagement(value: unknown, path: string): Management | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const why = (k: string) => strOrNull(opt(o, `${k}_blank_reason`), `${path}.${k}_blank_reason`);
  const part = <T,>(k: string, parse: (x: Obj, p: string) => T): T | null => {
    const v = opt(o, k);
    return v === null ? null : parse(obj(v, `${path}.${k}`), `${path}.${k}`);
  };
  return {
    profile: part('profile', (x, p) => ({
      profile: oneOf(has(x, 'profile', p), `${p}.profile`, ['DAY', 'SWING'] as const),
      family: str(has(x, 'family', p), `${p}.family`),
      grade: strOrNull(opt(x, 'grade'), `${p}.grade`),
      grade_cause: strOrNull(opt(x, 'grade_cause'), `${p}.grade_cause`),
      story_ppm: numOrNull(opt(x, 'story_ppm'), `${p}.story_ppm`),
      story_session: strOrNull(opt(x, 'story_session'), `${p}.story_session`),
      source: str(has(x, 'source', p), `${p}.source`),
      set_at: timeOrNull(opt(x, 'set_at'), `${p}.set_at`),
      promoted_at: timeOrNull(opt(x, 'promoted_at'), `${p}.promoted_at`),
      undecided: flag(x, 'undecided', p),
      decided_at: timeOrNull(opt(x, 'decided_at'), `${p}.decided_at`),
      legs_due: flag(x, 'legs_due', p),
    })),
    profile_blank_reason: why('profile'),
    band: part('band', (x, p) => ({
      watch: (() => {
        const v = opt(x, 'watch');
        if (v === null) return null;
        const w = obj(v, `${p}.watch`);
        const wp = `${p}.watch`;
        return {
          lo: decimal(has(w, 'lo', wp), `${wp}.lo`),
          hi: decimal(has(w, 'hi', wp), `${wp}.hi`),
          strength_milli: num(has(w, 'strength_milli', wp), `${wp}.strength_milli`),
          id: strOrNull(opt(w, 'id'), `${wp}.id`),
          tf: str(has(w, 'tf', wp), `${wp}.tf`),
          touched_end: timeOrNull(opt(w, 'touched_end'), `${wp}.touched_end`),
          unclear: flag(w, 'unclear', wp),
          judged: numOrNull(opt(w, 'judged'), `${wp}.judged`) ?? 0,
        };
      })(),
      last: (() => {
        const v = opt(x, 'last');
        if (v === null) return null;
        const l = obj(v, `${p}.last`);
        const lp = `${p}.last`;
        const basis = opt(l, 'basis');
        return {
          verdict: oneOf(has(l, 'verdict', lp), `${lp}.verdict`, BAND_VERDICTS),
          tf: str(has(l, 'tf', lp), `${lp}.tf`),
          basis: basis === null ? null : oneOf(basis, `${lp}.basis`, BAND_BASES),
          why: strOrNull(opt(l, 'why'), `${lp}.why`),
          bar_end: timeOrNull(opt(l, 'bar_end'), `${lp}.bar_end`),
          close: decimal(has(l, 'close', lp), `${lp}.close`),
          lo: decimal(has(l, 'lo', lp), `${lp}.lo`),
          hi: decimal(has(l, 'hi', lp), `${lp}.hi`),
          volume: num(has(l, 'volume', lp), `${lp}.volume`),
          volume_mean: numOrNull(opt(l, 'volume_mean'), `${lp}.volume_mean`),
          cvd_delta: numOrNull(opt(l, 'cvd_delta'), `${lp}.cvd_delta`),
        };
      })(),
      passed: opt(x, 'passed') === null ? [] : list(opt(x, 'passed'), `${p}.passed`, (v, vp) => decimal(v, vp)),
      passed_ids: opt(x, 'passed_ids') === null ? [] : list(opt(x, 'passed_ids'), `${p}.passed_ids`, (v, vp) => str(v, vp)),
      breakout_floor: decimalOrNull(opt(x, 'breakout_floor'), `${p}.breakout_floor`),
      reject_due: flag(x, 'reject_due', p),
      half_due: flag(x, 'half_due', p),
      half_taken: flag(x, 'half_taken', p),
    })),
    band_blank_reason: why('band'),
    day_surge: part('day_surge', (x, p) => ({
      at: timeOrNull(opt(x, 'at'), `${p}.at`),
      close: decimal(has(x, 'close', p), `${p}.close`),
      prior_close: decimal(has(x, 'prior_close', p), `${p}.prior_close`),
      base: decimalOrNull(opt(x, 'base'), `${p}.base`),
      atr: decimal(has(x, 'atr', p), `${p}.atr`),
      part_taken: flag(x, 'part_taken', p),
    })),
    day_surge_blank_reason: why('day_surge'),
    day_climax: part('day_climax', (x, p) => ({
      bar_end: timeOrNull(opt(x, 'bar_end'), `${p}.bar_end`),
      low: decimal(has(x, 'low', p), `${p}.low`),
      atr: decimal(has(x, 'atr', p), `${p}.atr`),
      volume: num(has(x, 'volume', p), `${p}.volume`),
      expected: num(has(x, 'expected', p), `${p}.expected`),
      basis: str(has(x, 'basis', p), `${p}.basis`),
      at: timeOrNull(opt(x, 'at'), `${p}.at`),
    })),
    day_climax_blank_reason: why('day_climax'),
    rebuy: part('rebuy', (x, p) => ({
      exit_price: decimal(has(x, 'exit_price', p), `${p}.exit_price`),
      exit_day: str(has(x, 'exit_day', p), `${p}.exit_day`),
      until_day: str(has(x, 'until_day', p), `${p}.until_day`),
      support_lo: decimalOrNull(opt(x, 'support_lo'), `${p}.support_lo`),
      support_hi: decimalOrNull(opt(x, 'support_hi'), `${p}.support_hi`),
      support_source: strOrNull(opt(x, 'support_source'), `${p}.support_source`),
      floor: decimalOrNull(opt(x, 'floor'), `${p}.floor`),
      grade: str(has(x, 'grade', p), `${p}.grade`),
      band_lo: decimal(has(x, 'band_lo', p), `${p}.band_lo`),
      band_hi: decimal(has(x, 'band_hi', p), `${p}.band_hi`),
      armed_at: timeOrNull(opt(x, 'armed_at'), `${p}.armed_at`),
    })),
    rebuy_blank_reason: why('rebuy'),
  };
}

export function parseTp1Guard(value: unknown, path: string): Tp1Guard | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  return {
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    line: decimal(has(o, 'line', path), `${path}.line`),
    order: strOrNull(has(o, 'order', path), `${path}.order`),
    order_blank_reason: strOrNull(opt(o, 'order_blank_reason') ?? null, `${path}.order_blank_reason`),
  };
}

export function parseTpLines(value: unknown, path: string): TpLines | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const why: Record<string, string> = {};
  for (const [k, v] of Object.entries(o)) {
    if (k.endsWith('_blank_reason') && typeof v === 'string') why[k.slice(0, -'_blank_reason'.length)] = v;
  }
  const covers = boolOrNull(has(o, 'covers_lot', path), `${path}.covers_lot`);
  if (covers === null) fail(`${path}.covers_lot`, 'boolean', covers);
  return {
    state: str(has(o, 'state', path), `${path}.state`),
    tp1: decimalOrNull(has(o, 'tp1', path), `${path}.tp1`),
    tp2: decimalOrNull(has(o, 'tp2', path), `${path}.tp2`),
    tp1_basis: strOrNull(has(o, 'tp1_basis', path), `${path}.tp1_basis`),
    tp2_basis: strOrNull(has(o, 'tp2_basis', path), `${path}.tp2_basis`),
    covers_lot: covers,
    why,
  };
}

export function parsePositionRow(value: unknown, path: string): PositionRow {
  const o = obj(value, path);
  return {
    position_id: str(has(o, 'position_id', path), `${path}.position_id`),
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    lot_id: str(has(o, 'lot_id', path), `${path}.lot_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    strategy: str(has(o, 'strategy', path), `${path}.strategy`),
    package_version: str(has(o, 'package_version', path), `${path}.package_version`),
    scenario_id: str(has(o, 'scenario_id', path), `${path}.scenario_id`),
    scenario_revision: num(has(o, 'scenario_revision', path), `${path}.scenario_revision`),
    entry_decision_id: str(has(o, 'entry_decision_id', path), `${path}.entry_decision_id`),
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    avg_price: decimal(has(o, 'avg_price', path), `${path}.avg_price`),
    cost_basis: decimal(has(o, 'cost_basis', path), `${path}.cost_basis`),
    stop: decimalOrNull(has(o, 'stop', path), `${path}.stop`),
    initial_stop: decimalOrNull(has(o, 'initial_stop', path), `${path}.initial_stop`),
    tp1_guard: parseTp1Guard(opt(o, 'tp1_guard'), `${path}.tp1_guard`),
    tp1_guard_blank_reason: strOrNull(opt(o, 'tp1_guard_blank_reason') ?? null, `${path}.tp1_guard_blank_reason`),
    tp_lines: parseTpLines(opt(o, 'tp_lines'), `${path}.tp_lines`),
    tp_lines_blank_reason: strOrNull(opt(o, 'tp_lines_blank_reason') ?? null, `${path}.tp_lines_blank_reason`),
    management: parseManagement(opt(o, 'management'), `${path}.management`),
    management_blank_reason: strOrNull(opt(o, 'management_blank_reason'), `${path}.management_blank_reason`),
    rebase_notes: (() => {
      const v = opt(o, 'rebase_notes');
      return v === undefined || v === null ? null : list(v, `${path}.rebase_notes`, parseRebaseNote);
    })(),
    rebase_notes_blank_reason: strOrNull(opt(o, 'rebase_notes_blank_reason') ?? null, `${path}.rebase_notes_blank_reason`),
    x: decimalOrNull(opt(o, 'x'), `${path}.x`),
    x_blank_reason: strOrNull(opt(o, 'x_blank_reason'), `${path}.x_blank_reason`),
    x_close_break: boolOrNull(opt(o, 'x_close_break') ?? null, `${path}.x_close_break`),
    x_close_break_note: strOrNull(opt(o, 'x_close_break_note') ?? null, `${path}.x_close_break_note`),
    x_close_break_blank_reason: strOrNull(opt(o, 'x_close_break_blank_reason') ?? null, `${path}.x_close_break_blank_reason`),
    held: boolOrNull(opt(o, 'held'), `${path}.held`),
    not_held_reason: strOrNull(opt(o, 'not_held_reason'), `${path}.not_held_reason`),
    initial_risk_1r: decimal(has(o, 'initial_risk_1r', path), `${path}.initial_risk_1r`),
    per_share_risk: decimalOrNull(has(o, 'per_share_risk', path), `${path}.per_share_risk`),
    mark: decimalOrNull(has(o, 'mark', path), `${path}.mark`),
    phase: str(has(o, 'phase', path), `${path}.phase`),
    sleeve: str(has(o, 'sleeve', path), `${path}.sleeve`),
    kill: str(has(o, 'kill', path), `${path}.kill`),
    protection_due_at: timeOrNull(has(o, 'protection_due_at', path), `${path}.protection_due_at`),
    exit_orders: num(has(o, 'exit_orders', path), `${path}.exit_orders`),
    capital_actions: list(opt(o, 'capital_actions') ?? [], `${path}.capital_actions`, parseCapitalAction),
    applied_cursor: num(has(o, 'applied_cursor', path), `${path}.applied_cursor`),
    row_version: num(has(o, 'row_version', path), `${path}.row_version`),
    updated_at: timeOrNull(has(o, 'updated_at', path), `${path}.updated_at`),
    sidecar: jsonObjectOrNull(has(o, 'sidecar', path), `${path}.sidecar`),
    blank_reason: blankReasonRequired(o, path),
    ladder: opt(o, 'ladder'),
    exit_order_list: opt(o, 'exit_order_list'),
    fill_ledger: opt(o, 'fill_ledger'),
    valuation: parseLotValuation(opt(o, 'valuation'), `${path}.valuation`),
    thesis: parseThesis(opt(o, 'thesis'), `${path}.thesis`),
    scenario_revision_now: intOrNull(opt(o, 'scenario_revision_now'), `${path}.scenario_revision_now`),
    scenario_revision_now_basis: oneOfOrNull(opt(o, 'scenario_revision_now_basis'), `${path}.scenario_revision_now_basis`, ['ZONE_MACHINE', 'ENTRY_PIN'] as const),
    scenario_revision_now_blank_reason: strOrNull(opt(o, 'scenario_revision_now_blank_reason'), `${path}.scenario_revision_now_blank_reason`),
    zone: parsePositionZone(opt(o, 'zone'), `${path}.zone`),
    zone_blank_reason: strOrNull(opt(o, 'zone_blank_reason'), `${path}.zone_blank_reason`),
    last_raise: parseLastRaise(opt(o, 'last_raise'), `${path}.last_raise`),
    last_raise_blank_reason: strOrNull(opt(o, 'last_raise_blank_reason'), `${path}.last_raise_blank_reason`),
    score_card: parseScoreCard(opt(o, 'score_card'), `${path}.score_card`),
    score_card_blank_reason: strOrNull(opt(o, 'score_card_blank_reason'), `${path}.score_card_blank_reason`),
    lines: parseLotLines(opt(o, 'lines'), `${path}.lines`),
    lines_blank_reason: strOrNull(opt(o, 'lines_blank_reason'), `${path}.lines_blank_reason`),
  };
}

export interface NoTradeRow {
  candidate_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  decided_at: string | null;
  counterfactual: string;
  reasons: string[];
  data_quality: string;
  missing_condition: string | null;
  evidence_refs: string[] | null;
  outcome: { r_multiple_bp: number | null; observed_at: string | null; labeled_at: string | null } | null;
  blank_reason: string | null;
}

export function parseNoTradeRow(value: unknown, path: string): NoTradeRow {
  const o = obj(value, path);
  const evidence = has(o, 'evidence_refs', path);
  return {
    candidate_id: str(has(o, 'candidate_id', path), `${path}.candidate_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    decided_at: timeOrNull(has(o, 'decided_at', path), `${path}.decided_at`),
    counterfactual: str(has(o, 'counterfactual', path), `${path}.counterfactual`),
    reasons: strList(has(o, 'reasons', path), `${path}.reasons`),
    data_quality: str(has(o, 'data_quality', path), `${path}.data_quality`),
    missing_condition: strOrNull(has(o, 'missing_condition', path), `${path}.missing_condition`),
    evidence_refs: evidence === null ? null : strList(evidence, `${path}.evidence_refs`),
    outcome: nullableObj(has(o, 'outcome', path), `${path}.outcome`, (x, p) => ({
      r_multiple_bp: numOrNull(has(x, 'r_multiple_bp', p), `${p}.r_multiple_bp`),
      observed_at: timeOrNull(has(x, 'observed_at', p), `${p}.observed_at`),
      labeled_at: timeOrNull(has(x, 'labeled_at', p), `${p}.labeled_at`),
    })),
    blank_reason: blankReasonRequired(o, path),
  };
}

export interface FillRow {
  fill_id: string;
  order_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  side: string;
  qty: string;
  price: string;
  fee: string;
  attribution: string;
  occurred_at: string | null;
  /** 이 체결을 낸 러너 후보(FIX-1021 B4 — 셋업 표 행 펼침의 타임라인). 싣지 않는 이전 서버 · 귀속 없는 체결이면 null. */
  candidate_id: string | null;
  blank_reason: string | null;
  /**
   * 매도 체결의 실현손익(정민님 10-27) — 러너 로트 원장이 그 매도로 더한 값(매도 대금 − 닫은 주식의 원가 − 함께 풀린 매수 수수료 − 매도
   * 수수료, 그 매도 수수료의 뒤 정정 포함), 계좌 통화 10진 문자열. 매수 · 원장이 답하지 못한 매도는 null + `realized_blank_reason`.
   * 계좌 응답(`ui.runtime_account.v1`)만 싣는다 — 포지션 · 시간선 응답과 이전 서버는 null(사유 null).
   */
  realized: string | null;
  /** 손익률(%) — `realized ÷ realized_basis × 100`, 소수 둘째 자리(서버 계산). */
  realized_pct: string | null;
  /** 닫은 주식의 원가(원장의 원가 + 함께 풀린 매수 수수료) — 손익률의 분모. */
  realized_basis: string | null;
  realized_blank_reason: string | null;
  realized_pct_blank_reason: string | null;
  /**
   * 매도가 무엇으로 끝났는지(정민님 2026-11-03 "tp1근처면 익절 평단 근처면 본절") — 서버가 `realized` 를 `realized_basis` 에 대어
   * ±`outcome_band_pct` 위 = 익절 · 안 = 본절 · 아래 = 손절로 정한 코드. 실현손익이 없는 매도 · 매수는 null + `outcome_blank_reason`
   * (손절로 메우지 않는다). 싣지 않는 응답 · 이전 서버도 null(사유 null).
   */
  outcome: SaleOutcome | null;
  /** 그 시장의 본절 폭(%, 소수 둘째 자리 — 국장 0.50 · 미장 0.80). */
  outcome_band_pct: string | null;
  outcome_blank_reason: string | null;
  /** 러너 원장이 정정한 체결의 집행 장부 원본 — 이때 `price` · `fee` 는 이미 원장 값. 정정 없으면 null. */
  restated: FillRestated | null;
}

/** 매도 결과 코드(서버 `fill_pnl::SaleOutcome`) — 익절 · 본절 · 손절. */
export const SALE_OUTCOMES = ['TAKE_PROFIT', 'BREAKEVEN', 'STOP_LOSS'] as const;
export type SaleOutcome = (typeof SALE_OUTCOMES)[number];

/** 정정된 체결의 원본(서버 `restated`) — 집행 장부가 받은 체결가 · 수수료, 정정 말, 근거 원문, 시각. */
export interface FillRestated {
  price: string;
  fee: string;
  /** 무엇을 왜 고쳤는지 한 줄(서버 한국어). */
  reason: string;
  /** 정정 기록의 근거 원문(코드 · 거래 이름이 섞임 — 툴팁에만). */
  source: string;
  applied_at: string | null;
  observed_at: string | null;
}

function parseFillRestated(value: unknown, path: string): FillRestated | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    price: decimal(has(o, 'price', path), `${path}.price`),
    fee: decimal(has(o, 'fee', path), `${path}.fee`),
    reason: str(has(o, 'reason', path), `${path}.reason`),
    source: str(has(o, 'source', path), `${path}.source`),
    applied_at: timeOrNull(opt(o, 'applied_at'), `${path}.applied_at`),
    observed_at: timeOrNull(opt(o, 'observed_at'), `${path}.observed_at`),
  };
}

export function parseFillRow(value: unknown, path: string): FillRow {
  const o = obj(value, path);
  return {
    fill_id: str(has(o, 'fill_id', path), `${path}.fill_id`),
    order_id: str(has(o, 'order_id', path), `${path}.order_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    side: str(has(o, 'side', path), `${path}.side`),
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    price: decimal(has(o, 'price', path), `${path}.price`),
    fee: decimal(has(o, 'fee', path), `${path}.fee`),
    attribution: str(has(o, 'attribution', path), `${path}.attribution`),
    occurred_at: timeOrNull(has(o, 'occurred_at', path), `${path}.occurred_at`),
    candidate_id: strOrNull(opt(o, 'candidate_id'), `${path}.candidate_id`),
    blank_reason: blankReasonRequired(o, path),
    realized: decimalOrNull(opt(o, 'realized'), `${path}.realized`),
    realized_pct: decimalOrNull(opt(o, 'realized_pct'), `${path}.realized_pct`),
    realized_basis: decimalOrNull(opt(o, 'realized_basis'), `${path}.realized_basis`),
    realized_blank_reason: strOrNull(opt(o, 'realized_blank_reason'), `${path}.realized_blank_reason`),
    realized_pct_blank_reason: strOrNull(opt(o, 'realized_pct_blank_reason'), `${path}.realized_pct_blank_reason`),
    outcome: oneOfOrNull(opt(o, 'outcome'), `${path}.outcome`, SALE_OUTCOMES),
    outcome_band_pct: decimalOrNull(opt(o, 'outcome_band_pct'), `${path}.outcome_band_pct`),
    outcome_blank_reason: strOrNull(opt(o, 'outcome_blank_reason'), `${path}.outcome_blank_reason`),
    restated: parseFillRestated(opt(o, 'restated'), `${path}.restated`),
  };
}

/** Z7 한 줄 — 시각이 있는 러너 사실 셋(후보 상태 진입 · 미진입 · 체결). */
export type TimelineRow =
  | {
      kind: 'CANDIDATE';
      at: string;
      candidate_id: string;
      instrument_id: string;
      symbol: string | null;
      name: string | null;
      state: CandidateState;
      /** 그 걸음 뒤 진입 상태(FIX-1021 B4) — 싣지 않는 이전 서버면 null. */
      entry_state: EntryStateCode | null;
      terminal_reason: TerminalReason | null;
      blank_reason: string | null;
    }
  | ({ kind: 'NO_TRADE'; at: string } & NoTradeRow)
  | ({ kind: 'FILL'; at: string } & FillRow);

export const TIMELINE_KINDS = ['CANDIDATE', 'NO_TRADE', 'FILL'] as const;

function parseTimelineRow(value: unknown, path: string): TimelineRow {
  const o = obj(value, path);
  const kind = oneOf(has(o, 'kind', path), `${path}.kind`, TIMELINE_KINDS);
  const at = time(has(o, 'at', path), `${path}.at`);
  if (kind === 'NO_TRADE') return { kind, at, ...parseNoTradeRow(o, path) };
  if (kind === 'FILL') return { kind, at, ...parseFillRow(o, path) };
  return {
    kind,
    at,
    candidate_id: str(has(o, 'candidate_id', path), `${path}.candidate_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    state: oneOf(has(o, 'state', path), `${path}.state`, CANDIDATE_STATES),
    entry_state: oneOfOrNull(opt(o, 'entry_state'), `${path}.entry_state`, ENTRY_STATES),
    terminal_reason: oneOfOrNull(has(o, 'terminal_reason', path), `${path}.terminal_reason`, TERMINAL_REASONS),
    blank_reason: blankReasonRequired(o, path),
  };
}

// ─────────────────────────────── ui.runtime_auto.v1 ───────────────────────────────

export interface Lanes {
  open: { state: CandidateState; entry_state: EntryStateCode | null; count: number }[];
  closed: { terminal_reason: TerminalReason; count: number }[];
  open_total: number;
  closed_total: number;
}

export const FUNNEL_STAGES = ['CANDIDATES', 'SCENARIO_READY', 'ARMED', 'TRIGGERED', 'ORDERS_WAITING', 'ORDERS_TODAY', 'FILLS_TODAY'] as const;
export type FunnelStage = (typeof FUNNEL_STAGES)[number];

/** 후보 깔때기(§16) — 단계마다 수와 기준(OPEN_NOW 지금 열린 것 · TODAY 시장 현지 오늘). 사실이 없으면 수 null + 사유. */
export interface Funnel {
  date: string | null;
  stages: { stage: FunnelStage; count: number | null; basis: 'OPEN_NOW' | 'TODAY'; blank_reason: string | null }[];
  rule: string;
}

function parseFunnel(value: unknown, path: string): Funnel | null {
  return nullableObj(value, path, (o, p) => ({
    date: dateOrNull(has(o, 'date', p), `${p}.date`),
    stages: list(has(o, 'stages', p), `${p}.stages`, (s, sp) => {
      const so = obj(s, sp);
      return {
        stage: oneOf(has(so, 'stage', sp), `${sp}.stage`, FUNNEL_STAGES),
        count: numOrNull(has(so, 'count', sp), `${sp}.count`),
        basis: oneOf(has(so, 'basis', sp), `${sp}.basis`, ['OPEN_NOW', 'TODAY'] as const),
        blank_reason: strOrNull(has(so, 'blank_reason', sp), `${sp}.blank_reason`),
      };
    }),
    rule: str(has(o, 'rule', p), `${p}.rule`),
  }));
}

/**
 * `ui.runtime_auto.v1` 대기 · 관찰 목록의 한 줄(DESK-1101-RUN P0-9) — 자동매매 화면이 목록에서 읽는 것만: 누구 · 단계 · 진입선까지
 * 거리(서버 값, 서버 `AUTO_CANDIDATE_KEYS`). 시나리오 · 기준가 · 판단 · 주문은 셋업 서랍(`ui.runtime_candidate.v1`)과 레인
 * (`ui.runtime_lane.v1`)이 요청 때 읽는다(목록이 1MB 상한에 붙어 틱마다 다시 짓던 것, 2026-11-04).
 */
export interface CandidateListRow {
  candidate_id: string;
  instrument_id: string;
  market: string | null;
  symbol: string | null;
  name: string | null;
  state: CandidateState;
  entry_state: EntryStateCode | null;
  /** 시나리오 진입·손절·목표까지 러너 기준가로 잰 거리 — 옛 모델이면 null. */
  distance: DistanceBlock | null;
  blank_reason: string | null;
}

export function parseCandidateListRow(value: unknown, path: string): CandidateListRow {
  const o = obj(value, path);
  return {
    candidate_id: str(has(o, 'candidate_id', path), `${path}.candidate_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    market: strOrNull(has(o, 'market', path), `${path}.market`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    state: oneOf(has(o, 'state', path), `${path}.state`, CANDIDATE_STATES),
    entry_state: oneOfOrNull(has(o, 'entry_state', path), `${path}.entry_state`, ENTRY_STATES),
    distance: parseDistance(opt(o, 'distance'), `${path}.distance`),
    blank_reason: blankReasonRequired(o, path),
  };
}

/**
 * `ui.runtime_auto.v1` 보유 목록의 한 줄(DESK-1101-RUN P0-9, 서버 `AUTO_POSITION_KEYS`) — 누구 · 실보유 여부. 평가 · 논지 · 관리 ·
 * 존 · 줄은 포지션 서랍(`ui.runtime_position.v1`)과 포트폴리오가 요청 때 읽는다.
 */
export interface PositionListRow {
  position_id: string;
  account_id: string;
  lot_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  qty: string;
  /** 실보유(수량 > 0, 서버). 옛 서버면 null — 화면은 수량 0 으로만 가른다. */
  held: boolean | null;
  /** held = false 일 때 서버 문장(진입 대기 · 진입 매수 결과 미확인 …). */
  not_held_reason: string | null;
  blank_reason: string | null;
}

export function parsePositionListRow(value: unknown, path: string): PositionListRow {
  const o = obj(value, path);
  return {
    position_id: str(has(o, 'position_id', path), `${path}.position_id`),
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    lot_id: str(has(o, 'lot_id', path), `${path}.lot_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    held: boolOrNull(opt(o, 'held'), `${path}.held`),
    not_held_reason: strOrNull(opt(o, 'not_held_reason'), `${path}.not_held_reason`),
    blank_reason: blankReasonRequired(o, path),
  };
}

export interface RuntimeAutoData {
  market: RuntimeMarket;
  runtime_source: RuntimeSource;
  account: RuntimeAccount | null;
  account_blank_reason: string | null;
  control: RuntimeControl | null;
  lanes: Lanes | null;
  waiting: CandidateListRow[] | null;
  observing: CandidateListRow[] | null;
  /** 진입선 근접으로 거른 대기·관찰 — 나머지는 사유별 개수(옛 서버는 없음). */
  waiting_focus?: ListFocus;
  observing_focus?: ListFocus;
  candidates_blank_reason: string | null;
  unattributed: { count: number; instruments: string[] };
  /** 후보 깔때기 — 옛 서버는 null. */
  funnel: Funnel | null;
  positions: PositionListRow[] | null;
  /** 이 시장 계좌의 평가 NAV(러너 표시 평가). */
  valuation: AccountValuation | null;
  /** 리스크 예산(Z2) — 옛 서버면 null. */
  risk_budget: RiskBudget | null;
  /** 계좌 손익 묶음(띠의 오늘 실현 · 누적 실현, 2026-10-28) — 옛 서버면 null + 사유. */
  pnl: AccountPnl | null;
  pnl_blank_reason: string | null;
  closed_positions: number | null;
  positions_blank_reason: string | null;
  today: { date: string; fills: { buy: number; sell: number } | null; fills_blank_reason: string | null } | null;
  timeline: TimelineRow[];
  gaps: Gap[];
  row_defects: ServerDefect[];
  /** 가드가 뺀 형식 결함 행 · 서버가 1MB 상한으로 자른 목록. */
  defects: RowDefect[];
  cuts: ListCut[];
}

export type RuntimeAutoEnvelope = Envelope<typeof RUNTIME_SCHEMA.auto, RuntimeAutoData>;

function parseLanes(value: unknown, path: string): Lanes | null {
  return nullableObj(value, path, (o, p) => ({
    open: list(has(o, 'open', p), `${p}.open`, (l, lp) => {
      const lo = obj(l, lp);
      return {
        state: oneOf(has(lo, 'state', lp), `${lp}.state`, CANDIDATE_STATES),
        entry_state: oneOfOrNull(has(lo, 'entry_state', lp), `${lp}.entry_state`, ENTRY_STATES),
        count: num(has(lo, 'count', lp), `${lp}.count`),
      };
    }),
    closed: list(has(o, 'closed', p), `${p}.closed`, (l, lp) => {
      const lo = obj(l, lp);
      return {
        terminal_reason: oneOf(has(lo, 'terminal_reason', lp), `${lp}.terminal_reason`, TERMINAL_REASONS),
        count: num(has(lo, 'count', lp), `${lp}.count`),
      };
    }),
    open_total: num(has(o, 'open_total', p), `${p}.open_total`),
    closed_total: num(has(o, 'closed_total', p), `${p}.closed_total`),
  }));
}

/** 목록이 null(원천을 못 읽음)이면 null 로 둔다 — 빈 목록으로 바꾸지 않는다. */
function rowsOrNull<T>(parent: Obj, key: string, path: string, parse: (v: unknown, p: string) => T, defects: RowDefect[], cuts: ListCut[], id: string): T[] | null {
  const value = has(parent, key, path);
  if (value === null) return null;
  const rows = lenientList(value, `${path}.${key}`, parse, defects, looseId(id));
  listCut(parent, key, path, rows.length, cuts);
  return rows;
}

function parseAutoData(value: unknown, path: string): RuntimeAutoData {
  const o = obj(value, path);
  const defects: RowDefect[] = [];
  const cuts: ListCut[] = [];
  const unattributed = obj(has(o, 'unattributed', path), `${path}.unattributed`);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    runtime_source: parseRuntimeSource(has(o, 'runtime_source', path), `${path}.runtime_source`),
    account: parseAccount(has(o, 'account', path), `${path}.account`),
    account_blank_reason: strOrNull(has(o, 'account_blank_reason', path), `${path}.account_blank_reason`),
    control: parseControl(has(o, 'control', path), `${path}.control`),
    lanes: parseLanes(has(o, 'lanes', path), `${path}.lanes`),
    waiting: rowsOrNull(o, 'waiting', path, parseCandidateListRow, defects, cuts, 'candidate_id'),
    observing: rowsOrNull(o, 'observing', path, parseCandidateListRow, defects, cuts, 'candidate_id'),
    waiting_focus: listFocus(opt(o, 'waiting_focus'), `${path}.waiting_focus`) ?? undefined,
    observing_focus: listFocus(opt(o, 'observing_focus'), `${path}.observing_focus`) ?? undefined,
    candidates_blank_reason: strOrNull(has(o, 'candidates_blank_reason', path), `${path}.candidates_blank_reason`),
    unattributed: {
      count: num(has(unattributed, 'count', `${path}.unattributed`), `${path}.unattributed.count`),
      instruments: strList(has(unattributed, 'instruments', `${path}.unattributed`), `${path}.unattributed.instruments`),
    },
    funnel: parseFunnel(opt(o, 'funnel'), `${path}.funnel`),
    risk_budget: parseRiskBudget(opt(o, 'risk_budget'), `${path}.risk_budget`),
    ...parsePnlOf(o, path),
    positions: rowsOrNull(o, 'positions', path, parsePositionListRow, defects, cuts, 'position_id'),
    valuation: parseAccountValuation(opt(o, 'valuation'), `${path}.valuation`),
    closed_positions: numOrNull(has(o, 'closed_positions', path), `${path}.closed_positions`),
    positions_blank_reason: strOrNull(has(o, 'positions_blank_reason', path), `${path}.positions_blank_reason`),
    today: nullableObj(has(o, 'today', path), `${path}.today`, (t, p) => ({
      date: date(has(t, 'date', p), `${p}.date`),
      fills: nullableObj(has(t, 'fills', p), `${p}.fills`, (f, fp) => ({
        buy: num(has(f, 'buy', fp), `${fp}.buy`),
        sell: num(has(f, 'sell', fp), `${fp}.sell`),
      })),
      fills_blank_reason: strOrNull(has(t, 'fills_blank_reason', p), `${p}.fills_blank_reason`),
    })),
    timeline: lenientList(has(o, 'timeline', path), `${path}.timeline`, parseTimelineRow, defects, looseId('candidate_id')),
    gaps: parseGaps(has(o, 'gaps', path), `${path}.gaps`),
    row_defects: parseServerDefects(has(o, 'row_defects', path), `${path}.row_defects`),
    defects,
    cuts,
  };
}

export function parseRuntimeAuto(raw: unknown): RuntimeAutoEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.auto, parseAutoData);
}

// ─────────────────────────────── ui.runtime_account.v1 ───────────────────────────────

export interface LotRow {
  position_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  qty: string;
  avg_price: string;
  strategy: string;
  package_version: string;
  scenario_id: string;
  scenario_revision: number;
  opened_at: string | null;
  updated_at: string | null;
  state_revision: number;
  blank_reason: string | null;
  valuation: LotValuation | null;
  /** 러너가 지키는 손절가(position_state) — 사람의 손절 올림은 이보다 위여야 한다. 없으면 null(옛 서버도). */
  stop: string | null;
  stop_blank_reason: string | null;
  /** 사람의 익절선(§9-3 U9, 러너 관리 기록) — 없으면 null(정하지 않음 · 해제 · 옛 서버). */
  tp_line: string | null;
  tp_line_blank_reason: string | null;
  /** 로트를 연 쪽(HUMAN · AUTO, de a9dfc7d9d) — 옛 서버는 null. */
  origin: string | null;
  origin_blank_reason: string | null;
}

/** 러너 쪽 행 원문(예약·대기 매수·러너가 믿는 주문·execd 주문) — 표에 싣는 열만 형식을 확인하고 나머지는 원문. */
export type BookRow = Readonly<Record<string, unknown>>;

/** 증권사가 적은 보유 한 줄(FIX-1025 E5) — 값은 증권사 글자 그대로, 없으면 null + 그 칸의 사유. */
export interface BrokerBookRow {
  symbol: string | null;
  name: string | null;
  qty: number | null;
  orderable_qty: number | null;
  avg_price: string | null;
  price: string | null;
  purchase_amount: string | null;
  eval_amount: string | null;
  pnl: string | null;
  pnl_rate_pct: string | null;
  /** 빈 칸의 사유(칸 이름 → 문장). */
  why: Readonly<Record<string, string>>;
}

/** 계좌 = 증권사 그대로(FIX-1025 E5, 서버 `runtime::broker_book`) — 현금 · 총평가 · 보유 · 그날 합계. 화면은 더하거나 나누지 않는다. */
export interface BrokerBook {
  account_id: string;
  currency: string;
  cash: {
    deposit: string | null;
    orderable_cash: string | null;
    total_eval: string | null;
    total_eval_blank_reason: string | null;
    total_eval_as_of: string | null;
    /** 서버가 증권사 값을 더해 총평가금액을 낸 경우의 기준 문장(미장 — 보유 평가금액 합 + 주문가능현금 + 미체결 매수 금액, 10-27). 증권사가 직접 적은 값이면 null. */
    total_eval_basis: string | null;
    /**
     * 총평가금액이 잠정인 까닭(서버 `total_eval_provisional_reason`, 10-28) — 미장 마감 뒤 마감 기록 전: KIS 모의 해외는 만료·취소된 매수에
     * 묶인 금액을 KST 아침 일괄 정산에서야 주문가능현금에 돌려줌. 값은 그대로 두고 까닭만 단다. 잠정이 아니면 null.
     */
    total_eval_provisional_reason: string | null;
    as_of: string | null;
    quality: string | null;
    source_tr: string | null;
    usable_now: boolean;
    blank_reason: string | null;
    why: Readonly<Record<string, string>>;
  } | null;
  cash_blank_reason: string | null;
  holdings: BrokerBookRow[] | null;
  holdings_blank_reason: string | null;
  holdings_as_of: string | null;
  holdings_source_tr: string | null;
  day: { fees_today: string | null; buy_amount_today: string | null; sell_amount_today: string | null; why: Readonly<Record<string, string>> };
}

export interface RuntimeAccountData {
  market: RuntimeMarket;
  runtime_source: RuntimeSource;
  /** 증권사가 적은 계좌(화면의 계좌 진실, 서버 `broker_book`) — 없으면 null + `broker_book_blank_reason`. 옛 서버는 null + 사유. */
  broker_book: BrokerBook | null;
  broker_book_blank_reason: string | null;
  /** 자금 한 덩어리(서버 `capital`, 10-28) — 없으면 null + `capital_blank_reason`. */
  capital: Capital | null;
  capital_blank_reason: string | null;
  /** 계좌 손익 묶음(서버 `pnl`, 10-28 — 모든 화면의 손익 값) — 없으면 null + `pnl_blank_reason`. */
  pnl: AccountPnl | null;
  pnl_blank_reason: string | null;
  account: RuntimeAccount | null;
  account_blank_reason: string | null;
  control: RuntimeControl | null;
  lots: LotRow[] | null;
  /** 이 시장 계좌의 평가 NAV. */
  valuation: AccountValuation | null;
  /** 표시용 환율(시장 띠와 같은 값) · 국장+미장 원화 합산 — 사이징에 쓰지 않는다. */
  fx: FxBlock | null;
  combined: CombinedBlock | null;
  reservations: BookRow[] | null;
  pending_buys: BookRow[] | null;
  open_orders: BookRow[] | null;
  book_blank_reason: string | null;
  /** 체결한 주문만(체결 수량 > 0 · 체결 행 있음 · 체결 수량 모름) — 아무것도 체결하지 않은 주문은 행이 아니다(서버, 10-28). */
  orders: BookRow[] | null;
  /** 체결 없이 끝난 주문(거부 · 체결 없는 취소)의 상태별 수 — 행으로 싣지 않는다. 그 전 서버 · 읽지 못함 = null. */
  unexecuted_orders: UnexecutedOrders[] | null;
  fills: FillRow[] | null;
  execution_blank_reason: string | null;
  gaps: Gap[];
  row_defects: ServerDefect[];
  defects: RowDefect[];
}

/** 체결 없이 끝난 주문 — 한 상태의 수와 가장 늦은 것의 마지막 변화 시각. */
export interface UnexecutedOrders {
  state: 'CANCELLED' | 'REJECTED';
  count: number;
  last_at: string | null;
}

function parseUnexecuted(value: unknown, path: string): UnexecutedOrders {
  const o = obj(value, path);
  return {
    state: oneOf(has(o, 'state', path), `${path}.state`, ['CANCELLED', 'REJECTED'] as const),
    count: num(has(o, 'count', path), `${path}.count`),
    last_at: timeOrNull(has(o, 'last_at', path), `${path}.last_at`),
  };
}

export type RuntimeAccountEnvelope = Envelope<typeof RUNTIME_SCHEMA.account, RuntimeAccountData>;

function parseLotRow(value: unknown, path: string): LotRow {
  const o = obj(value, path);
  return {
    position_id: str(has(o, 'position_id', path), `${path}.position_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    avg_price: decimal(has(o, 'avg_price', path), `${path}.avg_price`),
    strategy: str(has(o, 'strategy', path), `${path}.strategy`),
    package_version: str(has(o, 'package_version', path), `${path}.package_version`),
    scenario_id: str(has(o, 'scenario_id', path), `${path}.scenario_id`),
    scenario_revision: num(has(o, 'scenario_revision', path), `${path}.scenario_revision`),
    opened_at: timeOrNull(has(o, 'opened_at', path), `${path}.opened_at`),
    updated_at: timeOrNull(has(o, 'updated_at', path), `${path}.updated_at`),
    state_revision: num(has(o, 'state_revision', path), `${path}.state_revision`),
    blank_reason: blankReasonRequired(o, path),
    valuation: parseLotValuation(opt(o, 'valuation'), `${path}.valuation`),
    stop: decimalOrNull(opt(o, 'stop') ?? null, `${path}.stop`),
    stop_blank_reason: strOrNull(opt(o, 'stop_blank_reason') ?? null, `${path}.stop_blank_reason`),
    tp_line: decimalOrNull(opt(o, 'tp_line') ?? null, `${path}.tp_line`),
    tp_line_blank_reason: strOrNull(opt(o, 'tp_line_blank_reason') ?? null, `${path}.tp_line_blank_reason`),
    origin: strOrNull(opt(o, 'origin') ?? null, `${path}.origin`),
    origin_blank_reason: strOrNull(opt(o, 'origin_blank_reason') ?? null, `${path}.origin_blank_reason`),
  };
}

/** 객체의 `<칸>_blank_reason` 문장들(입구에서 이미 문장으로 바뀐 것). */
function cellWhy(o: Obj, path: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(o)) {
    if (!k.endsWith('_blank_reason') || v === null) continue;
    out[k.slice(0, -'_blank_reason'.length)] = str(v, `${path}.${k}`);
  }
  return out;
}

function parseBrokerBookRow(value: unknown, path: string): BrokerBookRow {
  const o = obj(value, path);
  const d = (k: string) => decimalOrNull(has(o, k, path), `${path}.${k}`);
  return {
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    qty: intOrNull(has(o, 'qty', path), `${path}.qty`),
    orderable_qty: intOrNull(has(o, 'orderable_qty', path), `${path}.orderable_qty`),
    avg_price: d('avg_price'),
    price: d('price'),
    purchase_amount: d('purchase_amount'),
    eval_amount: d('eval_amount'),
    pnl: d('pnl'),
    pnl_rate_pct: d('pnl_rate_pct'),
    why: cellWhy(o, path),
  };
}

/** `total_eval_provisional` 이 참일 때의 까닭 문장(사유 객체 `{code, text, …}` 또는 문장) — 아니면 null. */
function provisionalCause(co: Obj, cp: string): string | null {
  if (opt(co, 'total_eval_provisional') !== true) return null;
  const v = opt(co, 'total_eval_provisional_reason');
  if (typeof v === 'string') return v;
  return reasonSentence(obj(v, `${cp}.total_eval_provisional_reason`), `${cp}.total_eval_provisional_reason`);
}

function parseBrokerBookOf(value: unknown, path: string, defects: RowDefect[]): BrokerBook {
  const o = obj(value, path);
  const c = has(o, 'cash', path);
  let cash: BrokerBook['cash'] = null;
  if (c !== null) {
    const cp = `${path}.cash`;
    const co = obj(c, cp);
    const usable = has(co, 'usable_now', cp);
    if (typeof usable !== 'boolean') fail(`${cp}.usable_now`, '불리언', usable);
    cash = {
      deposit: decimalOrNull(has(co, 'deposit', cp), `${cp}.deposit`),
      orderable_cash: decimalOrNull(has(co, 'orderable_cash', cp), `${cp}.orderable_cash`),
      total_eval: decimalOrNull(has(co, 'total_eval', cp), `${cp}.total_eval`),
      total_eval_blank_reason: strOrNull(opt(co, 'total_eval_blank_reason') ?? null, `${cp}.total_eval_blank_reason`),
      total_eval_as_of: timeOrNull(opt(co, 'total_eval_as_of') ?? null, `${cp}.total_eval_as_of`),
      total_eval_basis: strOrNull(opt(co, 'total_eval_basis') ?? null, `${cp}.total_eval_basis`),
      total_eval_provisional_reason: provisionalCause(co, cp),
      as_of: timeOrNull(has(co, 'as_of', cp), `${cp}.as_of`),
      quality: strOrNull(has(co, 'quality', cp), `${cp}.quality`),
      source_tr: strOrNull(has(co, 'source_tr', cp), `${cp}.source_tr`),
      usable_now: usable,
      blank_reason: strOrNull(has(co, 'blank_reason', cp), `${cp}.blank_reason`),
      why: cellWhy(co, cp),
    };
  }
  const h = has(o, 'holdings', path);
  const dp = `${path}.day`;
  const day = obj(has(o, 'day', path), dp);
  return {
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    currency: str(has(o, 'currency', path), `${path}.currency`),
    cash,
    cash_blank_reason: strOrNull(has(o, 'cash_blank_reason', path), `${path}.cash_blank_reason`),
    holdings: h === null ? null : lenientList(h, `${path}.holdings`, parseBrokerBookRow, defects, looseId('symbol')),
    holdings_blank_reason: strOrNull(has(o, 'holdings_blank_reason', path), `${path}.holdings_blank_reason`),
    holdings_as_of: timeOrNull(has(o, 'holdings_as_of', path), `${path}.holdings_as_of`),
    holdings_source_tr: strOrNull(has(o, 'holdings_source_tr', path), `${path}.holdings_source_tr`),
    day: {
      fees_today: decimalOrNull(has(day, 'fees_today', dp), `${dp}.fees_today`),
      buy_amount_today: decimalOrNull(has(day, 'buy_amount_today', dp), `${dp}.buy_amount_today`),
      sell_amount_today: decimalOrNull(has(day, 'sell_amount_today', dp), `${dp}.sell_amount_today`),
      why: cellWhy(day, dp),
    },
  };
}

/** 자금 한 칸(서버 `runtime::capital`) — 금액 · 그 시각 · 원천, 금액이 없으면 null + 사유(0 이 아니다). */
export interface CapitalFigure {
  amount: string | null;
  as_of: string | null;
  source: string;
  blank_reason: string | null;
}

/**
 * 계좌의 자금 한 덩어리(정민님 2026-10-28 "전체 총 평가금액, 보유주식들 평가금액 … 지금 들어가있는 금액이 총 얼마이고 추매위해 남겨둔 금액은
 * 얼마고 여유 금액은 얼마인지") — 서버가 각 주인의 값을 그대로 모은 것: 총평가금액(증권사) · 보유 평가금액(증권사 보유 행 평가금액 합 — 표의 평가금액 칸과 같은 값) · 투입 금액(증권사 매입금액 합) ·
 * 걸린 매수 주문(러너 예약 합 · 건수) · 추매 예약 · 추매 부족 · 신규 진입 가능(러너 계획 예약). 화면은 더하거나 나누지 않는다.
 */
export interface Capital {
  currency: string;
  total_eval: CapitalFigure & { provisional_reason: string | null };
  holdings_value: CapitalFigure;
  invested: CapitalFigure;
  working_buys: CapitalFigure & { count: number | null };
  addbuy_reserved: CapitalFigure;
  addbuy_unfunded: CapitalFigure;
  free_cash: CapitalFigure;
  /** 러너 계획 예약이 판단한 현금 — `BROKER_ORDERABLE`(증권사) · `LEDGER`(증권사 현금을 못 써 마지막 증권사 값에서 이어진 장부 현금) · 모르면 null. */
  plan_cash_basis: string | null;
  /**
   * 대조 칸 `check` 에서 화면이 쓰는 셋(서버 값 그대로): 같은 증권사 응답의 주문가능현금(포트폴리오 맨 위 '현금' 하나) · 그 사유 · 러너가 판단한 현금
   * − 주문가능현금(0 이 아니면 그 차이를 현금 칸 아래에). 옛 서버(`check` 없음) = 셋 다 null.
   */
  orderable_cash: string | null;
  orderable_cash_blank_reason: string | null;
  plan_cash_vs_orderable: string | null;
  /** 값들이 어떻게 맞물리는지(서버 문장). */
  basis: string;
}

function parseCapitalFigure(value: unknown, path: string): CapitalFigure {
  const o = obj(value, path);
  const amount = decimalOrNull(has(o, 'amount', path), `${path}.amount`);
  const why = strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`);
  if (amount === null && why === null) fail(`${path}.blank_reason`, '금액이 없으면 사유', why);
  return {
    amount,
    as_of: timeOrNull(has(o, 'as_of', path), `${path}.as_of`),
    source: str(has(o, 'source', path), `${path}.source`),
    blank_reason: why,
  };
}

function parseCapitalOf(value: unknown, path: string): Capital {
  const o = obj(value, path);
  const f = (key: string) => parseCapitalFigure(has(o, key, path), `${path}.${key}`);
  const tp = `${path}.total_eval`;
  const total = obj(has(o, 'total_eval', path), tp);
  const prov = opt(total, 'provisional_reason');
  const wp = `${path}.working_buys`;
  const working = obj(has(o, 'working_buys', path), wp);
  const cp = `${path}.check`;
  const rawCheck = opt(o, 'check');
  const check = rawCheck === undefined || rawCheck === null ? null : obj(rawCheck, cp);
  return {
    currency: str(has(o, 'currency', path), `${path}.currency`),
    total_eval: {
      ...f('total_eval'),
      provisional_reason: prov === undefined || prov === null ? null : typeof prov === 'string' ? prov : reasonSentence(obj(prov, `${tp}.provisional_reason`), `${tp}.provisional_reason`),
    },
    holdings_value: f('holdings_value'),
    invested: f('invested'),
    working_buys: { ...f('working_buys'), count: intOrNull(has(working, 'count', wp), `${wp}.count`) },
    addbuy_reserved: f('addbuy_reserved'),
    addbuy_unfunded: f('addbuy_unfunded'),
    free_cash: f('free_cash'),
    plan_cash_basis: strOrNull(opt(o, 'plan_cash_basis') ?? null, `${path}.plan_cash_basis`),
    orderable_cash: check ? decimalOrNull(opt(check, 'orderable_cash') ?? null, `${cp}.orderable_cash`) : null,
    orderable_cash_blank_reason: check ? strOrNull(opt(check, 'orderable_cash_blank_reason') ?? null, `${cp}.orderable_cash_blank_reason`) : null,
    plan_cash_vs_orderable: check ? decimalOrNull(opt(check, 'plan_cash_vs_orderable') ?? null, `${cp}.plan_cash_vs_orderable`) : null,
    basis: str(has(o, 'basis', path), `${path}.basis`),
  };
}

/** 계좌 · 포트폴리오 모델의 `capital` 블록 — 형식이 어긋나도 모델 자체는 살리고 사유를 남긴다. 옛 서버(블록 없음)는 null + 사유. */
export function parseCapital(o: Obj, path: string): { capital: Capital | null; capital_blank_reason: string | null } {
  const why = strOrNull(opt(o, 'capital_blank_reason') ?? null, `${path}.capital_blank_reason`);
  if (!Object.prototype.hasOwnProperty.call(o, 'capital')) return { capital: null, capital_blank_reason: why ?? '서버가 자금 블록을 싣지 않음 — 이 데스크보다 옛 서버' };
  const raw = o.capital;
  if (raw === null) return { capital: null, capital_blank_reason: why ?? '자금 블록이 비었는데 서버가 사유를 싣지 않음' };
  try {
    return { capital: parseCapitalOf(raw, `${path}.capital`), capital_blank_reason: null };
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e);
    return { capital: null, capital_blank_reason: `자금 블록의 형식이 어긋남 — ${msg}` };
  }
}

/** 계좌 모델의 `broker_book` 블록 — 형식이 어긋나도 계좌 모델 자체는 살리고 사유를 남긴다. 옛 서버(블록 없음)는 null + 사유. */
function parseBrokerBook(o: Obj, path: string, defects: RowDefect[]): { broker_book: BrokerBook | null; broker_book_blank_reason: string | null } {
  const why = strOrNull(opt(o, 'broker_book_blank_reason') ?? null, `${path}.broker_book_blank_reason`);
  if (!Object.prototype.hasOwnProperty.call(o, 'broker_book')) return { broker_book: null, broker_book_blank_reason: why ?? '서버가 증권사 계좌 블록을 싣지 않음 — 이 데스크보다 옛 서버' };
  const raw = o.broker_book;
  if (raw === null) return { broker_book: null, broker_book_blank_reason: why ?? '증권사 계좌 블록이 비었는데 서버가 사유를 싣지 않음' };
  try {
    return { broker_book: parseBrokerBookOf(raw, `${path}.broker_book`, defects), broker_book_blank_reason: null };
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e);
    return { broker_book: null, broker_book_blank_reason: `증권사 계좌 블록의 형식이 어긋남 — ${msg}` };
  }
}

/** 러너 행 원문 — 객체인지와 시각 열(`*_at_ns` 는 원문 정수)만 본다. */
function parseBookRow(value: unknown, path: string): BookRow {
  return obj(value, path);
}

function parseAccountData(value: unknown, path: string): RuntimeAccountData {
  const o = obj(value, path);
  const defects: RowDefect[] = [];
  const book = (key: string, id: string) => {
    const v = has(o, key, path);
    return v === null ? null : lenientList(v, `${path}.${key}`, parseBookRow, defects, looseId(id));
  };
  const lots = has(o, 'lots', path);
  const fills = has(o, 'fills', path);
  const unexecuted = opt(o, 'unexecuted_orders');
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    runtime_source: parseRuntimeSource(has(o, 'runtime_source', path), `${path}.runtime_source`),
    ...parseBrokerBook(o, path, defects),
    ...parseCapital(o, path),
    ...parsePnlOf(o, path),
    account: parseAccount(has(o, 'account', path), `${path}.account`),
    account_blank_reason: strOrNull(has(o, 'account_blank_reason', path), `${path}.account_blank_reason`),
    control: parseControl(has(o, 'control', path), `${path}.control`),
    lots: lots === null ? null : lenientList(lots, `${path}.lots`, parseLotRow, defects, looseId('position_id')),
    valuation: parseAccountValuation(opt(o, 'valuation'), `${path}.valuation`),
    fx: parseFx(opt(o, 'fx'), `${path}.fx`),
    combined: parseCombined(opt(o, 'combined'), `${path}.combined`),
    reservations: book('reservations', 'reservation_id'),
    pending_buys: book('pending_buys', 'pending_id'),
    open_orders: book('open_orders', 'intent_id'),
    book_blank_reason: strOrNull(has(o, 'book_blank_reason', path), `${path}.book_blank_reason`),
    orders: book('orders', 'order_id'),
    unexecuted_orders: unexecuted === null ? null : list(unexecuted, `${path}.unexecuted_orders`, parseUnexecuted),
    fills: fills === null ? null : lenientList(fills, `${path}.fills`, parseFillRow, defects, looseId('fill_id')),
    execution_blank_reason: strOrNull(has(o, 'execution_blank_reason', path), `${path}.execution_blank_reason`),
    gaps: parseGaps(has(o, 'gaps', path), `${path}.gaps`),
    row_defects: parseServerDefects(has(o, 'row_defects', path), `${path}.row_defects`),
    defects,
  };
}

export function parseRuntimeAccount(raw: unknown): RuntimeAccountEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.account, parseAccountData);
}

// ─────────────────────────────── ui.runtime_health.v1 ───────────────────────────────

export interface SupervisorRow {
  state_dir: string;
  status: (typeof FILE_STATUSES)[number];
  phase: string | null;
  pid: number | null;
  started_at: string | null;
  observed_at: string | null;
  health_stale_after_ms: number | null;
  legacy_daemon_detected: boolean | null;
  legacy_autostart_detected: boolean | null;
  legacy_scan_incomplete: boolean | null;
  services: string[] | null;
  fault: string | null;
  blank_reason: string | null;
}

export interface ServiceClock {
  status: string | null;
  healthy: boolean | null;
  offset_ns: number | null;
  skew_budget_ns: number | null;
  sync_fault: string | null;
}

export interface ServiceRow {
  state_dir: string;
  service: string | null;
  file: string;
  status: (typeof FILE_STATUSES)[number];
  supervisor: {
    pid: number | null;
    running: boolean | null;
    restarts: number | null;
    started_at: string | null;
    last_snapshot_at: string | null;
    observed_at: string | null;
    health_stale: boolean | null;
    exit_code: number | null;
    fault: string | null;
  } | null;
  lifecycle_state: string | null;
  /** 수명 단계를 싣지 않은 까닭 — 준비 조건이 없는 자식(표면 · 수집기 · 계좌 조회기)은 기동(STARTING)이 정상 가동이라 서버가 비운다. */
  lifecycle_state_blank_reason: string | null;
  fenced: boolean | null;
  fault: string | null;
  execution_connected: boolean | null;
  broker_truth_healthy: boolean | null;
  broker_write_capable: boolean | null;
  new_risk_blocked: boolean | null;
  dirty_restart: boolean | null;
  host_safety_verified: boolean | null;
  release_identity: string | null;
  missing: { condition: string; reason: string | null; evidence: string | null }[] | null;
  unacked_frames: number | null;
  clock: ServiceClock | null;
  /** execd 주행(driver)이 연속 실패 중일 때만 — 자식 스냅샷 값 그대로(2026-10-13). 없으면 null. */
  driver_stall: DriverStall | null;
  /** O-30: execd 가 1분 넘게 못 보낸 위험 감소 주문(보호 청산 · 손절 · 익절) — 자식 스냅샷 값 그대로. 없으면 null. */
  exits_held: ExitsHeld | null;
  /**
   * 감독기가 띄우지 않고 맡은 자식(실거래 집행, 2026-10-14) — 작업 이름 · 제어 통로 연결 · 상태 파일 나이. 다른 자식은 null.
   * 실거래 집행은 꺼 둔 것이 정상일 수 있어 미가동을 '멈춤'이 아니라 주의로 그린다.
   */
  adopted: { task: string; control_connected: boolean; status_file_age_ms: number | null } | null;
  /** 맡은 자식이 떠 있지 않은 원인 코드(사유 레지스트리 ops) — 떠 있거나 맡은 자식이 아니면 null. */
  unavailable_code: string | null;
  blank_reason: string | null;
}

/** O-30: 거부 · 뒤로 밀림이 1분 넘게 이어진 위험 감소 주문(서버 `ExitsHeld`). */
export interface ExitsHeld {
  count: number;
  since_unix_ns: number;
  /** 가장 오래 묶인 주문의 지금 사유(집행기 문구 그대로 — `PREFLIGHT_UNOBSERVED: …` · `DEFERRED: …`). */
  reason: string;
  /** 그중 가장 오래 묶인 셋까지의 종목. */
  instruments: string[];
}

export interface DriverStall {
  code: string;
  detail: string;
  since_unix_ns: number;
  failed_ticks: number;
  /** 연속 20틱 또는 60초 실패 — 빨강. */
  stalled: boolean;
}

export interface RuntimeHealthData {
  runtime_source: RuntimeSource;
  /** 배포 폴더마다 러너 heartbeat(세대 10). 옛 모델이면 빈 목록이 아니라 null. */
  heartbeats: HeartbeatRow[] | null;
  /** 러너가 게시한 실행 모드(heartbeat) — 모드 배지의 원천. */
  execution_mode: ExecutionModeBlock | null;
  supervisors: SupervisorRow[];
  services: ServiceRow[];
  leases: { state_dir: string; db: string; writer: string; pid: string | number; acquired_at: string | null; heartbeat_at: string | null }[];
  generations: { state_dir: string; db: string; generation: number | null; expected_generation: number; status: string; blank_reason: string | null }[];
  alerts: { state_dir: string; alert_id: string; severity: string; state: string; incident_id: string | null; first_seen: string | null; last_seen: string | null; count: number; evidence: unknown }[];
  /** `held` = an older version kept NO_NEW beside its strategy's member to manage the lots it entered (FIX-1025 C6(c)); false on an older server. */
  packages: { active_revision: number | null; members: { state_dir: string; strategy_id: string; package_id: string; version: string | null; runtime_state: string; held: boolean }[]; blank_reason: string | null };
  gaps: Gap[];
  defects: RowDefect[];
}

export type RuntimeHealthEnvelope = Envelope<typeof RUNTIME_SCHEMA.health, RuntimeHealthData>;

function parseHealthData(value: unknown, path: string): RuntimeHealthData {
  const o = obj(value, path);
  const defects: RowDefect[] = [];
  const packages = obj(has(o, 'packages', path), `${path}.packages`);
  const heartbeats = opt(o, 'heartbeats');
  return {
    runtime_source: parseRuntimeSource(has(o, 'runtime_source', path), `${path}.runtime_source`),
    heartbeats: heartbeats === null ? null : lenientList(heartbeats, `${path}.heartbeats`, parseHeartbeat, defects, looseId('state_dir')),
    execution_mode: parseExecutionMode(opt(o, 'execution_mode'), `${path}.execution_mode`),
    supervisors: lenientList(has(o, 'supervisors', path), `${path}.supervisors`, (v, p) => {
      const s = obj(v, p);
      const services = has(s, 'services', p);
      return {
        state_dir: str(has(s, 'state_dir', p), `${p}.state_dir`),
        status: oneOf(has(s, 'status', p), `${p}.status`, FILE_STATUSES),
        phase: strOrNull(has(s, 'phase', p), `${p}.phase`),
        pid: intOrNull(has(s, 'pid', p), `${p}.pid`),
        started_at: timeOrNull(has(s, 'started_at', p), `${p}.started_at`),
        observed_at: timeOrNull(has(s, 'observed_at', p), `${p}.observed_at`),
        health_stale_after_ms: numOrNull(has(s, 'health_stale_after_ms', p), `${p}.health_stale_after_ms`),
        legacy_daemon_detected: boolOrNull(has(s, 'legacy_daemon_detected', p), `${p}.legacy_daemon_detected`),
        legacy_autostart_detected: boolOrNull(has(s, 'legacy_autostart_detected', p), `${p}.legacy_autostart_detected`),
        legacy_scan_incomplete: boolOrNull(has(s, 'legacy_scan_incomplete', p), `${p}.legacy_scan_incomplete`),
        services: services === null ? null : strList(services, `${p}.services`),
        fault: strOrNull(has(s, 'fault', p), `${p}.fault`),
        blank_reason: blankReasonRequired(s, p),
      };
    }, defects, looseId('state_dir')),
    services: lenientList(has(o, 'services', path), `${path}.services`, (v, p) => {
      const s = obj(v, p);
      const missing = has(s, 'missing', p);
      return {
        state_dir: str(has(s, 'state_dir', p), `${p}.state_dir`),
        service: strOrNull(has(s, 'service', p), `${p}.service`),
        file: str(has(s, 'file', p), `${p}.file`),
        status: oneOf(has(s, 'status', p), `${p}.status`, FILE_STATUSES),
        supervisor: nullableObj(has(s, 'supervisor', p), `${p}.supervisor`, (m, mp) => ({
          pid: intOrNull(has(m, 'pid', mp), `${mp}.pid`),
          running: boolOrNull(has(m, 'running', mp), `${mp}.running`),
          restarts: intOrNull(has(m, 'restarts', mp), `${mp}.restarts`),
          started_at: timeOrNull(has(m, 'started_at', mp), `${mp}.started_at`),
          last_snapshot_at: timeOrNull(has(m, 'last_snapshot_at', mp), `${mp}.last_snapshot_at`),
          observed_at: timeOrNull(has(m, 'observed_at', mp), `${mp}.observed_at`),
          health_stale: boolOrNull(has(m, 'health_stale', mp), `${mp}.health_stale`),
          exit_code: numOrNull(has(m, 'exit_code', mp), `${mp}.exit_code`),
          fault: strOrNull(has(m, 'fault', mp), `${mp}.fault`),
        })),
        lifecycle_state: strOrNull(has(s, 'lifecycle_state', p), `${p}.lifecycle_state`),
        lifecycle_state_blank_reason: strOrNull(opt(s, 'lifecycle_state_blank_reason'), `${p}.lifecycle_state_blank_reason`),
        fenced: boolOrNull(has(s, 'fenced', p), `${p}.fenced`),
        fault: strOrNull(has(s, 'fault', p), `${p}.fault`),
        execution_connected: boolOrNull(has(s, 'execution_connected', p), `${p}.execution_connected`),
        broker_truth_healthy: boolOrNull(has(s, 'broker_truth_healthy', p), `${p}.broker_truth_healthy`),
        broker_write_capable: boolOrNull(has(s, 'broker_write_capable', p), `${p}.broker_write_capable`),
        new_risk_blocked: boolOrNull(has(s, 'new_risk_blocked', p), `${p}.new_risk_blocked`),
        dirty_restart: boolOrNull(has(s, 'dirty_restart', p), `${p}.dirty_restart`),
        host_safety_verified: boolOrNull(has(s, 'host_safety_verified', p), `${p}.host_safety_verified`),
        release_identity: strOrNull(has(s, 'release_identity', p), `${p}.release_identity`),
        missing:
          missing === null
            ? null
            : list(missing, `${p}.missing`, (m, mp) => {
                const mo = obj(m, mp);
                return {
                  condition: str(has(mo, 'condition', mp), `${mp}.condition`),
                  reason: strOrNull(opt(mo, 'reason'), `${mp}.reason`),
                  evidence: strOrNull(opt(mo, 'evidence'), `${mp}.evidence`),
                };
              }),
        unacked_frames: numOrNull(has(s, 'unacked_frames', p), `${p}.unacked_frames`),
        clock: nullableObj(has(s, 'clock', p), `${p}.clock`, (c, cp) => ({
          status: strOrNull(has(c, 'status', cp), `${cp}.status`),
          healthy: boolOrNull(has(c, 'healthy', cp), `${cp}.healthy`),
          offset_ns: numOrNull(has(c, 'offset_ns', cp), `${cp}.offset_ns`),
          skew_budget_ns: numOrNull(has(c, 'skew_budget_ns', cp), `${cp}.skew_budget_ns`),
          sync_fault: strOrNull(has(c, 'sync_fault', cp), `${cp}.sync_fault`),
        })),
        adopted: nullableObj(opt(s, 'adopted'), `${p}.adopted`, (a, ap) => ({
          task: str(has(a, 'task', ap), `${ap}.task`),
          control_connected: has(a, 'control_connected', ap) === true,
          status_file_age_ms: numOrNull(opt(a, 'status_file_age_ms'), `${ap}.status_file_age_ms`),
        })),
        unavailable_code: strOrNull(opt(s, 'unavailable_code'), `${p}.unavailable_code`),
        driver_stall: nullableObj(opt(s, 'driver_stall'), `${p}.driver_stall`, (d, dp) => ({
          code: str(has(d, 'code', dp), `${dp}.code`),
          detail: str(has(d, 'detail', dp), `${dp}.detail`),
          since_unix_ns: num(has(d, 'since_unix_ns', dp), `${dp}.since_unix_ns`),
          failed_ticks: num(has(d, 'failed_ticks', dp), `${dp}.failed_ticks`),
          // 백엔드는 항상 참·거짓을 낸다; null 이면 형식 위반이라 멈춤으로 본다(빨강 쪽으로).
          stalled: boolOrNull(has(d, 'stalled', dp), `${dp}.stalled`) !== false,
        })),
        exits_held: nullableObj(opt(s, 'exits_held'), `${p}.exits_held`, (h, hp) => ({
          count: num(has(h, 'count', hp), `${hp}.count`),
          since_unix_ns: num(has(h, 'since_unix_ns', hp), `${hp}.since_unix_ns`),
          reason: str(has(h, 'reason', hp), `${hp}.reason`),
          instruments: list(has(h, 'instruments', hp), `${hp}.instruments`, (v, ip) => str(v, ip)),
        })),
        blank_reason: blankReasonRequired(s, p),
      };
    }, defects, looseId('file')),
    leases: list(has(o, 'leases', path), `${path}.leases`, (v, p) => {
      const l = obj(v, p);
      const pid = has(l, 'pid', p);
      return {
        state_dir: str(has(l, 'state_dir', p), `${p}.state_dir`),
        db: str(has(l, 'db', p), `${p}.db`),
        writer: str(has(l, 'writer', p), `${p}.writer`),
        pid: typeof pid === 'number' ? pid : str(pid, `${p}.pid`),
        acquired_at: timeOrNull(has(l, 'acquired_at', p), `${p}.acquired_at`),
        heartbeat_at: timeOrNull(has(l, 'heartbeat_at', p), `${p}.heartbeat_at`),
      };
    }),
    generations: list(has(o, 'generations', path), `${path}.generations`, (v, p) => {
      const g = obj(v, p);
      return {
        state_dir: str(has(g, 'state_dir', p), `${p}.state_dir`),
        db: str(has(g, 'db', p), `${p}.db`),
        generation: intOrNull(has(g, 'generation', p), `${p}.generation`),
        expected_generation: num(has(g, 'expected_generation', p), `${p}.expected_generation`),
        status: str(has(g, 'status', p), `${p}.status`),
        blank_reason: blankReasonRequired(g, p),
      };
    }),
    alerts: lenientList(has(o, 'alerts', path), `${path}.alerts`, (v, p) => {
      const a = obj(v, p);
      return {
        state_dir: str(has(a, 'state_dir', p), `${p}.state_dir`),
        alert_id: str(has(a, 'alert_id', p), `${p}.alert_id`),
        severity: str(has(a, 'severity', p), `${p}.severity`),
        state: str(has(a, 'state', p), `${p}.state`),
        incident_id: strOrNull(has(a, 'incident_id', p), `${p}.incident_id`),
        first_seen: timeOrNull(has(a, 'first_seen', p), `${p}.first_seen`),
        last_seen: timeOrNull(has(a, 'last_seen', p), `${p}.last_seen`),
        count: num(has(a, 'count', p), `${p}.count`),
        evidence: has(a, 'evidence', p),
      };
    }, defects, looseId('alert_id')),
    packages: {
      active_revision: intOrNull(has(packages, 'active_revision', `${path}.packages`), `${path}.packages.active_revision`),
      members: list(has(packages, 'members', `${path}.packages`), `${path}.packages.members`, (v, p) => {
        const m = obj(v, p);
        return {
          state_dir: str(has(m, 'state_dir', p), `${p}.state_dir`),
          strategy_id: str(has(m, 'strategy_id', p), `${p}.strategy_id`),
          package_id: str(has(m, 'package_id', p), `${p}.package_id`),
          version: strOrNull(has(m, 'version', p), `${p}.version`),
          runtime_state: str(has(m, 'runtime_state', p), `${p}.runtime_state`),
          held: boolOrNull(opt(m, 'held'), `${p}.held`) ?? false,
        };
      }),
      blank_reason: blankReasonRequired(packages, `${path}.packages`),
    },
    gaps: parseGaps(has(o, 'gaps', path), `${path}.gaps`),
    defects,
  };
}

export function parseRuntimeHealth(raw: unknown): RuntimeHealthEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.health, parseHealthData);
}

// ─────────────────────────────── 요청 때 읽는 네 모델(P-02·03·04·05) ───────────────────────────────

export interface RuntimeLaneData {
  market: RuntimeMarket;
  lane: string;
  offset: number;
  limit: number;
  total_count: number;
  rows: CandidateRow[];
  row_defects: ServerDefect[];
  blank_reason: string | null;
  defects: RowDefect[];
}
export type RuntimeLaneEnvelope = Envelope<typeof RUNTIME_SCHEMA.lane, RuntimeLaneData>;

export function parseRuntimeLane(raw: unknown): RuntimeLaneEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.lane, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      lane: str(has(o, 'lane', path), `${path}.lane`),
      offset: num(has(o, 'offset', path), `${path}.offset`),
      limit: num(has(o, 'limit', path), `${path}.limit`),
      total_count: num(has(o, 'total_count', path), `${path}.total_count`),
      rows: lenientList(has(o, 'rows', path), `${path}.rows`, parseCandidateRow, defects, looseId('candidate_id')),
      row_defects: parseServerDefects(has(o, 'row_defects', path), `${path}.row_defects`),
      blank_reason: blankReasonRequired(o, path),
      defects,
    };
  });
}

export const TAG_STATUSES = ['TAGGED', 'SESSION_PASSED', 'NO_SCREEN'] as const;
export type TagStatus = (typeof TAG_STATUSES)[number];

export interface TagEntry {
  tag: string;
  /** 측정 가족(`stock_strategy::candidate_tags::family_of` — 사전 `tagFamily`). */
  family: string;
}

export interface CandidateTags {
  status: TagStatus | null;
  /** 태그 규칙 판(`candidate-tags.<날짜>.<n>`). */
  rule: string | null;
  /** 화면을 계산한 시각(그때 알 수 있던 입력만 읽음). */
  screened_at: string | null;
  /** 화면의 기준 완료 일봉(세션 이름표). */
  as_of_bar: string | null;
  present: TagEntry[] | null;
  /** 입력이 없어 판정 못 한 태그(없음이 아니다). */
  undecided: TagEntry[] | null;
  why: string | null;
  cause: ReasonCause | null;
}

function parseTagEntries(value: unknown, path: string): TagEntry[] | null {
  if (value === null) return null;
  return list(value, path, (v, p) => {
    const e = obj(v, p);
    return { tag: str(has(e, 'tag', p), `${p}.tag`), family: str(has(e, 'family', p), `${p}.family`) };
  });
}

export function parseCandidateTags(value: unknown, path: string): CandidateTags | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    status: oneOfOrNull(has(o, 'status', path), `${path}.status`, TAG_STATUSES),
    rule: strOrNull(has(o, 'rule', path), `${path}.rule`),
    screened_at: timeOrNull(has(o, 'screened_at', path), `${path}.screened_at`),
    as_of_bar: timeOrNull(has(o, 'as_of_bar', path), `${path}.as_of_bar`),
    present: parseTagEntries(has(o, 'present', path), `${path}.present`),
    undecided: parseTagEntries(has(o, 'undecided', path), `${path}.undecided`),
    why: strOrNull(has(o, 'why', path), `${path}.why`),
    cause: parseCause(has(o, 'cause', path), `${path}.cause`),
  };
}

/**
 * ③ 셋업 후보 쌍의 자본 순위 — 배포가 고정한 우선순위 표에서 계획기와 같은 `plan::rank_of` 로 읽은 순위와 그 쌍을 거래하는 패키지.
 * 순위가 없으면 `rank: null` + 서버 사유(셋업 후보 아님 · 배포를 못 읽음 · 쌍을 거래하는 패키지 없음 · 표에 행 없음).
 */
export interface CapitalRank {
  rank: number | null;
  /** `<전략 id>@<판>` — 쌍을 거래하는 배포 패키지를 못 찾으면 null. */
  package: string | null;
  rank_blank_reason: string | null;
}

export function parseCapitalRank(value: unknown, path: string): CapitalRank | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    rank: intOrNull(has(o, 'rank', path), `${path}.rank`),
    package: strOrNull(has(o, 'package', path), `${path}.package`),
    rank_blank_reason: strOrNull(has(o, 'rank_blank_reason', path), `${path}.rank_blank_reason`),
  };
}

/** 러너의 그 시장 열린 역 건수(§16 `lanes.open` 과 같은 것 — §17 discover · §15 candidate_row 의 runner 블록). */
export interface RunnerLane {
  state: string;
  entry_state: string | null;
  count: number;
}

export function parseRunnerLanes(value: unknown, path: string): RunnerLane[] | null {
  if (value === null) return null;
  return list(value, path, (l, lp) => {
    const lo = obj(l, lp);
    return {
      state: str(has(lo, 'state', lp), `${lp}.state`),
      entry_state: strOrNull(has(lo, 'entry_state', lp), `${lp}.entry_state`),
      count: intOrNull(has(lo, 'count', lp), `${lp}.count`) ?? 0,
    };
  });
}

/** 목록의 러너 후보 행(§17 `ui.discover.v1` runner · §15 `ui.candidate_row.v1` runner) — Z4 행 + 러너가 다시 적은 등급·화면 문서. */
export type RunnerCandidateRow = CandidateRow & {
  /** 키가 없는 옛 생산자 응답은 null(화면은 계약 공백). */
  candidate_grade: CandidateGrade | null;
};

export function parseRunnerCandidateRow(value: unknown, path: string): RunnerCandidateRow {
  return { ...parseCandidateRow(value, path), candidate_grade: parseCandidateGradeOpt(obj(value, path), path) };
}

export interface RuntimeCandidateData {
  market: string | null;
  candidate: CandidateRow;
  positions: { position_id: string; account_id: string }[];
  row_defects: ServerDefect[];
  defects: RowDefect[];
  /** §15 후보의 가장 최근 자본 결정에 러너가 각인한 플레이북 점수카드 — 없으면 null + 서버 사유. 옛 서버 = null(사유 없음). */
  score_card: ScoreCard | null;
  score_card_blank_reason: string | null;
  /** ③ 러너가 시나리오 평가 문서에 다시 적은 등급·화면(`candidateGrade.ts`) — 키가 없는 옛 서버 = null(계약 공백). */
  candidate_grade: CandidateGrade | null;
  /** ③ 발견 태그 행 — 키가 없는 옛 서버 = null. */
  tags: CandidateTags | null;
  /** ③ 셋업 쌍의 자본 순위 — 키가 없는 옛 서버 = null. */
  capital_rank: CapitalRank | null;
}
export type RuntimeCandidateEnvelope = Envelope<typeof RUNTIME_SCHEMA.candidate, RuntimeCandidateData>;

export function parseRuntimeCandidate(raw: unknown): RuntimeCandidateEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.candidate, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    return {
      market: strOrNull(has(o, 'market', path), `${path}.market`),
      candidate: parseCandidateRow(has(o, 'candidate', path), `${path}.candidate`),
      candidate_grade: parseCandidateGradeOpt(o, path),
      tags: parseCandidateTags(opt(o, 'tags'), `${path}.tags`),
      capital_rank: parseCapitalRank(opt(o, 'capital_rank'), `${path}.capital_rank`),
      positions: list(has(o, 'positions', path), `${path}.positions`, (v, p) => {
        const l = obj(v, p);
        return { position_id: str(has(l, 'position_id', p), `${p}.position_id`), account_id: str(has(l, 'account_id', p), `${p}.account_id`) };
      }),
      row_defects: parseServerDefects(has(o, 'row_defects', path), `${path}.row_defects`),
      defects,
      score_card: parseScoreCard(opt(o, 'score_card'), `${path}.score_card`),
      score_card_blank_reason: strOrNull(opt(o, 'score_card_blank_reason'), `${path}.score_card_blank_reason`),
    };
  });
}

export interface RuntimePositionData {
  market: string | null;
  position: PositionRow;
  lot_events: { causal_seq: number; fill_id: string; price: string; allocator: unknown }[];
  fills: FillRow[] | null;
  fills_blank_reason: string | null;
  defects: RowDefect[];
}
export type RuntimePositionEnvelope = Envelope<typeof RUNTIME_SCHEMA.position, RuntimePositionData>;

export function parseRuntimePosition(raw: unknown): RuntimePositionEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.position, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    const fills = has(o, 'fills', path);
    return {
      market: strOrNull(has(o, 'market', path), `${path}.market`),
      position: parsePositionRow(has(o, 'position', path), `${path}.position`),
      lot_events: list(has(o, 'lot_events', path), `${path}.lot_events`, (v, p) => {
        const e = obj(v, p);
        return {
          causal_seq: num(has(e, 'causal_seq', p), `${p}.causal_seq`),
          fill_id: str(has(e, 'fill_id', p), `${p}.fill_id`),
          price: decimal(has(e, 'price', p), `${p}.price`),
          allocator: has(e, 'allocator', p),
        };
      }),
      fills: fills === null ? null : lenientList(fills, `${path}.fills`, parseFillRow, defects, looseId('fill_id')),
      fills_blank_reason: strOrNull(has(o, 'fills_blank_reason', path), `${path}.fills_blank_reason`),
      defects,
    };
  });
}

/** 요청 때 읽는 네 모델의 주소(쿼리 순서 고정). */
export type RuntimeRequest =
  | { kind: 'lane'; market: RuntimeMarket; lane: string; offset: number; limit: number }
  | { kind: 'candidate'; id: string }
  | { kind: 'position'; id: string }
  | { kind: 'portfolio'; market: RuntimeMarket }
  | { kind: 'holdingEvents'; market: RuntimeMarket }
  | { kind: 'gates'; market: RuntimeMarket }
  | { kind: 'portfolioRisk'; market: RuntimeMarket }
  /** `rows: 'LOT'` = 로트만(자동매매 보유 표 — 열린 시나리오 전부를 받지 않음). */
  | { kind: 'scenarioBoard'; market: RuntimeMarket; rows?: 'LOT' }
  /** 계좌 손익(모의 = 증권사 마감 잔고 기록, 실계좌 = 토스 표본). */
  | { kind: 'pnl'; market: RuntimeMarket; account: 'paper' | 'toss' }
  /** 자동매매 › 후보 — 세션(없으면 서버 기본 = 후보가 있는 다음 세션) · 한 후보(종목 = 러너 종목 id, 셋업 코드). */
  /** 후보 장부 — 시장 전체(후보 화면), 종목 하나(`symbol`, 종목 화면), 단계 거름(`stages`, 브리핑). */
  | { kind: 'aiSelection'; market: RuntimeMarket; session?: string; symbol?: string; stages?: readonly string[] }
  | { kind: 'aiSelectionDetail'; market: RuntimeMarket; symbol: string; setup: string; session?: string }
  /** 자동매매 › 수익 — AI 관문 성과(시장 하나). */
  | { kind: 'aiMeasure'; market: RuntimeMarket }
  /** 시스템 › 상태 — AI 선정 사용액(두 시장 합계, 시장 없음). */
  | { kind: 'aiSpend' }
  /** 자동매매 › 전략 — 패키지 집합은 하나, 보유는 그 시장 것. */
  | { kind: 'strategies'; market: RuntimeMarket };

export function runtimePath(req: RuntimeRequest): string {
  switch (req.kind) {
    case 'lane':
      return `/api/v1/runtime/lane?${new URLSearchParams({ market: req.market, lane: req.lane, offset: String(req.offset), limit: String(req.limit) })}`;
    case 'candidate':
      return `/api/v1/runtime/candidate?${new URLSearchParams({ id: req.id })}`;
    case 'position':
      return `/api/v1/runtime/position?${new URLSearchParams({ id: req.id })}`;
    case 'portfolio':
      return `/api/v1/runtime/portfolio?${new URLSearchParams({ market: req.market })}`;
    case 'holdingEvents':
      return `/api/v1/runtime/holding-events?${new URLSearchParams({ market: req.market })}`;
    case 'gates':
      return `/api/v1/runtime/gates?${new URLSearchParams({ market: req.market })}`;
    case 'portfolioRisk':
      return `/api/v1/runtime/portfolio-risk?${new URLSearchParams({ market: req.market })}`;
    case 'scenarioBoard':
      return `/api/v1/runtime/scenario-board?${new URLSearchParams({ market: req.market, ...(req.rows ? { rows: req.rows } : {}) })}`;
    case 'pnl':
      return `/api/v1/runtime/pnl?${new URLSearchParams({ market: req.market, account: req.account })}`;
    case 'aiSelection':
      return `/api/v1/ai/selection?${new URLSearchParams({ market: req.market, ...(req.session ? { session: req.session } : {}), ...(req.symbol ? { symbol: req.symbol } : {}), ...(req.stages?.length ? { stage: req.stages.join(',') } : {}) })}`;
    case 'aiSelectionDetail':
      return `/api/v1/ai/selection/detail?${new URLSearchParams({ market: req.market, symbol: req.symbol, setup: req.setup, ...(req.session ? { session: req.session } : {}) })}`;
    case 'aiMeasure':
      return `/api/v1/ai/measure?${new URLSearchParams({ market: req.market })}`;
    case 'aiSpend':
      return '/api/v1/ai/spend';
    case 'strategies':
      return `/api/v1/runtime/strategies?${new URLSearchParams({ market: req.market })}`;
  }
}

export type RuntimeDetailEnvelope =
  | RuntimeLaneEnvelope
  | RuntimeCandidateEnvelope
  | RuntimePositionEnvelope
  | RuntimePortfolioEnvelope
  | HoldingEventsEnvelope
  | GatesEnvelope
  | PortfolioRiskEnvelope
  | ScenarioBoardEnvelope
  | PnlEnvelope
  | AiSelectionEnvelope
  | AiSelectionDetailEnvelope
  | AiMeasureEnvelope
  | AiSpendEnvelope
  | StrategiesEnvelope;

export function parseRuntimeDetail(kind: RuntimeRequest['kind'], raw: unknown): RuntimeDetailEnvelope {
  switch (kind) {
    case 'lane':
      return parseRuntimeLane(raw);
    case 'candidate':
      return parseRuntimeCandidate(raw);
    case 'position':
      return parseRuntimePosition(raw);
    case 'portfolio':
      return parseRuntimePortfolio(raw);
    case 'holdingEvents':
      return parseHoldingEvents(raw);
    case 'gates':
      return parseRuntimeGates(raw);
    case 'portfolioRisk':
      return parsePortfolioRisk(raw);
    case 'scenarioBoard':
      return parseScenarioBoard(raw);
    case 'pnl':
      return parseRuntimePnl(raw);
    case 'aiSelection':
      return parseAiSelection(raw);
    case 'aiSelectionDetail':
      return parseAiSelectionDetail(raw);
    case 'aiMeasure':
      return parseAiMeasure(raw);
    case 'aiSpend':
      return parseAiSpend(raw);
    case 'strategies':
      return parseStrategies(raw);
  }
}

/** 한 페이지 크기(§16 기본 50 · 상한 200). */
export const RUNTIME_PAGE = 50;

/** P-04 레인 이름(`lanes` 의 역 한 곳) → 요청 `lane` 값. */
export function laneKey(state: CandidateState, detail: string | null): string {
  return detail ? `${state}:${detail}` : state;
}

// ─────────────── §18 ui.runtime_portfolio.v1 (요청 때 읽음) ───────────────

function bool(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') fail(path, '불리언', value);
  return value;
}

export interface Allocation {
  book_at_cost: string;
  components: { key: string; amount: string; share_bp: number | null }[];
  by_sleeve: { sleeve: string; positions: number; cost_basis: string; share_bp: number | null }[];
  sleeve_cost_total: string;
  sleeves_match_deployed: boolean;
}

/** 증권사 잔고 응답의 이 종목 행(KIS VTTC8434R / VTTS3012R output1) — 값은 증권사 10진 문자열 그대로, 계산 없음. */
export interface BrokerHolding {
  symbol: string;
  qty: number | null;
  /** 매입평균가격. */
  avg_price: string | null;
  /** 현재가. */
  price: string | null;
  /** 매입금액. */
  purchase_amount: string | null;
  /** 평가금액. */
  eval_amount: string | null;
  /** 평가손익금액. */
  pnl: string | null;
  /** 평가손익율(%). */
  pnl_rate_pct: string | null;
  /** 같은 종목을 든 러너 lot 수 — 증권사는 종목당 한 행. */
  lots_of_symbol: number | null;
  /** 증권사 보유 중 로트들 자신의 수량을 넘는 주식(직접 보유분) — 없거나 못 읽으면 null. */
  external_qty: number | null;
  as_of: string | null;
}

export type HoldingRow = PositionRow & {
  share_bp: number | null;
  /** 증권사 잔고 행(옛 서버·미보고면 null + 사유). */
  broker: BrokerHolding | null;
  broker_blank_reason: string | null;
  /**
   * 계좌 손익 묶음의 이 종목 행(서버 `pnl_row`, 10-28 — 보유수량 × 기준가 − 매입금액, 위 칸 평가손익과 같은 값의 행). 같은 종목의 첫 보유
   * 로트에만 — 나머지 · 체결 전 · 옛 서버는 null + 사유.
   */
  pnl_row: PnlHolding | null;
  pnl_row_blank_reason: string | null;
};

/** 계좌 단위 증권사 잔고 행 묶음(`broker_holdings`). */
export interface BrokerHoldings {
  status: string;
  source_tr: string | null;
  as_of: string | null;
  rows: BrokerHolding[];
  blank_reason: string | null;
}

function parseBrokerHolding(value: unknown, path: string): BrokerHolding {
  const o = obj(value, path);
  return {
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    qty: intOrNull(opt(o, 'qty'), `${path}.qty`),
    avg_price: decimalOrNull(opt(o, 'avg_price'), `${path}.avg_price`),
    price: decimalOrNull(opt(o, 'price'), `${path}.price`),
    purchase_amount: decimalOrNull(opt(o, 'purchase_amount'), `${path}.purchase_amount`),
    eval_amount: decimalOrNull(opt(o, 'eval_amount'), `${path}.eval_amount`),
    pnl: decimalOrNull(opt(o, 'pnl'), `${path}.pnl`),
    pnl_rate_pct: decimalOrNull(opt(o, 'pnl_rate_pct'), `${path}.pnl_rate_pct`),
    lots_of_symbol: intOrNull(opt(o, 'lots_of_symbol'), `${path}.lots_of_symbol`),
    external_qty: intOrNull(opt(o, 'external_qty'), `${path}.external_qty`),
    as_of: timeOrNull(opt(o, 'as_of'), `${path}.as_of`),
  };
}

/** 보유 행의 broker 블록 — 형식이 어긋나도 보유 행 자체는 살리고 사유를 남긴다. */
function parseHoldingBroker(o: Obj, path: string): { broker: BrokerHolding | null; broker_blank_reason: string | null } {
  const raw = opt(o, 'broker');
  const why = strOrNull(opt(o, 'broker_blank_reason'), `${path}.broker_blank_reason`);
  if (!Object.prototype.hasOwnProperty.call(o, 'broker')) return { broker: null, broker_blank_reason: why ?? '서버가 증권사 잔고 행을 싣지 않음 — 옛 서버' };
  if (raw === null) return { broker: null, broker_blank_reason: why };
  try {
    return { broker: parseBrokerHolding(raw, `${path}.broker`), broker_blank_reason: null };
  } catch (e) {
    return { broker: null, broker_blank_reason: `증권사 잔고 행 형식 오류 — ${e instanceof Error ? e.message : String(e)}` };
  }
}

/** 보유 행의 `pnl_row` — 형식이 어긋나도 보유 행 자체는 살리고 사유를 남긴다. */
function parseHoldingPnl(o: Obj, path: string): { pnl_row: PnlHolding | null; pnl_row_blank_reason: string | null } {
  if (!Object.prototype.hasOwnProperty.call(o, 'pnl_row')) return { pnl_row: null, pnl_row_blank_reason: '서버가 계좌 손익 행을 싣지 않음 — 옛 서버' };
  const why = strOrNull(opt(o, 'pnl_row_blank_reason') ?? null, `${path}.pnl_row_blank_reason`);
  try {
    const row = parsePnlRow(opt(o, 'pnl_row'), `${path}.pnl_row`);
    return { pnl_row: row, pnl_row_blank_reason: row === null ? why : null };
  } catch (e) {
    return { pnl_row: null, pnl_row_blank_reason: `계좌 손익 행 형식 오류 — ${e instanceof Error ? e.message : String(e)}` };
  }
}

function parseBrokerHoldings(value: unknown, path: string, defects: RowDefect[]): BrokerHoldings | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    status: str(has(o, 'status', path), `${path}.status`),
    source_tr: strOrNull(opt(o, 'source_tr'), `${path}.source_tr`),
    as_of: timeOrNull(opt(o, 'as_of'), `${path}.as_of`),
    rows: lenientList(has(o, 'rows', path), `${path}.rows`, parseBrokerHolding, defects, looseId('symbol')),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}

export interface RuntimePortfolioData {
  market: RuntimeMarket;
  account: RuntimeAccount | null;
  account_blank_reason: string | null;
  allocation: Allocation | null;
  holdings: HoldingRow[] | null;
  /** 증권사 잔고 응답의 종목별 행(옛 서버면 null). */
  broker_holdings: BrokerHoldings | null;
  /** 이 시장 계좌의 평가 NAV(러너 표시 평가). */
  valuation: AccountValuation | null;
  /** 리스크 예산(P3) — 옛 서버면 null. */
  risk_budget: RiskBudget | null;
  /** 자금 한 덩어리(서버 `capital`, 10-28) — 없으면 null + `capital_blank_reason`. */
  capital: Capital | null;
  capital_blank_reason: string | null;
  /** 계좌 손익 묶음(서버 `pnl`, 10-28) — 없으면 null + `pnl_blank_reason`. */
  pnl: AccountPnl | null;
  pnl_blank_reason: string | null;
  row_defects: ServerDefect[];
  blank_reason: string | null;
  defects: RowDefect[];
}
export type RuntimePortfolioEnvelope = Envelope<typeof RUNTIME_SCHEMA.portfolio, RuntimePortfolioData>;

export function parseRuntimePortfolio(raw: unknown): RuntimePortfolioEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.portfolio, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    const holdings = has(o, 'holdings', path);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      account: parseAccount(has(o, 'account', path), `${path}.account`),
      account_blank_reason: strOrNull(has(o, 'account_blank_reason', path), `${path}.account_blank_reason`),
      allocation: nullableObj(has(o, 'allocation', path), `${path}.allocation`, (a, p) => ({
        book_at_cost: decimal(has(a, 'book_at_cost', p), `${p}.book_at_cost`),
        components: list(has(a, 'components', p), `${p}.components`, (c, cp) => {
          const co = obj(c, cp);
          return { key: str(has(co, 'key', cp), `${cp}.key`), amount: decimal(has(co, 'amount', cp), `${cp}.amount`), share_bp: intOrNull(has(co, 'share_bp', cp), `${cp}.share_bp`) };
        }),
        by_sleeve: list(has(a, 'by_sleeve', p), `${p}.by_sleeve`, (s, sp) => {
          const so = obj(s, sp);
          return {
            sleeve: str(has(so, 'sleeve', sp), `${sp}.sleeve`),
            positions: num(has(so, 'positions', sp), `${sp}.positions`),
            cost_basis: decimal(has(so, 'cost_basis', sp), `${sp}.cost_basis`),
            share_bp: intOrNull(has(so, 'share_bp', sp), `${sp}.share_bp`),
          };
        }),
        sleeve_cost_total: decimal(has(a, 'sleeve_cost_total', p), `${p}.sleeve_cost_total`),
        sleeves_match_deployed: bool(has(a, 'sleeves_match_deployed', p), `${p}.sleeves_match_deployed`),
      })),
      holdings:
        holdings === null
          ? null
          : lenientList(
              holdings,
              `${path}.holdings`,
              (h, hp) => ({
                ...parsePositionRow(h, hp),
                share_bp: intOrNull(has(obj(h, hp), 'share_bp', hp), `${hp}.share_bp`),
                ...parseHoldingBroker(obj(h, hp), hp),
                ...parseHoldingPnl(obj(h, hp), hp),
              }),
              defects,
              looseId('position_id'),
            ),
      broker_holdings: parseBrokerHoldings(opt(o, 'broker_holdings'), `${path}.broker_holdings`, defects),
      valuation: parseAccountValuation(opt(o, 'valuation'), `${path}.valuation`),
      risk_budget: parseRiskBudget(opt(o, 'risk_budget'), `${path}.risk_budget`),
      ...parseCapital(o, path),
      ...parsePnlOf(o, path),
      row_defects: parseServerDefects(has(o, 'row_defects', path), `${path}.row_defects`),
      blank_reason: blankReasonRequired(o, path),
      defects,
    };
  });
}
