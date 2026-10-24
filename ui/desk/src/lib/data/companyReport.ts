/**
 * 종목분석 기업 리포트(plan/impl/COMPANY-REPORT.md §6) — `ui.company_report.v1` 타입·가드와 요청 함수.
 *
 * - 서버(stock-host `surface_http::company_report`)는 큐와 lake 를 읽기만 한다: 엔진 상태·오늘 예산(워커 행과 사용 장부), 이 종목의
 *   마지막 요청(단계·대기 순번·실패 원인), 저장된 리포트(절·표·근거·검사·사용량·갱신 가능 여부)와 지난 판. 화면은 그대로 그린다.
 * - 리포트는 LLM 의견이다 — 러너의 선정·진입·사이징·발주 입력이 아니고(AGENTS §3), 화면이 등급·점수를 덧붙이지 않는다.
 * - 쓰기는 `POST /api/v1/instrument/report {market, symbol}` 하나(주문·계좌 없음). 같은 출처 + JSON + 서버가 GET 으로 준
 *   토큰(`X-Desk-Token`)이 없으면 서버가 거절한다(analysisRequest.ts 와 같은 규칙). 같은 종목이 대기·진행 중이면 서버가 합친다.
 * - 어휘가 열린 코드(문장 역할·기간·관점·종류·검사 코드·요청 상태·엔진·예산·갱신·등급·단위)는 모르는 값을 기본값으로 바꾸지 않는다:
 *   원문 문자열 그대로 두고 `unknown_codes` 에 경로와 함께 모은다(화면은 원문 + "번역 없음"). 닫힌 값(`market`·`schema`)은 거부한다.
 * - 표·근거는 항목마다 따로 검사한다(`defects`) — 표 하나의 결함이 리포트 전체를 숨기지 않는다. 절·문장·요청·예산은 엄격하다.
 * - 같은 표·근거·입력 가드를 절 값 조회 모델 `ui.company_report_data.v1`(절마다 '지금 값', 설계 2026-10-14-report-gaps-design §G15)도
 *   쓴다 — 라이브 구획과 리포트 줄이 같은 ReportTable 로 그린다.
 */
import {
  ContractError,
  arr,
  fail,
  has,
  looseId,
  intOrNull,
  list,
  num,
  numOrNull,
  obj,
  oneOf,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  time,
  timeOrNull,
  type Envelope,
  type Obj,
  type RowDefect,
} from './guard';
import { requestJson, type Result } from './http';
import { LAYOUT_REVISION } from './companyReportLayout';
import { HEAVY_REQUEST_TIMEOUT_MS } from './protocol';

export const COMPANY_REPORT_SCHEMA = 'ui.company_report.v1' as const;
export const REPORT_ROUTE = '/api/v1/instrument/report';

export const REQUEST_STATES = ['QUEUED', 'BUNDLING', 'WRITING', 'CHECKING', 'REWRITING', 'DONE', 'FAILED', 'EXPIRED'] as const;
/** 대기·진행 중(`queue::State::active`) — 화면이 몇 초마다 다시 묻는다. */
export const ACTIVE_STATES = ['QUEUED', 'BUNDLING', 'WRITING', 'CHECKING', 'REWRITING'] as const;
export const ENGINE_STATUSES = ['CONFIGURED', 'NOT_CONFIGURED', 'AUTH_FAILED', 'UNKNOWN_YET'] as const;
export const BUDGET_STATUSES = ['OK', 'EXHAUSTED', 'UNKNOWN_YET'] as const;
export const REFRESH_STATUSES = ['CURRENT', 'REFRESHABLE'] as const;
export const REFRESH_KINDS = ['DISCLOSURE', 'EARNINGS'] as const;
export const CHECK_STATUSES = ['PASS', 'PARTIAL'] as const;
export const CHECK_CODES = [
  'PASS',
  'EVIDENCE_MISSING',
  'EVIDENCE_UNREGISTERED',
  'NUMBER_UNITLESS',
  'NUMBER_UNSOURCED',
  'NUMBER_MISMATCH',
  'ATTRIBUTION',
  'UNAVAILABLE_WITH_NUMBER',
] as const;
export const ROLES = ['VIEW', 'POINT', 'BODY'] as const;
export const HORIZONS = ['SHORT', 'MID', 'LONG'] as const;
export const STANCES = ['POSITIVE', 'NEUTRAL', 'NEGATIVE'] as const;
export const KINDS = ['FACT', 'ASSUMPTION', 'OPINION', 'UNAVAILABLE'] as const;
export const GRADES = ['A', 'B', 'C', 'D'] as const;
export const UNITS = ['KRW', 'USD', 'pct', 'pp', 'bp', 'multiple', 'shares', 'count', 'days', 'text', 'date'] as const;
export const INPUT_STATUSES = ['OK', 'MISSING'] as const;
export const ANSWERS = ['CREATED', 'MERGED'] as const;

export type RequestState = (typeof REQUEST_STATES)[number];
export type CheckCode = (typeof CHECK_CODES)[number];
export type Role = (typeof ROLES)[number];
export type Horizon = (typeof HORIZONS)[number];
export type Stance = (typeof STANCES)[number];
export type SentenceKind = (typeof KINDS)[number];
export type Grade = (typeof GRADES)[number];
export type Unit = (typeof UNITS)[number];

/** 열린 어휘 값 — 아는 값의 형이거나, 모르는 원문 문자열(`unknown_codes` 에 남는다). */
export type Open<T extends string> = T | (string & {});

/** 어휘 밖 값 하나 — 경로 · 어휘 이름 · 원문. */
export interface UnknownCode {
  path: string;
  vocabulary: string;
  code: string;
}

/** 묶음·엔진의 원인(`contract::Cause`). */
export interface Cause {
  code: string;
  detail: string;
}

/** 요청 실패 원인 — 세부가 없을 수 있다(`failure_detail` 은 NULL 허용 열). */
export interface Failure {
  code: string;
  detail: string | null;
}

/** 근거 하나(서버가 묶음 근거에서 고른 칸만 — 원값은 없다, 화면은 `display` 를 쓴다). */
export interface ReportEvidence {
  label: string;
  /**
   * 값(8f 9aeeafdfb) — 수 단위면 수, `text` · `date` 면 글. 표 칸은 이 값 + `unit` + `decimals` 를 데스크 규칙으로 그린다(한 행 한 배율).
   * 그 전 문서(값 없음)는 null — 그때 칸은 `display` 그대로.
   */
  value: number | string | null;
  /** 코드가 `display` 에 쓴 소수 자리(없으면 null). */
  decimals: number | null;
  /** 리포트가 문장에 쓴 모양(`1조 2,346억원`) — 문장 근거 칩은 이것. */
  display: string;
  unit: Open<Unit>;
  grade: Open<Grade>;
  source: string;
  source_url: string | null;
  /** 가용 시각(RFC 3339 UTC) — 묶음 `as_of` 이전. */
  available_at: string;
  /** 묶음 입력 id(`financials_annual`). */
  input: string;
  /**
   * 공시 문장 발견의 분류 코드(8f 5435fed67 — 발견 근거에만, 라벨은 "공시 사실" 하나). 화면은 `findingCategoryTerm` 말로 라벨 뒤에 붙인다.
   * 없으면 null(옛 문서 · 다른 근거).
   */
  finding_category?: string | null;
}

