/**
 * 러너 후보의 등급·화면 문서 `candidate_grade`(plan/UI.md §16 `ui.runtime_candidate.v1` · §17 `ui.discover.v1` runner 행 ·
 * §15 `ui.candidate_row.v1` runner 행 — 셋 다 같은 서버 읽기 `Display::candidate_grade`) — 타입과 런타임 가드.
 *
 * 러너가 시나리오 평가 문서(SCENARIO)에 다시 적은 것을 서버가 그대로 옮긴다(`composition/runner.rs` `grade_document` ·
 * `screen_document`). 세 모양이고, 가르는 것은 `grade` 키의 **있고 없음**이다:
 * - `graded` — S04 의 §3-3 보고서(`stock_strategy::candidate_grade::CandidateGradeReport` + `starter_grade`): 등급 · 적중 축 ·
 *   빠진 축(왜) · A 가능 · 플레이북 점수와 축 · 후보 유형 · 화면(ScreenFacts) · 검색식 13 · 꿀종목 등급 · 원천 표지.
 * - `screen` — 그 밖의 패키지(de R1 74515b40d): `rule · rule_version · screen · screeners · candidate_types` 만. 등급 키가 없다 =
 *   그 패키지에 등급 규칙이 없다(화면은 "등급 규칙 없는 패키지" — 빈칸이 아니다).
 * - `card` — 러너 기록 세대 29 부터: 러너 일일 후보 기록(`candidate_day` A·B 카드 · `candidate_day_names` C·D 이름)의 최근 세션
 *   카드(`analysis::bot::card_grade`) — 계획기의 점수 카드 등급, 러너가 진입을 받는 등급(FIX-1025 C2). 판별 = `basis` 키.
 * - `absent` — 문서가 없거나 문서에 키가 없음: `grade: null` + 레지스트리 원인 `cause{owner, code, args}`
 *   (`DESK_SCENARIO_NOT_PUBLISHED` · `DESK_CANDIDATE_SCREEN_ABSENT` — 화면은 `reasonTerm` 으로만 옮긴다). 원인 키가 없는 옛
 *   서버 응답은 `cause: null`(그때는 서버 문장 `blank_reason`).
 *
 * `blank_reason` 은 게시가 낡았다는 서버 문장뿐이다(없으면 null). 응답 입구(`normalizeReasons`)에서 이미 문장으로 바뀌어 온다.
 * 판별 키(`grade` · `verdict`)와 구조체 칸은 계약대로 검사하고, 화면 사실(ScreenFacts)의 칸은 없으면 null 로 둔다 — 등급·점수를
 * 다시 계산하지 않는다.
 */
import { boolOrNull, dateOrNull, has, list, numOrNull, obj, oneOf, oneOfOrNull, opt, str, strOrNull, type Obj } from './guard';

/** 사유 레지스트리 원인 하나(`stock-reasons/registry` — 화면은 `reasonTerm`). */
export interface ReasonCause {
  owner: string;
  code: string;
  args: Readonly<Record<string, unknown>>;
}

export function parseCause(value: unknown, path: string): ReasonCause | null {
  if (value === null) return null;
  const o = obj(value, path);
  const args = opt(o, 'args');
  return {
    owner: str(has(o, 'owner', path), `${path}.owner`),
    code: str(has(o, 'code', path), `${path}.code`),
    args: args === null ? {} : obj(args, `${path}.args`),
  };
}

function strList(value: unknown, path: string): string[] {
  return list(value, path, (v, p) => str(v, p));
}

function strListOrNull(value: unknown, path: string): string[] | null {
  return value === null ? null : strList(value, path);
}

// ─────────────────────────────── 화면 사실(ScreenFacts) ───────────────────────────────

/** 스캔 봉(마지막 25세션) — 25봉 미만이면 화면에 없다(`scan: null`). */
export interface ScanBarFacts {
  close: number | null;
  prior_close: number | null;
  /** ATR(14), 가격 단위. */
  atr: number | null;
  /** 직전 20세션 대비 상대 거래량. */
  rvol: number | null;
}

