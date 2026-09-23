<script lang="ts">
  /**
   * F 핵심 이벤트 5 — ui.event_radar.v1 `top5`(서버가 고른 순서 그대로 · 시장 선택으로 거름).
   * 행 = 시각·유형·출처 · 제목 · 4단 해석 한 줄(원문 기반 문장만, 빈 칸은 생산자 사유 원문) · 영향 종목 칩.
   * 행 → P-06 · 종목 칩 → P-01 · "전체 이벤트" = 칸 머리 링크. AI 메모(제목 기반)는 4단 밖이라 여기서는 싣지 않는다(P-06·이벤트 탭).
   */
  import { desk } from '../../../data/client.svelte';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import SkFeed from '../../../widgets/skeleton/SkFeed.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import EventLine from '../EventLine.svelte';
  import RowDefects from '../RowDefects.svelte';
  import TopicBody from '../TopicBody.svelte';
  import { generatedLine, sourcesLine, topRows, unknownMarketCount, unknownMarketNote } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'F';
  const topic = $derived(desk.eventRadar);
  const rows = $derived(topic.env ? topRows(topic.env.data.items, topic.env.data.top5, market) : []);
  /** 서버 top5 중 시장 선택으로 빠진 시장 미상 사건(인물 원문 등) — 소리 없이 빼지 않는다(§15 화면 규칙(검수 반영)). */
  const unknown = $derived(topic.env ? unknownMarketNote(unknownMarketCount(topRows(topic.env.data.items, topic.env.data.top5, 'all'), market)) : null);
  /**
   * 칸 머리 = 원천 구획 상태(§15 state — 공시·뉴스·인물·지분·미장) + "핵심 n/5"(5건보다 적으면 그 사실) + 시장 미상 건수.
   * 원천 절이 없으면 봉투 생성 시각.
   */
  const meta = $derived.by(() => {
    const env = topic.env;
    if (!env) return zoneMeta(ZONES[ID]);
    const extra = [`핵심 ${rows.length}/5${rows.length < 5 ? ` — 5건 미만(서버 top5 ${env.data.top5.length}건)` : ''}`, unknown].filter(Boolean).join(' · ');
    return env.data.sources.length ? sourcesLine(env.data.sources, now.ms, extra) : generatedLine(env.generated_at, now.ms, extra);
  });
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle} action={{ href: '/brief/events', label: '전체 이벤트 →' }}>
  <div class="list">
    <TopicBody state={topic} topic="eventRadar">
      {#snippet skeleton()}<SkFeed rows={5} />{/snippet}
      {#snippet children(env)}
        {#if rows.length === 0}
          {#if env.data.blank_reason}
            <Blank reason={env.data.blank_reason} compact />
          {:else}
            <p class="none">핵심 사건 0건 — 서버 top5 {env.data.top5.length}건 중 시장이 맞는 사건 없음</p>
          {/if}
        {:else}
          <ul>
            {#each rows as e, i (i)}
              <li><EventLine event={e} /></li>
            {/each}
          </ul>
        {/if}
        {#if unknown}<p class="none">{unknown}</p>{/if}
        <RowDefects defects={env.data.row_defects} prefixes={['$.data.items']} />
      {/snippet}
    </TopicBody>
  </div>
</Zone>

<style>
  /* 골격(피드 5행)과 같은 높이. */
  .list {
    min-height: calc(var(--feed-row-h) * 5);
  }

  ul {
    display: grid;
  }

  li + li {
    border-top: 1px solid var(--line);
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
