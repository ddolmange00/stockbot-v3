/**
 * `ui.ai_selection.v1` · `ui.ai_selection_detail.v1` — 자동매매 › 후보(DESK-1101 §5-4, plan/impl/DESK-1101-RUN.md P2-2). 생산자 =
 * `stock-surface` `GET /api/v1/ai/selection?market=&session=` · `…/selection/detail?market=&symbol=&setup=&session=`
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

export interface AiRow {
  key: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  name_blank_reason: string | null;
  setup: string;
  setup_name: string;
  /** 러너 후보 id(후보 기록 서랍) — 시나리오에 없으면 null. */
  candidate_id: string | null;
  strategies: string[];
  card_grade: string;
  score_ppm: number;
  stock_grade: string;
  stock_grade_from: 'ROW' | 'RECORD' | 'NONE';
  group: AiGroup;
  ai: AiVerdict | null;
  /** 관찰인 까닭(서버 코드 · 말). */
  observe: { code: string; text: string } | null;
  state: { candidate: string; entry: string | null; terminal: string | null } | null;
  state_blank_reason: string | null;
  gate: { verdict: string; codes: string | null } | null;
  entry: string | null;
  entry_blank_reason: string | null;
  current: MarkBlock | null;
  entry_distance_bp: number | null;
  entry_distance_bp_blank_reason: string | null;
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
}

export interface AiSelectionData {
  market: AiMarket;
  session: string | null;
  session_blank_reason: string | null;
  status: AiRunStatus;
  run: AiRun | null;
  run_blank_reason: string | null;
  running: AiRun | null;
  /** 끝 기록 없이 시작한 지 오래된 실행(멈춘 것으로 본다 — 서버 판정). */
  stalled: AiRun | null;
  deadline_at: string | null;
  market_read: AiMarketRead | null;
  market_read_blank_reason: string | null;
  counts: AiCounts;
  rows: AiRow[];
  blank_reason: string | null;
}

export type AiSelectionEnvelope = Envelope<typeof AI_SELECTION_SCHEMA, AiSelectionData>;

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

export function parseAiRow(value: unknown, path: string): AiRow {
  const o = obj(value, path);
  const ai = nullableObj(has(o, 'ai', path), `${path}.ai`, (a, p) => ({
    grade: oneOf(has(a, 'grade', p), `${p}.grade`, AI_GRADES),
    rank: intOrNull(opt(a, 'rank'), `${p}.rank`),
    confidence: oneOf(has(a, 'confidence', p), `${p}.confidence`, AI_CONFIDENCES),
    decided_at: timeOrNull(opt(a, 'decided_at'), `${p}.decided_at`),
    one_line: strOrNull(opt(a, 'one_line'), `${p}.one_line`),
    one_line_blank_reason: strOrNull(opt(a, 'one_line_blank_reason'), `${p}.one_line_blank_reason`),
  }));
  const group = oneOf(has(o, 'group', path), `${path}.group`, AI_GROUPS);
  const observe = nullableObj(has(o, 'observe', path), `${path}.observe`, (b, p) => ({
    code: str(has(b, 'code', p), `${p}.code`),
    text: str(has(b, 'text', p), `${p}.text`),
  }));
  // 묶음과 판정이 어긋나면 계약 위반 — 관찰인데 판정이 있거나, 판정 묶음인데 판정이 없는 행.
  if (group === 'OBSERVE' ? ai !== null || observe === null : ai === null || ai.grade !== group) {
    fail(`${path}.group`, 'AI 판정과 맞는 묶음', group);
  }
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(opt(o, 'symbol'), `${path}.symbol`),
    name: strOrNull(opt(o, 'name'), `${path}.name`),
    name_blank_reason: strOrNull(opt(o, 'name_blank_reason'), `${path}.name_blank_reason`),
    setup: str(has(o, 'setup', path), `${path}.setup`),
    setup_name: str(has(o, 'setup_name', path), `${path}.setup_name`),
    candidate_id: strOrNull(opt(o, 'candidate_id'), `${path}.candidate_id`),
    strategies: list(has(o, 'strategies', path), `${path}.strategies`, (x, p) => str(x, p)),
    card_grade: str(has(o, 'card_grade', path), `${path}.card_grade`),
    score_ppm: num(has(o, 'score_ppm', path), `${path}.score_ppm`),
    stock_grade: str(has(o, 'stock_grade', path), `${path}.stock_grade`),
    stock_grade_from: oneOf(has(o, 'stock_grade_from', path), `${path}.stock_grade_from`, GRADE_FROM),
    group,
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
    current: parseMark(opt(o, 'current'), `${path}.current`),
    entry_distance_bp: signedIntOrNull(opt(o, 'entry_distance_bp'), `${path}.entry_distance_bp`),
    entry_distance_bp_blank_reason: strOrNull(opt(o, 'entry_distance_bp_blank_reason'), `${path}.entry_distance_bp_blank_reason`),
  };
}

