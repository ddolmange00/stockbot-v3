/**
 * `ui.ai_selection.v1` · `ui.ai_selection_detail.v1` — 후보 장부(DESK-1101 §3-1 FR-1 · FR-2 · §5-4, plan/impl/DESK-1101-RUN.md P1-2 · P2-2):
 * 시장 · 세션 · 종목 한 행 — 자동매매 › 후보 · 브리핑 러너 후보 · 종목 화면이 같은 행을 읽는다. 생산자 =
 * `stock-surface` `GET /api/v1/ai/selection?market=&session=&symbol=&stage=` · `…/selection/detail?market=&symbol=&setup=&session=`
 * (`surface_http/runtime/ai_selection.rs`, 요청 때 읽음 — 러너 AI 선정 파일 · 배치 저장소 · 러너 후보 기록, 모두 읽기 전용).
 *
 * 규칙
 * - 묶음(최종 후보 · 관심 · 제외 · 관찰) · 순위 · 확신 · 한 줄 · 문장 · 근거는 서버 값 그대로. 화면은 묶어 보이고 쪽을 나눌 뿐 등급 ·
 *   판정 · 문장을 만들지 않는다(AGENTS §3).
 * - 관찰 행은 왜 관찰인지 서버 말(`observe.text`)을 싣는다 — AI 판정이 없는 행을 정상처럼 보이지 않는다.
 * - 근거(사실)는 이름 · 값 · 출처 · 시점만 — 서버가 근거 id 를 싣지 않는다. 코드가 값인 사실은 `code` 로 와서 용어집으로 옮긴다.
 * - 값이 없으면 null + `<칸>_blank_reason`(입구에서 문장으로 바뀐 사유).
 */
import { boolOrNull, fail, has, intOrNull, list, nullableObj, num, numOrNull, obj, oneOf, opt, parseEnvelope, str, strOrNull, time, timeOrNull, type Envelope, type Obj } from './guard';
import { decimalOrNull } from './runtime';
import { parseMark, type MarkBlock } from './valuation';

export const AI_SELECTION_SCHEMA = 'ui.ai_selection.v1';
export const AI_SELECTION_DETAIL_SCHEMA = 'ui.ai_selection_detail.v1';

export const AI_MARKETS = ['KR', 'US'] as const;
export type AiMarket = (typeof AI_MARKETS)[number];
/** 묶음 — 서버 순서(최종 후보 → 관심 → 제외 → 관찰). */
export const AI_GROUPS = ['FINAL', 'WATCH', 'REJECT', 'OBSERVE'] as const;
export type AiGroup = (typeof AI_GROUPS)[number];
export const AI_GRADES = ['FINAL', 'WATCH', 'REJECT'] as const;
export type AiGrade = (typeof AI_GRADES)[number];
/** 행의 목록(L-1, 정민님 11-03) — 후보(자동매매 대상 중 진입가 1.5 ATR 안) · 워치리스트(자동매매 대상). 목록 밖 = null(서버 판정). */
export const AI_LISTS = ['CANDIDATE', 'WATCHLIST'] as const;
export type AiList = (typeof AI_LISTS)[number];
/** 행의 AI 판정 열(L-5) — 최종 · 관심 · 반려 · 규칙 진입 · 없음(서버 값, 목록이 아니라 열). */
export const AI_VERDICTS = ['FINAL', 'WATCH', 'REJECT', 'RULE', 'NONE'] as const;
export type AiVerdictWord = (typeof AI_VERDICTS)[number];
export const AI_CONFIDENCES = ['HIGH', 'MEDIUM', 'LOW'] as const;
export type AiConfidence = (typeof AI_CONFIDENCES)[number];
/** 머리 상태 — 끝난 실행의 상태, 끝난 것이 없으면 도는 중 · 없음. */
export const AI_RUN_STATUSES = ['COMPLETE', 'PARTIAL', 'RUNNING', 'FAILED', 'NONE'] as const;
export type AiRunStatus = (typeof AI_RUN_STATUSES)[number];

/** 문장이 인용한 사실 하나(이름 · 값 · 출처 · 시점). */
export interface AiFact {
  label: string;
  value: string;
  source: string;
  as_of: string | null;
  /** 종목 이야기 항목(이름은 용어집 storyItem) — 셋업 카드 지표는 서버가 이름을 붙여 온다. */
  item: string | null;
  /** 값이 코드인 사실 — 화면은 용어집으로 옮긴다(SETUP · STRATEGIES · GATE · REGIME · AT · STATE). */
  code: { kind: string; code: string | null; codes: string[] } | null;
}

export interface AiSentence {
  text: string;
  facts: AiFact[];
  /** 저장소가 그 사실을 들고 있지 않아 펼치지 못한 근거 수. */
  unresolved: number;
}

export interface AiVerdict {
  grade: AiGrade;
  rank: number | null;
  confidence: AiConfidence;
  decided_at: string | null;
  one_line: string | null;
  one_line_blank_reason: string | null;
}

/**
 * 후보 장부의 단계(DESK-1101 §3-1 FR-1, 서버 `surface_http/runtime/ledger.rs`) — 러너 사실에서 서버가 정한다. 파이프라인 순서 뒤 곁가지
 * 셋(AI 관심 · AI 제외 · 관문 막힘). 화면은 말로 옮길 뿐 단계를 판정하지 않는다.
 */
export const LEDGER_STAGES = ['OBSERVE', 'CANDIDATE', 'AI_SELECTED', 'ENTRY_WAIT', 'SIGNAL', 'ORDER', 'HELD', 'AI_WATCH', 'AI_REJECT', 'GATE_REFUSED'] as const;
export type LedgerStage = (typeof LEDGER_STAGES)[number];
/** 파이프라인 단계(곁가지 빼고) — 단계 표시 줄. */
export const LEDGER_PIPELINE = ['OBSERVE', 'CANDIDATE', 'AI_SELECTED', 'ENTRY_WAIT', 'SIGNAL', 'ORDER', 'HELD'] as const;
/** 행의 출처 — 셋업 카드 행이 있는 종목 · 카드 행 없는 러너 후보뿐인 종목 · 검색식만 걸린 종목. */
export const LEDGER_ORIGINS = ['CARD', 'RUNNER', 'SCAN'] as const;
export type LedgerOrigin = (typeof LEDGER_ORIGINS)[number];

/** 셋업이 기다리는 것 — 사유 레지스트리 코드(또는 후보 화면의 원인 코드)와 서버 말. */
export interface AiWait {
  owner: string;
  code: string;
  text: string;
}

export interface AiState {
  candidate: string;
  entry: string | null;
  terminal: string | null;
}

