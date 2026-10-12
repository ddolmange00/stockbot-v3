/**
 * 세션 리포트 사실 값의 목적형 읽기(순수) — 2026-09-27 대표님 "api 값이 그대로 노출된다 … 2차가공한걸 넘겨야".
 * 생산자 값(형식 미정 JSON)에서 화면이 그릴 몇 개 필드만 골라 읽는다. 값을 만들거나 판정하지 않는다: 숫자는 그대로 옮기고,
 * 모양이 기대와 다르면 null 을 돌려 호출 쪽이 구조 렌더러(ValueView)로 원문을 보이게 한다(숨기지 않는다).
 */
import type { LineSeries } from '../../components/lineChart';
import { NO_REASON } from '../../blank';
import { say } from '../../glossary';

type Rec = Readonly<Record<string, unknown>>;

function rec(v: unknown): Rec | null {
  return typeof v === 'object' && v !== null && !Array.isArray(v) ? (v as Rec) : null;
}

function num(v: unknown): number | null {
  return typeof v === 'number' && Number.isFinite(v) ? v : null;
}

function text(v: unknown): string | null {
  return typeof v === 'string' && v !== '' ? v : null;
}

// ─────────────────────────────── 시각 ───────────────────────────────

const KST_PARTS = new Intl.DateTimeFormat('en-CA', {
  timeZone: 'Asia/Seoul',
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
  hourCycle: 'h23',
});

/** RFC3339(UTC·오프셋 어느 쪽이든) → KST 짧은 글자 "09.23 15:31"(같은 날이면 "15:31"). 읽지 못하면 null. */
export function kstShort(iso: string, nowMs: number = Date.now()): string | null {
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return null;
  const pick = (d: number) => {
    const p = KST_PARTS.formatToParts(new Date(d));
    const g = (t: Intl.DateTimeFormatPartTypes) => p.find((x) => x.type === t)?.value ?? '';
    return { day: `${g('year')}-${g('month')}-${g('day')}`, md: `${g('month')}.${g('day')}`, hm: `${g('hour')}:${g('minute')}` };
  };
  const at = pick(ms);
  return at.day === pick(nowMs).day ? at.hm : `${at.md} ${at.hm}`;
}

/** "20260922" · "2026-09-22" → "09.22". 모르는 모양은 원문. */
export function dayShort(value: string): string {
  const m = /^(\d{4})-?(\d{2})-?(\d{2})$/.exec(value);
  return m ? `${m[2]}.${m[3]}` : value;
}

// ─────────────────────────────── 시장 폭 ───────────────────────────────

export interface BoardBreadth {
  board: string;
  advances: number;
  declines: number;
  unchanged: number | null;
  newHighs: number | null;
  newLows: number | null;
  highLowWindow: number | null;
  aboveMa20: number | null;
  aboveMa50: number | null;
  aboveMa200: number | null;
  netAdvancePct: number | null;
  netAdvancePctMa: number | null;
  smoothing: number | null;
  /** 그 보드 값의 기준 세션("20260922"). */
  session: string | null;
  members: number | null;
  /** 생산자 공백 사유(있으면). */
  blankReasons: string[];
}

/** `market_context.breadth_internals.boards` → 보드별 폭(상승·하락 수가 없는 보드는 뺀다 — 0 으로 만들지 않음). */
export function breadthBoards(marketContext: unknown): BoardBreadth[] | null {
  const internals = rec(rec(marketContext)?.breadth_internals);
  const boards = rec(internals?.boards);
  if (!boards) return null;
  const out: BoardBreadth[] = [];
  for (const [board, raw] of Object.entries(boards)) {
    const b = rec(raw);
    const adv = num(b?.advances);
    const dec = num(b?.declines);
    if (!b || adv === null || dec === null) continue;
    out.push({
      board,
      advances: adv,
      declines: dec,
      unchanged: num(b.unchanged),
      newHighs: num(b.new_high_count),
      newLows: num(b.new_low_count),
      highLowWindow: num(b.high_low_window),
      aboveMa20: num(b.above_ma20_pct),
      aboveMa50: num(b.above_ma50_pct),
      aboveMa200: num(b.above_ma200_pct),
      netAdvancePct: num(b.net_advance_pct),
      netAdvancePctMa: num(b.net_advance_pct_ma),
      smoothing: num(b.smoothing_sessions_used),
      session: text(b.session),
      members: num(b.member_count),
      blankReasons: Array.isArray(b.blank_reasons) ? b.blank_reasons.filter((x): x is string => typeof x === 'string') : [],
    });
  }
  // KOSPI 먼저(보드 이름순이면 KOSDAQ 이 앞선다).
  const order = (name: string) => (name === 'KOSPI' ? 0 : name === 'KOSDAQ' ? 1 : 2);
  return out.sort((a, b) => order(a.board) - order(b.board) || a.board.localeCompare(b.board));
}

