<script lang="ts">
  /**
   * R 새로 올라온 후보(v2 장중, V2BriefLive) — 셸 알림 센터와 같은 원천(`ui.alert_feed.v1`, 시장마다 — 러너 기록에서 서버 계산)의
   * 후보 단계 묶음 중 '올라온' 종류만: 후보 진입 무장 · 워치에 오름 · 오늘 후보로 승급. 최신 먼저, 시각은 서버 `last_at`.
   * 줄 글 = 서버 문장(`text`) 그대로.
   */
  import { desk } from '../../../data/client.svelte';
  import type { AlertGroup } from '../../../data/alertFeed';
  import { kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { analysisPath } from '../../../nav';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { V2_ZONES } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import Zone from '../Zone.svelte';

  let { market }: { market: BriefMarket } = $props();

  const topic = $derived(market === 'KR' ? desk.alertFeedKr : desk.alertFeedUs);
  const topicId = $derived(market === 'KR' ? 'alertFeedKr' : 'alertFeedUs');
  const RISE: readonly string[] = ['CANDIDATE_ARMED', 'LIST_WATCH_ADDED', 'LIST_PROMOTED'];
  const rows = (groups: readonly AlertGroup[]) =>
    groups
      .filter((g) => g.tier_code === 'CANDIDATE' && RISE.includes(g.kind))
      .sort((a, b) => Date.parse(b.last_at ?? '') - Date.parse(a.last_at ?? ''))
      .slice(0, 8);
  const meta = $derived.by(() => {
    const d = topic.env?.data;
    if (!d) return V2_ZONES.R.model;
    return { tone: 'muted' as const, text: `최근 ${d.window_days}일 · 최신 먼저`, tip: d.blank_reason ?? '알림 센터 후보 단계(서버 계산)' };
  });
</script>

<Zone id="R" title={V2_ZONES.R.title} {meta}>
  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<SkLines lines={4} />{/snippet}
    {#snippet children(env)}
      {@const list = rows(env.data.groups)}
      {#if list.length === 0}
        <p class="tv-mut">{env.data.blank_reason ?? '올라온 후보 없음'}</p>
      {:else}
        {#each list as g (g.key)}
          {@const r = g.members[0]}
          <div class="row">
            <span class="t tnum" use:tip={g.last_at ? kstStamp(g.last_at, now.ms) : null}>{g.last_at ? kstStamp(g.last_at, now.ms).replace(/:\d\d$/, '') : '—'}</span>
            {#if r?.symbol}<button type="button" class="nm" onclick={() => router.navigate(analysisPath(market, r.symbol!))}>{r.name ?? r.symbol}</button>{:else}<span class="nm">{r?.name ?? '—'}</span>{/if}
            <span class="s" use:tip={r?.detail ?? null}>{say('alertKind', g.kind, g.kind)}{r?.strategy ? ` · ${say('strategy', r.strategy, r.strategy)}` : ''}{g.count > 1 ? ` · ${g.count}건` : ''}</span>
          </div>
        {/each}
      {/if}
    {/snippet}
  </TopicBody>
</Zone>

<style>
  .row {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr) auto;
    gap: 10px;
    align-items: baseline;
    font-size: var(--fs-14);
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
  }

  .t {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .nm {
    font: inherit;
    font-weight: 600;
    text-align: left;
    color: inherit;
    background: none;
    border: 0;
    padding: 0;
    cursor: pointer;
  }

  .nm:hover {
    color: var(--pt);
  }

  .s {
    font-size: var(--fs-13);
    color: var(--ink2);
    text-align: right;
  }
</style>