export interface TrendTemplateFacts {
  /** `PASS` · `NEAR` · `FAIL`. */
  grade: string | null;
  /** 일곱 조건 중 성립 수. */
  criteria_met: number | null;
}

/** 상대강도 판독(`RsReading`, `state` 로 가른다) — 그 상태에 없는 칸은 null. */
export interface RsFacts {
  /** `RATED` · `UNRATED` · `NO_MAP` · `UNDECIDED` · `NOT_PRODUCED`. */
  state: string;
  rating: number | null;
  is_leader: boolean | null;
  is_laggard: boolean | null;
  pool: number | null;
  /** `NO_MAP` 의 까닭 코드(`TOO_FEW_SYMBOLS` · `ZERO_DISPERSION` · `POOL_INPUT_MISSING`). */
  miss: string | null;
  scored: number | null;
  /** `UNDECIDED` 의 생산자 문장. */
  why: string | null;
}

/** 잔차·동적 모멘텀 판독(`FactorReading`). */
export interface FactorFacts {
  /** `RATED` · `UNRATED` · `NO_MAP`. */
  state: string;
  rating: number | null;
  is_leader: boolean | null;
  counter_trend_leader: boolean | null;
  pool: number | null;
  why: string | null;
}

/** 섹터 상대강도 판독(`SectorReading`). */
export interface SectorFacts {
  /** `RATED` · `UNRANKED` · `NO_MAP`. */
  state: string;
  sector: string | null;
  rank: number | null;
  n_sectors: number | null;
  /** 섹터 수익률 − 시장 수익률, %. */
  rs_pct: number | null;
  pctile: number | null;
  is_leading: boolean | null;
  is_lagging: boolean | null;
  members: number | null;
  why: string | null;
}

export interface ScreenFacts {
  /** 기준 완료 일봉의 세션 이름표(러너 ns → RFC3339 UTC). 화면은 날짜로만 쓴다. */
  as_of_bar: string | null;
  /** 그 일봉 종가(가격 단위). */
  close: number | null;
  scan: ScanBarFacts | null;
  trend_template: TrendTemplateFacts | null;
  /** `UPTREND` · `DOWNTREND` · `SIDEWAYS`. */
  trend_state: string | null;
  /** 52주 검출기 — null = 판정할 수 없음. */
  momentum_52w: boolean | null;
  rs: RsFacts | null;
  residual: FactorFacts | null;
  dynamic: FactorFacts | null;
  sector: SectorFacts | null;
  /** 섹터 명부 · 시가총액 스냅샷(국장 = 원, 미장 = USD). */
  reference: { sector: string | null; sector_as_of: string | null; market_cap: number | null; market_cap_as_of: string | null } | null;
  /** 엔진 층 — 일봉이 엔진 최소 봉 수에 못 미치면 null. */
  engines: { present: string[]; undecided: string[] } | null;
  /** 두 숫자 검색식이 읽는 값(그 시장 돈 단위). */
  context: { turnover: number | null; turnover_floor: number | null; market_cap: number | null; market_cap_cap: number | null } | null;
  /** 이 시장이 검색식 층을 돌리는가. */
  screener_layer: boolean | null;
  /**
   * 빈 사실의 원인 — 러너가 그 칸 옆에 적은 `<칸>_blank_reason`(레지스트리 글 형식, 예 `SCAN_SCREEN_HISTORY_SHORT{have=20,need=25}`).
   * 칸이 차 있으면 없음(null). 원인을 싣기 전 판의 문서면 넷 다 null.
   */
  causes: { scan: string | null; trend_template: string | null; trend_state: string | null; market_cap: string | null };
}

/** 러너 ns 정수 → RFC3339 UTC(정밀도는 밀리초 — 날짜 이름표용). 숫자가 아니면 null. */
function nsIso(value: unknown): string | null {
  if (typeof value !== 'number' || !Number.isFinite(value)) return null;
  const d = new Date(value / 1e6);
  return Number.isNaN(d.getTime()) ? null : d.toISOString();
}

function num(o: Obj, key: string, path: string): number | null {
  return numOrNull(opt(o, key), `${path}.${key}`);
}