/** 표 칸 — 근거 id 하나, 또는 빈칸과 그 원인(둘 중 하나만 null 이 아니다). */
export type ReportCell = { evidence_id: string; blank: null } | { evidence_id: null; blank: Cause };

export interface ReportTableRow {
  id: string;
  label: string;
  cells: ReportCell[];
}

/** 묶음 표 그대로(`contract::Table`). `blank` = 빌더가 표를 만들지 못한 원인(첫 결측 입력의 것) — 그때 칸은 전부 빈칸이거나 없다. */
export interface ReportTableData {
  id: string;
  section: string;
  title: string;
  inputs: string[];
  columns: { id: string; label: string }[];
  rows: ReportTableRow[];
  note: string | null;
  blank: Cause | null;
}

export interface ReportSentence {
  index: number;
  role: Open<Role>;
  horizon: Open<Horizon> | null;
  /** 표지 VIEW 의 관점(LLM 의견) — 배치 계약 전에 저장된 문서에는 없다. */
  stance: Open<Stance> | null;
  kind: Open<SentenceKind>;
  text: string;
  evidence_ids: string[];
  /** 확인 불가 문장의 필요한 자료. */
  needs: string | null;
  check: { code: Open<CheckCode>; details: string[] };
  /** 검사 실패 뒤 한 번 고쳐 씀. */
  rewritten: boolean;
}

export interface ReportInput {
  id: string;
  status: Open<(typeof INPUT_STATUSES)[number]>;
  cause: Cause | null;
}

export interface ReportSection {
  id: string;
  title: string;
  inputs: ReportInput[];
  tables: string[];
  sentences: ReportSentence[];
}

/** 갱신 사유 — 리포트 `as_of` 뒤의 공시(`available_at` = 공시의 `filed_at` 원문: RFC 3339 또는 날짜만). */
export interface RefreshReason {
  kind: Open<(typeof REFRESH_KINDS)[number]>;
  id: string | null;
  title: string;
  available_at: string;
}

export interface CompanyReport {
  report_id: string;
  as_of: string;
  created_at: string;
  model: string;
  prompt_revision: string;
  refresh: { status: Open<(typeof REFRESH_STATUSES)[number]>; reasons: RefreshReason[] };
  check: {
    status: Open<(typeof CHECK_STATUSES)[number]>;
    sentences: number;
    passed: number;
    failed: number;
    rewritten: number;
    codes: Readonly<Record<string, number>>;
  };
  usage: {
    cost_usd: number;
    input_tokens: number;
    output_tokens: number;
    cache_read_input_tokens: number;
    calls: number;
    fallback_calls: number;
    cost_notes: string[];
  };
  sections: ReportSection[];
  /** 표 id → 표(형식 결함 표는 빠지고 `defects` 에 남는다). */
  tables: ReadonlyMap<string, ReportTableData>;
  /** 근거 id → 근거(형식 결함 근거는 빠지고 `defects` 에 남는다). */
  evidence: ReadonlyMap<string, ReportEvidence>;
}

export interface ReportRequest {
  request_id: string;
  state: Open<RequestState>;
  stage_started_at: string | null;
  requested_at: string;
  started_at: string | null;
  completed_at: string | null;
  /** 대기 중일 때만 — 1 = 다음 차례. */
  queue_position: number | null;
  /** 같은 자료·모델의 리포트를 다시 씀(엔진 호출 없음). */
  reused: boolean;
  failure: Failure | null;
}

export interface ReportRevision {
  report_id: string;
  as_of: string;
  model: string;
  check_status: Open<(typeof CHECK_STATUSES)[number]>;
  created_at: string;
}

export interface ReportModelData {
  market: 'KR' | 'US';
  symbol: string;
  /** 지금 이 화면에서 요청할 수 있나(아니면 `blank_reason`). */
  requestable: boolean;
  /** 요청할 수 없는 사유, 또는 리포트가 없는 사유(`REPORT_NONE — …`). */
  blank_reason: string | null;
  csrf_token: string | null;
  engine: { status: Open<(typeof ENGINE_STATUSES)[number]>; model: string | null; checked_at: string | null; cause: Cause | null };
  /** 이번 달(KST) AI 예산(정민님 2026-10-25: 요청당 $10 · 월 $200) — 상한을 읽지 못하면 null(0 이 아니다). */
  budget: AiBudget;
  request: ReportRequest | null;
  worker: { checked_at: string | null; silent: boolean; rss_mb: number | null; blank_reason: string | null };
  report: CompanyReport | null;
  revisions: ReportRevision[];
  /** POST 응답에서만 — 새 요청(CREATED)인가, 대기·진행 중인 요청에 합쳤나(MERGED). */
  answer: Open<(typeof ANSWERS)[number]> | null;
  limits: { rate_max: number; rate_window_ms: number; queue_max: number; body_max_bytes: number; window_hours: number } | null;
  /** 어휘 밖 값(원문 그대로 둔 것). */
  unknown_codes: UnknownCode[];
  /** 항목 단위 형식 결함(빠진 표·근거·지난 판). */
  defects: RowDefect[];
}

export type CompanyReportModel = Envelope<typeof COMPANY_REPORT_SCHEMA, ReportModelData>;

// ─────────────────────────────── 절 값 조회 모델(`ui.company_report_data.v1`) ───────────────────────────────
//
// G15(8f f90e60e45 · G11 290a12a0d): `GET /api/v1/instrument/report-data?market=&symbol=&section=` — 리포트 빌더(`report::bundle::
// build_sections`)를 LLM 없이 요청한 절에만 불러, 그 절들의 배치 표를 묶음 모양 그대로 낸다(표 · 그 표가 인용한 근거 · 읽은 입력 상태 +
// as_of · layout_revision · builder_revision · data_id, 리스크 절이면 공시 요지 상태). 알 수 없는 절·종목 = 422, 빌더 실패 = 503.

export const COMPANY_REPORT_DATA_SCHEMA = 'ui.company_report_data.v1' as const;
export const REPORT_DATA_ROUTE = '/api/v1/instrument/report-data';
/** 공시 요지 상태의 원인(설계 §G11) — 작업이 주기를 넘김 · 로컬 모델 불가 · 운영 정지 표지. */
export const DIGEST_CAUSES = ['DIGEST_PRODUCER_IDLE', 'DIGEST_LLM_UNAVAILABLE', 'DIGEST_PAUSED'] as const;

/** 공시 절 머리 한 줄 `{total, digested, pending, cause}`(설계 §G11). */
export interface DigestState {
  total: number;
  digested: number;
  pending: number;
  /** 생산자 원인(`Cause {code, detail}` — 정지 시작 · 사유 · 마지막 산출 시각은 detail 문장 안). 없으면 작업이 돌고 나머지는 차례 대기. */
  cause: {
    code: Open<(typeof DIGEST_CAUSES)[number]>;
    detail: string | null;
  } | null;
}

