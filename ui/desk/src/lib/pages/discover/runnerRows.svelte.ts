/**
 * 러너 열린 후보 전부(`ui.runner_rows.v1`) — 시장마다 한 벌. 주제 `ui.discover.v1` 은 최근 200건만 싣는다(2026-10-26 미장 4,658건 중
 * 200건 · 국장 717건 중 200건 — 셋업 칩의 후보 수 · 서랍의 [비교에 담기]가 그 200건만 봤다). 주제가 잘랐을 때만, 그 후보를 쓰는
 * 화면이 열려 있는 동안 1분마다 쪽 합본을 다시 받는다(워커가 쪽을 이어 붙인다). 값은 서버 것 그대로 들고만 있다.
 *
 * `follow` · `load` 는 `$effect` 안에서 불린다 — 동기 구간은 추적 밖(`untrack`)에서 읽고 쓴다(`listsQuery` 2026-10-21 과 같은 까닭:
 * 부른 효과가 제 쓰기에 다시 깨어 끝없이 돌지 않게).
 */
import { untrack } from 'svelte';
import { desk, requestDetail } from '../../data/client.svelte';
import type { DiscoverEnvelope, DiscoverMarket, RunnerRowsData } from '../../data/discover';
import type { ListCut } from '../../data/guard';
import type { FetchError } from '../../data/protocol';
import type { RunnerCandidateRow } from '../../data/runtime';
import { joinRunnerRows } from './runnerJoin';

const REFRESH_MS = 60_000;

/** 그 시장 주제가 자른 열린 후보(`runner.rows_truncated`) — 안 잘렸거나 아직 못 받았으면 null. */
export function topicCutOf(env: DiscoverEnvelope | null, market: DiscoverMarket): ListCut | null {
  return env?.data.market === market ? (env.data.cuts.find((c) => c.list.endsWith('.runner.rows')) ?? null) : null;
}

class RunnerRows {
  full = $state.raw<Record<DiscoverMarket, RunnerRowsData | null>>({ KR: null, US: null });
  error = $state.raw<Record<DiscoverMarket, FetchError | null>>({ KR: null, US: null });
  #seq: Record<DiscoverMarket, number> = { KR: 0, US: 0 };
  #followers: Record<DiscoverMarket, number> = { KR: 0, US: 0 };
  #timers: Record<DiscoverMarket, ReturnType<typeof setInterval> | null> = { KR: null, US: null };

  #topic(market: DiscoverMarket): DiscoverEnvelope | null {
    return (market === 'KR' ? desk.discoverKr : desk.discoverUs).env;
  }

  /** 한 번 읽는다 — 주제가 안 잘렸으면 읽지 않는다(주제 행이 전부). 같은 시장의 앞선 요청 답은 버린다. */
  async load(market: DiscoverMarket): Promise<void> {
    const mine = untrack(() => {
      if (topicCutOf(this.#topic(market), market) === null) return null;
      return ++this.#seq[market];
    });
    if (mine === null) return;
    const outcome = await requestDetail({ kind: 'runnerRows', market });
    if (mine !== this.#seq[market]) return;
    if (outcome.kind === 'ready' && outcome.env.schema === 'ui.runner_rows.v1' && outcome.env.data.market === market) {
      this.full = { ...this.full, [market]: outcome.env.data };
      this.error = { ...this.error, [market]: null };
    } else if (outcome.kind === 'error') {
      this.error = { ...this.error, [market]: outcome.error };
    }
  }

  /** 그 후보를 쓰는 화면이 열려 있는 동안 — 지금 읽고 1분마다. 돌려준 함수가 멈춘다(마지막 화면이 닫히면 타이머도). */
  follow(market: DiscoverMarket): () => void {
    untrack(() => {
      this.#followers[market]++;
      void this.load(market);
      this.#timers[market] ??= setInterval(() => void this.load(market), REFRESH_MS);
    });
    return () => {
      this.#followers[market]--;
      if (this.#followers[market] <= 0) {
        this.#followers[market] = 0;
        const timer = this.#timers[market];
        if (timer !== null) clearInterval(timer);
        this.#timers[market] = null;
      }
    };
  }

  /** 받은 합본(러너를 읽은 것만) — 주제가 안 잘렸으면 null(주제 행이 전부). */
  #fullOf(market: DiscoverMarket): RunnerRowsData | null {
    const full = this.full[market];
    return topicCutOf(this.#topic(market), market) !== null && full && full.blank_reason === null ? full : null;
  }

  /** 그 시장 열린 후보 — 합본에 주제(더 새것)를 얹은 것, 합본이 없으면 주제 행 그대로(주제도 없으면 null). */
  rows(market: DiscoverMarket): readonly RunnerCandidateRow[] | null {
    const env = this.#topic(market);
    return joinRunnerRows(this.#fullOf(market)?.rows ?? null, env?.data.market === market ? env.data.runner.rows : null);
  }

  /** 아직 잘린 채인 열린 후보 — 주제가 잘랐고 합본을 아직 못 받음. 받은 수 / 전체 수. */
  cut(market: DiscoverMarket): ListCut | null {
    const topicCut = topicCutOf(this.#topic(market), market);
    return topicCut && this.#fullOf(market) === null ? topicCut : null;
  }
}

export const runnerRows = new RunnerRows();
