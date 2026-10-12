/**
 * 세션 리포트 읽기 규칙(순수 함수 · 상태 묶음) — ReportsTab 이 쓴다. 값을 만들지 않고 색인·본문·facts 페이지를 고르고 잇기만 한다.
 *
 * - 기본 날짜 = 브리핑 기준일(색인에 있으면), 아니면 색인의 가장 늦은 날. 기본 종류 = 그 날 데이터 컷오프가 가장 늦은 리포트.
 *   기본 차수 = 그 날·종류의 마지막.
 * - 읽는 중에 새 리포트가 도착해도 읽던 날짜·종류·차수는 그대로 둔다(고정) — 새 차수는 "새 차수 도착"으로 알린다.
 * - [더보기] = facts 페이지(서버 기본 50행)를 이어 붙인다. 본문이 바뀌면 옛 응답을 버린다(요청 토큰 + 요청 구간 확인).
 * - AI 해설을 이 리포트 옆에 붙일지는 서버 판정(`ai.available`) — 화면은 날짜를 비교하지 않는다(§15 검수 반영).
 */
import { NO_REASON } from '../../blank';
import { REPORT_KINDS, type ReportFact, type ReportFactsData, type ReportIndexDate, type ReportKind, type SessionReportData } from '../../data/briefing';
import type { SourceFile } from '../../data/guard';
import { FACTS_PAGE_SIZE, type FactsRequest, type FetchError } from '../../data/protocol';

/** 서버가 본문을 거부한 응답(`data: null`)의 사유 — 봉투 source.files 의 blank_reason 원문(여럿이면 잇는다). */
export function refusalReason(files: readonly SourceFile[]): string | null {
  const reasons = files.map((f) => f.blank_reason).filter((r): r is string => r !== null);
  return reasons.length ? reasons.join(' · ') : null;
}

// ─────────────────────────────── 날짜 · 종류 · 차수 ───────────────────────────────

/** 기본 종류 = 그 날 색인에서 데이터 컷오프가 가장 늦은 리포트의 종류(같으면 장전 → 장중 → 장마감 앞쪽). 없으면 장전. */
export function defaultKind(entry: ReportIndexDate | null): ReportKind {
  let best: { kind: ReportKind; cutoff: string } | null = null;
  for (const kind of REPORT_KINDS) {
    // 컷오프는 색인이 준 RFC3339 UTC 문자열 — 글자 순서 = 시각 순서.
    const cutoff = entry?.kinds[kind].at(-1)?.data_cutoff ?? null;
    if (cutoff !== null && (best === null || cutoff > best.cutoff)) best = { kind, cutoff };
  }
  return best?.kind ?? 'PREMARKET';
}

/** 사용자가 고른 것(없으면 null). 날짜를 고르면 종류·차수는 비운다. */
export interface ReportPick {
  date: string | null;
  kind: ReportKind | null;
  sequence: number | null;
}

/** 마지막으로 본문을 받아 읽고 있는 리포트 — 새 리포트가 와도 이것을 유지한다. */
export interface ReportPin {
  date: string;
  kind: ReportKind;
  sequence: number;
}

export interface ReportView {
  date: string | null;
  entry: ReportIndexDate | null;
  kind: ReportKind;
  sequence: number | null;
  /** 그 날·종류의 마지막 차수가 읽는 차수보다 뒤면 그 차수(새 리포트 도착 알림). */
  newer: number | null;
}

export function resolveReportView(
  dates: readonly ReportIndexDate[],
  pick: ReportPick,
  pin: ReportPin | null,
  briefingSessionDate: string | null,
): ReportView {
  const inIndex = (d: string | null): d is string => d !== null && dates.some((x) => x.session_date === d);
  const latest = dates.reduce<string | null>((acc, d) => (acc === null || d.session_date > acc ? d.session_date : acc), null);
  const date = inIndex(pick.date) ? pick.date : pin && inIndex(pin.date) ? pin.date : inIndex(briefingSessionDate) ? briefingSessionDate : latest;
  const entry = dates.find((d) => d.session_date === date) ?? null;
  const pinned = pin !== null && pin.date === date ? pin : null;
  const kind = pick.kind ?? pinned?.kind ?? defaultKind(entry);
  const seqs = entry ? entry.kinds[kind] : [];
  const has = (s: number | null | undefined): s is number => s !== null && s !== undefined && seqs.some((x) => x.sequence === s);
  const last = seqs.at(-1)?.sequence ?? null;
  const sequence = has(pick.sequence) ? pick.sequence : pinned && pinned.kind === kind && has(pinned.sequence) ? pinned.sequence : last;
  return { date, entry, kind, sequence, newer: last !== null && sequence !== null && last > sequence ? last : null };
}

// ─────────────────────────────── AI 해설(서버 판정) ───────────────────────────────

/** `server` = 사유가 서버 원문인가(화면 문장이면 false). */
export type AiVerdict = { show: true } | { show: false; reason: string; server: boolean };

/** 이 리포트 옆에 AI 해설을 붙일지 — 서버 `ai.available` 만 본다. */
export function aiVerdict(report: SessionReportData | null): AiVerdict {
  if (report === null) return { show: false, reason: '리포트 본문이 없어 AI 해설 판정 없음', server: false };
  if (report.ai === null) return { show: false, reason: '서버 판정 없음 — ui.session_report.v1 에 ai 필드 없음(서버 반영 전)', server: false };
  if (report.ai.available === true) return { show: true };
  if (report.ai.blank_reason !== null) return { show: false, reason: report.ai.blank_reason, server: true };
  return { show: false, reason: `AI 해설 없음 — ${NO_REASON}`, server: false };
}