function bool(o: Obj, key: string, path: string): boolean | null {
  return boolOrNull(opt(o, key), `${path}.${key}`);
}

function text(o: Obj, key: string, path: string): string | null {
  return strOrNull(opt(o, key), `${path}.${key}`);
}

function parseRs(value: unknown, path: string): RsFacts | null {
  if (value === null) return null;
  const o = obj(value, path);
  const miss = opt(o, 'miss');
  const m = miss === null ? null : obj(miss, `${path}.miss`);
  return {
    state: str(has(o, 'state', path), `${path}.state`),
    rating: num(o, 'rating', path),
    is_leader: bool(o, 'is_leader', path),
    is_laggard: bool(o, 'is_laggard', path),
    pool: num(o, 'pool', path),
    miss: m === null ? null : strOrNull(opt(m, 'code'), `${path}.miss.code`),
    scored: m === null ? null : numOrNull(opt(m, 'scored'), `${path}.miss.scored`),
    why: text(o, 'why', path),
  };
}

function parseFactor(value: unknown, path: string): FactorFacts | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    state: str(has(o, 'state', path), `${path}.state`),
    rating: num(o, 'rating', path),
    is_leader: bool(o, 'is_leader', path),
    counter_trend_leader: bool(o, 'counter_trend_leader', path),
    pool: num(o, 'pool', path),
    why: text(o, 'why', path),
  };
}

function parseSector(value: unknown, path: string): SectorFacts | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    state: str(has(o, 'state', path), `${path}.state`),
    sector: text(o, 'sector', path),
    rank: num(o, 'rank', path),
    n_sectors: num(o, 'n_sectors', path),
    rs_pct: num(o, 'rs_pct', path),
    pctile: num(o, 'pctile', path),
    is_leading: bool(o, 'is_leading', path),
    is_lagging: bool(o, 'is_lagging', path),
    members: num(o, 'members', path),
    why: text(o, 'why', path),
  };
}

export function parseScreenFacts(value: unknown, path: string): ScreenFacts | null {
  if (value === null) return null;
  const o = obj(value, path);
  const scan = opt(o, 'scan');
  const tt = opt(o, 'trend_template');
  const ref = opt(o, 'reference');
  const eng = opt(o, 'engines');
  const ctx = opt(o, 'context');
  return {
    as_of_bar: nsIso(opt(o, 'as_of_bar_ns')),
    close: num(o, 'close', path),
    scan:
      scan === null
        ? null
        : ((s: Obj, p: string) => ({ close: num(s, 'close', p), prior_close: num(s, 'prior_close', p), atr: num(s, 'atr', p), rvol: num(s, 'rvol', p) }))(obj(scan, `${path}.scan`), `${path}.scan`),
    trend_template:
      tt === null
        ? null
        : ((t: Obj, p: string) => ({ grade: text(t, 'grade', p), criteria_met: num(t, 'criteria_met', p) }))(obj(tt, `${path}.trend_template`), `${path}.trend_template`),
    trend_state: text(o, 'trend_state', path),
    momentum_52w: bool(o, 'momentum_52w', path),
    rs: parseRs(opt(o, 'rs'), `${path}.rs`),
    residual: parseFactor(opt(o, 'residual'), `${path}.residual`),
    dynamic: parseFactor(opt(o, 'dynamic'), `${path}.dynamic`),
    sector: parseSector(opt(o, 'sector'), `${path}.sector`),
    reference:
      ref === null
        ? null
        : ((r: Obj, p: string) => ({
            sector: text(r, 'sector', p),
            sector_as_of: dateOrNull(opt(r, 'sector_as_of'), `${p}.sector_as_of`),
            market_cap: num(r, 'market_cap', p),
            market_cap_as_of: dateOrNull(opt(r, 'market_cap_as_of'), `${p}.market_cap_as_of`),
          }))(obj(ref, `${path}.reference`), `${path}.reference`),
    engines:
      eng === null
        ? null
        : ((e: Obj, p: string) => ({ present: strList(opt(e, 'present') ?? [], `${p}.present`), undecided: strList(opt(e, 'undecided') ?? [], `${p}.undecided`) }))(
            obj(eng, `${path}.engines`),
            `${path}.engines`,
          ),
    context:
      ctx === null
        ? null
        : ((c: Obj, p: string) => ({
            turnover: num(c, 'turnover', p),
            turnover_floor: num(c, 'turnover_floor', p),
            market_cap: num(c, 'market_cap', p),
            market_cap_cap: num(c, 'market_cap_cap', p),
          }))(obj(ctx, `${path}.context`), `${path}.context`),
    screener_layer: bool(o, 'screener_layer', path),
    causes: {
      scan: text(o, 'scan_blank_reason', path),
      trend_template: text(o, 'trend_template_blank_reason', path),
      trend_state: text(o, 'trend_state_blank_reason', path),
      market_cap: text(o, 'market_cap_blank_reason', path),
    },
  };
}