export interface ReportValuesData {
  market: 'KR' | 'US';
  symbol: string;
  /** 회사 이름. */
  name: string;
  /** 요청한 절(요청 순서 그대로). */
  sections: string[];
  /** 묶음 시각(RFC 3339 UTC) — 모든 값이 이 시각 기준(PIT). */
  as_of: string;
  layout_revision: string;
  builder_revision: string;
  /** 이 응답 내용의 주소(입력 · 근거 · 표 · as_of 의 내용 id — 리포트의 bundle_id 와 같은 계산). */
  data_id: string;
  /** 요청한 절의 표가 읽는 입력 상태. */
  inputs: ReportInput[];
  /** 표 id → 표(응답 순서 = 배치 순서). */
  tables: ReadonlyMap<string, ReportTableData>;
  /** 표가 인용한 근거. */
  evidence: ReadonlyMap<string, ReportEvidence>;
  /** 공시 요지 상태(리스크 절을 요청했을 때만 — 아니면 null). */
  disclosure_digest: DigestState | null;
  unknown_codes: UnknownCode[];
  defects: RowDefect[];
}

export type CompanyReportDataModel = Envelope<typeof COMPANY_REPORT_DATA_SCHEMA, ReportValuesData>;

// ─────────────────────────────── 가드 ───────────────────────────────

interface Ctx {
  unknown: UnknownCode[];
  defects: RowDefect[];
}

function bool(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') fail(path, '불리언', value);
  return value;
}

function count(value: unknown, path: string): number {
  const n = intOrNull(value, path);
  if (n === null) fail(path, '0 이상 정수', value);
  return n;
}

function strings(value: unknown, path: string): string[] {
  return list(value, path, str);
}

/** 열린 어휘 — 문자열이면 받고, 어휘 밖이면 원문 그대로 두되 모은다. */
function open<T extends string>(ctx: Ctx, value: unknown, path: string, vocab: readonly T[], name: string): Open<T> {
  const s = str(value, path);
  if (!(vocab as readonly string[]).includes(s)) ctx.unknown.push({ path, vocabulary: name, code: s });
  return s;
}

function cause(value: unknown, path: string): Cause {
  const o = obj(value, path);
  return { code: str(has(o, 'code', path), `${path}.code`), detail: str(has(o, 'detail', path), `${path}.detail`) };
}

function causeOrNull(value: unknown, path: string): Cause | null {
  return value === null ? null : cause(value, path);
}

/**
 * 묶음 모양(항목마다 `id` 가 있는 배열 — `bundle.tables` · `bundle.evidence`, 절 값 조회 모델)을 id → 값 지도로. 항목마다 따로 검사하고
 * 결함 항목만 `defects` 에(리포트 라우트의 id 지도는 `lenientMap`). 배열이 아니면 계약 위반.
 */
function lenientIndex<T>(ctx: Ctx, value: unknown, path: string, parse: (item: unknown, path: string, key: string) => T): Map<string, T> {
  if (!Array.isArray(value)) fail(path, '항목마다 id 가 있는 배열', value);
  const out = new Map<string, T>();
  value.forEach((item, index) => {
    const p = `${path}[${index}]`;
    try {
      const key = str(has(obj(item, p), 'id', p), `${p}.id`);
      if (out.has(key)) fail(`${p}.id`, '목록 안에서 한 번만 나오는 id', key);
      out.set(key, parse(item, p, key));
    } catch (e) {
      if (!(e instanceof ContractError)) throw e;
      ctx.defects.push({ list: path, index, id: looseId('id')(item), reason: e.message });
    }
  });
  return out;
}

/** 항목마다 따로 검사하는 id → 값 지도(계약 불일치 항목은 빼고 `defects` 에). */
function lenientMap<T>(ctx: Ctx, value: unknown, path: string, parse: (item: unknown, path: string, key: string) => T): Map<string, T> {
  const out = new Map<string, T>();
  Object.entries(obj(value, path)).forEach(([key, item], index) => {
    try {
      out.set(key, parse(item, `${path}.${key}`, key));
    } catch (e) {
      if (!(e instanceof ContractError)) throw e;
      ctx.defects.push({ list: path, index, id: key, reason: e.message });
    }
  });
  return out;
}

function evidence(ctx: Ctx, value: unknown, path: string): ReportEvidence {
  const o = obj(value, path);
  return {
    label: str(has(o, 'label', path), `${path}.label`),
    value: evidenceValue(opt(o, 'value'), `${path}.value`),
    decimals: intOrNull(opt(o, 'decimals'), `${path}.decimals`),
    display: str(has(o, 'display', path), `${path}.display`),
    unit: open(ctx, has(o, 'unit', path), `${path}.unit`, UNITS, 'unit'),
    grade: open(ctx, has(o, 'grade', path), `${path}.grade`, GRADES, 'grade'),
    source: str(has(o, 'source', path), `${path}.source`),
    source_url: strOrNull(has(o, 'source_url', path), `${path}.source_url`),
    available_at: time(has(o, 'available_at', path), `${path}.available_at`),
    input: str(has(o, 'input', path), `${path}.input`),
    finding_category: strOrNull(opt(o, 'finding_category'), `${path}.finding_category`),
  };
}

/** 근거 값 — 유한한 수 · 글 · 없음(옛 문서). 유한하지 않은 수는 계약 위반(묶음이 숫자로 내지 않는다). */
function evidenceValue(value: unknown, path: string): number | string | null {
  if (value === null || value === undefined || typeof value === 'string') return value ?? null;
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  fail(path, '유한한 수 · 글 · null', value);
}

function cell(value: unknown, path: string): ReportCell {
  const o = obj(value, path);
  if (Object.hasOwn(o, 'evidence_id')) return { evidence_id: str(o.evidence_id, `${path}.evidence_id`), blank: null };
  if (Object.hasOwn(o, 'blank')) return { evidence_id: null, blank: cause(o.blank, `${path}.blank`) };
  fail(path, '{evidence_id} 또는 {blank}', value);
}

function table(value: unknown, path: string, key: string | null): ReportTableData {
  const o = obj(value, path);
  const id = str(has(o, 'id', path), `${path}.id`);
  if (key !== null && id !== key) fail(`${path}.id`, `지도 키와 같은 id "${key}"`, id);
  const blank = opt(o, 'blank');
  return {
    id,
    section: str(has(o, 'section', path), `${path}.section`),
    title: str(has(o, 'title', path), `${path}.title`),
    inputs: strings(has(o, 'inputs', path), `${path}.inputs`),
    columns: list(has(o, 'columns', path), `${path}.columns`, (c, p) => {
      const co = obj(c, p);
      return { id: str(has(co, 'id', p), `${p}.id`), label: str(has(co, 'label', p), `${p}.label`) };
    }),
    rows: list(has(o, 'rows', path), `${path}.rows`, (r, p) => {
      const ro = obj(r, p);
      return {
        id: str(has(ro, 'id', p), `${p}.id`),
        label: str(has(ro, 'label', p), `${p}.label`),
        cells: list(has(ro, 'cells', p), `${p}.cells`, cell),
      };
    }),
    // `note` 는 Option(빠짐 없이 null 로 옴), `blank` 은 없을 때 키가 빠진다(skip_serializing_if).
    note: strOrNull(opt(o, 'note'), `${path}.note`),
    blank: causeOrNull(blank, `${path}.blank`),
  };
}

