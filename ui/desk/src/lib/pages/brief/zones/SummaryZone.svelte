<script lang="ts">
  /**
   * I 세션 요약 — ui.briefing.v1 `session_summary`: 시장 논지 · 미장 영향 · 수급 요약(원문, 3줄까지) + "AI 보조 해설 · 모델 · 생성 시각".
   * 상태는 서버 판정 그대로(STALE = 해석 날짜 < 브리핑 기준일, D1) — STALE 칩 + 흐리게, MISSING 이면 사유 원문. "원문 보기" = 세션 리포트 탭.
   */
  import { desk } from '../../../data/client.svelte';
  import { kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import Skeleton from '../../../widgets/state/Skeleton.svelte';
  import StaleChip from '../../../widgets/state/StaleChip.svelte';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import { stateLine, type ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { folded, ontoggle }: { folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'I';
  const topic = $derived(desk.briefing);
  const summary = $derived(topic.env?.data.session_summary ?? null);

  /** 칸 머리 = 서버 판정 `status`(LIVE·STALE·MISSING, 판정할 날짜가 없으면 null) + 해석 날짜, 툴팁 = 구획 상태(§15 state) 원문과 사유. */
  const meta = $derived.by((): ZoneLine | string => {
    if (!summary) return zoneMeta(ZONES[ID]);
    const tone = summary.status === 'LIVE' ? 'ok' : summary.status === 'STALE' ? 'warn' : 'muted';
    const text = `${summary.status ?? '판정 없음'}${summary.ai?.kst_date ? ` · 해석 ${summary.ai.kst_date}` : ''}`;
    const tip = [text, summary.state ? stateLine(summary.state, now.ms).tip : null, summary.blank_reason].filter((x): x is string => !!x).join(' · ');
    return { tone, text, tip };
  });
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle} action={{ href: '/brief/reports', label: '원문 보기 →' }}>
  <div class="stack">
    <TopicBody state={topic} topic="briefing">
      {#snippet skeleton()}
        <SkLines lines={3} />
        <p class="line"><span class="ai">AI 보조 해설</span><span>모델</span><Skeleton width="72px" height="12px" /><span>생성</span><Skeleton width="64px" height="12px" /></p>
      {/snippet}
      {#snippet children(env)}
        {@const s = env.data.session_summary}
        {#if s.status === 'MISSING' || (s.market_thesis === null && s.us_impact_on_kr === null && s.flow_summary === null)}
          <div class="text"><Blank reason={s.blank_reason} compact /></div>
        {:else}
          <div class="text" class:dim={s.status === 'STALE'}>
            {#if s.market_thesis}<p use:tip={s.market_thesis}>{s.market_thesis}</p>{/if}
            {#if s.us_impact_on_kr}<p use:tip={s.us_impact_on_kr}>{s.us_impact_on_kr}</p>{/if}
            {#if s.flow_summary}<p use:tip={s.flow_summary}>{s.flow_summary}</p>{/if}
          </div>
        {/if}
        <p class="line">
          <span class="ai">AI 보조 해설</span>
          <span>모델 <span class="mono">{s.ai?.model ?? '—'}</span></span>
          <span>생성 <span class="tnum">{s.ai?.generated_at ? kstStamp(s.ai.generated_at, now.ms) : '—'}</span></span>
          {#if s.status === 'STALE'}<StaleChip asOf={s.ai?.generated_at ?? null} />{/if}
        </p>
      {/snippet}
    </TopicBody>
  </div>
</Zone>

<style>
  .stack {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  /* 골격(문단 3줄)과 같은 높이 — 줄마다 한 줄로 자르고 전문은 툴팁. */
  .text {
    display: grid;
    align-content: start;
    height: calc(var(--line-row-h) * 3);
    overflow: hidden;
  }

  .text p {
    height: var(--line-row-h);
    line-height: var(--line-row-h);
    font-size: var(--fs-14);
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .text.dim p {
    color: var(--ink3);
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    min-height: var(--kv-row-h);
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .ai {
    font-size: var(--fs-12);
    color: var(--ink2);
    background: var(--s2);
    border-radius: var(--r-chip);
    padding: 2px 6px;
  }
</style>