/** 장부 행의 셋업 하나 — 셋업 카드 행이거나, 이 세션 카드 행이 없는 러너 후보(`setup` null). */
export interface AiSetup {
  key: string;
  setup: string | null;
  setup_name: string | null;
  candidate_id: string | null;
  strategies: string[];
  card_grade: string | null;
  score_ppm: number | null;
  group: AiGroup;
  /** 관찰 중 러너가 규칙대로 진입하는 셋업(AI 검수 대상인데 판정이 없음 — 실패 · 한도 · 시간 초과 등, 서버 판정 `AI_FALLBACK_RULE`). */
  rule_entry: boolean;
  ai: AiVerdict | null;
  /** AI 판정이 없는 까닭(서버 코드 · 말). */
  observe: { code: string; text: string } | null;
  state: AiState | null;
  state_blank_reason: string | null;
  gate: { verdict: string; codes: string | null } | null;
  entry: string | null;
  entry_blank_reason: string | null;
  invalidation: string | null;
  stop: string | null;
  target: string | null;
  entry_distance_bp: number | null;
  entry_distance_bp_blank_reason: string | null;
  stage: LedgerStage;
  wait: AiWait;
  /** 점수 카드에서 기여가 큰 항목(서버가 골라 이름을 붙임). */
  top: { item: string; card: string | null; name: string | null; f_ppm: number | null }[];
}

/** 검색식만 걸린 종목의 셋업 하나(셋업 화면 행 그대로). */
export interface AiScanSetup {
  setup: string | null;
  timing: string | null;
  playbook: string | null;
  bucket: string | null;
  entry: string | null;
  invalidation: string | null;
  hard_stop: string | null;
  /** 셋업 화면의 자동매매 대상 코드 목록(`setup_screen` 행 그대로 — 예: ["NOT_CANDIDATE_SHAPED"], 판정 없음 = 빈 목록). 키 없음 = null. */
  eligibility: string[] | null;
}

/**
 * 장부 행 — 시장 · 세션 · 종목 하나(FR-1). 숫자(단계 · 진입가 · 거리 · 카드 등급)는 서버가 앞세운 셋업(`lead`) 것이고, 화면 셋 —
 * 후보 표 · 브리핑 러너 후보 · 종목 화면 — 이 같은 행을 읽는다. `ai` · `observe` · `state` · `gate` · `candidate_id` · `strategies` 는
 * 앞세운 셋업의 칸을 그대로 옮긴 것(검색식만 걸린 행은 앞세울 셋업이 없어 `observe` = 서버 `wait`).
 */
export interface AiRow {
  key: string;
  origin: LedgerOrigin;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  name_blank_reason: string | null;
  stage: LedgerStage;
  group: AiGroup;
  /** 목록(서버 판정) — 후보 · 워치리스트, 자동매매 대상 밖이면 null(까닭 = `list_blank_reason`). 옛 서버(칸 없음)도 null. */
  list: AiList | null;
  list_blank_reason: string | null;
  /** AI 판정 열(서버 값) — 옛 서버면 null. */
  ai_verdict: AiVerdictWord | null;
  /** (현재가 − 진입가) ÷ ATR × 1000, 부호 있음(+ = 현재가가 진입가 위) — 서버 값, 없으면 null + 사유. */
  entry_distance_atr_milli: number | null;
  entry_distance_atr_milli_blank_reason: string | null;
  /** 거리에 쓴 일봉 ATR(14)(서버 10진)과 그 마지막 일봉 날짜. */
  atr: string | null;
  atr_day: string | null;
  /** 앞세운 셋업이 규칙 진입인지(서버 값 — 묶음은 관찰 그대로). */
  rule_entry: boolean;
  lead: AiSetup | null;
  setup: string | null;
  setup_name: string | null;
  card_grade: string | null;
  score_ppm: number | null;
  stock_grade: string | null;
  stock_grade_from: 'ROW' | 'RECORD' | 'NONE';
  stock_grade_blank_reason: string | null;
  entry: string | null;
  entry_blank_reason: string | null;
  current: MarkBlock | null;
  entry_distance_bp: number | null;
  entry_distance_bp_blank_reason: string | null;
  wait: AiWait;
  /** 이유 한 줄(FR-2) — 셋업 + 점수 카드 기여 상위 + 기다리는 조건, 서버 문장. */
  reason_line: string;
  setups: AiSetup[];
  scan: AiScanSetup[];
  ai: AiVerdict | null;
  observe: { code: string; text: string } | null;
  state: AiState | null;
  state_blank_reason: string | null;
  gate: { verdict: string; codes: string | null } | null;
  candidate_id: string | null;
  strategies: string[];
}

export interface AiRun {
  status: string;
  started_at: string | null;
  finished_at: string | null;
  eligible: number | null;
  reviewed: number | null;
  reused: number | null;
  missing: number | null;
}

/** 시장 판독의 다섯 항목 — 서버 순서(방향 · 심리 · 위험 인식 · 수급 · 변동성 기대). */
export const AI_READINGS = ['direction', 'sentiment', 'risk_perception', 'flows', 'volatility_expectation'] as const;
export type AiReading = (typeof AI_READINGS)[number];

/** 오늘 유리한 · 불리한 셋업 하나(서버 이름 — 이름 표에 없으면 null + 사유). */
export interface AiSetupView {
  setup: string;
  setup_name: string | null;
  setup_name_blank_reason: string | null;
  sentence: AiSentence | null;
}

export interface AiMarketRead {
  regime: string | null;
  decided_at: string | null;
  summary: AiSentence[];
  key_risks: AiSentence[];
  /** 항목마다 문장 목록 — 옛 답(항목 없음)은 빈 목록. */
  readings: Record<AiReading, AiSentence[]>;
  favored_setups: AiSetupView[];
  disfavored_setups: AiSetupView[];
}

export interface AiCounts {
  all: number;
  sa: number;
  final: number;
  watch: number;
  reject: number;
  observe: number;
  /** 관찰 중 러너가 규칙대로 진입하는 행 수(서버가 센 수 — `observe` 안에 든다). */
  rule_entry: number;
  /** 목록별 행 수(서버가 센 수) — 후보 · 워치리스트. 옛 서버면 0. */
  lists: { candidate: number; watchlist: number };
  /** 단계별 행 수(서버가 센 수). */
  stages: Record<LedgerStage, number>;
  origins: Record<'card' | 'runner' | 'scan', number>;
}

