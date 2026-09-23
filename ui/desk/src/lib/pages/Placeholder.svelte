<script lang="ts">
  /**
   * 서브탭 자리표시 — 이 서브탭의 질문, 명세(§5)의 영역 배치(12열 폭 그대로), 연결 단계(§13).
   * 값·수치를 만들지 않는다: 영역 칸에는 명세 문구만 있고, 데이터 칸은 연결될 조회 모델 이름이다.
   */
  import ContractGap from '../widgets/state/ContractGap.svelte';
  import Unsupported from '../widgets/state/Unsupported.svelte';
  import { STAGES } from './stages';
  import type { SubtabSpec, ZoneSpec } from './types';

  let { spec, pageQuestion }: { spec: SubtabSpec; pageQuestion: string } = $props();

  const stage = $derived(STAGES[spec.stage]);

  /** 중간 폭(761–1279px)에서는 두 칸까지만 나란히: 6/12 이상은 전폭, 그 아래는 반폭. */
  function spanMd(z: ZoneSpec): number {
    const w = z.width ?? 12;
    return w >= 6 ? 12 : 6;
  }
</script>

<div class="ph">
  <div class="intro">
    {#if spec.question}
      <p class="q"><span class="k">이 서브탭의 질문</span><span class="v">{spec.question}</span></p>
    {:else}
      <p class="q"><span class="k">페이지 질문</span><span class="v">{pageQuestion}</span></p>
    {/if}
    {#if spec.summary}<p class="sum">{spec.summary}</p>{/if}
    <p class="stage">
      <span class="chip">단계 {spec.stage}에서 연결</span>
      <span class="scope">{stage.scope}</span>
      <span class="done">완료 조건 · {stage.done}</span>
    </p>
  </div>

  {#if spec.header}
    <section class="zone header-zone" aria-label="고정 머리 {spec.header.name}">
      {@render zoneBody(spec.header)}
    </section>
  {/if}

  <ol class="zones" aria-label="계획된 영역 (plan/UI.md §5)">
    {#each spec.zones as z (z.id ?? z.name)}
      {@const focused = spec.focus ? spec.focus.includes(z.id ?? '') : true}
      <li
        class="zone"
        class:dim={!focused}
        style:--span-lg={z.width ?? 12}
        style:--span-md={spanMd(z)}
        aria-current={spec.focus && focused ? 'true' : undefined}
      >
        {@render zoneBody(z)}
      </li>
    {/each}
  </ol>

  {#if spec.unsupported?.length || spec.gaps?.length || spec.notes?.length}
    <div class="extra">
      {#each spec.unsupported ?? [] as u (u.reason)}
        <Unsupported market={u.market} reason={u.reason} />
      {/each}
      {#each spec.gaps ?? [] as g (g.field)}
        <ContractGap field={g.field} reason={g.reason} />
      {/each}
      {#if spec.notes?.length}
        <ul class="notes">
          {#each spec.notes as n (n)}<li>{n}</li>{/each}
        </ul>
      {/if}
    </div>
  {/if}
</div>

{#snippet zoneBody(z: ZoneSpec)}
  <div class="z-top">
    {#if z.id}<span class="z-id mono">{z.id}</span>{/if}
    <span class="z-name">{z.name}</span>
    {#if z.kind || z.width}
      <span class="z-meta">{[z.kind, z.width ? `${z.width}/12` : null].filter(Boolean).join(' · ')}</span>
    {/if}
  </div>
  <p class="z-content">{z.content}</p>
  {#if z.data || z.popup}
    <dl class="z-facts">
      {#if z.data}<div><dt>데이터</dt><dd class="mono-ish">{z.data}</dd></div>{/if}
      {#if z.popup}<div><dt>누르면</dt><dd>{z.popup}</dd></div>{/if}
    </dl>
  {/if}
{/snippet}

<style>
  .ph {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--sp-24);
    min-width: 0;
  }

  .intro {
    display: grid;
    gap: var(--sp-8);
    max-width: 96ch;
  }

  .q {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
  }

  .q .k {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .q .v {
    font-size: var(--fs-18);
    color: var(--ink);
    font-weight: 500;
  }

  .sum {
    color: var(--ink2);
  }

  .stage {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .chip {
    flex: none;
    font: 500 var(--fs-12) / 1 var(--f-sans);
    color: var(--accent);
    background: var(--accent-soft);
    border-radius: var(--r-chip);
    padding: 5px 8px;
  }

  .done {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .zones {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    gap: var(--gutter);
  }

  /* 열 폭 규칙은 영역 격자(.zones) 안의 칸에만 — 고정 머리(.header-zone)는 .ph 의 한 줄 전체다. */
  .zones > .zone {
    grid-column: span var(--span-lg);
  }

  .zone {
    display: grid;
    align-content: start;
    gap: var(--sp-8);
    min-width: 0;
    min-height: 120px;
    padding: 12px;
    background: var(--s1);
    border: 1px solid var(--line);
    border-radius: var(--r-panel);
  }

  .header-zone {
    min-height: 0;
  }

  .zone.dim {
    background: transparent;
  }

  .zone.dim .z-name,
  .zone.dim .z-content {
    color: var(--ink3);
  }

  .z-top {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 8px;
  }

  .z-id {
    font-size: var(--fs-12);
    color: var(--accent);
  }

  .z-name {
    font-weight: 600;
    font-size: var(--fs-15);
    color: var(--ink);
  }

  .z-meta {
    margin-left: auto;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .z-content {
    font-size: var(--fs-14);
    color: var(--ink2);
    line-height: 1.55;
  }

  .z-facts {
    display: grid;
    gap: 4px;
    margin: 0;
    font-size: var(--fs-13);
  }

  .z-facts div {
    display: grid;
    grid-template-columns: 48px minmax(0, 1fr);
    gap: 8px;
  }

  .z-facts dt {
    color: var(--ink3);
  }

  .z-facts dd {
    margin: 0;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .mono-ish {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    line-height: 1.6;
  }

  .extra {
    display: grid;
    justify-items: start;
    gap: var(--sp-8);
  }

  .notes {
    display: grid;
    gap: 4px;
    font-size: var(--fs-14);
    color: var(--ink2);
    max-width: 96ch;
  }

  .notes li {
    padding-left: 12px;
    position: relative;
  }

  .notes li::before {
    content: '·';
    position: absolute;
    left: 2px;
    color: var(--ink3);
  }

  @media (max-width: 1279px) {
    .zones > .zone {
      grid-column: span var(--span-md);
    }
  }

  @media (max-width: 760px) {
    .zones > .zone {
      grid-column: span 12;
    }

    .zone {
      min-height: 0;
    }

    .z-meta {
      margin-left: 0;
    }
  }
</style>
