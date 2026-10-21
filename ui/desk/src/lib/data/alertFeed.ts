/**
 * `ui.alert_feed.v1` — DESK-1018 §3.4 C4 알림 센터: 시장 하나의 최근 7일 상태 전이(보호 매도 · 보유 사건 · 후보 전이 · 관심 종목 공시).
 * 생산자 = `stock-surface` `GET /api/v1/runtime/alert-feed?market=KR|US`(요청 때 판독 — `surface_http/runtime/alert_feed.rs`).
 * 셸 주제로 주기 조회(`/ws/v1` 주제 없음 — 요청 때 읽는 러너 모델은 WS 변경 알림이 없다, ETag 로 304).
 *
 * 규칙
 * - 판정은 서버: 단계(①–④) · 종류 · ×N 접기(같은 종목 · 종류가 접기 창 안에) · 순서(단계 → 최신)를 서버가 정해 보낸다. 화면은 그리기만.
 * - 줄 글(`text`)은 서버가 사실로 만든 한 줄. 종류 · 단계 · 원천 상태 · 공백 코드는 glossary(`alertKind` · `alertTier` · `alertSourceStatus` · `alertGap`).
 * - 값이 없으면 null + `<칸>_blank_reason`(서버 사유 그대로). 원천을 못 읽으면 `sources` 의 원인 줄 — 빈 목록을 "조용함"으로 그리지 않는다.
 * - 운영(조치 요청)은 이 계약에 없다 — `ui.safety.v1 owner_requests`(그 원장의 단일 판독기)를 그대로 그린다.
 */
import { fail, has, list, num, obj, oneOf, opt, parseEnvelope, str, strOrNull, timeOrNull, type Envelope } from './guard';

function bool(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') fail(path, 'true · false', value);
  return value;
}

export const ALERT_FEED_SCHEMA = 'ui.alert_feed.v1';

const MARKETS = ['KR', 'US'] as const;
export type AlertMarket = (typeof MARKETS)[number];

/** 서버 단계 어휘(`alert_feed.rs` `Tier::code`), 우선순위 순. */
export const ALERT_TIERS = ['HOLDING_PROTECTION', 'HOLDING_EVENT', 'CANDIDATE', 'INTEREST'] as const;
export type AlertTier = (typeof ALERT_TIERS)[number];

/** 서버 종류 어휘(`alert_feed.rs` `Kind::code`). 모르는 종류는 계약 불일치(서버 · 화면이 같이 바뀐다). */
export const ALERT_KINDS = [
  'NEAR_STOP',
  'NEAR_STOP_CLEARED',
  'PROTECTIVE_SELL_PLACED',
  'PROTECTIVE_SELL_FILLED',
  'TP1_HALF_STOP_SET',
  'TP1_HALF_STOP_FILLED',
  'BREAKEVEN_MOVE',
  'PYRAMID_ADD',
  'ADVERSE_ACTION',
  'ADVERSE_FILING',
  'HELD_NEWS_TONE',
  'EARNINGS_D1',
  'LOT_REBASED',
  'SELL_FILLED',
  'CANDIDATE_ARMED',
  'CANDIDATE_DROPPED',
  'SCENARIO_REVISED',
  'LIST_WATCH_ADDED',
  'LIST_PROMOTED',
  'LIST_DEMOTED',
  'LIST_DROPPED',
  'FILING',
  'NEWS_TONE',
] as const;
export type AlertKind = (typeof ALERT_KINDS)[number];

/** 줄을 누르면 여는 서랍(서버 `link.drawer`). */
export const ALERT_DRAWERS = ['runtimePosition', 'runtimeCandidate', 'symbol'] as const;
export type AlertDrawer = (typeof ALERT_DRAWERS)[number];

export const ALERT_TONES = ['GOOD', 'BAD', 'NEUTRAL'] as const;
export type AlertTone = (typeof ALERT_TONES)[number];