export interface AiSelectionData {
  market: AiMarket;
  session: string | null;
  session_blank_reason: string | null;
  /** 이 세션 앞에 AI 선정 파일이 있는 가장 최근 세션(지난 판정 다시 보기, 11-02) — 없거나 옛 서버면 null. */
  previous_session: string | null;
  /** 이 세션 뒤에 후보 행이 있는 가장 이른 세션(장 마감 뒤 러너가 쓴 다음 세션 준비 — 서버 기본은 시장 현지 날짜의 세션이라 그날 자정까지 오늘 세션, 11-03) — 없거나 옛 서버면 null. */
  next_session: string | null;
  /** 종목 하나를 물었을 때 그 종목(종목 화면). */
  symbol: string | null;
  /** 단계를 걸러 물었을 때 그 단계(브리핑). */
  stages: LedgerStage[] | null;
  status: AiRunStatus;
  run: AiRun | null;
  run_blank_reason: string | null;
  running: AiRun | null;
  /** 끝 기록 없이 시작한 지 오래된 실행(멈춘 것으로 본다 — 서버 판정). */
  stalled: AiRun | null;
  deadline_at: string | null;
  market_read: AiMarketRead | null;
  market_read_blank_reason: string | null;
  /** 검색식만 걸린 행(셋업 화면)을 읽었는지 — 읽지 않았으면 까닭. */
  scan: { status: 'READ' | 'SKIPPED' | 'FAILED'; rows: number | null; why: string | null };
  /** 그 세션의 장전 흐름(O-23) — 후보 스캔 · AI 선정 · 장전 일괄이 언제 돌았고 · 도는 중이고 · 예정인지(서버가 각 기록에서 읽음). 옛 서버면 null. */
  pipeline: AiPipeline | null;
  /** 행의 ATR 을 읽는 장부(일봉 세대마다 한 번 만듦, O-23) — `BUILDING` 이면 ATR 칸이 "ATR 계산 중"이고 후보 수는 아직 셀 수 없다. 옛 서버면 null. */
  atr_book: AiAtrBook | null;
  counts: AiCounts;
  rows: AiRow[];
  /** 물은 종목의 행이 없을 때 그 까닭. */
  absent: string | null;
  /** 쪽 — 워커가 다음 쪽을 다 받아 이어 붙인 뒤 화면에 준다. */
  page: { offset: number; count: number; total: number; next_offset: number | null; snapshot: string } | null;
  blank_reason: string | null;
}

export type AiSelectionEnvelope = Envelope<typeof AI_SELECTION_SCHEMA, AiSelectionData>;

/** 장전 흐름 한 단계의 상태(서버 `pipeline.steps[].state`). */
export const PIPELINE_STATES = ['BEFORE', 'RUNNING', 'DONE', 'WAITING', 'FAILED', 'NOT_RUN', 'NONE', 'UNKNOWN', 'STALLED'] as const;
export type PipelineState = (typeof PIPELINE_STATES)[number];
export const PIPELINE_STEPS = ['SCAN', 'AI', 'BATCH'] as const;
export type PipelineStep = (typeof PIPELINE_STEPS)[number];

/** 장전 흐름 한 단계 — 예약 시각은 작업 스케줄러 정의, 돈 시각은 그 단계의 기록(서버 `runtime/pipeline.rs`). */
export interface AiPipelineStepRow {
  step: PipelineStep;
  state: PipelineState;
  /** 그 세션 날의 예약 시각(RFC 3339) — 없으면 빈 목록 + `schedule_why`. */
  scheduled: string[];
  schedule_why: string | null;
  next_at: string | null;
  next_at_blank_reason: string | null;
  started_at: string | null;
  done_at: string | null;
  /** 도는 중이면 끝난 마지막 단계, 실패면 그 단계(서버 말). */
  detail: string | null;
  /** AI 실행 상태(COMPLETE · PARTIAL · FAILED). */
  status: string | null;
  /** 장전 일괄 규칙(서버 말) · 없으면 까닭. */
  rule: string | null;
  why: string | null;
}

export interface AiPipeline {
  session: string;
  steps: AiPipelineStepRow[];
  /** 러너 카드 행(그 세션) — 수 · 처음 · 마지막 갱신. */
  cards: { rows: number | null; first_at: string | null; last_at: string | null; rows_blank_reason: string | null };
}

export interface AiAtrBook {
  status: 'READY' | 'BUILDING' | 'NONE';
  as_of: string | null;
  built_in_ms: number | null;
  /** 만들기 시작 시각(BUILDING). */
  since: string | null;
  why: string | null;
}

function parsePipelineStep(value: unknown, path: string): AiPipelineStepRow {
  const o = obj(value, path);
  const scheduled = opt(o, 'scheduled');
  return {
    step: oneOf(has(o, 'step', path), `${path}.step`, PIPELINE_STEPS),
    state: oneOf(has(o, 'state', path), `${path}.state`, PIPELINE_STATES),
    scheduled: scheduled === null || scheduled === undefined ? [] : list(scheduled, `${path}.scheduled`, (x, p) => time(x, p)),
    schedule_why: strOrNull(opt(o, 'schedule_why'), `${path}.schedule_why`),
    next_at: timeOrNull(opt(o, 'next_at'), `${path}.next_at`),
    next_at_blank_reason: strOrNull(opt(o, 'next_at_blank_reason'), `${path}.next_at_blank_reason`),
    started_at: timeOrNull(opt(o, 'started_at'), `${path}.started_at`),
    done_at: timeOrNull(opt(o, 'done_at'), `${path}.done_at`),
    detail: strOrNull(opt(o, 'detail'), `${path}.detail`),
    status: strOrNull(opt(o, 'status'), `${path}.status`),
    rule: strOrNull(opt(o, 'rule'), `${path}.rule`),
    why: strOrNull(opt(o, 'why'), `${path}.why`),
  };
}

function parsePipeline(o: Obj, path: string): AiPipeline {
  const cards = obj(has(o, 'cards', path), `${path}.cards`);
  return {
    session: str(has(o, 'session', path), `${path}.session`),
    steps: list(has(o, 'steps', path), `${path}.steps`, parsePipelineStep),
    cards: {
      rows: intOrNull(opt(cards, 'rows'), `${path}.cards.rows`),
      first_at: timeOrNull(opt(cards, 'first_at'), `${path}.cards.first_at`),
      last_at: timeOrNull(opt(cards, 'last_at'), `${path}.cards.last_at`),
      rows_blank_reason: strOrNull(opt(cards, 'rows_blank_reason'), `${path}.cards.rows_blank_reason`),
    },
  };
}

function parseAtrBook(o: Obj, path: string): AiAtrBook {
  return {
    status: oneOf(has(o, 'status', path), `${path}.status`, ['READY', 'BUILDING', 'NONE'] as const),
    as_of: timeOrNull(opt(o, 'as_of'), `${path}.as_of`),
    built_in_ms: intOrNull(opt(o, 'built_in_ms'), `${path}.built_in_ms`),
    since: timeOrNull(opt(o, 'since'), `${path}.since`),
    why: strOrNull(opt(o, 'why'), `${path}.why`),
  };
}

// ── 부품 ──

/** 부호 있는 정수(진입가까지 bp — 진입가가 기준가 아래면 음수) 또는 null. */
function signedIntOrNull(value: unknown, path: string): number | null {
  const n = numOrNull(value, path);
  if (n !== null && !Number.isInteger(n)) fail(path, '정수 또는 null', value);
  return n;
}

/** 근거의 시점 — 서버가 RFC 3339 UTC 로 싣는다. 다른 모양이면 그 한 칸만 비운다(근거 하나가 상세 전체를 거부하지 않게). */
function factTime(value: unknown, path: string): string | null {
  if (value === null || value === undefined) return null;
  try {
    return time(value, path);
  } catch {
    return null;
  }
}

