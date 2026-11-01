<script lang="ts">
  /**
   * 브리핑 › 파생(DESK-1101 §5-3 · 정민님 11-01 시안 A "숫자 여섯 + 미결제 전폭") — K200 옵션 · 야간선물 · VKOSPI 의 정본(매크로에서 옮김, §5-10).
   * 위에서부터: 숫자 여섯(코스피 200 · 야간선물 · VKOSPI · 풋/콜 미결제 전 월물 · 근월물 만기까지 · 근월 최대 미결제 행사가) → 해석(서버 문장 —
   * 시장 방향 `options_read` 한 문장 + 옵션 해석 줄) → 근월물 행사가별 미결제 전폭 · IV 기간구조 · IV 스마일 · 월물 표(`K200OptionsBlock`
   * layout deriv) → VKOSPI · 풋/콜 거래량 20점 추이. 폰 = 숫자 행(PhoneRow) → 해석 → 같은 그림(폰 배치) → 추이.
   * 값 · 판정 · 문장은 서버(`ui.macro_panel.v1` `k200_options` · `ui.market_direction.v1`), 화면은 배치와 단위 표기만(`derivView.ts`).
   */
  import { desk } from '../../data/client.svelte';
  import { cellsById, type MacroCell } from '../../data/macroPanel';
  import { leanTone } from '../../data/marketDirection';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import Sparkline from '../../widgets/Sparkline.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import { krDaySession } from '../../data/marketSession';
  import { derivFacts, derivReading, type DerivFact } from './derivView';
  import K200OptionsBlock from './K200OptionsBlock.svelte';
  import TopicBody from './TopicBody.svelte';

  const topic = $derived(desk.macroPanel);
  const k = $derived(topic.env?.data.k200_options ?? null);
  const md = $derived(desk.marketDirection.env?.data ?? null);
  // 국장 주간 세션 중에는 야간선물 칸을 뺀다(지난밤 값 — 정민님 11-01).
  const daySession = $derived(krDaySession(desk.marketSession.env?.data ?? null));
  const facts = $derived(
    derivFacts(k, md, topic.env ? (cellsById(topic.env.data).get('kr_mkt_vkospi') ?? null) : null).filter((f) => !(daySession && f.id === 'night')),
  );
  const reading = $derived(derivReading(k, md));
  const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  /** 추이 두 줄 — 매크로 패널 칸(VKOSPI · K200 풋/콜 거래량)의 서버 20점. 칸이 없으면 줄도 없다. */
  const trends = $derived.by((): { c: MacroCell; name: string }[] => {
    const byId = topic.env ? cellsById(topic.env.data) : null;
    return [
      { id: 'kr_mkt_vkospi', name: 'VKOSPI' },
      { id: 'kr_opt_k200_put_call', name: '풋/콜 거래량' },
    ].flatMap(({ id, name }) => {
      const c = byId?.get(id);
      return c ? [{ c, name }] : [];
    });
  });
  const trendTip = (c: MacroCell) => `${say('macroSource', c.source, c.source)}${c.date ? ` · 기준 ${c.date}` : ''}${c.previous_date ? ` (앞 점 ${c.previous_date})` : ''}`;
  /** 전 점 대비(서버 `change` · `change_pct`) — 매크로 칸에서 옮긴 값 그대로. 없으면 null. */
  const changeText = (c: MacroCell) =>
    c.change === null ? null : `${c.change > 0 ? '+' : c.change < 0 ? '−' : ''}${n2(Math.abs(c.change))}${c.change_pct === null ? '' : ` (${c.change_pct > 0 ? '+' : ''}${c.change_pct.toFixed(2)}%)`}`;
</script>

