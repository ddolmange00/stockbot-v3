<script lang="ts">
  /**
   * I 세션 요약(보드 맨 위) — ui.briefing.v1 `session_summary`: 시장 논지 · 미장 영향 · 수급 · 유의점을 이름 붙은 문단으로, 원문
   * 전문(자르지 않는다 — 2026-09-24 대표님 "제일 중요한 요약이 너무 밑에 가있고 심지어 내용도 짤려있다") + "AI 보조 해설 · 모델 · 생성 시각".
   * 상태는 서버 판정 그대로(STALE = 해석 날짜 < 브리핑 기준일, D1) — STALE 칩 + 흐리게, MISSING 이면 사유 원문. "원문 보기" = 세션 리포트 탭.
   */
  import { desk } from '../../../data/client.svelte';
  import { kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import Skeleton from '../../../widgets/state/Skeleton.svelte';
  import StaleChip from '../../../widgets/state/StaleChip.svelte';
  import { say } from '../../../glossary';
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
    const text = `${say('status', summary.status, '판정 없음')}${summary.ai?.kst_date ? ` · 해석 ${summary.ai.kst_date}` : ''}`;
    const tip = [text, summary.state ? stateLine(summary.state, now.ms).tip : null, summary.blank_reason].filter((x): x is string => !!x).join(' · ');
    return { tone, text, tip };
  });
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle} action={{ href: '/brief/reports', label: '원문 보기 →' }}>
  <TopicBody state={topic} topic="briefing">
    {#snippet skeleton()}
      <SkLines lines={4} />
      <p class="by"><span class="ai">AI 보조 해설</span><Skeleton width="72px" height="12px" /><Skeleton width="64px" height="12px" /></p>
    {/snippet}
    {#snippet children(env)}
      {@const s = env.data.session_summary}
      {#if s.status === 'MISSING' || (s.market_thesis === null && s.us_impact_on_kr === null && s.flow_summary === null && s.caveats === null)}
        <Blank reason={s.blank_reason} />
      {:else}
        <dl class="brief" class:dim={s.status === 'STALE'}>
          {#each [['시장 논지', s.market_thesis, 'lead'], ['미장 영향', s.us_impact_on_kr, ''], ['수급', s.flow_summary, ''], ['유의점', s.caveats, 'note']] as [label, text, tone] (label)}
            {#if text}
              <div class="para {tone}"><dt>{label}</dt><dd>{text}</dd></div>
            {/if}
          {/each}
        </dl>
      {/if}
      <p class="by">
        <span class="ai">AI 보조 해설</span>
        <span class="mono">{s.ai?.model ?? '모델 미상'}</span>
        <span class="tnum">{s.ai?.generated_at ? `${kstStamp(s.ai.generated_at, now.ms)} 생성` : '생성 시각 미상'}</span>
        {#if s.status === 'STALE'}<StaleChip asOf={s.ai?.generated_at ?? null} />{/if}
      </p>
    {/snippet}
  </TopicBody>
</Zone>

<style>
  /* 칸 폭을 다 쓴다(글 폭을 묶으면 오른쪽이 반쯤 빈다 — 2026-09-24 대표님). */
  .brief {
    display: grid;
    gap: 14px;
    margin: 0;
  }

  .para {
    display: grid;
    grid-template-columns: 76px minmax(0, 1fr);
    column-gap: 20px;
    align-items: baseline;
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
    white-space: nowrap;
  }

  dd {
    margin: 0;
    font-size: var(--fs-16);
    line-height: 1.7;
    color: var(--ink2);
    text-wrap: pretty;
  }

  .lead dd {
    font-size: var(--fs-20);
    line-height: 1.6;
    font-weight: 500;
    letter-spacing: -0.012em;
    color: var(--ink);
  }

  .note dd {
    font-size: var(--fs-14);
    color: var(--ink3);
  }

  .brief.dim dd {
    color: var(--ink3);
  }

  .by {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    margin-top: 20px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ai {
    font: 500 11px / 1 var(--f-mono);
    letter-spacing: 0.14em;
    color: var(--ink2);
    border: 1px solid var(--line2);
    border-radius: 999px;
    padding: 4px 9px;
  }

  @media (max-width: 760px) {
    .para {
      grid-template-columns: minmax(0, 1fr);
      row-gap: 4px;
    }

    .lead dd {
      font-size: var(--fs-18);
    }
  }
</style>