// ─────────────────────────────── 검색식 13 ───────────────────────────────

export const SCREENER_VERDICTS = ['MATCH', 'DIED_AT', 'UNDECIDED'] as const;
export type ScreenerVerdictCode = (typeof SCREENER_VERDICTS)[number];

/** 검색식 하나의 답(`ScreenerReading`) — `verdict: null` = 이 시장에 검색식 층이 없다. */
export interface ScreenerReading {
  /** `SCREENER_*` 이름(사전 `strategy`). */
  screener: string;
  verdict: ScreenerVerdictCode | null;
  /** 탈락 지점(DIED_AT) 또는 처음 판정 못 한 관문(UNDECIDED) — 사전 `gate`. */
  gate: string | null;
  /** DIED_AT 앞 관문 중 판정 못 한 것이 있었나. */
  after_undecided: boolean | null;
  /** UNDECIDED 의 판정 못 한 관문 전부(순서대로). */
  undecided: string[];
  /** 탈락 영수증 `SCREENER_<이름>_DIED_AT_<관문>`(원문 — 툴팁용). */
  receipt: string | null;
}

function parseScreener(value: unknown, path: string): ScreenerReading {
  const o = obj(value, path);
  const v = has(o, 'verdict', path);
  const vo = v === null ? null : obj(v, `${path}.verdict`);
  return {
    screener: str(has(o, 'screener', path), `${path}.screener`),
    verdict: vo === null ? null : oneOf(has(vo, 'verdict', `${path}.verdict`), `${path}.verdict.verdict`, SCREENER_VERDICTS),
    gate: vo === null ? null : strOrNull(opt(vo, 'gate'), `${path}.verdict.gate`),
    after_undecided: vo === null ? null : boolOrNull(opt(vo, 'after_undecided'), `${path}.verdict.after_undecided`),
    undecided: vo === null ? [] : strList(opt(vo, 'undecided') ?? [], `${path}.verdict.undecided`),
    receipt: strOrNull(opt(o, 'receipt'), `${path}.receipt`),
  };
}

// ─────────────────────────────── 등급(§3-3, S04) ───────────────────────────────

export const GRADES = ['A', 'B', 'C'] as const;
export const AXIS_OUTCOMES = ['HIT', 'MISS', 'LEGACY_MISSING', 'UNDECIDED'] as const;
/** 러너 일일 후보 기록 카드의 등급(계획기 점수 카드 A~D). */
export const CARD_GRADES = ['A', 'B', 'C', 'D'] as const;
export const CARD_BASES = ['CANDIDATE_DAY', 'CANDIDATE_DAY_NAMES'] as const;

/** 적중도 빗나감도 아닌 축과 그 까닭. */
export interface MissingAxis {
  /** 등급 축(사전 `axis`). */
  axis: string;
  outcome: (typeof AXIS_OUTCOMES)[number];
  why: string | null;
}

/** 플레이북 점수 축 하나(`AxisScore`). */
export interface PlaybookAxis {
  /** 사전 `scoreAxis`(snake_case 코드). */
  axis: string;
  weight: number | null;
  score: number | null;
  /** 사전 `scoreState` — `scored` · `absent_data` · `absent_producer` · `undecided`. */
  state: string;
  why: string | null;
}