function parseFact(value: unknown, path: string): AiFact {
  const o = obj(value, path);
  const code = nullableObj(opt(o, 'code'), `${path}.code`, (c, p) => ({
    kind: str(has(c, 'kind', p), `${p}.kind`),
    code: strOrNull(opt(c, 'code'), `${p}.code`),
    codes: opt(c, 'codes') === null ? [] : list(opt(c, 'codes'), `${p}.codes`, (x, q) => str(x, q)),
  }));
  return {
    label: str(has(o, 'label', path), `${path}.label`),
    value: strOrNull(has(o, 'value', path), `${path}.value`) ?? '',
    source: str(has(o, 'source', path), `${path}.source`),
    as_of: factTime(opt(o, 'as_of'), `${path}.as_of`),
    item: strOrNull(opt(o, 'item'), `${path}.item`),
    code,
  };
}

export function parseSentence(value: unknown, path: string): AiSentence {
  const o = obj(value, path);
  return {
    text: str(has(o, 'text', path), `${path}.text`),
    facts: list(has(o, 'facts', path), `${path}.facts`, parseFact),
    unresolved: intOrNull(opt(o, 'facts_unresolved'), `${path}.facts_unresolved`) ?? 0,
  };
}

function sentenceOrNull(value: unknown, path: string): AiSentence | null {
  return value === null ? null : parseSentence(value, path);
}

function parseRun(o: Obj, path: string): AiRun {
  return {
    status: str(has(o, 'status', path), `${path}.status`),
    started_at: timeOrNull(opt(o, 'started_at'), `${path}.started_at`),
    finished_at: timeOrNull(opt(o, 'finished_at'), `${path}.finished_at`),
    eligible: intOrNull(opt(o, 'eligible'), `${path}.eligible`),
    reviewed: intOrNull(opt(o, 'reviewed'), `${path}.reviewed`),
    reused: intOrNull(opt(o, 'reused'), `${path}.reused`),
    missing: intOrNull(opt(o, 'missing'), `${path}.missing`),
  };
}

const GRADE_FROM = ['ROW', 'RECORD', 'NONE'] as const;

function parseWait(value: unknown, path: string): AiWait {
  const o = obj(value, path);
  return { owner: str(has(o, 'owner', path), `${path}.owner`), code: str(has(o, 'code', path), `${path}.code`), text: str(has(o, 'text', path), `${path}.text`) };
}

function parseVerdict(value: unknown, path: string): AiVerdict | null {
  return nullableObj(value, path, (a, p) => ({
    grade: oneOf(has(a, 'grade', p), `${p}.grade`, AI_GRADES),
    rank: intOrNull(opt(a, 'rank'), `${p}.rank`),
    confidence: oneOf(has(a, 'confidence', p), `${p}.confidence`, AI_CONFIDENCES),
    decided_at: timeOrNull(opt(a, 'decided_at'), `${p}.decided_at`),
    one_line: strOrNull(opt(a, 'one_line'), `${p}.one_line`),
    one_line_blank_reason: strOrNull(opt(a, 'one_line_blank_reason'), `${p}.one_line_blank_reason`),
  }));
}

function parseObserve(value: unknown, path: string): { code: string; text: string } | null {
  return nullableObj(value, path, (b, p) => ({
    code: str(has(b, 'code', p), `${p}.code`),
    text: str(has(b, 'text', p), `${p}.text`),
  }));
}

/** 묶음과 AI 판정이 어긋나면 계약 위반 — 관찰인데 판정이 있거나, 판정 묶음인데 판정이 없는 것. */
function checkGroup(group: AiGroup, ai: AiVerdict | null, observe: { code: string; text: string } | null, path: string): void {
  if (group === 'OBSERVE' ? ai !== null || observe === null : ai === null || ai.grade !== group) {
    fail(`${path}.group`, 'AI 판정과 맞는 묶음', group);
  }
}

/** 규칙 진입 표지 — 없으면(옛 서버) 아님. 관찰 묶음 밖의 규칙 진입은 계약 위반. */
function ruleEntry(o: Obj, group: AiGroup, path: string): boolean {
  const rule = boolOrNull(opt(o, 'rule_entry'), `${path}.rule_entry`) ?? false;
  if (rule && group !== 'OBSERVE') fail(`${path}.rule_entry`, '관찰 묶음의 규칙 진입', rule);
  return rule;
}

export function parseAiSetup(value: unknown, path: string): AiSetup {
  const o = obj(value, path);
  const group = oneOf(has(o, 'group', path), `${path}.group`, AI_GROUPS);
  const ai = parseVerdict(has(o, 'ai', path), `${path}.ai`);
  const observe = parseObserve(has(o, 'observe', path), `${path}.observe`);
  checkGroup(group, ai, observe, path);
  const top = opt(o, 'top');
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    setup: strOrNull(opt(o, 'setup'), `${path}.setup`),
    setup_name: strOrNull(opt(o, 'setup_name'), `${path}.setup_name`),
    candidate_id: strOrNull(opt(o, 'candidate_id'), `${path}.candidate_id`),
    strategies: list(has(o, 'strategies', path), `${path}.strategies`, (x, p) => str(x, p)),
    card_grade: strOrNull(opt(o, 'card_grade'), `${path}.card_grade`),
    score_ppm: numOrNull(opt(o, 'score_ppm'), `${path}.score_ppm`),
    group,
    rule_entry: ruleEntry(o, group, path),
    ai,
    observe,
    state: nullableObj(opt(o, 'state'), `${path}.state`, (s, p) => ({
      candidate: str(has(s, 'candidate', p), `${p}.candidate`),
      entry: strOrNull(opt(s, 'entry'), `${p}.entry`),
      terminal: strOrNull(opt(s, 'terminal'), `${p}.terminal`),
    })),
    state_blank_reason: strOrNull(opt(o, 'state_blank_reason'), `${path}.state_blank_reason`),
    gate: nullableObj(opt(o, 'gate'), `${path}.gate`, (g, p) => ({
      verdict: str(has(g, 'verdict', p), `${p}.verdict`),
      codes: strOrNull(opt(g, 'codes'), `${p}.codes`),
    })),
    entry: decimalOrNull(opt(o, 'entry'), `${path}.entry`),
    entry_blank_reason: strOrNull(opt(o, 'entry_blank_reason'), `${path}.entry_blank_reason`),
    invalidation: decimalOrNull(opt(o, 'invalidation'), `${path}.invalidation`),
    stop: decimalOrNull(opt(o, 'stop'), `${path}.stop`),
    target: decimalOrNull(opt(o, 'target'), `${path}.target`),
    entry_distance_bp: signedIntOrNull(opt(o, 'entry_distance_bp'), `${path}.entry_distance_bp`),
    entry_distance_bp_blank_reason: strOrNull(opt(o, 'entry_distance_bp_blank_reason'), `${path}.entry_distance_bp_blank_reason`),
    stage: oneOf(has(o, 'stage', path), `${path}.stage`, LEDGER_STAGES),
    wait: parseWait(has(o, 'wait', path), `${path}.wait`),
    top:
      top === null || top === undefined
        ? []
        : list(top, `${path}.top`, (t, p) => {
            const to = obj(t, p);
            return {
              item: str(has(to, 'item', p), `${p}.item`),
              card: strOrNull(opt(to, 'card'), `${p}.card`),
              name: strOrNull(opt(to, 'name'), `${p}.name`),
              f_ppm: numOrNull(opt(to, 'f_ppm'), `${p}.f_ppm`),
            };
          }),
  };
}

