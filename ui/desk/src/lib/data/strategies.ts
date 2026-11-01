/**
 * `ui.strategies.v1` — 자동매매 › 전략(DESK-1101 §5-7, plan/impl/DESK-1101-RUN.md P2-6 시안 B). 생산자 = `stock-surface`
 * `GET /api/v1/runtime/strategies?market=KR|US`(`surface_http/runtime/strategies.rs`, 요청 때 읽음 — 러너 활성 패키지 세트를 읽기 전용으로
 * 다시 검증해 읽고, 보유는 같은 시장 포트폴리오 답의 로트를 전략 · 판으로 묶는다).
 *
 * 규칙
 * - 전략 이름 · 상태 · 진입 방식 한 마디 · 규칙 문장(찾는 자리 · 진입 · 손절 · 익절·관리 · 허용)은 서버가 패키지 정의에서 만든 말 그대로.
 *   화면은 문장을 짓거나 고치지 않는다(AGENTS §3). 셋업 이름만 코드로 와서 용어집(`setup` · `setupTiming`)으로 옮긴다.
 * - 보유 로트 · 평가손익은 포트폴리오 답과 같은 값(서버가 같은 함수로 읽음) — 화면에서 더하지 않는다.
 * - 값이 없으면 null + `<칸>_blank_reason`(입구에서 문장으로 바뀐 사유).
 */
import { fail, has, intOrNull, list, num, obj, oneOf, opt, parseEnvelope, str, strOrNull, type Envelope, type Obj } from './guard';
import { decimalOrNull } from './runtime';

export const STRATEGIES_SCHEMA = 'ui.strategies.v1';

export const STRATEGY_MARKETS = ['KR', 'US'] as const;
export type StrategyMarket = (typeof STRATEGY_MARKETS)[number];
/** 신규 진입(새 판 · 발견 규칙이 있는 패키지) · 관리만(옛 판 · 사람 주문). */
export const STRATEGY_STATUSES = ['NEW_ENTRY', 'MANAGE_ONLY'] as const;
export type StrategyStatus = (typeof STRATEGY_STATUSES)[number];
/** 판의 자리 — 새 진입을 받는 판(`MEMBER`) · 그 판으로 산 로트만 관리하는 옛 판(`HELD`). */
export const STRATEGY_ROLES = ['MEMBER', 'HELD'] as const;
export type StrategyRole = (typeof STRATEGY_ROLES)[number];
/** 규칙 줄 — 서버 순서(찾는 자리 → 진입 → 손절 → 익절·관리 → 허용). */
export const RULE_IDS = ['FIND', 'ENTRY', 'STOP', 'MANAGE', 'ADMIT'] as const;
export type RuleId = (typeof RULE_IDS)[number];
/** 로트의 수량 · 평단이 어디 값인가 — 증권사 잔고 행 · 러너 장부. */
export const LOT_SOURCES = ['BROKER', 'RUNNER'] as const;
export type LotSource = (typeof LOT_SOURCES)[number];

export interface StrategyRule {
  id: RuleId;
  label: string;
  text: string | null;
  blank_reason: string | null;
}

export interface StrategySetup {
  code: string;
  timing: string;
}

export interface StrategyLot {
  position_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  version: string;
  held: boolean;
  qty: string | null;
  avg_price: string | null;
  source: LotSource;
  unrealized: string | null;
  unrealized_blank_reason: string | null;
  unrealized_pct: string | null;
  unrealized_pct_blank_reason: string | null;
}

export interface Strategy {
  key: string;
  strategy_id: string;
  name: string | null;
  name_blank_reason: string | null;
  version: string;
  role: StrategyRole;
  status: StrategyStatus;
  /** 상태 한 마디(신규 진입 · 관리만) · 관리만인 까닭(신규 진입 행은 null). */
  status_text: string;
  status_note: string | null;
  entry_word: string | null;
  entry_word_blank_reason: string | null;
  setups: StrategySetup[];
  rules: StrategyRule[];
  /** 보유 로트(체결된 것) 수 · 체결 전 로트 수. */
  lots: number;
  waiting: number;
  unrealized: string | null;
  unrealized_blank_reason: string | null;
  holdings: StrategyLot[];
}

export interface StrategiesData {
  market: StrategyMarket;
  revision: number | null;
  set_blank_reason: string | null;
  card_grades: string[];
  card_grades_blank_reason: string | null;
  strategies: Strategy[];
  held: Strategy[];
  /** 배포 세트에 그 전략의 지금 판이 없는 로트 — 행에 접지 않고 따로(러너는 실린 패키지로만 로트를 관리한다). */
  outside: (StrategyLot & { strategy_id: string })[];
  lots_blank_reason: string | null;
}

export type StrategiesEnvelope = Envelope<typeof STRATEGIES_SCHEMA, StrategiesData>;

const reason = (o: Obj, key: string, path: string) => strOrNull(opt(o, `${key}_blank_reason`), `${path}.${key}_blank_reason`);