// ─────────────────────────────── facts 페이지 ───────────────────────────────

export function factKey(section: string, label: string): string {
  return `${section}\u0000${label}`;
}

/** [더보기]로 받은 값 — 본문 뒤에 이어 붙인다. */
export interface FactsSlot {
  values: readonly unknown[];
  /** 페이지가 알려 준 전체 수(모르면 본문의 total_count). */
  total: number | null;
  /** 마지막 페이지를 받았다(더 없음). */
  done: boolean;
  loading: boolean;
  error: FetchError | null;
  /** 서버가 본문을 거부해 `data: null` 로 답했을 때 그 사유 원문. */
  refusal: string | null;
}

/** 지금 보이는 값 수 = 본문 목록 + 받은 페이지(목록이 아닌 값은 1). */
export function shownCount(fact: ReportFact, slot: FactsSlot | null): number {
  return (Array.isArray(fact.value) ? fact.value.length : 1) + (slot?.values.length ?? 0);
}

/**
 * [더보기]를 둘지 — 전체 수를 알면 보이는 수보다 클 때, 모르면 서버가 잘랐다고 했을 때(`truncated`) 마지막 페이지를 받을 때까지.
 * (§15 검수 반영: truncated=true 인데 total_count 가 null 이어도 [더보기].)
 */
export function hasMore(fact: ReportFact, slot: FactsSlot | null): boolean {
  if (!Array.isArray(fact.value) || slot?.done) return false;
  const total = slot?.total ?? fact.total_count;
  if (total !== null) return total > shownCount(fact, slot);
  return fact.truncated === true;
}

/** 다음 페이지 요청 — 보이는 수부터 서버 기본 페이지(50행). 차수가 없거나 목록이 아니면 null. */
export function nextFactsRequest(report: SessionReportData, section: string, fact: ReportFact, slot: FactsSlot | null): FactsRequest | null {
  if (report.sequence === null || !Array.isArray(fact.value)) return null;
  return {
    date: report.session_date,
    kind: report.kind,
    sequence: report.sequence,
    section,
    label: fact.label,
    offset: shownCount(fact, slot),
    limit: FACTS_PAGE_SIZE,
  };
}

/** 받은 페이지를 붙인다 — 요청한 목록·구간이 아니면(옛 응답·순서 뒤바뀜) 버린다(null). */
export function appendPage(slot: FactsSlot | null, page: ReportFactsData, req: FactsRequest): FactsSlot | null {
  if (page.section !== req.section || page.label !== req.label) return null;
  if (page.offset !== null && page.offset !== req.offset) return null;
  const values = [...(slot?.values ?? []), ...page.values];
  const total = page.total_count ?? slot?.total ?? null;
  const done = page.values.length < req.limit || (total !== null && req.offset + page.values.length >= total);
  return { values, total, done, loading: false, error: null, refusal: null };
}

export type FactsOutcomeLike =
  | { kind: 'ready'; data: ReportFactsData | null; refusal: string | null }
  | { kind: 'error'; error: FetchError };

/**
 * 한 본문의 [더보기] 상태 묶음 — 본문이 바뀌면 `reset()` 으로 토큰을 올려, 그 전에 나간 요청의 응답은 `settle` 이 버린다(경합).
 * `slots` 는 바뀔 때마다 새 Map(화면이 참조 비교로 다시 그림).
 */
export class FactsBook {
  private epoch = 0;
  slots: ReadonlyMap<string, FactsSlot> = new Map();

  reset(): void {
    this.epoch += 1;
    this.slots = new Map();
  }

  get(key: string): FactsSlot | null {
    return this.slots.get(key) ?? null;
  }

  /** 요청 시작 — 이 본문의 토큰을 돌려준다(이미 받는 중이면 null). */
  begin(key: string): number | null {
    const prev = this.get(key);
    if (prev?.loading) return null;
    this.put(key, {
      values: prev?.values ?? [],
      total: prev?.total ?? null,
      done: prev?.done ?? false,
      loading: true,
      error: null,
      refusal: null,
    });
    return this.epoch;
  }

  /** 응답 반영 — 토큰이 지금 본문의 것이 아니거나 요청 구간이 맞지 않으면 버린다(false). */
  settle(key: string, token: number, req: FactsRequest, outcome: FactsOutcomeLike): boolean {
    if (token !== this.epoch) return false;
    const prev = this.get(key);
    if (outcome.kind === 'error') {
      this.put(key, { ...(prev ?? emptySlot()), loading: false, error: outcome.error });
      return true;
    }
    if (outcome.data === null) {
      this.put(key, { ...(prev ?? emptySlot()), loading: false, refusal: outcome.refusal ?? `서버가 본문을 거부함 — ${NO_REASON}` });
      return true;
    }
    const next = appendPage(prev, outcome.data, req);
    if (next === null) {
      this.put(key, { ...(prev ?? emptySlot()), loading: false });
      return false;
    }
    this.put(key, next);
    return true;
  }

  private put(key: string, slot: FactsSlot): void {
    const next = new Map(this.slots);
    next.set(key, slot);
    this.slots = next;
  }
}

function emptySlot(): FactsSlot {
  return { values: [], total: null, done: false, loading: false, error: null, refusal: null };
}