{#snippet value(f: DerivFact)}
  {#if f.value === null}
    <Mark reason={f.why ?? '값 없음'} tone="muted" label={f.label} text="없음" />
  {:else}
    <span class="tnum" class:up={f.tone === 'up'} class:down={f.tone === 'down'} class:dim={f.stale !== null}>{f.value}</span>
    {#if f.stale}<Mark reason={f.stale} label={f.label} />{/if}
  {/if}
{/snippet}

{#snippet trendsRow()}
  {#if trends.length}
    <div class="trends">
      {#each trends as { c, name } (c.id)}
        {@const ch = changeText(c)}
        <figure class="trend">
          <figcaption use:tip={trendTip(c)}>
            <span>{name}{#if c.points.length > 0} · 최근 {c.points.length}거래일{/if}</span>
            <span class="tv">
              {#if c.value === null}<Mark reason={c.value_blank_reason ?? '값 없음'} tone="muted" label={name} text="없음" />{:else}<span class="tnum" class:dim={c.stale === true}>{n2(c.value)}</span>{/if}
              {#if ch}<span class="tnum" class:up={(c.change ?? 0) > 0} class:down={(c.change ?? 0) < 0}>전일 대비 {ch}</span>{/if}
            </span>
          </figcaption>
          {#if c.points.length >= 2}
            <Sparkline points={c.points} height={56} label="{name} 최근 {c.points.length}점" />
          {:else}
            <!-- 추이 점이 모자라면 선 대신 짧은 사실 한 줄 — "점 0개" 같은 개수 표기는 올리지 않는다. 서버 사유 문장(원천 · 수집 작업 이름이 섞임)은
                 툴팁(값의 사유)으로만. -->
            <p class="few" use:tip={c.value_blank_reason}>{c.points.length === 1 ? '추이 점 하나 — 선을 그리지 않음' : '수집된 추이 없음'}</p>
          {/if}
        </figure>
      {/each}
    </div>
  {/if}
{/snippet}

<section class="deriv" aria-labelledby="deriv-title">
  <h2 id="deriv-title" class="visually-hidden">파생 — K200 옵션 · 야간선물 · VKOSPI</h2>
  {#if viewport.narrow}
    <!-- 폰(10-27 폰 문법): 숫자 여섯 = 행 하나씩(이름 | 값), 회색 줄 = 기준 · 순위 · 최종거래일. -->
    <section class="psec" aria-label="파생 숫자">
      <PhoneHead title="파생" aside={k?.session ? `${k.session} 확정` : null} />
      {#each facts as f (f.id)}
        <PhoneRow
          title={f.label}
          line={f.value === null ? f.why : f.sub}
          value={f.value}
          valueTone={f.tone}
          note={f.stale ? '지연' : null}
          label="{f.label} {f.value ?? f.why}"
        />
      {/each}
    </section>
    {#if reading.lead || reading.lines.length}
      <section class="psec" aria-label="옵션 해석">
        <PhoneHead title="해석" />
        {#if reading.lead}<p class="lead"><span class="lw"><i class="dot {leanTone(reading.lead.lean)}" aria-hidden="true"></i>{reading.lead.word ?? ''}</span>{reading.lead.text}</p>{/if}
        {#each reading.lines as line, i (i)}<p class="line">{line}</p>{/each}
      </section>
    {/if}
  {:else}
    <dl class="kpis" style:--n={facts.length}>
      {#each facts as f (f.id)}
        <div class="kpi" use:tip={f.value === null ? null : f.tip}>
          <dt>{f.label}</dt>
          <dd class="v">{@render value(f)}</dd>
          {#if f.value !== null && f.sub}<dd class="s">{f.sub}</dd>{/if}
        </div>
      {/each}
    </dl>
    {#if reading.lead || reading.lines.length}
      <section class="read" aria-label="옵션 해석">
        {#if reading.lead}<p class="lead"><span class="lw"><i class="dot {leanTone(reading.lead.lean)}" aria-hidden="true"></i>{reading.lead.word ?? ''}</span>{reading.lead.text}</p>{/if}
        {#if reading.lines.length}
          <ul class="lines">
            {#each reading.lines as line, i (i)}<li>{line}</li>{/each}
          </ul>
        {/if}
      </section>
    {/if}
  {/if}

  <TopicBody state={topic} topic="macroPanel">
    {#snippet skeleton()}<SkLines lines={10} />{/snippet}
    {#snippet children(env)}
      <K200OptionsBlock k={env.data.k200_options} rule={env.data.rules.k200_options ?? null} layout="deriv">
        {#snippet aside()}{@render trendsRow()}{/snippet}
      </K200OptionsBlock>
    {/snippet}
  </TopicBody>
</section>

<style>
  .deriv {
    display: grid;
    gap: 24px;
    min-width: 0;
  }

  /* 숫자 여섯 — 상자 없이 한 줄 격자(이름 위 · 큰 숫자 · 작은 한 줄). 굵기 600, 700 은 쓰지 않는다. */
  .kpis {
    display: grid;
    grid-template-columns: repeat(var(--n, 6), minmax(0, 1fr));
    gap: 16px 24px;
    margin: 0;
    padding-bottom: 16px;
    border-bottom: 1px solid var(--line);
  }

  .kpi {
    display: grid;
    align-content: start;
    gap: 4px;
    min-width: 0;
  }

  .kpi dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .kpi dd {
    margin: 0;
    min-width: 0;
  }

  .v {
    display: flex;
    align-items: baseline;
    gap: 6px;
    font-size: var(--fs-24);
    font-weight: 600;
    line-height: 1.2;
    color: var(--ink);
  }

  .s {
    font-size: var(--fs-13);
    line-height: 1.45;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .dim {
    color: var(--ink3);
  }

  /* 해석 — 앞 문장(판정 말 앞 점만 색) · 그 아래 규칙 문장 줄. */
  .read {
    display: grid;
    gap: 8px;
    max-width: 1200px;
  }

  .lead {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    margin: 0;
    font-size: var(--fs-16);
    line-height: 1.55;
    color: var(--ink);
    word-break: keep-all;
  }

  .lw {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-weight: 600;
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

  .lines {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .lines li,
  .line {
    font-size: var(--fs-14);
    line-height: 1.55;
    color: var(--ink2);
    word-break: keep-all;
    overflow-wrap: anywhere;
  }

  .line {
    margin: 8px 0 0;
  }

  /* 추이 두 줄 — 나란히(폰은 위아래). */
  .trends {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px 32px;
  }

  .trend {
    margin: 0;
    min-width: 0;
    color: var(--ink2);
  }

  .trend figcaption {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 12px;
    margin-bottom: 6px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .tv {
    display: inline-flex;
    align-items: baseline;
    gap: 10px;
  }

  .tv > .tnum:first-child {
    color: var(--ink);
  }

  .trend .few {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .psec + .psec {
    margin-top: 8px;
  }

  @media (max-width: 1280px) {
    .kpis {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }

  @media (max-width: 760px) {
    .trends {
      grid-template-columns: minmax(0, 1fr);
    }
    .lead {
      font-size: var(--fs-15);
    }
  }
</style>