export interface AlertRow {
  /** 상태 전이 키 `<종류>:<시장>:<종목>:<상태>`. */
  key: string;
  tier: number;
  tier_code: AlertTier;
  kind: AlertKind;
  state: string;
  market: AlertMarket;
  instrument_id: string | null;
  symbol: string | null;
  name: string | null;
  account_id: string | null;
  at: string | null;
  /** `at` 이 무엇의 시각인지(서버 코드 — 주문 제출 · 체결 · 러너 결정 · 공시 수집 …). */
  at_basis: string;
  observed_at: string | null;
  text: string;
  cause: string | null;
  /** 후보 줄의 러너 전략(화면은 용어집 이름으로). */
  strategy: string | null;
  /** 러너가 남긴 원문(근거 — 툴팁에만, 줄 글이 아님). */
  detail: string | null;
  /**
   * 공시의 호재 · 악재 · 중립(`FILING` · `ADVERSE_FILING` 줄만 — 러너 공시 커널 심각도 부호, 종목분석 공시 `tone` 과 같은 규칙,
   * FIX-1021 B6 (b)). 다른 줄 · 칸이 없는 응답은 null.
   */
  tone: AlertTone | null;
  source: { kind: string; id: string };
  link: { drawer: AlertDrawer; id: string | null };
  /** 칸 → 서버 사유(값이 없는 칸만). */
  why: Readonly<Record<string, string>>;
}

export interface AlertGroup {
  key: string;
  tier: number;
  tier_code: AlertTier;
  kind: AlertKind;
  market: AlertMarket;
  symbol: string | null;
  count: number;
  first_at: string | null;
  last_at: string | null;
  /** C11 — 이 종목 · 단계를 꺼 둠(서버 판정, ③④만). 끈 묶음도 서버가 보내고 화면은 '끈 알림' 아래로 접는다. */
  muted: boolean;
  /** 최신 먼저(첫 줄 = 대표). */
  members: AlertRow[];
}

export interface AlertTierCount {
  rank: number;
  groups: number;
  rows: number;
  /** 단계 상한을 넘어 뺀 줄 수. */
  cut: number;
  /** 꺼 둔 묶음 수(C11). */
  muted: number;
}

export interface AlertSource {
  name: string;
  status: string;
  blank_reason: string | null;
}

export interface AlertGap {
  field: string;
  code: string;
  /** 화면 문장(무엇이 없고 무엇이 생기면 켜지는지 — 개발 참조 없음). */
  reason: string;
  /** 개발 참조(트랙 · 규칙) — 툴팁 근거에만. */
  owed_by: string;
}

export interface AlertFeedData {
  market: AlertMarket;
  window_days: number;
  fold_window_sec: number;
  tier_row_cap: number;
  counts: Readonly<Record<AlertTier, AlertTierCount>>;
  newest_at: string | null;
  newest_at_blank_reason: string | null;
  groups: AlertGroup[];
  sources: AlertSource[];
  gaps: AlertGap[];
  row_defects: { table: string; key: string; reason: string }[];
  blank_reason: string | null;
}

export type AlertFeedEnvelope = Envelope<typeof ALERT_FEED_SCHEMA, AlertFeedData>;

/** `<칸>_blank_reason` 전부(값이 있는 사유만). */
function reasons(o: Record<string, unknown>, path: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(o)) {
    if (!key.endsWith('_blank_reason') || value === null || value === undefined) continue;
    out[key.slice(0, -'_blank_reason'.length)] = str(value, `${path}.${key}`);
  }
  return out;
}

function row(value: unknown, path: string): AlertRow {
  const o = obj(value, path);
  const source = obj(has(o, 'source', path), `${path}.source`);
  const link = obj(has(o, 'link', path), `${path}.link`);
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    tier: num(has(o, 'tier', path), `${path}.tier`),
    tier_code: oneOf(has(o, 'tier_code', path), `${path}.tier_code`, ALERT_TIERS),
    kind: oneOf(has(o, 'kind', path), `${path}.kind`, ALERT_KINDS),
    state: str(has(o, 'state', path), `${path}.state`),
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    instrument_id: strOrNull(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    account_id: strOrNull(has(o, 'account_id', path), `${path}.account_id`),
    at: timeOrNull(has(o, 'at', path), `${path}.at`),
    at_basis: str(has(o, 'at_basis', path), `${path}.at_basis`),
    observed_at: timeOrNull(has(o, 'observed_at', path), `${path}.observed_at`),
    text: str(has(o, 'text', path), `${path}.text`),
    cause: strOrNull(has(o, 'cause', path), `${path}.cause`),
    strategy: strOrNull(has(o, 'strategy', path), `${path}.strategy`),
    detail: strOrNull(has(o, 'detail', path), `${path}.detail`),
    tone: opt(o, 'tone') === null ? null : oneOf(opt(o, 'tone'), `${path}.tone`, ALERT_TONES),
    source: { kind: str(has(source, 'kind', path), `${path}.source.kind`), id: str(has(source, 'id', path), `${path}.source.id`) },
    link: {
      drawer: oneOf(has(link, 'drawer', `${path}.link`), `${path}.link.drawer`, ALERT_DRAWERS),
      id: strOrNull(has(link, 'id', `${path}.link`), `${path}.link.id`),
    },
    why: reasons(o, path),
  };
}