function input(ctx: Ctx, value: unknown, path: string): ReportInput {
  const o = obj(value, path);
  const status = open(ctx, has(o, 'status', path), `${path}.status`, INPUT_STATUSES, 'inputStatus');
  const c = causeOrNull(has(o, 'cause', path), `${path}.cause`);
  if (status === 'MISSING' && c === null) fail(`${path}.cause`, 'MISSING 이면 원인', c);
  return { id: str(has(o, 'id', path), `${path}.id`), status, cause: c };
}

/** 묶음 표 하나(`contract::Table`) — 리포트 문서와 절 값 조회 모델이 같이 쓴다. 칸·빈칸 원인까지 엄격하다. */
export function parseReportTable(value: unknown, path: string): ReportTableData {
  return table(value, path, null);
}

/** 근거 하나(서버가 고른 8칸 또는 묶음 근거 전체 — 원값·자릿수 칸은 읽지 않는다). 어휘 밖 단위·등급은 `unknown` 에 모은다. */
export function parseReportEvidence(value: unknown, path: string, unknown: UnknownCode[] = []): ReportEvidence {
  return evidence({ unknown, defects: [] }, value, path);
}

/** 묶음 입력 상태 하나(`contract::InputState`) — MISSING 이면 원인이 있어야 한다. */
export function parseInputState(value: unknown, path: string, unknown: UnknownCode[] = []): ReportInput {
  return input({ unknown, defects: [] }, value, path);
}

function sentence(ctx: Ctx, value: unknown, path: string): ReportSentence {
  const o = obj(value, path);
  const horizon = has(o, 'horizon', path);
  const stance = opt(o, 'stance');
  const co = obj(has(o, 'check', path), `${path}.check`);
  const cp = `${path}.check`;
  return {
    index: count(has(o, 'index', path), `${path}.index`),
    role: open(ctx, has(o, 'role', path), `${path}.role`, ROLES, 'role'),
    horizon: horizon === null ? null : open(ctx, horizon, `${path}.horizon`, HORIZONS, 'horizon'),
    stance: stance === null ? null : open(ctx, stance, `${path}.stance`, STANCES, 'stance'),
    kind: open(ctx, has(o, 'kind', path), `${path}.kind`, KINDS, 'kind'),
    text: str(has(o, 'text', path), `${path}.text`),
    evidence_ids: strings(has(o, 'evidence_ids', path), `${path}.evidence_ids`),
    needs: strOrNull(has(o, 'needs', path), `${path}.needs`),
    check: {
      code: open(ctx, has(co, 'code', cp), `${cp}.code`, CHECK_CODES, 'check'),
      details: strings(has(co, 'details', cp), `${cp}.details`),
    },
    rewritten: bool(has(o, 'rewritten', path), `${path}.rewritten`),
  };
}

function section(ctx: Ctx, value: unknown, path: string): ReportSection {
  const o = obj(value, path);
  return {
    id: str(has(o, 'id', path), `${path}.id`),
    title: str(has(o, 'title', path), `${path}.title`),
    inputs: list(has(o, 'inputs', path), `${path}.inputs`, (v, p) => input(ctx, v, p)),
    tables: strings(has(o, 'tables', path), `${path}.tables`),
    sentences: list(has(o, 'sentences', path), `${path}.sentences`, (v, p) => sentence(ctx, v, p)),
  };
}

/** `filed_at` 원문 — RFC 3339(어느 오프셋이든) 또는 앞 10자가 날짜(`sources::filed_instant_ns` 가 받는 꼴). */
const FILED = /^\d{4}-\d{2}-\d{2}/;

function reason(ctx: Ctx, value: unknown, path: string): RefreshReason {
  const o = obj(value, path);
  const id = has(o, 'id', path);
  const at = str(has(o, 'available_at', path), `${path}.available_at`);
  if (!FILED.test(at)) fail(`${path}.available_at`, '공시 시각(RFC 3339 또는 YYYY-MM-DD)', at);
  return {
    kind: open(ctx, has(o, 'kind', path), `${path}.kind`, REFRESH_KINDS, 'refreshKind'),
    id: id === null ? null : typeof id === 'number' && Number.isFinite(id) ? String(id) : str(id, `${path}.id`),
    title: str(has(o, 'title', path), `${path}.title`),
    available_at: at,
  };
}

function report(ctx: Ctx, value: unknown, path: string): CompanyReport {
  const o = obj(value, path);
  const fo = obj(has(o, 'refresh', path), `${path}.refresh`);
  const fp = `${path}.refresh`;
  const ko = obj(has(o, 'check', path), `${path}.check`);
  const kp = `${path}.check`;
  const uo = obj(has(o, 'usage', path), `${path}.usage`);
  const up = `${path}.usage`;
  const status = open(ctx, has(fo, 'status', fp), `${fp}.status`, REFRESH_STATUSES, 'refresh');
  const reasons = list(has(fo, 'reasons', fp), `${fp}.reasons`, (v, p) => reason(ctx, v, p));
  // 서버 판정 그대로: 사유가 있으면 REFRESHABLE, 없으면 CURRENT(company_report.rs report_value).
  if (status === 'REFRESHABLE' && reasons.length === 0) fail(`${fp}.reasons`, 'REFRESHABLE 이면 사유 1개 이상', reasons);
  if (status === 'CURRENT' && reasons.length > 0) fail(`${fp}.status`, '사유가 있으면 REFRESHABLE', status);
  const codes: Record<string, number> = {};
  for (const [k, v] of Object.entries(obj(has(ko, 'codes', kp), `${kp}.codes`))) codes[k] = count(v, `${kp}.codes.${k}`);
  const reportId = str(has(o, 'report_id', path), `${path}.report_id`);
  if (reportId === '') fail(`${path}.report_id`, '비지 않은 id', reportId);
  return {
    report_id: reportId,
    as_of: time(has(o, 'as_of', path), `${path}.as_of`),
    created_at: time(has(o, 'created_at', path), `${path}.created_at`),
    model: str(has(o, 'model', path), `${path}.model`),
    prompt_revision: str(has(o, 'prompt_revision', path), `${path}.prompt_revision`),
    refresh: { status, reasons },
    check: {
      status: open(ctx, has(ko, 'status', kp), `${kp}.status`, CHECK_STATUSES, 'checkStatus'),
      sentences: count(has(ko, 'sentences', kp), `${kp}.sentences`),
      passed: count(has(ko, 'passed', kp), `${kp}.passed`),
      failed: count(has(ko, 'failed', kp), `${kp}.failed`),
      rewritten: count(has(ko, 'rewritten', kp), `${kp}.rewritten`),
      codes,
    },
    usage: {
      cost_usd: num(has(uo, 'cost_usd', up), `${up}.cost_usd`),
      input_tokens: count(has(uo, 'input_tokens', up), `${up}.input_tokens`),
      output_tokens: count(has(uo, 'output_tokens', up), `${up}.output_tokens`),
      cache_read_input_tokens: count(has(uo, 'cache_read_input_tokens', up), `${up}.cache_read_input_tokens`),
      calls: count(has(uo, 'calls', up), `${up}.calls`),
      fallback_calls: count(has(uo, 'fallback_calls', up), `${up}.fallback_calls`),
      cost_notes: strings(has(uo, 'cost_notes', up), `${up}.cost_notes`),
    },
    sections: list(has(o, 'sections', path), `${path}.sections`, (v, p) => section(ctx, v, p)),
    tables: lenientMap(ctx, has(o, 'tables', path), `${path}.tables`, table),
    evidence: lenientMap(ctx, has(o, 'evidence', path), `${path}.evidence`, (v, p) => evidence(ctx, v, p)),
  };
}