/** 시장 폭 값의 출처·기준(작은 "출처" 표지의 툴팁 한 문장) — 생산자 메타를 사람 말로. */
export function breadthProvenance(marketContext: unknown, nowMs: number): { line: string; stale: string | null } | null {
  const mc = rec(marketContext);
  const internals = rec(mc?.breadth_internals);
  if (!mc || !internals) return null;
  const parts: string[] = [];
  const src = text(internals.source);
  if (src) parts.push(`원천 ${say('value', src, src)}`);
  const scanned = num(internals.symbols_scanned);
  const anchored = num(internals.symbols_with_anchor_bar);
  if (scanned !== null) parts.push(`스캔 ${scanned.toLocaleString('ko-KR')}종목${anchored !== null ? ` · 기준봉 있는 ${anchored.toLocaleString('ko-KR')}` : ''}`);
  const window = num(internals.window_sessions);
  if (window !== null) parts.push(`창 ${window}세션`);
  const contract = rec(internals.measurement_contract);
  if (contract) {
    const horizon = num(contract.horizon_days);
    const minObs = num(contract.min_observations);
    const minT = num(contract.min_abs_t);
    parts.push(
      `측정 계약: 다음 날 시가→종가 시장 수익률과의 순위상관${horizon !== null ? `(${horizon}일)` : ''}${minObs !== null ? ` · 최소 ${minObs}관측` : ''}${minT !== null ? ` · |t| ≥ ${minT}` : ''}`,
    );
  }
  const computed = text(mc.computed_at_utc);
  const at = computed ? kstShort(computed, nowMs) : null;
  if (at) parts.push(`계산 ${at}`);
  const requested = text(internals.requested_anchor);
  const effective = text(internals.effective_anchor);
  const stale =
    internals.stale === true
      ? `요청 기준일 ${requested ? dayShort(requested) : '—'} 대신 ${effective ? dayShort(effective) : '—'} 값${src ? `(${say('value', src, src)})` : ''}`
      : null;
  return { line: parts.join(' · '), stale };
}

export interface BoardRegime {
  board: string;
  trend: string | null;
  volatility: string | null;
  posture: string | null;
  breadthState: string | null;
  flowState: string | null;
  indexUpBreadthDown: boolean;
  ret20: number | null;
  ddFromHigh60: number | null;
  ma200Dist: number | null;
  adx: number | null;
  atrPct: number | null;
  atrPercentile: number | null;
}

/** `market_context.kospi` · `.kosdaq` 의 국면 라벨과 몇 개 수치(생산자 값 그대로). */
export function boardRegimes(marketContext: unknown): BoardRegime[] {
  const mc = rec(marketContext);
  const out: BoardRegime[] = [];
  for (const [key, board] of [['kospi', 'KOSPI'], ['kosdaq', 'KOSDAQ']] as const) {
    const r = rec(mc?.[key]);
    if (!r) continue;
    const short = rec(r.short);
    const trend = rec(r.trend);
    const vol = rec(r.vol);
    out.push({
      board,
      trend: text(r.trend_state),
      volatility: text(r.volatility_state),
      posture: text(r.posture),
      breadthState: text(r.breadth_state),
      flowState: text(r.kr_flow_state),
      indexUpBreadthDown: r.index_up_breadth_down === true,
      ret20: num(short?.ret_20d_pct),
      ddFromHigh60: num(short?.dd_from_high_60d_pct),
      ma200Dist: num(trend?.ma200_dist_pct),
      adx: num(trend?.adx_14),
      atrPct: num(vol?.atr_pct),
      atrPercentile: num(vol?.atr_percentile),
    });
  }
  return out;
}