function group(value: unknown, path: string): AlertGroup {
  const o = obj(value, path);
  const members = list(has(o, 'members', path), `${path}.members`, row);
  const count = num(has(o, 'count', path), `${path}.count`);
  if (members.length === 0 || members.length !== count) fail(`${path}.count`, `members 줄 수(${members.length})와 같은 1 이상`, count);
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    tier: num(has(o, 'tier', path), `${path}.tier`),
    tier_code: oneOf(has(o, 'tier_code', path), `${path}.tier_code`, ALERT_TIERS),
    kind: oneOf(has(o, 'kind', path), `${path}.kind`, ALERT_KINDS),
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    count,
    first_at: timeOrNull(has(o, 'first_at', path), `${path}.first_at`),
    last_at: timeOrNull(has(o, 'last_at', path), `${path}.last_at`),
    muted: bool(has(o, 'muted', path), `${path}.muted`),
    members,
  };
}

export function parseAlertFeed(raw: unknown): AlertFeedEnvelope {
  return parseEnvelope(raw, ALERT_FEED_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const c = obj(has(o, 'counts', path), `${path}.counts`);
    const counts = {} as Record<AlertTier, AlertTierCount>;
    for (const tier of ALERT_TIERS) {
      const t = obj(has(c, tier, `${path}.counts`), `${path}.counts.${tier}`);
      const p = `${path}.counts.${tier}`;
      counts[tier] = {
        rank: num(has(t, 'rank', p), `${p}.rank`),
        groups: num(has(t, 'groups', p), `${p}.groups`),
        rows: num(has(t, 'rows', p), `${p}.rows`),
        // 서버는 늘 수를 보낸다(잘린 줄 없음 = 0) — null 을 0 으로 바꾸지 않고 계약 위반(G2-T3 L7).
        cut: num(has(t, 'cut', p), `${p}.cut`),
        muted: num(has(t, 'muted', p), `${p}.muted`),
      };
    }
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      window_days: num(has(o, 'window_days', path), `${path}.window_days`),
      fold_window_sec: num(has(o, 'fold_window_sec', path), `${path}.fold_window_sec`),
      tier_row_cap: num(has(o, 'tier_row_cap', path), `${path}.tier_row_cap`),
      counts,
      newest_at: timeOrNull(has(o, 'newest_at', path), `${path}.newest_at`),
      newest_at_blank_reason: strOrNull(opt(o, 'newest_at_blank_reason') ?? null, `${path}.newest_at_blank_reason`),
      groups: list(has(o, 'groups', path), `${path}.groups`, group),
      sources: list(has(o, 'sources', path), `${path}.sources`, (v, p) => {
        const s = obj(v, p);
        return { name: str(has(s, 'name', p), `${p}.name`), status: str(has(s, 'status', p), `${p}.status`), blank_reason: strOrNull(has(s, 'blank_reason', p), `${p}.blank_reason`) };
      }),
      gaps: list(has(o, 'gaps', path), `${path}.gaps`, (v, p) => {
        const g = obj(v, p);
        return {
          field: str(has(g, 'field', p), `${p}.field`),
          code: str(has(g, 'code', p), `${p}.code`),
          reason: str(has(g, 'reason', p), `${p}.reason`),
          owed_by: str(has(g, 'owed_by', p), `${p}.owed_by`),
        };
      }),
      row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (v, p) => {
        const r = obj(v, p);
        return { table: str(has(r, 'table', p), `${p}.table`), key: str(has(r, 'key', p), `${p}.key`), reason: str(has(r, 'reason', p), `${p}.reason`) };
      }),
      blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    };
  });
}