function parseRule(value: unknown, path: string): StrategyRule {
  const o = obj(value, path);
  const text = strOrNull(has(o, 'text', path), `${path}.text`);
  const blank = strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`);
  // 문장도 사유도 없는 줄은 계약 위반 — 빈 줄을 정상처럼 보이지 않는다.
  if (text === null && blank === null) fail(`${path}.text`, '문장 또는 사유', null);
  return { id: oneOf(has(o, 'id', path), `${path}.id`, RULE_IDS), label: str(has(o, 'label', path), `${path}.label`), text, blank_reason: blank };
}

function parseLot(value: unknown, path: string): StrategyLot {
  const o = obj(value, path);
  return {
    position_id: str(has(o, 'position_id', path), `${path}.position_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(opt(o, 'symbol'), `${path}.symbol`),
    name: strOrNull(opt(o, 'name'), `${path}.name`),
    version: str(has(o, 'version', path), `${path}.version`),
    held: has(o, 'held', path) === true,
    qty: decimalOrNull(opt(o, 'qty'), `${path}.qty`),
    avg_price: decimalOrNull(opt(o, 'avg_price'), `${path}.avg_price`),
    source: oneOf(has(o, 'source', path), `${path}.source`, LOT_SOURCES),
    unrealized: decimalOrNull(opt(o, 'unrealized'), `${path}.unrealized`),
    unrealized_blank_reason: reason(o, 'unrealized', path),
    unrealized_pct: decimalOrNull(opt(o, 'unrealized_pct'), `${path}.unrealized_pct`),
    unrealized_pct_blank_reason: reason(o, 'unrealized_pct', path),
  };
}

function parseStrategy(value: unknown, path: string): Strategy {
  const o = obj(value, path);
  const rules = list(has(o, 'rules', path), `${path}.rules`, parseRule);
  // 규칙 줄은 다섯 개, 서버 순서 그대로.
  if (rules.map((r) => r.id).join() !== RULE_IDS.join()) fail(`${path}.rules`, RULE_IDS.join('·'), rules.map((r) => r.id));
  const holdings = list(has(o, 'holdings', path), `${path}.holdings`, parseLot);
  const lots = num(has(o, 'lots', path), `${path}.lots`);
  const waiting = num(has(o, 'waiting', path), `${path}.waiting`);
  if (lots + waiting !== holdings.length) fail(`${path}.lots`, `보유 ${holdings.length}행과 맞는 수`, { lots, waiting });
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    strategy_id: str(has(o, 'strategy_id', path), `${path}.strategy_id`),
    name: strOrNull(opt(o, 'name'), `${path}.name`),
    name_blank_reason: reason(o, 'name', path),
    version: str(has(o, 'version', path), `${path}.version`),
    role: oneOf(has(o, 'role', path), `${path}.role`, STRATEGY_ROLES),
    status: oneOf(has(o, 'status', path), `${path}.status`, STRATEGY_STATUSES),
    status_text: str(has(o, 'status_text', path), `${path}.status_text`),
    status_note: strOrNull(opt(o, 'status_note'), `${path}.status_note`),
    entry_word: strOrNull(opt(o, 'entry_word'), `${path}.entry_word`),
    entry_word_blank_reason: reason(o, 'entry_word', path),
    setups: list(has(o, 'setups', path), `${path}.setups`, (s, p) => {
      const so = obj(s, p);
      return { code: str(has(so, 'code', p), `${p}.code`), timing: str(has(so, 'timing', p), `${p}.timing`) };
    }),
    rules,
    lots,
    waiting,
    unrealized: decimalOrNull(opt(o, 'unrealized'), `${path}.unrealized`),
    unrealized_blank_reason: reason(o, 'unrealized', path),
    holdings,
  };
}

export function parseStrategiesData(value: unknown, path: string): StrategiesData {
  const o = obj(value, path);
  const strategies = list(has(o, 'strategies', path), `${path}.strategies`, parseStrategy);
  const held = list(has(o, 'held', path), `${path}.held`, parseStrategy);
  // 새 진입 판 목록에 옛 판이, 옛 판 목록에 새 판이 섞이면 계약 위반.
  strategies.forEach((s, i) => s.role !== 'MEMBER' && fail(`${path}.strategies[${i}].role`, 'MEMBER', s.role));
  held.forEach((s, i) => (s.role !== 'HELD' || s.status !== 'MANAGE_ONLY') && fail(`${path}.held[${i}]`, '옛 판(HELD · MANAGE_ONLY)', s.role));
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, STRATEGY_MARKETS),
    revision: intOrNull(has(o, 'revision', path), `${path}.revision`),
    set_blank_reason: strOrNull(opt(o, 'set_blank_reason'), `${path}.set_blank_reason`),
    card_grades: list(has(o, 'card_grades', path), `${path}.card_grades`, (g, p) => str(g, p)),
    card_grades_blank_reason: strOrNull(opt(o, 'card_grades_blank_reason'), `${path}.card_grades_blank_reason`),
    strategies,
    held,
    outside: list(has(o, 'outside', path), `${path}.outside`, (l, p) => ({ ...parseLot(l, p), strategy_id: str(has(obj(l, p), 'strategy_id', p), `${p}.strategy_id`) })),
    lots_blank_reason: strOrNull(opt(o, 'lots_blank_reason'), `${path}.lots_blank_reason`),
  };
}

export function parseStrategies(raw: unknown): StrategiesEnvelope {
  return parseEnvelope(raw, STRATEGIES_SCHEMA, parseStrategiesData);
}
