/**
 * 종목 상세가 그 종목에 대해 요청 때 읽는 것 — 공시 · 기사(`/api/v1/instrument?section=news`), 컨센서스 · 실적 일정(`section=consensus`,
 * 실적 일정 = 서버 `earnings_events`), AI 판단(`/api/v1/ai/selection?symbol=` 세션 답 몇 개 + 고른 검수의 상세). 모두 읽기만.
 *
 * AI 세션 답은 묶어서 세 번 이하: 기본 세션(시장 현지 날짜) · 그 앞 AI 선정이 있던 세션(`previous_session`) 한 번 · 보유 로트면 진입 세션.
 * 더 거슬러 올라가지 않는다(그 너머는 종목분석 화면). 같은 주소는 1분 동안 다시 묻지 않는다(행을 오가며 다시 열 때).
 */
import type { AiRow, AiSelectionData, AiSelectionDetail, AiSetup } from '../../../data/aiSelection';
import { requestInstrument, requestRuntime } from '../../../data/client.svelte';
import type { NewsBody, OverviewData } from '../../../data/instrument';
import type { RuntimeMarket } from '../../../data/runtime';
import { pickAi, type AiPick, type SessionRead } from './detailModel';

const FRESH_MS = 60_000;
const KEEP = 48;
const kept = new Map<string, { at: number; value: unknown }>();

function remember(key: string, value: unknown): void {
  kept.delete(key);
  kept.set(key, { at: Date.now(), value });
  while (kept.size > KEEP) kept.delete(kept.keys().next().value as string);
}

function fresh<T>(key: string): T | undefined {
  const k = kept.get(key);
  return k && Date.now() - k.at < FRESH_MS ? (k.value as T) : undefined;
}

export interface Part<T> {
  value: T | null;
  pending: boolean;
  error: string | null;
}

const IDLE = { value: null, pending: true, error: null } as const;

/** 상세 하나가 따라가는 종목(시장 · 종목 · 보유 로트의 진입 세션 · 후보의 세션). */
export interface FactsKey {
  market: RuntimeMarket;
  symbol: string;
  /** 보유 로트의 진입일(러너 관리 기록, 시장 현지 날짜) — 그 세션의 AI 판정을 함께 읽는다. */
  entryDay?: string | null;
  /** 후보 화면이 보는 세션(없으면 서버 기본). */
  session?: string | null;
  /** 후보 화면이 이미 상세를 읽는다(그 세션 · 셋업) — 여기서 다시 묻지 않는다. */
  ownDetail?: boolean;
}

const keyOf = (k: FactsKey) => `${k.market}:${k.symbol}:${k.entryDay ?? ''}:${k.session ?? ''}:${k.ownDetail ? 1 : 0}`;

export class StockFacts {
  news = $state.raw<Part<NewsBody>>(IDLE);
  consensus = $state.raw<Part<OverviewData>>(IDLE);
  /** 세션 답들(최근 먼저) · 아직 받는 중인지. */
  reads = $state.raw<SessionRead[]>([]);
  readsPending = $state(true);
  /** 기본 세션 답을 받지 못한 까닭(서버 · 전송 문장). */
  readsError = $state<string | null>(null);
  /** 고른 검수의 상세(후보 화면은 자기 상세를 넘긴다). */
  detail = $state.raw<Part<AiSelectionDetail>>(IDLE);
  private key = '';
  private seq = 0;
  private held = false;
  private last: FactsKey | null = null;
  private entryDay: string | null = null;

  /** 지금 따라가는 종목의 AI 고르기(보유 = 진입 세션 맥락). */
  pick(prefer: { session: string; setupKey: string; row?: AiRow | null; setup?: AiSetup | null } | null = null): AiPick {
    return pickAi(this.reads, { pending: this.readsPending, held: this.held, entryDay: this.entryDay, prefer, error: this.readsError });
  }

  /** [다시] — 같은 종목을 처음부터 다시 묻는다(받은 답만 1분 남기므로 실패한 것은 새로 묻는다). */
  reload(): void {
    if (this.last === null) return;
    this.key = '';
    this.follow(this.last);
  }

