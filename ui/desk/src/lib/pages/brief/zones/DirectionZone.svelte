<script lang="ts">
  /**
   * K 시장 방향(정민님 2026-10-27 "그래서 시장방향이 뭔데 알수가없다" → 시안 V2 "둘다 브이 투로 가자"): 게이지 + 판정 한 마디 + 한 줄,
   * 근거 2×2 타일 — 판정은 근거와 함께만(정민님 "근거 지표와 함께, 단정 금지"). [전체 보기] = 근거마다 백분위 막대 · 의미 · 읽는 법 ·
   * 원천과 규칙. 판정 · 기울기 · 백분위 · 문장은 서버 `ui.market_direction.v1`(규칙 direction.2026-10-27.2) 그대로 — 화면은 그리기만.
   * 옛 근거 표(지수 띠의 SPY · QQQ · VIX 를 다시 늘어놓던 줄)는 지수 띠 [상세]와 겹쳐 뺐다(정민님 "중벅이잖아").
   */
  import { desk } from '../../../data/client.svelte';
  import { krPreopen } from '../../../data/market_context';
  import { directionOf, evidenceValue, gauge, leanTone, type DirectionEvidence } from '../../../data/marketDirection';
  import { pct } from '../../../format';
  import type { BriefMarket } from '../../../router.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import PhoneTrack from '../../../widgets/PhoneTrack.svelte';
  import LoadingNote from '../../../widgets/state/LoadingNote.svelte';
  import { V2_ZONES } from '../board';
  import type { BriefPhase } from '../phase';
  import Zone from '../Zone.svelte';

  let { market, phase }: { market: BriefMarket; phase: BriefPhase } = $props();

  const topic = $derived(desk.marketDirection);
  const data = $derived(topic.env?.data ?? null);
  const m = $derived(directionOf(data, market));
  const g = $derived(m ? gauge(m) : null);
  const mc = $derived(desk.marketContext.env?.data ?? null);
  const pre = $derived(market === 'KR' && phase === 'pre' && mc ? krPreopen(mc, 'kospi') : null);

  const meta = $derived.by(() => {
    if (!m) return 'ui.market_direction.v1';
    const asOf = m.evidence.map((e) => e.as_of).filter((d): d is string => !!d).sort().at(-1);
    return { tone: 'muted' as const, text: `근거 ${m.evidence.length}${asOf ? ` · ${asOf.slice(5)} 기준` : ''}`, tip: `규칙 ${data?.rule ?? ''} — ${data?.rules.note ?? ''}` };
  });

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
  const tip = $derived(g ? xy(g.needle, R - 24) : null);
  const arc = (from: number, to: number) => `M ${at(from)} A ${R} ${R} 0 0 1 ${at(to)}`;

  const tone = (e: DirectionEvidence) => leanTone(e.lean);
</script>