/** 생산자 `unsupported_axes`({축: 사유}) → [축, 사유]. */
export function unsupportedAxes(marketContext: unknown): [string, string][] {
  const axes = rec(rec(marketContext)?.unsupported_axes);
  if (!axes) return [];
  return Object.entries(axes).flatMap(([k, v]) => (typeof v === 'string' ? [[k, v.replace(/^UNSUPPORTED:\s*/, '')] as [string, string]] : []));
}

/**
 * 시장 폭 추세 — lake 일별 계열(서버 `ui.market_context.v1` series: KRX 종가 기준 코스피 상승·하락 종목 수)을 리포트 날짜까지만
 * (그 날 뒤 값을 과거 리포트에 섞지 않는다), 최근 `max` 거래일. 두 계열이 모두 없으면 null.
 * 점 x = 거래일(일봉 개장 라벨의 날짜 부분).
 */
export function breadthTrend(
  series: Readonly<Record<string, { points: [string, number][] }>> | null | undefined,
  untilDate: string | null,
  max = 60,
): LineSeries[] | null {
  if (!series) return null;
  const pick = (key: string) => {
    const pts = series[key]?.points ?? [];
    const kept = pts.map(([ts, v]) => ({ x: ts.slice(0, 10), y: v })).filter((p) => untilDate === null || p.x <= untilDate);
    return kept.slice(-max);
  };
  const adv = pick('kr_breadth_kospi_adv_close');
  const dec = pick('kr_breadth_kospi_dec_close');
  if (adv.length === 0 && dec.length === 0) return null;
  const count = (v: number) => `${v.toLocaleString('ko-KR')}종목`;
  return [
    { id: 'adv', label: '상승', points: adv, tone: 'up', format: count },
    { id: 'dec', label: '하락', points: dec, tone: 'down', format: count },
  ];
}

// ─────────────────────────────── 실시간 지수 ───────────────────────────────

/** KIS 업종 코드 → 흔히 부르는 지수 이름(표시 전용 — 원 이름·코드는 툴팁). */
const INDEX_NAME: Readonly<Record<string, string>> = { '0001': 'KOSPI', '1001': 'KOSDAQ', '2001': 'KOSPI 200' };

export interface IndexRow {
  name: string;
  /** 생산자 원 이름·코드(툴팁). */
  raw: string;
  current: number | null;
  change: number | null;
  changePct: number | null;
  suspect: string | null;
  note: string | null;
}

export function liveIndices(value: unknown): { rows: IndexRow[]; fetchedAt: string | null; source: string | null; blank: string | null } | null {
  const v = rec(value);
  if (!v || !Array.isArray(v.rows)) return null;
  const rows: IndexRow[] = [];
  for (const raw of v.rows) {
    const r = rec(raw);
    if (!r) return null;
    const code = text(r.code) ?? '';
    const name = text(r.name) ?? code;
    rows.push({
      name: INDEX_NAME[code] ?? name,
      raw: `${name} · 코드 ${code || '—'}`,
      current: num(r.current),
      change: num(r.change),
      changePct: num(r.change_pct),
      suspect: r.suspect === true ? (text(r.suspect_reason) ?? `의심 — ${NO_REASON}`) : null,
      note: text(r.plausibility_note),
    });
  }
  return { rows, fetchedAt: text(v.fetched_at_utc), source: text(v.source), blank: text(v.blank_reason) };
}

// ─────────────────────────────── 섹터 · 수급 ───────────────────────────────

export interface SectorRow {
  rank: number | null;
  sector: string;
  rs: number | null;
  ret: number | null;
  market: number | null;
  members: number | null;
  leading: boolean;
  lagging: boolean;
}