function request(ctx: Ctx, value: unknown, path: string): ReportRequest | null {
  if (value === null) return null;
  const o = obj(value, path);
  const state = open(ctx, has(o, 'state', path), `${path}.state`, REQUEST_STATES, 'state');
  const position = intOrNull(has(o, 'queue_position', path), `${path}.queue_position`);
  if (state === 'QUEUED' && position === null) fail(`${path}.queue_position`, 'QUEUED 이면 순번', position);
  const failureRaw = has(o, 'failure', path);
  let failure: Failure | null = null;
  if (failureRaw !== null) {
    const fo = obj(failureRaw, `${path}.failure`);
    failure = {
      code: str(has(fo, 'code', `${path}.failure`), `${path}.failure.code`),
      detail: strOrNull(has(fo, 'detail', `${path}.failure`), `${path}.failure.detail`),
    };
  }
  if (state === 'FAILED' && failure === null) fail(`${path}.failure`, 'FAILED 이면 원인', failure);
  return {
    request_id: str(has(o, 'request_id', path), `${path}.request_id`),
    state,
    stage_started_at: timeOrNull(has(o, 'stage_started_at', path), `${path}.stage_started_at`),
    requested_at: time(has(o, 'requested_at', path), `${path}.requested_at`),
    started_at: timeOrNull(has(o, 'started_at', path), `${path}.started_at`),
    completed_at: timeOrNull(has(o, 'completed_at', path), `${path}.completed_at`),
    queue_position: position,
    reused: bool(has(o, 'reused', path), `${path}.reused`),
    failure,
  };
}

function revision(ctx: Ctx, value: unknown, path: string): ReportRevision {
  const o = obj(value, path);
  return {
    report_id: str(has(o, 'report_id', path), `${path}.report_id`),
    as_of: time(has(o, 'as_of', path), `${path}.as_of`),
    model: str(has(o, 'model', path), `${path}.model`),
    check_status: open(ctx, has(o, 'check_status', path), `${path}.check_status`, CHECK_STATUSES, 'checkStatus'),
    created_at: time(has(o, 'created_at', path), `${path}.created_at`),
  };
}

function limits(value: unknown, path: string): ReportModelData['limits'] {
  if (value === null) return null;
  const o: Obj = obj(value, path);
  const n = (k: string) => num(has(o, k, path), `${path}.${k}`);
  return {
    rate_max: n('rate_max'),
    rate_window_ms: n('rate_window_ms'),
    queue_max: n('queue_max'),
    body_max_bytes: n('body_max_bytes'),
    window_hours: n('window_hours'),
  };
}