{#snippet head()}
  {#if m && g}
    <div class="gauge">
      <svg viewBox="0 0 240 132" role="img" aria-label="시장 방향 {m.verdict_word} — 우호 {m.counts.FAVORABLE} · 중립 {m.counts.NEUTRAL} · 경계 {m.counts.CAUTION}">
        <path class="band warn" d={arc(180, g.leftEdge + 1.5)} />
        <path class="band mid" d={arc(g.leftEdge - 1.5, g.rightEdge + 1.5)} />
        <path class="band ok" d={arc(g.rightEdge - 1.5, 0)} />
        {#if tip}<line class="needle" x1={CX} y1={CY} x2={tip.x} y2={tip.y} />{/if}
        <circle class="hub" cx={CX} cy={CY} r="6" />
        <text x="22" y="131" class="lab warn">경계</text>
        <text x={CX} y="12" class="lab" text-anchor="middle">중립</text>
        <text x="218" y="131" class="lab ok" text-anchor="end">우호</text>
      </svg>
      <span class="verdict">{m.verdict_word}</span>
      <span class="sentence">{m.sentence}</span>
    </div>
  {:else if m}
    <!-- 판정 없음(근거가 3개 미만) — 사유 그대로, 근거 타일은 아래에 그대로 그린다. -->
    <p class="none">{m.verdict_blank_reason ?? '판정 없음'}</p>
  {/if}
  {#if pre && pre.change.value !== null}
    <p class="pre">장전 예상 코스피 <b class="tnum" class:up={pre.change.value > 0} class:down={pre.change.value < 0}>{pct(pre.change.value)}</b> · 예상 상승 {pre.adv ?? '—'} · 하락 {pre.dec ?? '—'}</p>
  {/if}
{/snippet}

{#snippet tiles(list: DirectionEvidence[])}
  <div class="tiles" role="group" aria-label="시장 방향 근거">
    {#each list as e (e.key)}
      <div class="tile">
        <span class="tk">{e.label}</span>
        <span class="tv tnum">{evidenceValue(e)}{#if e.unit !== 'WORD' && e.band}<small>{e.band}</small>{/if}</span>
        {#if e.percentile !== null}
          <PhoneTrack pos={e.percentile} label="{e.label} 이력 중 {e.percentile}%" mid={false} />
        {:else if e.meaning}
          <span class="tm">{e.meaning}</span>
        {/if}
        <span class="tf">
          <span class="tp">{e.percentile !== null ? `${e.percentile}%` : ''}</span>
          {#if e.lean_word}<span class="lw"><i class="dot {tone(e)}" aria-hidden="true"></i>{e.lean_word}</span>{/if}
        </span>
      </div>
    {/each}
  </div>
{/snippet}

<Zone id="K" title={phase === 'close' ? '내일 방향 · 근거' : V2_ZONES.K.title} {meta}>
  {#snippet body(brief)}
    {#if !m}
      {#if topic.kind === 'error'}
        <p class="none">{topic.error.message}</p>
      {:else}
        <LoadingNote label="시장 방향" />
      {/if}
    {:else if brief}
      {@render head()}
      {@render tiles(m.evidence.slice(0, 4))}
    {:else}
      {#if !viewport.narrow}{@render head()}{/if}
      <!-- 전체 = 근거마다 백분위 막대 · 의미 · 읽는 법 · 원천(줄을 바꾼다 — 자르지 않음), 끝에 규칙. -->
      <div class="evs">
        {#each m.evidence as e (e.key)}
          <div class="ev">
            <div class="l1">
              <span class="nm">{e.label}</span>
              <span class="vv tnum">{evidenceValue(e)}{#if e.unit !== 'WORD' && e.band}<small>{e.band}</small>{/if}</span>
              {#if e.lean_word}<span class="lw"><i class="dot {tone(e)}" aria-hidden="true"></i>{e.lean_word}</span>{/if}
            </div>
            {#if e.percentile !== null}
              <PhoneTrack pos={e.percentile} label="{e.label} 이력 중 {e.percentile}%" mid={false} />
              <span class="ticks"><span>최저</span><span>지금 {e.percentile}% · {e.window_points}거래일</span><span>최고</span></span>
            {/if}
            <p class="mean">{e.meaning ?? e.meaning_blank_reason}</p>
            <p class="sub">{e.how}</p>
            <p class="sub">{e.source}{e.as_of ? ` · ${e.as_of}` : ''}{e.stale ? ' · 지연' : ''}</p>
          </div>
        {/each}
      </div>
      {#if data}
        <div class="rule">
          <span class="rh">판정 규칙 {data.rule}</span>
          <span>{data.rules.verdict}</span>
          <span>{data.rules.note}</span>
        </div>
      {/if}
    {/if}
  {/snippet}
</Zone>

<style>
  .gauge {
    display: grid;
    justify-items: center;
    gap: 2px;
    padding: 4px 0 12px;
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
    /* 한국어는 어절 단위로 꺾는다(10-27 실화면: "코스 / 피"). */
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

  .tiles {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 1px;
    background: var(--line);
    border-block: 1px solid var(--line);
  }

  .tile {
    display: grid;
    align-content: start;
    gap: 4px;
    min-height: 92px;
    padding: 12px 10px;
    background: var(--bg);
  }

  .tk {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .tv {
    font-size: var(--fs-20);
    font-weight: 700;
    color: var(--ink);
  }

  .tv small,
  .vv small {
    margin-left: 4px;
    font-size: var(--fs-13);
    font-weight: 400;
    color: var(--ink3);
  }

  .tm {
    font-size: var(--fs-12);
    line-height: 1.4;
    color: var(--ink3);
  }

  .tf {
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lw {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--ink3);
  }

  .dot.ok {
    background: var(--ok);
  }

  .dot.warn {
    background: var(--warn);
  }

  .evs {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 320px), 1fr));
    column-gap: var(--sp-24);
  }

  .ev {
    display: grid;
    gap: 5px;
    padding: 12px 0;
    border-bottom: 1px solid var(--line);
  }

  .l1 {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }

  .nm {
    flex: 1;
    min-width: 0;
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .vv {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .ticks {
    display: flex;
    justify-content: space-between;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mean {
    margin: 0;
    font-size: var(--fs-14, 14px);
    color: var(--ink);
  }

  .sub {
    margin: 0;
    font-size: var(--fs-12);
    line-height: 1.45;
    color: var(--ink3);
  }

  .rule {
    display: grid;
    gap: 4px;
    margin-top: 14px;
    padding: 10px 12px;
    border-radius: var(--r-ctl, 8px);
    background: var(--s1);
    font-size: var(--fs-12);
    line-height: 1.5;
    color: var(--ink3);
  }

  .rh {
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }
</style>