function parseCounts(value: unknown, path: string): AiCounts {
  const o = obj(value, path);
  const n = (k: keyof AiCounts) => num(has(o, k, path), `${path}.${k}`);
  return { all: n('all'), sa: n('sa'), final: n('final'), watch: n('watch'), reject: n('reject'), observe: n('observe') };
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

export function parseAiSelectionData(value: unknown, path: string): AiSelectionData {
  const o = obj(value, path);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, AI_MARKETS),
    session: strOrNull(has(o, 'session', path), `${path}.session`),
    session_blank_reason: strOrNull(opt(o, 'session_blank_reason'), `${path}.session_blank_reason`),
    status: oneOf(has(o, 'status', path), `${path}.status`, AI_RUN_STATUSES),
    run: nullableObj(has(o, 'run', path), `${path}.run`, parseRun),
    run_blank_reason: strOrNull(opt(o, 'run_blank_reason'), `${path}.run_blank_reason`),
    running: nullableObj(opt(o, 'running'), `${path}.running`, parseRun),
    stalled: nullableObj(opt(o, 'stalled'), `${path}.stalled`, parseRun),
    deadline_at: timeOrNull(opt(o, 'deadline_at'), `${path}.deadline_at`),
    market_read: nullableObj(has(o, 'market_read', path), `${path}.market_read`, parseMarketRead),
    market_read_blank_reason: strOrNull(opt(o, 'market_read_blank_reason'), `${path}.market_read_blank_reason`),
    counts: parseCounts(has(o, 'counts', path), `${path}.counts`),
    rows: list(has(o, 'rows', path), `${path}.rows`, parseAiRow),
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

export interface AiReview {
  decided_at: string | null;
  grade: AiGrade | null;
  rank: number | null;
  confidence: AiConfidence | null;
  /** 종목 검수가 매긴 등급(PM 검토 전). */
  reviewed_grade: string | null;
  demoted_by_pm: boolean;
  horizon: string | null;
  one_line: string | null;
  sections: Record<AiSection, AiSentence[]>;
  event_risk: { kind: string; days_to_event: number | null; sentence: AiSentence }[];
  agreement: string | null;
  agreement_note: AiSentence | null;
  pm: { keep: boolean | null; rank: number | null; reason: AiSentence | null } | null;
  /** AI 가 읽지 못한 입력 수. */
  inputs_unread: number;
  scenario_changed: boolean | null;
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
  row: AiRow;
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
    inputs_unread: intOrNull(opt(o, 'inputs_unread'), `${path}.inputs_unread`) ?? 0,
    scenario_changed: boolOrNull(opt(o, 'scenario_changed'), `${path}.scenario_changed`),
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
    review: nullableObj(has(o, 'review', path), `${path}.review`, parseReview),
    review_blank_reason: strOrNull(opt(o, 'review_blank_reason'), `${path}.review_blank_reason`),
    scenario: parseScenario(has(o, 'scenario', path), `${path}.scenario`),
    grades: { stock: parseStockGrade(has(g, 'stock', path), `${path}.grades.stock`), card: parseCard(has(g, 'card', path), `${path}.grades.card`) },
  };
}

export function parseAiSelectionDetail(raw: unknown): AiSelectionDetailEnvelope {
  return parseEnvelope(raw, AI_SELECTION_DETAIL_SCHEMA, parseAiSelectionDetailData);
}