export function parseReportModelData(value: unknown, path: string): ReportModelData {
  const ctx: Ctx = { unknown: [], defects: [] };
  const o = obj(value, path);
  const eo = obj(has(o, 'engine', path), `${path}.engine`);
  const ep = `${path}.engine`;
  const bo = obj(has(o, 'budget', path), `${path}.budget`);
  const bp = `${path}.budget`;
  const wo = obj(has(o, 'worker', path), `${path}.worker`);
  const wp = `${path}.worker`;
  const requestable = bool(has(o, 'requestable', path), `${path}.requestable`);
  const blank = strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`);
  if (!requestable && blank === null) fail(`${path}.blank_reason`, '요청할 수 없으면 사유', blank);
  const reportRaw = has(o, 'report', path);
  const parsedReport = reportRaw === null ? null : report(ctx, reportRaw, `${path}.report`);
  if (parsedReport === null && blank === null) fail(`${path}.blank_reason`, '리포트가 없으면 사유', blank);
  const silent = bool(has(wo, 'silent', wp), `${wp}.silent`);
  const workerBlank = strOrNull(has(wo, 'blank_reason', wp), `${wp}.blank_reason`);
  if (silent && workerBlank === null) fail(`${wp}.blank_reason`, '응답 없는 워커면 사유', workerBlank);
  const answer = has(o, 'answer', path);
  const revisions: ReportRevision[] = [];
  arr(has(o, 'revisions', path), `${path}.revisions`).forEach((item, index) => {
    const p = `${path}.revisions[${index}]`;
    try {
      revisions.push(revision(ctx, item, p));
    } catch (e) {
      if (!(e instanceof ContractError)) throw e;
      ctx.defects.push({ list: `${path}.revisions`, index, id: null, reason: e.message });
    }
  });
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    requestable,
    blank_reason: blank,
    csrf_token: strOrNull(opt(o, 'csrf_token'), `${path}.csrf_token`),
    engine: {
      status: open(ctx, has(eo, 'status', ep), `${ep}.status`, ENGINE_STATUSES, 'engine'),
      model: strOrNull(has(eo, 'model', ep), `${ep}.model`),
      checked_at: timeOrNull(has(eo, 'checked_at', ep), `${ep}.checked_at`),
      cause: causeOrNull(has(eo, 'cause', ep), `${ep}.cause`),
    },
    budget: parseAiBudget(ctx, bo, bp),
    request: request(ctx, has(o, 'request', path), `${path}.request`),
    worker: {
      checked_at: timeOrNull(has(wo, 'checked_at', wp), `${wp}.checked_at`),
      silent,
      rss_mb: numOrNull(has(wo, 'rss_mb', wp), `${wp}.rss_mb`),
      blank_reason: workerBlank,
    },
    report: parsedReport,
    revisions,
    answer: answer === null ? null : open(ctx, answer, `${path}.answer`, ANSWERS, 'answer'),
    limits: limits(opt(o, 'limits'), `${path}.limits`),
    unknown_codes: ctx.unknown,
    defects: ctx.defects,
  };
}

export function parseCompanyReport(raw: unknown): CompanyReportModel {
  return parseEnvelope(raw, COMPANY_REPORT_SCHEMA, parseReportModelData);
}

function digest(ctx: Ctx, value: unknown, path: string): DigestState | null {
  if (value === null) return null;
  const o = obj(value, path);
  // 원인이 없으면 생산자가 키를 쓰지 않는다(`skip_serializing_if`).
  const c = opt(o, 'cause');
  let cause: DigestState['cause'] = null;
  if (c !== null) {
    const co = obj(c, `${path}.cause`);
    const cp = `${path}.cause`;
    cause = {
      code: open(ctx, has(co, 'code', cp), `${cp}.code`, DIGEST_CAUSES, 'digestCause'),
      detail: strOrNull(opt(co, 'detail'), `${cp}.detail`),
    };
  }
  return {
    total: count(has(o, 'total', path), `${path}.total`),
    digested: count(has(o, 'digested', path), `${path}.digested`),
    pending: count(has(o, 'pending', path), `${path}.pending`),
    cause,
  };
}

/**
 * `ui.company_report_data.v1` `data`(라우트 그대로, `surface_http::company_report::data_route`):
 * `{schema, market, symbol, name, as_of, sections, layout_revision, builder_revision, data_id, inputs: [InputState], evidence: [Evidence],
 *  tables: [Table], context: [Context], disclosure_digest: {total, digested, pending, cause?: {code, detail}} | null}`. `context`(인용 안 되는
 * 맥락)는 LLM 문장이 없는 이 조회에서 쓰지 않는다. 표·근거는 항목마다 따로 검사한다(결함 항목만 빠짐). 배치 판이 데스크 사본과 다르면
 * `unknown_codes` 에 남긴다(표는 그대로 그린다).
 */
export function parseReportValuesData(value: unknown, path: string): ReportValuesData {
  const ctx: Ctx = { unknown: [], defects: [] };
  const o = obj(value, path);
  const tables = lenientIndex(ctx, has(o, 'tables', path), `${path}.tables`, table);
  const layoutRevision = str(has(o, 'layout_revision', path), `${path}.layout_revision`);
  if (layoutRevision !== LAYOUT_REVISION) ctx.unknown.push({ path: `${path}.layout_revision`, vocabulary: 'layoutRevision', code: layoutRevision });
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    name: str(has(o, 'name', path), `${path}.name`),
    sections: strings(has(o, 'sections', path), `${path}.sections`),
    as_of: time(has(o, 'as_of', path), `${path}.as_of`),
    layout_revision: layoutRevision,
    builder_revision: str(has(o, 'builder_revision', path), `${path}.builder_revision`),
    data_id: str(has(o, 'data_id', path), `${path}.data_id`),
    inputs: list(has(o, 'inputs', path), `${path}.inputs`, (v, p) => input(ctx, v, p)),
    tables,
    evidence: lenientIndex(ctx, has(o, 'evidence', path), `${path}.evidence`, (v, p) => evidence(ctx, v, p)),
    // 리스크 절을 묻지 않았으면 null(빠져도 같은 뜻 — 이 칸 하나로 다른 절의 표까지 거부하지 않는다).
    disclosure_digest: digest(ctx, opt(o, 'disclosure_digest'), `${path}.disclosure_digest`),
    unknown_codes: ctx.unknown,
    defects: ctx.defects,
  };
}

/** 절 값 조회 모델(`ui.company_report_data.v1`) 봉투 가드. */
export function parseCompanyReportData(raw: unknown): CompanyReportDataModel {
  return parseEnvelope(raw, COMPANY_REPORT_DATA_SCHEMA, parseReportValuesData);
}

// ─────────────────────────────── 요청 ───────────────────────────────

export type { RequestError, Result } from './http';

/** 조회 주소(쿼리 순서 고정). `reportId` = 지난 판 하나(없으면 가장 최근 판). */
export function reportPath(market: 'KR' | 'US', symbol: string, reportId: string | null = null): string {
  const q = new URLSearchParams({ market, symbol });
  if (reportId !== null) q.set('report_id', reportId);
  return `${REPORT_ROUTE}?${q.toString()}`;
}

export function fetchCompanyReport(market: 'KR' | 'US', symbol: string, reportId: string | null = null): Promise<Result<CompanyReportModel>> {
  return requestJson(reportPath(market, symbol, reportId), { method: 'GET' }, parseCompanyReport);
}

/** 절 값 조회 주소 — 절은 배치 순서로 쉼표로 잇는다(빈 목록이면 `section` 을 빼 서버 기본에 맡긴다). */
export function reportDataPath(market: 'KR' | 'US', symbol: string, sections: readonly string[]): string {
  const q = new URLSearchParams({ market, symbol });
  if (sections.length > 0) q.set('section', sections.join(','));
  return `${REPORT_DATA_ROUTE}?${q.toString()}`;
}

/** 절 값 조회 — 서버가 요청 때 빌더를 돌리므로(밸류에이션 밴드가 수 초) 무거운 조회 제한 시간을 쓴다. */
export function fetchCompanyReportData(market: 'KR' | 'US', symbol: string, sections: readonly string[]): Promise<Result<CompanyReportDataModel>> {
  return requestJson(reportDataPath(market, symbol, sections), { method: 'GET' }, parseCompanyReportData, { timeoutMs: HEAVY_REQUEST_TIMEOUT_MS });
}

/** 리포트를 요청한다 — `token` = GET 이 준 `csrf_token`. 저절로 다시 보내지 않는다(http.ts 규칙: POST 는 재시도 없음). */
export function requestReport(market: 'KR' | 'US', symbol: string, token: string): Promise<Result<CompanyReportModel>> {
  return requestJson(
    REPORT_ROUTE,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Desk-Token': token },
      body: JSON.stringify({ market, symbol }),
    },
    parseCompanyReport,
  );
}

// ─────────────────────────────── 읽기 도우미(판정 없음 — 서버 값을 고르기만) ───────────────────────────────

/** 대기·진행 중 상태인가. */
export function isActiveState(state: string): boolean {
  return (ACTIVE_STATES as readonly string[]).includes(state);
}

/** 대기·진행 중인 요청(없으면 null). */
export function activeRequest(d: { request: ReportRequest | null } | null): ReportRequest | null {
  const r = d?.request ?? null;
  return r !== null && isActiveState(r.state) ? r : null;
}

/**
 * 보일 실패 — 마지막 요청이 실패·만료이고, 지금 보이는 리포트보다 나중에 요청한 것일 때(그 뒤에 리포트가 생겼으면 지난 실패는 보이지 않는다).
 */
export function failedRequest(d: ReportModelData | null): ReportRequest | null {
  const r = d?.request ?? null;
  if (r === null || (r.state !== 'FAILED' && r.state !== 'EXPIRED')) return null;
  const rep = d?.report ?? null;
  if (rep !== null && Date.parse(r.requested_at) <= Date.parse(rep.created_at)) return null;
  return r;
}

/**
 * 새 요청을 막는 까닭(없으면 null) — 서버 값의 순서대로: 이 종목을 요청할 수 없음(`blank_reason`) → 작성기가 돌지 않음·응답 없음
 * (`worker.blank_reason`) → 엔진 키 없음·거부(`engine.cause`) → 오늘 예산 소진.
 * `action` = 화면이 둘 단추: 'recheck'(다시 묻기 — 작성기를 켠 뒤), 'ask'(요청해 보기 — 엔진 상태는 워커가 다음 요청 때에만 다시 확인하므로,
 * 키를 넣은 뒤 요청 한 번이 상태를 바꾸는 유일한 길), null(단추 없음).
 */
export function reportBlocker(
  d: Pick<ReportModelData, 'requestable' | 'blank_reason' | 'worker' | 'engine' | 'budget'>,
): { reason: { code: string; detail: string | null } | string; action: 'recheck' | 'ask' | null } | null {
  if (!d.requestable) return { reason: d.blank_reason ?? '이 종목은 리포트를 요청할 수 없음', action: null };
  if (d.worker.silent) return { reason: d.worker.blank_reason ?? 'REPORT_WORKER_SILENT', action: 'recheck' };
  if (d.engine.status === 'NOT_CONFIGURED' || d.engine.status === 'AUTH_FAILED') {
    // 원인 = 워커의 `CODE: 세부`(8f 9aeeafdfb — 키 없음 · 거부 둘 다 같은 형식). 원인 칸이 비면 상태의 코드만.
    const code = d.engine.status === 'NOT_CONFIGURED' ? 'REPORT_ENGINE_NOT_CONFIGURED' : 'REPORT_ENGINE_AUTH_FAILED';
    return { reason: d.engine.cause ?? { code, detail: null }, action: 'ask' };
  }
  if (d.budget.status === 'EXHAUSTED') return { reason: { code: 'REPORT_BUDGET_EXHAUSTED', detail: budgetExhaustedText(d.budget) }, action: null };
  return null;
}

/** 절마다 맨 앞에 둘 표 — 밸류에이션은 배수의 기준(설계 §G4: 모든 PER·PBR·PSR 의 분모 하나)을 먼저 보인다. */
export const LEAD_TABLE: Readonly<Record<string, string>> = { valuation: 'valuation_basis' };

/** 절의 표 id 를 화면 순서로 — 앞에 둘 표가 있으면 맨 앞, 나머지는 받은 순서(= 배치 순서). */
export function orderTables(sectionId: string, ids: readonly string[]): string[] {
  const lead = Object.hasOwn(LEAD_TABLE, sectionId) ? LEAD_TABLE[sectionId] : null;
  return lead !== null && ids.includes(lead) ? [lead, ...ids.filter((id) => id !== lead)] : [...ids];
}

/** 절 값 조회 모델에서 한 절의 표(화면 순서). 라이브 구획이 이 표들을 ReportTable 로 그린다. */
export function valuesTables(d: ReportValuesData, sectionId: string): ReportTableData[] {
  const ids = [...d.tables.values()].filter((t) => t.section === sectionId).map((t) => t.id);
  return orderTables(sectionId, ids).flatMap((id) => {
    const t = d.tables.get(id);
    return t ? [t] : [];
  });
}

/** 절 하나(없으면 null — 그 절을 그리지 않는다). */
export function sectionOf(rep: CompanyReport | null, id: string): ReportSection | null {
  return rep?.sections.find((s) => s.id === id) ?? null;
}

const HORIZON_ORDER: readonly string[] = HORIZONS;

/** 절의 문장을 화면 묶음으로: 의견(단기 → 중기 → 장기), 핵심 포인트, 그 밖(순서대로). 모르는 역할은 그 밖에 둔다(숨기지 않는다). */
export function sentenceGroups(sec: ReportSection): { views: ReportSentence[]; points: ReportSentence[]; body: ReportSentence[] } {
  const byIndex = [...sec.sentences].sort((a, b) => a.index - b.index);
  const rank = (s: ReportSentence) => {
    const i = s.horizon === null ? -1 : HORIZON_ORDER.indexOf(s.horizon);
    return i < 0 ? HORIZON_ORDER.length : i;
  };
  return {
    views: byIndex.filter((s) => s.role === 'VIEW').sort((a, b) => rank(a) - rank(b) || a.index - b.index),
    points: byIndex.filter((s) => s.role === 'POINT'),
    body: byIndex.filter((s) => s.role !== 'VIEW' && s.role !== 'POINT'),
  };
}

/** 관점 말(`Stance::phrase`)로 시작하는 VIEW 문장은 그 말을 표지로 떼어 낸다 — 같은 말을 두 번 보이지 않게(글자는 바꾸지 않는다). */
export function stanceSplit(text: string, phrase: string | null): string {
  if (phrase === null || !text.startsWith(phrase)) return text;
  const rest = text.slice(phrase.length).replace(/^\s*[—–-]\s*/, '');
  return rest.length > 0 ? rest : text;
}

/** 검사 실패 문장인가(PASS 가 아니면 — 모르는 코드도 실패로 본다, 숨기지 않고 표지를 단다). */
export function checkFailed(s: ReportSentence): boolean {
  return s.check.code !== 'PASS';
}

/** 이번 달(KST) AI 예산 — 리포트와 진입 조언이 함께 쓴다(서버 `budget_value`). */
export interface AiBudget {
  /** `YYYY-MM`. */
  month_kst: string;
  /** 월 한도(설정 파일, 없으면 작성기 행) — 못 읽으면 null. */
  monthly_cap_usd: number | null;
  /** 요청당 상한. */
  request_cap_usd: number | null;
  spent_usd: number;
  remaining_usd: number | null;
  calls_month: number;
  status: Open<(typeof BUDGET_STATUSES)[number]>;
  price_revision: string | null;
}

/** `budget` 블록(리포트·진입 조언 모델 공통). */
function parseAiBudget(ctx: Ctx, bo: Record<string, unknown>, bp: string): AiBudget {
  return {
    month_kst: str(has(bo, 'month_kst', bp), `${bp}.month_kst`),
    monthly_cap_usd: numOrNull(has(bo, 'monthly_cap_usd', bp), `${bp}.monthly_cap_usd`),
    request_cap_usd: numOrNull(has(bo, 'request_cap_usd', bp), `${bp}.request_cap_usd`),
    spent_usd: num(has(bo, 'spent_usd', bp), `${bp}.spent_usd`),
    remaining_usd: numOrNull(has(bo, 'remaining_usd', bp), `${bp}.remaining_usd`),
    calls_month: count(has(bo, 'calls_month', bp), `${bp}.calls_month`),
    status: open(ctx, has(bo, 'status', bp), `${bp}.status`, BUDGET_STATUSES, 'budget'),
    price_revision: strOrNull(has(bo, 'price_revision', bp), `${bp}.price_revision`),
  };
}

/** 한도에 닿았을 때의 한 줄 — 이번 달 사용 · 한도 · 남은 한도(서버 값 그대로). */
export function budgetExhaustedText(b: AiBudget): string {
  const cap = b.monthly_cap_usd !== null ? ` / 한도 $${b.monthly_cap_usd.toFixed(2)}` : '';
  const left = b.remaining_usd !== null ? ` — 남은 한도 $${b.remaining_usd.toFixed(2)}` : '';
  return `이번 달(${b.month_kst} KST) 사용 $${b.spent_usd.toFixed(2)}${cap}${left} · 다음 달 1일(KST)부터 다시`;
}

/** 예산 한 줄 — 돈이 드는 단추 옆에 붙인다. */
export function budgetLine(b: AiBudget): { text: string; tip: string } {
  const tip = [
    b.monthly_cap_usd !== null ? `월 한도 ${'$' + b.monthly_cap_usd.toFixed(2)}` : null,
    b.request_cap_usd !== null ? `요청당 최대 ${'$' + b.request_cap_usd.toFixed(2)}` : null,
    `이번 달 사용 $${b.spent_usd.toFixed(2)} · ${b.calls_month}회`,
    `${b.month_kst} KST`,
  ]
    .filter((p): p is string => p !== null)
    .join(' · ');
  if (b.remaining_usd === null) return { text: `AI 예산 한도를 읽지 못함 — 설정 파일과 작성기 행 모두 없음 · 이번 달 ${b.calls_month}회 사용`, tip };
  return { text: `이번 달 남은 AI 예산 $${b.remaining_usd.toFixed(2)} · ${b.calls_month}회 사용`, tip };
}

// ─────────────────────────────── AI 진입 조언(FIX-1025 E15) ───────────────────────────────

export const ENTRY_OPINION_SCHEMA = 'ui.entry_opinion.v1' as const;
export const OPINION_ROUTE = '/api/v1/instrument/opinion';
export const OPINION_VERDICTS = ['ENTER_NOW', 'WAIT', 'SKIP'] as const;

/** 저장된 조언 하나(작성기가 셋업·시나리오·수치를 읽고 쓴 것 — 서버 문장 그대로). */
export interface EntryOpinion {
  request_id: string;
  verdict: Open<(typeof OPINION_VERDICTS)[number]>;
  headline: string;
  reasons: string[];
  cautions: string[];
  created_at: string;
  facts_as_of: string | null;
  model: string;
  cost_usd: number;
}

export interface EntryOpinionData {
  market: 'KR' | 'US';
  symbol: string;
  requestable: boolean;
  blank_reason: string | null;
  csrf_token: string | null;
  engine: ReportModelData['engine'];
  budget: AiBudget;
  request: ReportRequest | null;
  worker: ReportModelData['worker'];
  opinion: EntryOpinion | null;
  opinion_blank_reason: string | null;
  answer: Open<(typeof ANSWERS)[number]> | null;
  advice_only: string;
  unknown_codes: UnknownCode[];
}

export type EntryOpinionModel = Envelope<typeof ENTRY_OPINION_SCHEMA, EntryOpinionData>;

function lines(value: unknown, path: string): string[] {
  return arr(value, path).map((v, i) => str(v, `${path}[${i}]`));
}

export function parseEntryOpinionData(value: unknown, path: string): EntryOpinionData {
  const ctx: Ctx = { unknown: [], defects: [] };
  const o = obj(value, path);
  const eo = obj(has(o, 'engine', path), `${path}.engine`);
  const ep = `${path}.engine`;
  const wo = obj(has(o, 'worker', path), `${path}.worker`);
  const wp = `${path}.worker`;
  const requestable = bool(has(o, 'requestable', path), `${path}.requestable`);
  const blank = strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`);
  if (!requestable && blank === null) fail(`${path}.blank_reason`, '요청할 수 없으면 사유', blank);
  const silent = bool(has(wo, 'silent', wp), `${wp}.silent`);
  const workerBlank = strOrNull(has(wo, 'blank_reason', wp), `${wp}.blank_reason`);
  if (silent && workerBlank === null) fail(`${wp}.blank_reason`, '응답 없는 워커면 사유', workerBlank);
  const raw = has(o, 'opinion', path);
  let opinion: EntryOpinion | null = null;
  if (raw !== null) {
    const op = `${path}.opinion`;
    const oo = obj(raw, op);
    opinion = {
      request_id: str(has(oo, 'request_id', op), `${op}.request_id`),
      verdict: open(ctx, has(oo, 'verdict', op), `${op}.verdict`, OPINION_VERDICTS, 'verdict'),
      headline: str(has(oo, 'headline', op), `${op}.headline`),
      reasons: lines(has(oo, 'reasons', op), `${op}.reasons`),
      cautions: lines(has(oo, 'cautions', op), `${op}.cautions`),
      created_at: time(has(oo, 'created_at', op), `${op}.created_at`),
      facts_as_of: strOrNull(has(oo, 'facts_as_of', op), `${op}.facts_as_of`),
      model: str(has(oo, 'model', op), `${op}.model`),
      cost_usd: num(has(oo, 'cost_usd', op), `${op}.cost_usd`),
    };
  }
  const opinionBlank = strOrNull(has(o, 'opinion_blank_reason', path), `${path}.opinion_blank_reason`);
  if (opinion === null && opinionBlank === null) fail(`${path}.opinion_blank_reason`, '조언이 없으면 사유', opinionBlank);
  const answer = has(o, 'answer', path);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    requestable,
    blank_reason: blank,
    csrf_token: strOrNull(opt(o, 'csrf_token'), `${path}.csrf_token`),
    engine: {
      status: open(ctx, has(eo, 'status', ep), `${ep}.status`, ENGINE_STATUSES, 'engine'),
      model: strOrNull(has(eo, 'model', ep), `${ep}.model`),
      checked_at: timeOrNull(has(eo, 'checked_at', ep), `${ep}.checked_at`),
      cause: causeOrNull(has(eo, 'cause', ep), `${ep}.cause`),
    },
    budget: parseAiBudget(ctx, obj(has(o, 'budget', path), `${path}.budget`), `${path}.budget`),
    request: request(ctx, has(o, 'request', path), `${path}.request`),
    worker: {
      checked_at: timeOrNull(has(wo, 'checked_at', wp), `${wp}.checked_at`),
      silent,
      rss_mb: numOrNull(has(wo, 'rss_mb', wp), `${wp}.rss_mb`),
      blank_reason: workerBlank,
    },
    opinion,
    opinion_blank_reason: opinionBlank,
    answer: answer === null ? null : open(ctx, answer, `${path}.answer`, ANSWERS, 'answer'),
    advice_only: str(has(o, 'advice_only', path), `${path}.advice_only`),
    unknown_codes: ctx.unknown,
  };
}