// ─────────────────────────────── 그리기 보조(판정 없음) ───────────────────────────────

/** 두 시장 봉투 → 단계 순(①→④) · 같은 단계 안 최신 먼저로 이어 붙인 묶음. 순서는 서버가 시장마다 정한 것과 같은 규칙(단계 · last_at)이다. */
export function mergeMarkets(feeds: readonly (AlertFeedData | null)[]): AlertGroup[] {
  const all = feeds.flatMap((f) => f?.groups ?? []);
  return all
    .map((g, i) => ({ g, i }))
    .sort((a, b) => a.g.tier - b.g.tier || (b.g.last_at ?? '').localeCompare(a.g.last_at ?? '') || a.i - b.i)
    .map(({ g }) => g);
}

/** 단계별 묶음 수(두 시장 합) — 서버 `counts` 를 더할 뿐. */
export function tierTotals(feeds: readonly (AlertFeedData | null)[]): Record<AlertTier, number> {
  const out = { HOLDING_PROTECTION: 0, HOLDING_EVENT: 0, CANDIDATE: 0, INTEREST: 0 } as Record<AlertTier, number>;
  for (const f of feeds) if (f) for (const t of ALERT_TIERS) out[t] += f.counts[t].groups;
  return out;
}

/**
 * 종 숫자 = 마지막으로 본 시각(이 브라우저의 보기 상태) 뒤에 생긴 묶음 수. 기준점이 없으면(처음 연 브라우저) 0 — 부팅 때 이미 있던
 * 사건으로 울리지 않는다(호출자가 기준점을 지금 최신으로 심는다).
 */
export function unseenCount(groups: readonly AlertGroup[], seenAt: string | null): number {
  if (seenAt === null) return 0;
  return groups.filter((g) => !g.muted && g.last_at !== null && g.last_at > seenAt).length;
}

/** 지금 받은 묶음의 가장 늦은 시각(기준점 심기 · 갱신용). */
export function newestAt(groups: readonly AlertGroup[]): string | null {
  let out: string | null = null;
  for (const g of groups) if (g.last_at !== null && (out === null || g.last_at > out)) out = g.last_at;
  return out;
}

/** 원인 줄로 그릴 원천(정상 `OK` 와 사유 없는 `NOT_APPLICABLE` 은 뺀다). */
export function sourceLines(feeds: readonly (AlertFeedData | null)[]): (AlertSource & { market: AlertMarket })[] {
  const out: (AlertSource & { market: AlertMarket })[] = [];
  for (const f of feeds) {
    if (!f) continue;
    for (const s of f.sources) {
      if (s.status === 'OK' && s.blank_reason === null) continue;
      if (s.status === 'NOT_APPLICABLE' && s.blank_reason === null) continue;
      out.push({ ...s, market: f.market });
    }
  }
  return out;
}

/** 두 시장의 공백 줄 — 같은 코드는 한 줄(시장 공통 공백), 시장 고유(미장 실적)는 그 시장. */
export function gapLines(feeds: readonly (AlertFeedData | null)[]): (AlertGap & { markets: AlertMarket[] })[] {
  const byCode = new Map<string, AlertGap & { markets: AlertMarket[] }>();
  for (const f of feeds) {
    if (!f) continue;
    for (const g of f.gaps) {
      const held = byCode.get(g.code);
      if (held) held.markets.push(f.market);
      else byCode.set(g.code, { ...g, markets: [f.market] });
    }
  }
  return [...byCode.values()];
}

/**
 * 브라우저 알림 대상(①②)인가 — 서버 단계 그대로. 단 보유 종목 뉴스 판정(참고 정보)은 최신 판정이 악재로 바뀐 때만
 * (리드 10-18: 보유 악재는 알아야 할 일, 호재 · 중립으로의 변화는 목록에만 — 주의 문구 최소화). 판정 = 서버 상태 `<판정>@<날짜>`.
 */
export function notifies(g: AlertGroup): boolean {
  if (g.muted || (g.tier_code !== 'HOLDING_PROTECTION' && g.tier_code !== 'HOLDING_EVENT')) return false;
  return g.kind !== 'HELD_NEWS_TONE' || (g.members[0]?.state.startsWith('BAD@') ?? false);
}