function parseScanSetup(value: unknown, path: string): AiScanSetup {
  const o = obj(value, path);
  const s = (k: string) => strOrNull(opt(o, k), `${path}.${k}`);
  return {
    setup: s('setup'),
    timing: s('timing'),
    playbook: s('playbook'),
    bucket: s('bucket'),
    entry: decimalOrNull(opt(o, 'entry'), `${path}.entry`),
    invalidation: decimalOrNull(opt(o, 'invalidation'), `${path}.invalidation`),
    hard_stop: decimalOrNull(opt(o, 'hard_stop'), `${path}.hard_stop`),
    eligibility: codeList(opt(o, 'eligibility'), `${path}.eligibility`),
  };
}

/** 코드 목록(문자열 배열) — 키 없음·null 은 null. 11-02: 셋업 화면이 배열로 쓰는 값을 문자열로 읽어 장부 둘째 쪽부터 '형식 불일치'. */
const codeList = (value: unknown, path: string): string[] | null =>
  value === null || value === undefined ? null : list(value, path, (v, p) => str(v, p));

export function parseAiRow(value: unknown, path: string): AiRow {
  const o = obj(value, path);
  const setups = list(has(o, 'setups', path), `${path}.setups`, parseAiSetup);
  const leadAt = intOrNull(opt(o, 'lead'), `${path}.lead`);
  const lead = leadAt === null ? null : (setups[leadAt] ?? fail(`${path}.lead`, '셋업 목록 안의 번호', leadAt));
  const group = oneOf(has(o, 'group', path), `${path}.group`, AI_GROUPS);
  const wait = parseWait(has(o, 'wait', path), `${path}.wait`);
  // 행의 묶음은 앞세운 셋업의 묶음 — 어긋나면 계약 위반. 앞세울 셋업이 없는 행(검색식만)은 관찰뿐.
  if (lead ? lead.group !== group : group !== 'OBSERVE') fail(`${path}.group`, '앞세운 셋업의 묶음', group);
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    origin: oneOf(has(o, 'origin', path), `${path}.origin`, LEDGER_ORIGINS),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(opt(o, 'symbol'), `${path}.symbol`),
    name: strOrNull(opt(o, 'name'), `${path}.name`),
    name_blank_reason: strOrNull(opt(o, 'name_blank_reason'), `${path}.name_blank_reason`),
    stage: oneOf(has(o, 'stage', path), `${path}.stage`, LEDGER_STAGES),
    group,
    list: opt(o, 'list') === null || opt(o, 'list') === undefined ? null : oneOf(opt(o, 'list'), `${path}.list`, AI_LISTS),
    list_blank_reason: strOrNull(opt(o, 'list_blank_reason'), `${path}.list_blank_reason`),
    ai_verdict: opt(o, 'ai_verdict') === null || opt(o, 'ai_verdict') === undefined ? null : oneOf(opt(o, 'ai_verdict'), `${path}.ai_verdict`, AI_VERDICTS),
    entry_distance_atr_milli: signedIntOrNull(opt(o, 'entry_distance_atr_milli'), `${path}.entry_distance_atr_milli`),
    entry_distance_atr_milli_blank_reason: strOrNull(opt(o, 'entry_distance_atr_milli_blank_reason'), `${path}.entry_distance_atr_milli_blank_reason`),
    atr: decimalOrNull(opt(o, 'atr'), `${path}.atr`),
    atr_day: strOrNull(opt(o, 'atr_day'), `${path}.atr_day`),
    rule_entry: ruleEntry(o, group, path),
    lead,
    setup: strOrNull(opt(o, 'setup'), `${path}.setup`),
    setup_name: strOrNull(opt(o, 'setup_name'), `${path}.setup_name`),
    card_grade: strOrNull(opt(o, 'card_grade'), `${path}.card_grade`),
    score_ppm: numOrNull(opt(o, 'score_ppm'), `${path}.score_ppm`),
    stock_grade: strOrNull(opt(o, 'stock_grade'), `${path}.stock_grade`),
    stock_grade_from: oneOf(has(o, 'stock_grade_from', path), `${path}.stock_grade_from`, GRADE_FROM),
    stock_grade_blank_reason: strOrNull(opt(o, 'stock_grade_blank_reason'), `${path}.stock_grade_blank_reason`),
    entry: decimalOrNull(opt(o, 'entry'), `${path}.entry`),
    entry_blank_reason: strOrNull(opt(o, 'entry_blank_reason'), `${path}.entry_blank_reason`),
    current: parseMark(opt(o, 'current'), `${path}.current`),
    entry_distance_bp: signedIntOrNull(opt(o, 'entry_distance_bp'), `${path}.entry_distance_bp`),
    entry_distance_bp_blank_reason: strOrNull(opt(o, 'entry_distance_bp_blank_reason'), `${path}.entry_distance_bp_blank_reason`),
    wait,
    reason_line: str(has(o, 'reason_line', path), `${path}.reason_line`),
    setups,
    scan: opt(o, 'scan') === null || opt(o, 'scan') === undefined ? [] : list(opt(o, 'scan'), `${path}.scan`, parseScanSetup),
    ai: lead?.ai ?? null,
    observe: lead ? lead.observe : { code: wait.code, text: wait.text },
    state: lead?.state ?? null,
    state_blank_reason: lead ? lead.state_blank_reason : '검색식만 걸린 종목 — 러너 후보 기록 없음',
    gate: lead?.gate ?? null,
    candidate_id: lead?.candidate_id ?? null,
    strategies: lead?.strategies ?? [],
  };
}

function parseCounts(value: unknown, path: string): AiCounts {
  const o = obj(value, path);
  const n = (k: string) => num(has(o, k, path), `${path}.${k}`);
  const so = opt(o, 'stages');
  const stages = Object.fromEntries(LEDGER_STAGES.map((s) => [s, so === null || so === undefined ? 0 : (numOrNull(opt(obj(so, `${path}.stages`), s), `${path}.stages.${s}`) ?? 0)])) as Record<LedgerStage, number>;
  const oo = opt(o, 'origins');
  const origin = (k: 'card' | 'runner' | 'scan') => (oo === null || oo === undefined ? 0 : (numOrNull(opt(obj(oo, `${path}.origins`), k), `${path}.origins.${k}`) ?? 0));
  const rule = numOrNull(opt(o, 'rule_entry'), `${path}.rule_entry`) ?? 0;
  const lo = opt(o, 'lists');
  const listed = (k: 'candidate' | 'watchlist') => (lo === null || lo === undefined ? 0 : (numOrNull(opt(obj(lo, `${path}.lists`), k), `${path}.lists.${k}`) ?? 0));
  return { all: n('all'), sa: n('sa'), final: n('final'), watch: n('watch'), reject: n('reject'), observe: n('observe'), rule_entry: rule, lists: { candidate: listed('candidate'), watchlist: listed('watchlist') }, stages, origins: { card: origin('card'), runner: origin('runner'), scan: origin('scan') } };
}