export function sectorRows(value: unknown): SectorRow[] | null {
  if (!Array.isArray(value)) return null;
  const out: SectorRow[] = [];
  for (const raw of value) {
    const r = rec(raw);
    const sector = text(r?.sector);
    if (!r || sector === null) return null;
    out.push({
      rank: num(r.rank),
      sector,
      rs: num(r.rs_pct),
      ret: num(r.cap_weighted_return_pct),
      market: num(r.market_return_pct),
      members: num(r.member_count),
      leading: r.is_leading === true,
      lagging: r.is_lagging === true,
    });
  }
  return out;
}

export interface FlowRow {
  board: string;
  foreignZ: number | null;
  instZ: number | null;
  cum5: number | null;
  cum20: number | null;
  state: string | null;
  asof: string | null;
  source: string | null;
}

export function flowRows(value: unknown): FlowRow[] | null {
  if (!Array.isArray(value)) return null;
  const out: FlowRow[] = [];
  for (const raw of value) {
    const r = rec(raw);
    const board = text(r?.board);
    if (!r || board === null) return null;
    out.push({
      board,
      foreignZ: num(r.foreign_net_z20),
      instZ: num(r.inst_net_z20),
      cum5: num(r.foreign_cum5_krw),
      cum20: num(r.foreign_cum20_krw),
      state: text(r.state),
      asof: text(r.flow_asof_session),
      source: text(r.source),
    });
  }
  return out;
}

// ─────────────────────────────── 시나리오 · 관심종목 변동 ───────────────────────────────

/**
 * 변동 사유 코드 → 화면 말. `stale:7d` = "7일 갱신 없음", `maturation:A,B` = "신호 성숙 · A 이름, B 이름"(엔진 신호 사전),
 * 사전에 있는 문장·코드는 그 말, 모르는 것은 원문(숨기지 않음).
 */
export function reasonText(reason: string | null): string {
  if (reason === null || reason === '') return '—';
  const stale = /^stale:(\d+)d$/.exec(reason);
  if (stale) return `${stale[1]}일 갱신 없음`;
  const colon = reason.indexOf(':');
  if (colon > 0) {
    const head = reason.slice(0, colon);
    const tail = reason.slice(colon + 1);
    const headWord = say('changeReason', head, head);
    const tags = tail.split(',').map((t) => say('engineVote', t.trim(), t.trim()));
    return `${headWord} · ${tags.join(', ')}`;
  }
  return say('changeReason', reason, reason);
}

export interface ScenarioChange {
  at: string | null;
  symbol: string | null;
  from: string | null;
  to: string | null;
  reason: string | null;
  /** 원 식별자(툴팁 — 화면 글자에는 넣지 않음). */
  ids: string;
}

export function scenarioChanges(values: readonly unknown[]): ScenarioChange[] | null {
  const out: ScenarioChange[] = [];
  for (const raw of values) {
    const r = rec(raw);
    if (!r) return null;
    const ids = [
      text(r.scenario_id) && `시나리오 ${r.scenario_id}`,
      text(r.candidate_id) && `후보 ${r.candidate_id}`,
      text(r.scenario_revision) && `개정 ${r.scenario_revision}`,
      text(r.request_id) && `요청 ${r.request_id}`,
    ].filter(Boolean);
    out.push({ at: text(r.at), symbol: text(r.symbol), from: text(r.from_state), to: text(r.to_state), reason: text(r.reason), ids: ids.join(' · ') });
  }
  return out;
}

export interface WatchChange {
  date: string | null;
  symbol: string | null;
  event: string | null;
  reason: string | null;
  strategy: string | null;
  source: string | null;
  ids: string;
}

export function watchChanges(values: readonly unknown[]): WatchChange[] | null {
  const out: WatchChange[] = [];
  for (const raw of values) {
    const r = rec(raw);
    if (!r) return null;
    const prov = rec(r.registration_provenance);
    const ids = [text(r.event_id) && `사건 ${r.event_id}`, text(prov?.candidate_id) && `후보 ${prov?.candidate_id}`, text(prov?.feature_revision) && `특징 ${prov?.feature_revision}`].filter(Boolean);
    out.push({
      date: text(r.effective_date),
      symbol: text(r.symbol),
      event: text(r.event_type),
      reason: text(r.reason),
      strategy: text(r.scan_strategy),
      source: text(r.registration_source),
      ids: ids.join(' · '),
    });
  }
  return out;
}