export interface PlaybookFacts {
  playbook: string | null;
  /** 채점된 축의 평균(축이 모자라면 null). */
  score: number | null;
  /** 판정 못 한 축이 허락하는 가장 낮은·높은 점수. */
  range_lo: number | null;
  range_hi: number | null;
  range_may_lack_score: boolean | null;
  axes: PlaybookAxis[];
}

function parsePlaybook(value: unknown, path: string): PlaybookFacts | null {
  if (value === null) return null;
  const o = obj(value, path);
  const range = opt(o, 'range');
  const r = Array.isArray(range) ? range : [null, null];
  return {
    playbook: strOrNull(opt(o, 'playbook'), `${path}.playbook`),
    score: numOrNull(opt(o, 'score'), `${path}.score`),
    range_lo: numOrNull(r[0] ?? null, `${path}.range[0]`),
    range_hi: numOrNull(r[1] ?? null, `${path}.range[1]`),
    range_may_lack_score: boolOrNull(opt(o, 'range_may_lack_score'), `${path}.range_may_lack_score`),
    axes: list(opt(o, 'axes') ?? [], `${path}.axes`, (a, ap) => {
      const ao = obj(a, ap);
      return {
        axis: str(has(ao, 'axis', ap), `${ap}.axis`),
        weight: numOrNull(opt(ao, 'weight'), `${ap}.weight`),
        score: numOrNull(opt(ao, 'score'), `${ap}.score`),
        state: str(has(ao, 'state', ap), `${ap}.state`),
        why: strOrNull(opt(ao, 'why'), `${ap}.why`),
      };
    }),
  };
}

export type CandidateGrade =
  | {
      kind: 'graded';
      rule: string;
      rule_version: string;
      grade: (typeof GRADES)[number];
      axes_hit: string[];
      axes_missing: MissingAxis[];
      /** A 가 아니고, 판정 못 한 축이 A 로 올릴 수 있다. */
      a_reachable: boolean | null;
      playbook: PlaybookFacts | null;
      /** 스캔 봉의 후보 유형(스캔 봉이 없으면 null). */
      candidate_types: string[] | null;
      screen: ScreenFacts | null;
      screeners: ScreenerReading[];
      /** 게시된 §3-2 꿀종목 등급. */
      hidden_gem_grade: string | null;
      /** §5-2 원천 표지(HIDDEN_GEM · 맞은 스타터 검색식). */
      source_tags: string[];
      /** §5-2 원천 — 하나라도 맞음 true · 전부 아님 false · 그 밖 null. */
      source_eligible: boolean | null;
      /** §5-2 스타터가 읽는 등급(판정 못 한 축이 남아 A 가능이면 null). */
      starter_grade: string | null;
      blank_reason: string | null;
    }
  | {
      kind: 'screen';
      rule: string;
      rule_version: string;
      candidate_types: string[] | null;
      screen: ScreenFacts | null;
      screeners: ScreenerReading[];
      blank_reason: string | null;
    }
  | {
      kind: 'card';
      grade: (typeof CARD_GRADES)[number];
      /** `CANDIDATE_DAY`(A·B 카드 행) · `CANDIDATE_DAY_NAMES`(C·D 이름만). */
      basis: (typeof CARD_BASES)[number];
      card_session: string;
      /** 셋업 · 점수 · 갱신 시각 — C·D 이름에는 없다(null). */
      card_setup: string | null;
      card_score_ppm: number | null;
      card_updated_at: string | null;
      /** 러너가 진입을 받는 등급이면 그 등급, 아니면 null. */
      starter_grade: (typeof CARD_GRADES)[number] | null;
      /** 러너 진입 등급(예: `A·B`). */
      admitted_grades: string;
      /** `DEPLOY`(배포 설정) · `RUNNER_DEFAULT`(배포 설정을 못 읽어 러너 기본). */
      admitted_basis: string;
      admitted_reason: string | null;
      blank_reason: string | null;
    }
  | {
      kind: 'absent';
      /** 레지스트리 원인 — 원인 키가 없는 옛 서버면 null(그때는 `blank_reason`). */
      cause: ReasonCause | null;
      blank_reason: string | null;
    };

