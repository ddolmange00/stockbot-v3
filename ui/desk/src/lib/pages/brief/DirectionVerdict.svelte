<script lang="ts">
  /**
   * 시장 방향 판정(정민님 2026-10-27 "그래서 시장방향이 뭔데 알수가없다" → 시안 V2) — 반원 게이지 + 판정 한 마디 + 한 줄, 장전이면 코스피
   * 장전 예상. 판정 · 기울기 · 문장은 서버 `ui.market_direction.v1` 그대로(화면은 각도를 좌표로 옮길 뿐). 2026-11-01 시안 A 부터 AI 시장
   * 판독이 아직 없을 때 그 자리에 선다(ReadZone) — 근거 격자는 방향 근거 구획(DirectionZone). 그 자리에서 AI 판정처럼 보이지 않게
   * 게이지 위에 '규칙 판정'과 서버가 센 근거 수(우호 · 중립 · 경계)를 밝힌다(11-03 정민님 — "중립" 게이지가 AI 판독 자리에서 AI 말처럼 읽힘).
   */
  import { desk } from '../../data/client.svelte';
  import { krPreopen } from '../../data/market_context';
  import { directionOf, gauge } from '../../data/marketDirection';
  import { pct } from '../../format';
  import type { BriefMarket } from '../../router.svelte';
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import type { BriefPhase } from './phase';

  let { market, phase }: { market: BriefMarket; phase: BriefPhase } = $props();

  const topic = $derived(desk.marketDirection);
  const m = $derived(directionOf(topic.env?.data ?? null, market));
  const g = $derived(m ? gauge(m) : null);
  const mc = $derived(desk.marketContext.env?.data ?? null);
  const pre = $derived(market === 'KR' && phase === 'pre' && mc ? krPreopen(mc, 'kospi') : null);

  // 반원 게이지(180° = 왼쪽 경계, 0° = 오른쪽 우호) — 각도는 서버 점수에서(gauge()), 여기서는 좌표로만 옮긴다.
  const CX = 120;
  const CY = 118;
  const R = 96;
  const xy = (deg: number, r = R) => {
    const t = (deg * Math.PI) / 180;
    return { x: +(CX + r * Math.cos(t)).toFixed(2), y: +(CY - r * Math.sin(t)).toFixed(2) };
  };
  const at = (deg: number, r = R) => {
    const p = xy(deg, r);
    return `${p.x} ${p.y}`;
  };
  const needle = $derived(g ? xy(g.needle, R - 24) : null);
  const arc = (from: number, to: number) => `M ${at(from)} A ${R} ${R} 0 0 1 ${at(to)}`;
</script>

{#if m && g}
  <div class="gauge">
    <span class="src">규칙 판정 · 방향 근거 우호 {m.counts.FAVORABLE} · 중립 {m.counts.NEUTRAL} · 경계 {m.counts.CAUTION} — AI 판독 아님</span>
    <svg viewBox="0 0 240 132" role="img" aria-label="규칙 판정 시장 방향 {m.verdict_word} — 우호 {m.counts.FAVORABLE} · 중립 {m.counts.NEUTRAL} · 경계 {m.counts.CAUTION}">
      <path class="band warn" d={arc(180, g.leftEdge + 1.5)} />
      <path class="band mid" d={arc(g.leftEdge - 1.5, g.rightEdge + 1.5)} />
      <path class="band ok" d={arc(g.rightEdge - 1.5, 0)} />
      {#if needle}<line class="needle" x1={CX} y1={CY} x2={needle.x} y2={needle.y} />{/if}
      <circle class="hub" cx={CX} cy={CY} r="6" />
      <text x="22" y="131" class="lab warn">경계</text>
      <text x={CX} y="12" class="lab" text-anchor="middle">중립</text>
      <text x="218" y="131" class="lab ok" text-anchor="end">우호</text>
    </svg>
    <span class="verdict">{m.verdict_word}</span>
    <span class="sentence">{m.sentence}</span>
  </div>
{:else if m}
  <!-- 판정 없음(근거가 3개 미만) — 사유 그대로. -->
  <p class="none">{m.verdict_blank_reason ?? '판정 없음'}</p>
{:else if topic.kind === 'error'}
  <p class="none">{topic.error.message}</p>
{:else}
  <LoadingNote label="시장 방향" />
{/if}
{#if pre && pre.change.value !== null}
  <p class="pre">장전 예상 코스피 <b class="tnum" class:up={pre.change.value > 0} class:down={pre.change.value < 0}>{pct(pre.change.value)}</b> · 예상 상승 {pre.adv ?? '—'} · 하락 {pre.dec ?? '—'}</p>
{/if}

<style>
  .gauge {
    display: grid;
    justify-items: center;
    gap: 2px;
    padding: 4px 0 12px;
  }

  /* 출처 한 줄 — 규칙 판정임을 게이지 위에(AI 판독 자리에 서므로). */
  .src {
    font-size: var(--fs-12);
    line-height: 1.4;
    color: var(--ink3);
    text-align: center;
    word-break: keep-all;
  }

  .gauge svg {
    width: min(100%, 240px);
    height: auto;
  }

  .band {
    fill: none;
    stroke-width: 16;
  }

  .band.warn {
    stroke: color-mix(in oklch, var(--warn) 40%, var(--bg));
  }

  .band.mid {
    stroke: var(--s3);
  }

  .band.ok {
    stroke: color-mix(in oklch, var(--ok) 40%, var(--bg));
  }

  .needle {
    stroke: var(--ink);
    stroke-width: 3;
    stroke-linecap: round;
  }

  .hub {
    fill: var(--ink);
  }

  .lab {
    font-size: 12px;
    font-weight: 600;
    fill: var(--ink3);
  }

  .lab.warn {
    fill: var(--warn);
  }

  .lab.ok {
    fill: var(--ink2);
  }

  .verdict {
    font-size: var(--fs-24);
    font-weight: 700;
    color: var(--ink);
  }

  .sentence {
    max-width: 36ch;
    text-align: center;
    font-size: var(--fs-15);
    line-height: 1.4;
    color: var(--ink2);
    text-wrap: balance;
    word-break: keep-all;
  }

  .none,
  .pre {
    margin: 0 0 10px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .pre b {
    font-weight: 600;
    color: var(--ink);
  }

  .pre .up {
    color: var(--up);
  }

  .pre .down {
    color: var(--down);
  }
</style>