function sentencesOpt(o: Obj, key: string, path: string): AiSentence[] {
  return opt(o, key) === null ? [] : list(opt(o, key), `${path}.${key}`, parseSentence);
}

function parseSetupView(value: unknown, path: string): AiSetupView {
  const o = obj(value, path);
  return {
    setup: str(has(o, 'setup', path), `${path}.setup`),
    setup_name: strOrNull(opt(o, 'setup_name'), `${path}.setup_name`),
    setup_name_blank_reason: strOrNull(opt(o, 'setup_name_blank_reason'), `${path}.setup_name_blank_reason`),
    sentence: sentenceOrNull(opt(o, 'sentence'), `${path}.sentence`),
  };
}

function parseMarketRead(o: Obj, path: string): AiMarketRead {
  const setups = (key: string) => (opt(o, key) === null ? [] : list(opt(o, key), `${path}.${key}`, parseSetupView));
  return {
    regime: strOrNull(opt(o, 'regime'), `${path}.regime`),
    decided_at: timeOrNull(opt(o, 'decided_at'), `${path}.decided_at`),
    summary: list(has(o, 'summary', path), `${path}.summary`, parseSentence),
    key_risks: sentencesOpt(o, 'key_risks', path),
    readings: Object.fromEntries(AI_READINGS.map((k) => [k, sentencesOpt(o, k, path)])) as Record<AiReading, AiSentence[]>,
    favored_setups: setups('favored_setups'),
    disfavored_setups: setups('disfavored_setups'),
  };
}

const SCAN_STATUSES = ['READ', 'SKIPPED', 'FAILED'] as const;

export function parseAiSelectionData(value: unknown, path: string): AiSelectionData {
  const o = obj(value, path);
  const stages = opt(o, 'stages');
  const scan = opt(o, 'scan');
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, AI_MARKETS),
    session: strOrNull(has(o, 'session', path), `${path}.session`),
    session_blank_reason: strOrNull(opt(o, 'session_blank_reason'), `${path}.session_blank_reason`),
    previous_session: strOrNull(opt(o, 'previous_session'), `${path}.previous_session`),
    next_session: strOrNull(opt(o, 'next_session'), `${path}.next_session`),
    symbol: strOrNull(opt(o, 'symbol'), `${path}.symbol`),
    stages: stages === null || stages === undefined ? null : list(stages, `${path}.stages`, (x, p) => oneOf(x, p, LEDGER_STAGES)),
    status: oneOf(has(o, 'status', path), `${path}.status`, AI_RUN_STATUSES),
    run: nullableObj(has(o, 'run', path), `${path}.run`, parseRun),
    run_blank_reason: strOrNull(opt(o, 'run_blank_reason'), `${path}.run_blank_reason`),
    running: nullableObj(opt(o, 'running'), `${path}.running`, parseRun),
    stalled: nullableObj(opt(o, 'stalled'), `${path}.stalled`, parseRun),
    deadline_at: timeOrNull(opt(o, 'deadline_at'), `${path}.deadline_at`),
    market_read: nullableObj(has(o, 'market_read', path), `${path}.market_read`, parseMarketRead),
    market_read_blank_reason: strOrNull(opt(o, 'market_read_blank_reason'), `${path}.market_read_blank_reason`),
    scan:
      scan === null || scan === undefined
        ? { status: 'SKIPPED', rows: null, why: '이 답에 검색식 행 읽기 정보 없음' }
        : (() => {
            const so = obj(scan, `${path}.scan`);
            return {
              status: oneOf(has(so, 'status', `${path}.scan`), `${path}.scan.status`, SCAN_STATUSES),
              rows: intOrNull(opt(so, 'rows'), `${path}.scan.rows`),
              why: strOrNull(opt(so, 'why'), `${path}.scan.why`),
            };
          })(),
    pipeline: nullableObj(opt(o, 'pipeline') ?? null, `${path}.pipeline`, parsePipeline),
    atr_book: nullableObj(opt(o, 'atr_book') ?? null, `${path}.atr_book`, parseAtrBook),
    counts: parseCounts(has(o, 'counts', path), `${path}.counts`),
    rows: list(has(o, 'rows', path), `${path}.rows`, parseAiRow),
    absent: strOrNull(opt(o, 'absent'), `${path}.absent`),
    page: nullableObj(opt(o, 'page'), `${path}.page`, (pg, p) => ({
      offset: num(has(pg, 'offset', p), `${p}.offset`),
      count: num(has(pg, 'count', p), `${p}.count`),
      total: num(has(pg, 'total', p), `${p}.total`),
      next_offset: intOrNull(opt(pg, 'next_offset'), `${p}.next_offset`),
      snapshot: str(has(pg, 'snapshot', p), `${p}.snapshot`),
    })),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}

export function parseAiSelection(raw: unknown): AiSelectionEnvelope {
  return parseEnvelope(raw, AI_SELECTION_SCHEMA, parseAiSelectionData);
}

// ── 상세 ──

/** 시나리오 수치 한 벌(진입 · 무효선 · 손절 · 목표) — 서버 10진 문자열. */
export interface AiLevels {
  entry: string | null;
  invalidation: string | null;
  stop: string | null;
  targets: string[];
}

export interface AiScenarioLevels extends AiLevels {
  ladder: string[];
  expiry_at: string | null;
  /** 러너가 진입하는 이 시나리오의 손절폭 %((E − H) ÷ E, 서버가 잰 값) — 없으면 사유. */
  risk_pct: number | null;
  risk_pct_blank_reason: string | null;
  /** 첫 목표 손익비((T − E) ÷ (E − H), 서버) — 목표 없는 추적 청산이면 null + 사유. */
  rr1: number | null;
  rr1_blank_reason: string | null;
}

/**
 * 시나리오 전 · 후 — 전 = 지금 시나리오, 후 = 배치가 AI 선택을 가격으로 풀고 공장 규칙으로 검사한 결과(`adjust_check`, 데스크는 풀지
 * 않는다). 러너는 지금 시나리오 수치로 진입한다(1단계 — `applied_text`).
 */
export interface AiScenario {
  revision: number | null;
  before: AiScenarioLevels;
  /** 검사가 본 검수 당시 시나리오(검수 뒤 시나리오가 바뀌었으면 `before` 와 다르다). */
  checked_before: AiLevels | null;
  after: AiLevels | null;
  after_blank_reason: string | null;
  /** AI 가 옮긴 칸(entry · invalidation · stop · targets). */
  changed: string[];
  /** 공장 규칙 검사를 통과했는지. */
  valid: boolean | null;
  /** 어긴 규칙(서버 말 그대로). */
  failures: { code: string | null; text: string }[];
  risk_pct: number | null;
  rr1: number | null;
  x_room_atr: number | null;
  reason: AiSentence | null;
  applied: boolean;
  /** 러너가 무엇으로 진입하는지(서버 말). */
  applied_text: string | null;
  changed_since_review: boolean | null;
}


