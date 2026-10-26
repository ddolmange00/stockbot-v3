<script lang="ts">
  /**
   * 러너 섹터 상대강도 막대(섹터 탭 · 정민님 10-19) — 러너 섹터 단면(`rs_runner`, 세대 17)의 순위 섹터를 서버 순서 그대로 가로 막대로:
   * 0 을 가운데 두고 RS(%p) 길이, 값 글자 · 백분위 · 띠(선도 · 후행)는 서버 값. 이 종목의 섹터 줄만 진하게. 막대 길이 = 그 단면 안 최대
   * 절댓값 대비 배치일 뿐(새 점수 아님). 순위 · 띠를 화면이 만들지 않는다.
   * 폰(≤ 760px, 2026-10-26): 섹터 이름은 칸 안에서 접히고(가로로 밀리지 않게), 원천 설명 문장(`block.text` — 러너 등급 절 번호 같은 개발 기록)은
   * [출처] 툴팁으로. 단면 머리 줄(기준 세션 · 없으면 그 까닭)은 그대로.
   */
  import type { RsRunner } from '../../../data/atlas';
  import { tip } from '../../../shell/tooltip.svelte';
  import { bandText, rsText, sectionHead } from '../../atlas/runnerView';
  import { viewport } from '../../../shell/viewport.svelte';

  let { block, mine = null }: { block: RsRunner; /** 이 종목의 섹터(서버 분류 원문 — 단면의 섹터 이름과 같을 때만 강조). */ mine?: string | null } = $props();

  const rows = $derived(block.status === 'READY' && block.section === 'BUILT' ? block.sectors : []);
  const max = $derived(Math.max(0.0001, ...rows.map((r) => Math.abs(r.rs_pct))));
  const phone = $derived(viewport.narrow);
</script>

{#if rows.length}
  <ol class="bars" aria-label="러너 섹터 상대강도">
    {#each rows as r (r.sector)}
      {@const w = (Math.abs(r.rs_pct) / max) * 50}
      <li class:me={mine !== null && r.sector === mine}>
        <span class="rk tnum">{r.rank}</span>
        <span class="nm">{r.sector}</span>
        <span class="trk" aria-hidden="true">
          <span class="zero"></span>
          <span class="bar" style:left="{r.rs_pct < 0 ? 50 - w : 50}%" style:width="{w}%"></span>
        </span>
        <span class="v tnum">{rsText(r.rs_pct)}</span>
        <span class="p tnum">{r.pctile === null ? '—' : r.pctile.toFixed(0)}</span>
        <span class="bd">{bandText(r)}</span>
      </li>
    {/each}
  </ol>
  <p class="cap">{sectionHead(block)} · 막대 = RS(%p) · 숫자 = 백분위</p>
{:else}
  <p class="cap">{sectionHead(block)}</p>
{/if}
{#if block.text && phone}<p class="cap"><span class="src" use:tip={block.text}>출처</span></p>{:else if block.text}<p class="cap">{block.text}</p>{/if}

<style>
  .bars {
    display: grid;
    grid-template-columns: 2ch minmax(6em, max-content) minmax(72px, 1fr) max-content 3ch max-content;
    gap: 0 10px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  li {
    display: contents;
    color: var(--ink2);
  }

  li > span {
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }

  li.me > span {
    color: var(--ink);
    font-weight: 600;
  }

  .rk,
  .v,
  .p {
    text-align: right;
  }

  .rk,
  .p,
  .bd {
    color: var(--ink3);
  }

  .trk {
    position: relative;
    align-self: stretch;
  }

  .zero {
    position: absolute;
    top: 3px;
    bottom: 3px;
    left: 50%;
    width: 1px;
    background: var(--line2);
  }

  .bar {
    position: absolute;
    top: 50%;
    height: 8px;
    transform: translateY(-50%);
    background: var(--ink3);
  }

  li.me .bar {
    background: var(--ink);
  }

  .cap {
    margin: 6px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .src {
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }

  @media (max-width: 760px) {
    .bars {
      grid-template-columns: 2ch minmax(0, 1fr) 56px max-content 3ch max-content;
      gap: 0 8px;
      font-size: 14px;
    }

    li > span {
      padding: 8px 0;
    }

    .nm {
      white-space: normal;
      overflow-wrap: anywhere;
    }

    .cap {
      font-size: 13px;
      line-height: 1.45;
    }

    .src {
      display: inline-flex;
      align-items: center;
      min-height: 44px;
    }
  }
</style>