export function parseEntryOpinion(raw: unknown): EntryOpinionModel {
  return parseEnvelope(raw, ENTRY_OPINION_SCHEMA, parseEntryOpinionData);
}

export function opinionPath(market: 'KR' | 'US', symbol: string): string {
  return `${OPINION_ROUTE}?market=${market}&symbol=${encodeURIComponent(symbol)}`;
}

export function fetchEntryOpinion(market: 'KR' | 'US', symbol: string): Promise<Result<EntryOpinionModel>> {
  return requestJson(opinionPath(market, symbol), { method: 'GET' }, parseEntryOpinion);
}

/** AI 진입 조언을 요청한다 — `token` = GET 이 준 `csrf_token`. 재시도 없음(POST). 이번 달 한도에 닿았으면 서버가 남은 한도와 함께 거절한다. */
export function requestEntryOpinion(market: 'KR' | 'US', symbol: string, token: string): Promise<Result<EntryOpinionModel>> {
  return requestJson(
    OPINION_ROUTE,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Desk-Token': token },
      body: JSON.stringify({ market, symbol }),
    },
    parseEntryOpinion,
  );
}

/** 조언 판단의 화면 말. */
export const VERDICT_WORD: Readonly<Record<(typeof OPINION_VERDICTS)[number], string>> = {
  ENTER_NOW: '지금 들어갈 자리',
  WAIT: '기다릴 자리',
  SKIP: '들어가지 않을 자리',
};

/** 보일 조언 실패 — 마지막 요청이 실패·만료이고, 지금 보이는 조언보다 나중에 요청한 것일 때. */
export function failedOpinion(d: EntryOpinionData | null): ReportRequest | null {
  const r = d?.request ?? null;
  if (r === null || (r.state !== 'FAILED' && r.state !== 'EXPIRED')) return null;
  const op = d?.opinion ?? null;
  if (op !== null && Date.parse(r.requested_at) <= Date.parse(op.created_at)) return null;
  return r;
}
