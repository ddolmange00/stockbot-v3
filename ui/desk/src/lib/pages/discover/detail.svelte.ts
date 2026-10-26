/**
 * 요청형 조회 한 건의 화면 상태(요청 때 읽는 모델 — 시장 후보 셋업 검색 · 종목분석 요청형 시나리오). 값은 만들지 않는다: Worker 가
 * 검증한 봉투를 그대로 들고, 다시 받는 동안에도 직전 봉투와 직전 실패를 지우지 않는다(§4.6). 주소별 마지막 봉투를 조금 남겨(최근 24)
 * 행을 오가도 곧바로 그린다.
 */
import { requestDetail } from '../../data/client.svelte';
import type { DetailEnvelope, DetailRequest, ScenarioRequestEnvelope } from '../../data/scenarioRequest';
import type { SetupScreenEnvelope } from '../../data/setups';
import type { RunnerRowsEnvelope, ScreenerRowsEnvelope } from '../../data/discover';
import { detailPath } from '../../data/scenarioRequest';
import type { FetchError } from '../../data/protocol';

const KEEP = 24;
const kept = new Map<string, DetailEnvelope>();
/** 주소 → 마지막으로 받은 시각. 이보다 최근이면 같은 주소를 다시 열어도 서버에 다시 묻지 않는다(요청형 시나리오·셋업 검색은 일봉 세대가 바뀔 때만 바뀐다 — [다시]·reload 는 늘 묻는다). */
const keptAt = new Map<string, number>();
const FRESH_MS = 60_000;

function keep(path: string, env: DetailEnvelope): void {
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
  env: E | null;
  pending: boolean;
  error: FetchError | null;
}

type EnvOf<R extends DetailRequest> = R['kind'] extends 'scenario'
  ? ScenarioRequestEnvelope
  : R['kind'] extends 'screenerRows'
    ? ScreenerRowsEnvelope
    : R['kind'] extends 'runnerRows'
      ? RunnerRowsEnvelope
      : SetupScreenEnvelope;

export class DetailQuery<R extends DetailRequest> {
  state = $state.raw<Loaded<EnvOf<R>>>({ env: null, pending: false, error: null });
  private path = '';
  private seq = 0;

  set(req: R | null): void {
    const path = req ? detailPath(req) : '';
    if (path === this.path) return;
    this.path = path;
    this.seq++;
    if (!req) {
      this.state = { env: null, pending: false, error: null };
      return;
    }
    const env = (kept.get(path) as EnvOf<R> | undefined) ?? null;
    if (env && Date.now() - (keptAt.get(path) ?? 0) < FRESH_MS) {
      this.state = { env, pending: false, error: null };
      return;
    }
    this.state = { env, pending: true, error: null };
    void this.fetch(req);
  }

  reload(req: R): void {
    if (detailPath(req) !== this.path) return this.set(req);
    this.state = { ...this.state, pending: true };
    void this.fetch(req);
  }

  private async fetch(req: R): Promise<void> {
    const seq = ++this.seq;
    const path = detailPath(req);
    const outcome = await requestDetail(req);
    if (seq !== this.seq) return;
    if (outcome.kind === 'ready') {
      keep(path, outcome.env);
      this.state = { env: outcome.env as EnvOf<R>, pending: false, error: null };
    } else {
      this.state = { env: this.state.env, pending: false, error: outcome.error };
    }
  }
}