export const AI_SECTIONS = ['bot_view', 'thesis', 'catalysts', 'strengths', 'bear_case', 'invalidation', 'watch'] as const;
export type AiSection = (typeof AI_SECTIONS)[number];

/** 검수 판정을 낮춘 까닭(서버 `review.demotion`). */
export interface AiDemotion {
  by: string;
  label: string;
  failures: { code: string | null; text: string }[];
}

export interface AiReview {
  decided_at: string | null;
  grade: AiGrade | null;
  rank: number | null;
  confidence: AiConfidence | null;
  /** 종목 검수가 매긴 등급(PM 검토 전). */
  reviewed_grade: string | null;
  demoted_by_pm: boolean;
  /**
   * 러너가 받은 판정이 검수 판정보다 낮은 까닭(서버) — `by` = `PM`(후보끼리 본 마지막 검토) 또는 사유 코드(`AI_ADJUST_INVALID` — AI 조정이 검사를
   * 못 넘음, D8), `label` = 서버 말, `failures` = 깨진 검사(조정 무효일 때). 낮추지 않았으면 null.
   */
  demotion: AiDemotion | null;
  horizon: string | null;
  one_line: string | null;
  sections: Record<AiSection, AiSentence[]>;
  event_risk: { kind: string; days_to_event: number | null; sentence: AiSentence }[];
  agreement: string | null;
  agreement_note: AiSentence | null;
  pm: { keep: boolean | null; rank: number | null; reason: AiSentence | null } | null;
  /** PM 검토가 없는 까닭(서버 — 최종 후보 둘 이상일 때만 오른다). */
  pm_blank_reason: string | null;
  /** AI 가 읽지 못한 입력 수. */
  inputs_unread: number;
  scenario_changed: boolean | null;
  /**
   * O-17b 실적 한 줄(서버가 관문과 같은 함수로 만든 말 — "실적 D-2 · 예상 하회 · 반응 하락 · 확신 중간 (근거 …) → 진입 보류"),
   * `bad` = AI 실적 판단이 나쁜 예상인가. 옛 서버 = null.
   */
  earnings: { line: string | null; line_blank: string | null; bad: boolean | null } | null;
}

export interface AiStockGrade {
  grade: string;
  from: 'ROW' | 'RECORD' | 'NONE';
  record_day: string | null;
  score_ppm: number | null;
  coverage_ppm: number | null;
  missing: { item: string; cause: string | null }[];
  blank_reason: string | null;
}

export interface AiMeasure {
  card: string | null;
  name: string | null;
  item: string;
  known: boolean;
  f_ppm: number | null;
  weight_ppm: number | null;
}

export interface AiCard {
  grade: string;
  score_ppm: number;
  s_ppm: number | null;
  p_ppm: number | null;
  w_ppm: number | null;
  measures: AiMeasure[];
}

export interface AiSelectionDetail {
  market: AiMarket;
  session: string;
  /** 종목의 장부 행(목록과 같은 행). */
  row: AiRow;
  /** 물은 셋업의 칸. */
  setup: AiSetup;
  review: AiReview | null;
  review_blank_reason: string | null;
  scenario: AiScenario;
  grades: { stock: AiStockGrade; card: AiCard };
}

export type AiSelectionDetailEnvelope = Envelope<typeof AI_SELECTION_DETAIL_SCHEMA, AiSelectionDetail>;

function decimals(value: unknown, path: string): string[] {
  return value === null ? [] : list(value, path, (x, p) => decimalOrNull(x, p) ?? '');
}

function parseAiLevels(o: Obj, path: string): AiLevels {
  return {
    entry: decimalOrNull(opt(o, 'entry'), `${path}.entry`),
    invalidation: decimalOrNull(opt(o, 'invalidation'), `${path}.invalidation`),
    stop: decimalOrNull(opt(o, 'stop'), `${path}.stop`),
    targets: decimals(opt(o, 'targets'), `${path}.targets`).filter((t) => t !== ''),
  };
}

function parseLevels(value: unknown, path: string): AiScenarioLevels {
  const o = obj(value, path);
  return {
    ...parseAiLevels(o, path),
    ladder: decimals(opt(o, 'ladder'), `${path}.ladder`).filter((t) => t !== ''),
    expiry_at: timeOrNull(opt(o, 'expiry_at'), `${path}.expiry_at`),
    risk_pct: numOrNull(opt(o, 'risk_pct'), `${path}.risk_pct`),
    risk_pct_blank_reason: strOrNull(opt(o, 'risk_pct_blank_reason'), `${path}.risk_pct_blank_reason`),
    rr1: numOrNull(opt(o, 'rr1'), `${path}.rr1`),
    rr1_blank_reason: strOrNull(opt(o, 'rr1_blank_reason'), `${path}.rr1_blank_reason`),
  };
}

function parseScenario(value: unknown, path: string): AiScenario {
  const o = obj(value, path);
  const applied = opt(o, 'applied_reason');
  const changed = opt(o, 'changed');
  const failures = opt(o, 'failures');
  return {
    revision: intOrNull(opt(o, 'revision'), `${path}.revision`),
    before: parseLevels(has(o, 'before', path), `${path}.before`),
    checked_before: nullableObj(opt(o, 'checked_before'), `${path}.checked_before`, parseAiLevels),
    after: nullableObj(opt(o, 'after'), `${path}.after`, parseAiLevels),
    after_blank_reason: strOrNull(opt(o, 'after_blank_reason'), `${path}.after_blank_reason`),
    changed: changed === null ? [] : list(changed, `${path}.changed`, (x, p) => str(x, p)),
    valid: boolOrNull(opt(o, 'valid'), `${path}.valid`),
    failures:
      failures === null
        ? []
        : list(failures, `${path}.failures`, (f, p) => {
            const fo = obj(f, p);
            return { code: strOrNull(opt(fo, 'code'), `${p}.code`), text: str(has(fo, 'text', p), `${p}.text`) };
          }),
    risk_pct: numOrNull(opt(o, 'risk_pct'), `${path}.risk_pct`),
    rr1: numOrNull(opt(o, 'rr1'), `${path}.rr1`),
    x_room_atr: numOrNull(opt(o, 'x_room_atr'), `${path}.x_room_atr`),
    reason: sentenceOrNull(opt(o, 'reason'), `${path}.reason`),
    applied: boolOrNull(opt(o, 'applied'), `${path}.applied`) ?? false,
    applied_text: applied !== null && typeof applied === 'object' ? strOrNull((applied as Obj).text ?? null, `${path}.applied_reason.text`) : strOrNull(applied, `${path}.applied_reason`),
    changed_since_review: boolOrNull(opt(o, 'changed_since_review'), `${path}.changed_since_review`),
  };
}


