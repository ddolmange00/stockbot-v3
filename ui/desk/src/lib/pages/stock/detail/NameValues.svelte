<script lang="ts">
  /**
   * 이름–값 줄(시안 A `facts`) — 한 열 또는 두 열 격자, 줄 사이는 가는 선. 값이 없으면 그 까닭(서버 사유)을 회색 글자로 값 자리에.
   * 숫자 값만 고정폭(한글 문장 값에 고정폭을 걸면 자간이 벌어진다). 폰 시트(좁은 칸)에서는 두 열도 한 열로 접힌다.
   */
  import { tip } from '../../../shell/tooltip.svelte';
  import type { Fact } from '../../../widgets/FactList.svelte';

  let { facts, cols = 1, label = null }: { facts: readonly Fact[]; cols?: 1 | 2; label?: string | null } = $props();
  const isNum = (v: string) => /^[−+\-$]?[\d,.]+(%p?|R|주|원| USD)?(\s·\s.*)?$/.test(v.trim());
</script>

{#if facts.length}
  <dl class="nv" class:c2={cols === 2} aria-label={label}>
    {#each facts as f, i (i)}
      <div use:tip={f.hint ?? null}>
        <dt>{f.label}</dt>
        {#if f.value !== null}<dd class:tnum={isNum(f.value)} class:up={f.tone === 'up'} class:down={f.tone === 'down'}>{f.value}</dd>{:else}<dd class="why">{f.why ?? '—'}</dd>{/if}
      </div>
    {/each}
  </dl>
{/if}

<style>
  .nv {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    column-gap: 24px;
    margin: 0;
    min-width: 0;
  }

  .nv.c2 {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .nv > div {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 12px;
    min-width: 0;
    padding: 4px 0;
    border-top: 1px solid var(--line);
  }

  dt {
    flex: none;
    max-width: 55%;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  dd {
    margin: 0;
    min-width: 0;
    font-size: var(--fs-14);
    color: var(--ink);
    text-align: right;
    overflow-wrap: anywhere;
  }

  dd.tnum {
    font-family: var(--f-mono);
  }

  dd.up {
    color: var(--up);
  }

  dd.down {
    color: var(--down);
  }

  dd.why {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  @container stock-detail (max-width: 440px) {
    .nv.c2 {
      grid-template-columns: minmax(0, 1fr);
    }

    .nv > div {
      padding: 8px 0;
    }

    dt,
    dd {
      font-size: var(--fs-15);
    }

    dd.why {
      font-size: var(--fs-13);
    }
  }
</style>
