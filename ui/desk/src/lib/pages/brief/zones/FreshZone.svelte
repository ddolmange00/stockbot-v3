<script lang="ts">
  /**
   * R 새로 올라온 후보(v2 장중, V2BriefLive) — 셸 알림 센터와 같은 원천(`ui.alert_feed.v1`, 시장마다 — 러너 기록에서 서버 계산)의
   * 후보 단계 묶음 중 '올라온' 종류만: 후보 진입 무장 · 워치에 오름 · 오늘 후보로 승급. 최신 먼저, 시각은 서버 `last_at`.
   * 줄 글 = 서버 문장(`text`) 그대로.
   */
  import { untrack } from 'svelte';
  import { desk, lookupSymbol } from '../../../data/client.svelte';
  import type { AlertGroup } from '../../../data/alertFeed';
  import { kstStamp } from '../../../format';
  import { say, term } from '../../../glossary';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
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
    if (!d) return '';
    return { tone: 'muted' as const, text: `최근 ${d.window_days}일 · 최신 먼저`, tip: d.blank_reason ?? '알림 센터 후보 단계(서버 계산)' };
  });

  // ─── 폰 — 서버가 종목명을 싣지 않은 행(name_blank_reason)은 종목 사전에서 이름을 찾는다(급변 구획과 같은 길, 코드 글자를 이름 자리에 두지 않음) ───
  let looked = $state<Record<string, string>>({});
  const asked = new Set<string>();
  $effect(() => {
    if (!viewport.narrow) return;
    const mk = market;
    for (const g of topic.env ? rows(topic.env.data.groups) : []) {
      const r = g.members[0];
      if (!r?.symbol || r.name || asked.has(`${mk}:${r.symbol}`)) continue;
      const code = r.symbol;
      asked.add(`${mk}:${code}`);
      void lookupSymbol(mk, code).then((res) => {
        const name = res.ref?.name;
        if (name) looked = { ...untrack(() => looked), [`${mk}:${code}`]: name };
      });
    }
  });
  /** 폰 행 이름 — 서버 이름 → 사전 이름 → (둘 다 없으면) 종목 코드. */
  const phoneName = (r: AlertGroup['members'][number] | undefined) =>
    r?.name ?? (r?.symbol ? (looked[`${market}:${r.symbol}`] ?? r.symbol) : '종목 없음');
</script>

<Zone id="R" title={V2_ZONES.R.title} {meta}>
  {#snippet body(brief)}
  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<SkLines lines={4} />{/snippet}
    {#snippet children(env)}
      {@const list = rows(env.data.groups)}
      {#if list.length === 0}
        <p class="tv-mut">{env.data.blank_reason ?? '올라온 후보 없음'}</p>
      {:else if viewport.narrow}
        <!-- 폰(2026-10-26 폰 문법) = 이름 | 시각, 회색 한 줄 = 무엇이 일어났나(종류 · 전략 · 건수). 요약 3행, 시트 8행. 행 → 종목분석. -->
        {#each brief ? list.slice(0, 3) : list as g (g.key)}
          {@const r = g.members[0]}
          {@const nm = phoneName(r)}
          <PhoneRow
            title={nm}
            line={[say('alertKind', g.kind, g.kind), r?.strategy && term('strategy', r.strategy)?.known ? say('strategy', r.strategy) : null, g.count > 1 ? `${g.count}건` : null].filter(Boolean).join(' · ')}
            note={g.last_at ? kstStamp(g.last_at, now.ms).replace(/:\d\d$/, '') : null}
            onopen={r?.symbol ? () => router.navigate(analysisPath(market, r.symbol!)) : undefined}
          />
        {/each}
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
  {/snippet}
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
    font-size: var(--fs-14);
    color: var(--ink2);
    text-align: right;
  }
</style>
