/**
 * 종목분석 조회 한 건의 화면 상태(§19 — 요청 때 읽는 모델). 값은 만들지 않는다: Worker 가 검증한 봉투를 그대로 들고,
 * 다시 받는 동안에도 직전 봉투와 직전 실패를 지우지 않는다(§4.6 — 깜빡임·레이아웃 이동 없이, 실패는 실패로).
 * 메인 스레드에 주소별 마지막 봉투를 조금 남겨(최근 32) 탭을 오가도 곧바로 그린다 — 새 값은 Worker 가 ETag 로 확인한다.
 */
import { requestInstrument } from '../../data/client.svelte';
import type { BotEnvelope, ChartEnvelope, InstrumentEnvelope, InstrumentRequest, OverviewEnvelope, QuickEnvelope } from '../../data/instrument';
import type { FundViewEnvelope, OverlapEnvelope, StockHoldersEnvelope } from '../../data/nport';
import { instrumentPath } from '../../data/instrument';
import type { FetchError } from '../../data/protocol';
import type { ResearchHistoryEnvelope } from '../../data/researchHistory';
import type { FlowIntradayEnvelope } from '../../data/flowIntraday';

const KEEP = 32;
const kept = new Map<string, InstrumentEnvelope>();
/** 주소 → 마지막으로 받은 시각. 이보다 최근이면 같은 주소를 다시 열어도 묻지 않는다(탭·행을 오갈 때 — reload 는 늘 묻는다). */
const keptAt = new Map<string, number>();
const FRESH_MS = 30_000;

function keep(path: string, env: InstrumentEnvelope): void {
  kept.delete(path);
  kept.set(path, env);
  keptAt.set(path, Date.now());
  while (kept.size > KEEP) {
    const old = kept.keys().next().value as string;
    kept.delete(old);
    keptAt.delete(old);
  }
}

export interface Loaded<E> {
  /** 마지막으로 검증을 통과한 봉투(없으면 null). */
  env: E | null;
  /** 받는 중. */
  pending: boolean;
  /** 지금 요청을 보낸 시각(받는 중일 때만) — 진행 줄의 경과 시간. */
  since: number | null;
  /** 마지막 요청의 실패(성공하면 null). */
  error: FetchError | null;
}

type EnvOf<R extends InstrumentRequest> = R['kind'] extends 'overview'
  ? OverviewEnvelope
  : R['kind'] extends 'chart'
    ? ChartEnvelope
    : R['kind'] extends 'bot'
      ? BotEnvelope
      : R['kind'] extends 'researchHistory'
        ? ResearchHistoryEnvelope
        : R['kind'] extends 'fundHolders'
          ? StockHoldersEnvelope
          : R['kind'] extends 'fund'
            ? FundViewEnvelope
            : R['kind'] extends 'fundOverlap'
              ? OverlapEnvelope
              : R['kind'] extends 'flowIntraday'
                ? FlowIntradayEnvelope
                : QuickEnvelope;

/** 요청 하나(주소가 바뀌면 새로). `load()` = 다시 받기(ETag 로 대부분 304). */
export class InstrumentQuery<R extends InstrumentRequest> {
  state = $state.raw<Loaded<EnvOf<R>>>({ env: null, pending: false, since: null, error: null });
  private path = '';
  private seq = 0;

  /** 요청을 바꾼다 — 같은 주소면 아무것도 하지 않는다. 주소의 마지막 봉투가 남아 있으면 그것부터 보인다. */
  set(req: R | null): void {
    const path = req ? instrumentPath(req) : '';
    if (path === this.path) return;
    this.path = path;
    this.seq++;
    if (!req) {
      this.state = { env: null, pending: false, since: null, error: null };
      return;
    }
    const env = (kept.get(path) as EnvOf<R> | undefined) ?? null;
    if (env && Date.now() - (keptAt.get(path) ?? 0) < FRESH_MS) {
      this.state = { env, pending: false, since: null, error: null };
      return;
    }
    this.state = { env, pending: true, since: Date.now(), error: null };
    void this.fetch(req);
  }

  /** 지금 주소를 다시 받는다. */
  reload(req: R): void {
    if (instrumentPath(req) !== this.path) return this.set(req);
    this.state = { ...this.state, pending: true, since: Date.now() };
    void this.fetch(req);
  }

  private async fetch(req: R): Promise<void> {
    const seq = ++this.seq;
    const path = instrumentPath(req);
    const outcome = await requestInstrument(req);
    if (seq !== this.seq) return;
    if (outcome.kind === 'ready') {
      keep(path, outcome.env);
      this.state = { env: outcome.env as EnvOf<R>, pending: false, since: null, error: null };
    } else {
      this.state = { env: this.state.env, pending: false, since: null, error: outcome.error };
    }
  }
}