export function parseCandidateGrade(value: unknown, path: string): CandidateGrade {
  const o = obj(value, path);
  const blank_reason = strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`);
  if (!Object.hasOwn(o, 'grade')) {
    // de R1: 등급 규칙이 없는 패키지 — 화면과 검색식만(등급 키 없음).
    return {
      kind: 'screen',
      rule: str(has(o, 'rule', path), `${path}.rule`),
      rule_version: str(has(o, 'rule_version', path), `${path}.rule_version`),
      candidate_types: strListOrNull(opt(o, 'candidate_types'), `${path}.candidate_types`),
      screen: parseScreenFacts(has(o, 'screen', path), `${path}.screen`),
      screeners: list(has(o, 'screeners', path), `${path}.screeners`, parseScreener),
      blank_reason,
    };
  }
  if (o.grade === null) {
    return { kind: 'absent', cause: parseCause(opt(o, 'cause'), `${path}.cause`), blank_reason };
  }
  if (Object.hasOwn(o, 'basis')) {
    return {
      kind: 'card',
      grade: oneOf(o.grade, `${path}.grade`, CARD_GRADES),
      basis: oneOf(has(o, 'basis', path), `${path}.basis`, CARD_BASES),
      card_session: str(has(o, 'card_session', path), `${path}.card_session`),
      card_setup: strOrNull(opt(o, 'card_setup'), `${path}.card_setup`),
      card_score_ppm: numOrNull(opt(o, 'card_score_ppm'), `${path}.card_score_ppm`),
      card_updated_at: strOrNull(opt(o, 'card_updated_at'), `${path}.card_updated_at`),
      starter_grade: oneOfOrNull(opt(o, 'starter_grade'), `${path}.starter_grade`, CARD_GRADES),
      admitted_grades: str(has(o, 'admitted_grades', path), `${path}.admitted_grades`),
      admitted_basis: str(has(o, 'admitted_basis', path), `${path}.admitted_basis`),
      admitted_reason: strOrNull(opt(o, 'admitted_reason'), `${path}.admitted_reason`),
      blank_reason,
    };
  }
  return {
    kind: 'graded',
    rule: str(has(o, 'rule', path), `${path}.rule`),
    rule_version: str(has(o, 'rule_version', path), `${path}.rule_version`),
    grade: oneOf(o.grade, `${path}.grade`, GRADES),
    axes_hit: strList(has(o, 'axes_hit', path), `${path}.axes_hit`),
    axes_missing: list(has(o, 'axes_missing', path), `${path}.axes_missing`, (a, ap) => {
      const ao = obj(a, ap);
      return {
        axis: str(has(ao, 'axis', ap), `${ap}.axis`),
        outcome: oneOf(has(ao, 'outcome', ap), `${ap}.outcome`, AXIS_OUTCOMES),
        why: strOrNull(opt(ao, 'why'), `${ap}.why`),
      };
    }),
    a_reachable: boolOrNull(has(o, 'a_reachable', path), `${path}.a_reachable`),
    playbook: parsePlaybook(has(o, 'playbook', path), `${path}.playbook`),
    candidate_types: strListOrNull(has(o, 'candidate_types', path), `${path}.candidate_types`),
    screen: parseScreenFacts(has(o, 'screen', path), `${path}.screen`),
    screeners: list(has(o, 'screeners', path), `${path}.screeners`, parseScreener),
    hidden_gem_grade: strOrNull(opt(o, 'hidden_gem_grade'), `${path}.hidden_gem_grade`),
    source_tags: strList(opt(o, 'source_tags') ?? [], `${path}.source_tags`),
    source_eligible: boolOrNull(opt(o, 'source_eligible'), `${path}.source_eligible`),
    starter_grade: oneOfOrNull(opt(o, 'starter_grade'), `${path}.starter_grade`, GRADES),
    blank_reason,
  };
}

/** 목록 행의 `candidate_grade` — 키가 없는 옛 생산자 응답은 null(화면은 계약 공백). */
export function parseCandidateGradeOpt(o: Obj, path: string): CandidateGrade | null {
  const v = opt(o, 'candidate_grade');
  return v === null ? null : parseCandidateGrade(v, `${path}.candidate_grade`);
}