  /** 받은 답을 바로 놓는다(시험) — 같은 종목의 `follow` 는 다시 묻지 않는다. */
  seed(k: FactsKey, got: { news?: Part<NewsBody>; consensus?: Part<OverviewData>; reads?: SessionRead[]; readsError?: string | null; detail?: Part<AiSelectionDetail> }): this {
    this.key = keyOf(k);
    this.seq++;
    this.held = !!k.entryDay;
    this.entryDay = k.entryDay ?? null;
    if (got.news) this.news = got.news;
    if (got.consensus) this.consensus = got.consensus;
    if (got.reads) {
      this.reads = got.reads;
      this.readsPending = false;
    }
    if (got.readsError !== undefined) {
      this.readsError = got.readsError;
      this.readsPending = false;
    }
    if (got.detail) this.detail = got.detail;
    return this;
  }

  follow(k: FactsKey): void {
    const key = keyOf(k);
    this.last = k;
    if (key === this.key) return;
    this.key = key;
    const mine = ++this.seq;
    this.held = !!k.entryDay;
    this.entryDay = k.entryDay ?? null;
    this.news = IDLE;
    this.consensus = IDLE;
    this.reads = [];
    this.readsPending = true;
    this.readsError = null;
    this.detail = k.ownDetail ? { value: null, pending: false, error: null } : IDLE;
    void this.overview(mine, k, 'news');
    void this.overview(mine, k, 'consensus');
    void this.ai(mine, k);
  }

  private async overview(mine: number, k: FactsKey, section: 'news' | 'consensus'): Promise<void> {
    const ck = `ov:${k.market}:${k.symbol}:${section}`;
    let data = fresh<OverviewData>(ck);
    let error: string | null = null;
    if (data === undefined) {
      const out = await requestInstrument({ kind: 'overview', market: k.market, symbol: k.symbol, section });
      if (mine !== this.seq) return;
      if (out.kind === 'error') error = out.error.message;
      else if (out.env.schema === 'ui.instrument_overview.v1') {
        data = out.env.data as OverviewData;
        remember(ck, data);
      } else error = `다른 계약 ${out.env.schema}`;
    }
    if (section === 'news') {
      const body = data?.content?.section === 'news' ? data.content.body : null;
      this.news = { value: body, pending: false, error: error ?? (data && body === null ? (data.blank_reason ?? '분석 정본에 공시 · 기사 없음') : null) };
    } else this.consensus = { value: data ?? null, pending: false, error };
  }

  private async read(k: FactsKey, session: string | null): Promise<SessionRead> {
    const ck = `ai:${k.market}:${k.symbol}:${session ?? '*'}`;
    const hit = fresh<SessionRead>(ck);
    if (hit) return hit;
    const out = await requestRuntime({ kind: 'aiSelection', market: k.market, symbol: k.symbol, ...(session ? { session } : {}) });
    let r: SessionRead;
    if (out.kind === 'error') r = { session: session ?? '', data: null, error: out.error.message };
    else if (out.env.schema === 'ui.ai_selection.v1') {
      const d = out.env.data as AiSelectionData;
      r = { session: d.session ?? session ?? '', data: d, error: null };
    } else r = { session: session ?? '', data: null, error: `다른 계약 ${out.env.schema}` };
    if (r.data) remember(ck, r);
    return r;
  }

  private async ai(mine: number, k: FactsKey): Promise<void> {
    const first = await this.read(k, k.session ?? null);
    if (mine !== this.seq) return;
    if (first.data === null) {
      this.readsError = first.error ?? 'AI 선정 장부를 읽지 못함';
      this.readsPending = false;
      this.detail = { value: null, pending: false, error: null };
      return;
    }
    const reads: SessionRead[] = [first];
    this.reads = reads;
    const more: Promise<SessionRead>[] = [];
    const prev = first.data?.previous_session ?? null;
    if (prev) more.push(this.read(k, prev));
    if (k.entryDay && k.entryDay !== first.session && k.entryDay !== prev) more.push(this.read(k, k.entryDay));
    const rest = await Promise.all(more);
    if (mine !== this.seq) return;
    this.reads = [...reads, ...rest.filter((r) => r.session)];
    this.readsPending = false;
    if (k.ownDetail) return;
    const p = this.pick();
    if (p.kind !== 'review' || p.setup.setup === null) {
      this.detail = { value: null, pending: false, error: null };
      return;
    }
    const out = await requestRuntime({ kind: 'aiSelectionDetail', market: k.market, symbol: k.symbol, setup: p.setup.setup, session: p.session });
    if (mine !== this.seq) return;
    if (out.kind === 'error') this.detail = { value: null, pending: false, error: out.error.message };
    else if (out.env.schema === 'ui.ai_selection_detail.v1') this.detail = { value: out.env.data as AiSelectionDetail, pending: false, error: null };
    else this.detail = { value: null, pending: false, error: `다른 계약 ${out.env.schema}` };
  }
}