function parseReview(o: Obj, path: string): AiReview {
  const s = obj(has(o, 'sections', path), `${path}.sections`);
  const sections = Object.fromEntries(AI_SECTIONS.map((k) => [k, opt(s, k) === null ? [] : list(opt(s, k), `${path}.sections.${k}`, parseSentence)])) as Record<AiSection, AiSentence[]>;
  const grade = opt(o, 'grade');
  const confidence = opt(o, 'confidence');
  return {
    decided_at: timeOrNull(opt(o, 'decided_at'), `${path}.decided_at`),
    grade: grade === null ? null : oneOf(grade, `${path}.grade`, AI_GRADES),
    rank: intOrNull(opt(o, 'rank'), `${path}.rank`),
    confidence: confidence === null ? null : oneOf(confidence, `${path}.confidence`, AI_CONFIDENCES),
    reviewed_grade: strOrNull(opt(o, 'reviewed_grade'), `${path}.reviewed_grade`),
    demoted_by_pm: boolOrNull(opt(o, 'demoted_by_pm'), `${path}.demoted_by_pm`) ?? false,
    demotion: nullableObj(opt(o, 'demotion'), `${path}.demotion`, (d, p) => ({
      by: str(has(d, 'by', p), `${p}.by`),
      label: str(has(d, 'label', p), `${p}.label`),
      failures: list(has(d, 'failures', p), `${p}.failures`, (f, fp) => {
        const fo = obj(f, fp);
        return { code: strOrNull(opt(fo, 'code'), `${fp}.code`), text: str(has(fo, 'text', fp), `${fp}.text`) };
      }),
    })),
    horizon: strOrNull(opt(o, 'horizon'), `${path}.horizon`),
    one_line: strOrNull(opt(o, 'one_line'), `${path}.one_line`),
    sections,
    event_risk: list(has(o, 'event_risk', path), `${path}.event_risk`, (e, p) => {
      const eo = obj(e, p);
      return {
        kind: str(has(eo, 'kind', p), `${p}.kind`),
        days_to_event: intOrNull(opt(eo, 'days_to_event'), `${p}.days_to_event`),
        sentence: parseSentence(has(eo, 'sentence', p), `${p}.sentence`),
      };
    }),
    agreement: strOrNull(opt(o, 'agreement'), `${path}.agreement`),
    agreement_note: sentenceOrNull(opt(o, 'agreement_note'), `${path}.agreement_note`),
    pm: nullableObj(opt(o, 'pm'), `${path}.pm`, (m, p) => ({
      keep: boolOrNull(opt(m, 'keep'), `${p}.keep`),
      rank: intOrNull(opt(m, 'rank'), `${p}.rank`),
      reason: sentenceOrNull(opt(m, 'reason'), `${p}.reason`),
    })),
    pm_blank_reason: strOrNull(opt(o, 'pm_blank_reason'), `${path}.pm_blank_reason`),
    inputs_unread: intOrNull(opt(o, 'inputs_unread'), `${path}.inputs_unread`) ?? 0,
    scenario_changed: boolOrNull(opt(o, 'scenario_changed'), `${path}.scenario_changed`),
    earnings: nullableObj(opt(o, 'earnings'), `${path}.earnings`, (e, p) => {
      const blank = opt(e, 'line_blank_reason');
      const view = opt(e, 'view');
      return {
        line: strOrNull(opt(e, 'line'), `${p}.line`),
        line_blank:
          typeof blank === 'string' ? blank : blank !== null && typeof blank === 'object' ? strOrNull(opt(blank as Obj, 'text'), `${p}.line_blank_reason.text`) : null,
        bad: view === null ? null : boolOrNull(opt(obj(view, `${p}.view`), 'bad'), `${p}.view.bad`),
      };
    }),
  };
}

function parseStockGrade(value: unknown, path: string): AiStockGrade {
  const o = obj(value, path);
  return {
    grade: str(has(o, 'grade', path), `${path}.grade`),
    from: oneOf(has(o, 'from', path), `${path}.from`, GRADE_FROM),
    record_day: strOrNull(opt(o, 'record_day'), `${path}.record_day`),
    score_ppm: intOrNull(opt(o, 'score_ppm'), `${path}.score_ppm`),
    coverage_ppm: intOrNull(opt(o, 'coverage_ppm'), `${path}.coverage_ppm`),
    missing:
      opt(o, 'missing') === null
        ? []
        : list(opt(o, 'missing'), `${path}.missing`, (m, p) => {
            const mo = obj(m, p);
            return { item: str(has(mo, 'item', p), `${p}.item`), cause: strOrNull(opt(mo, 'cause'), `${p}.cause`) };
          }),
    blank_reason: strOrNull(opt(o, 'score_ppm_blank_reason'), `${path}.score_ppm_blank_reason`),
  };
}

function parseCard(value: unknown, path: string): AiCard {
  const o = obj(value, path);
  return {
    grade: str(has(o, 'grade', path), `${path}.grade`),
    score_ppm: num(has(o, 'score_ppm', path), `${path}.score_ppm`),
    s_ppm: intOrNull(opt(o, 's_ppm'), `${path}.s_ppm`),
    p_ppm: intOrNull(opt(o, 'p_ppm'), `${path}.p_ppm`),
    w_ppm: intOrNull(opt(o, 'w_ppm'), `${path}.w_ppm`),
    measures: list(has(o, 'measures', path), `${path}.measures`, (m, p) => {
      const mo = obj(m, p);
      return {
        card: strOrNull(opt(mo, 'card'), `${p}.card`),
        name: strOrNull(opt(mo, 'name'), `${p}.name`),
        item: str(has(mo, 'item', p), `${p}.item`),
        known: boolOrNull(opt(mo, 'known'), `${p}.known`) ?? false,
        f_ppm: intOrNull(opt(mo, 'f_ppm'), `${p}.f_ppm`),
        weight_ppm: intOrNull(opt(mo, 'weight_ppm'), `${p}.weight_ppm`),
      };
    }),
  };
}

export function parseAiSelectionDetailData(value: unknown, path: string): AiSelectionDetail {
  const o = obj(value, path);
  const g = obj(has(o, 'grades', path), `${path}.grades`);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, AI_MARKETS),
    session: str(has(o, 'session', path), `${path}.session`),
    row: parseAiRow(has(o, 'row', path), `${path}.row`),
    setup: parseAiSetup(has(o, 'setup', path), `${path}.setup`),
    review: nullableObj(has(o, 'review', path), `${path}.review`, parseReview),
    review_blank_reason: strOrNull(opt(o, 'review_blank_reason'), `${path}.review_blank_reason`),
    scenario: parseScenario(has(o, 'scenario', path), `${path}.scenario`),
    grades: { stock: parseStockGrade(has(g, 'stock', path), `${path}.grades.stock`), card: parseCard(has(g, 'card', path), `${path}.grades.card`) },
  };
}

export function parseAiSelectionDetail(raw: unknown): AiSelectionDetailEnvelope {
  return parseEnvelope(raw, AI_SELECTION_DETAIL_SCHEMA, parseAiSelectionDetailData);
}
