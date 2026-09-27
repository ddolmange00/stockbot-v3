/**
 * 정보 카드 조회 한 건의 화면 상태(§17.1 — 요청 때 읽는 모델). 값은 만들지 않는다: Worker 가 검증한 봉투를 그대로 들고,
 * 다시 받는 동안에도 직전 봉투와 직전 실패를 지우지 않는다(§4.6). 주소별 마지막 봉투를 조금 남겨(최근 24) 행을 오가도 곧바로 그린다.
 */
import { requestDetail } from '../../data/client.svelte';
import type { CandidateDetailEnvelope, DetailEnvelope, DetailRequest, ScenarioRequestEnvelope } from '../../data/candidateDetail';
import { detailPath } from '../../data/candidateDetail';
import type { FetchError } from '../../data/protocol';

const KEEP = 24;
const kept = new Map<string, DetailEnvelope>();

function keep(path: string, env: DetailEnvelope): void {
  kept.delete(path);
  kept.set(path, env);
  while (kept.size > KEEP) kept.delete(kept.keys().next().value as string);
}

export interface Loaded<E> {
  env: E | null;
  pending: boolean;
  error: FetchError | null;
}

type EnvOf<R extends DetailRequest> = R['kind'] extends 'candidate' ? CandidateDetailEnvelope : ScenarioRequestEnvelope;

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
    this.state = { env: (kept.get(path) as EnvOf<R> | undefined) ?? null, pending: true, error: null };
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
