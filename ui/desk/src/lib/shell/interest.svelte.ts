/**
 * 관심 목록 셸 상태(C10) — 종목분석 머리의 ♥ 와 관심 목록 드로어가 같은 한 벌을 본다. 목록 · 순서 · 거절 판정은 서버
 * (`ui.interest_list.v1`), 여기는 마지막 답과 보내는 중 표시뿐. 쓰기는 누를 때 한 번만 보내고 저절로 다시 보내지 않는다.
 * 관심은 주문을 내지 않는다 — 수집 대상과 알림 ④ 의 종목일 뿐(쓰기 뒤 알림 피드를 다시 받아 ④ 를 맞춘다).
 */
import { retryTopic } from '../data/client.svelte';
import { fetchInterestList, postInterest, type InterestAsk, type InterestListData } from '../data/interestList';
import { say } from '../glossary';

class InterestList {
  /** 마지막으로 받은 목록(받기 전 null). */
  data = $state<InterestListData | null>(null);
  /** 읽기 · 쓰기 실패 한 줄(거절 코드의 뜻 + 서버 문장). */
  note = $state<string | null>(null);
  /** 보내는 중인 쓰기(같은 것을 두 번 보내지 않게). */
  busy = $state<string | null>(null);
  private loading: Promise<void> | null = null;

  /** 처음 한 번(또는 [다시]) 받는다. */
  load(force = false): Promise<void> {
    if (this.loading && !force) return this.loading;
    this.loading = (async () => {
      const got = await fetchInterestList();
      if (got.ok) {
        this.data = got.value.data;
        this.note = null;
      } else this.note = `관심 목록을 읽지 못함 — ${got.error.message}`;
    })();
    return this.loading;
  }

  /** 쓰기 한 번. 성공하면 서버가 돌려준 목록으로 바꾼다. */
  async send(ask: InterestAsk): Promise<boolean> {
    if (!this.data) await this.load(true);
    const data = this.data;
    if (!data || this.busy !== null) return false;
    this.busy = `${ask.command}:${ask.market}:${'symbol' in ask ? ask.symbol : ''}`;
    const got = await postInterest(data.csrf_token, ask);
    this.busy = null;
    if (!got.ok) {
      const meaning = say('interestRefusal', got.error.code, '');
      this.note = meaning ? `${meaning} — ${got.error.message}` : got.error.message;
      return false;
    }
    this.data = got.value.data;
    this.note = null;
    // 알림 ④ 의 종목이 바뀌었다 — 피드를 서버에서 다시 받는다.
    retryTopic('alertFeedKr');
    retryTopic('alertFeedUs');
    return true;
  }
}

export const interestList = new InterestList();
