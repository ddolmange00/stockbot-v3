<script lang="ts" module>
  export interface Fact {
    label: string;
    /** 화면 말로 만든 값 — null 이면 `why` 를 값 자리에. */
    value: string | null;
    /** 값이 없는 까닭(서버 사유 문장). */
    why?: string | null;
    /** 등락 색 — 등락이 아닌 값은 없음. */
    tone?: 'up' | 'down' | null;
    /** 툴팁(출처 · 기준 · 시각). */
    hint?: string | null;
  }
</script>

<script lang="ts">
  /**
   * 시트 · 세부 화면의 이름–값 줄(폰 한 항목 한 생각의 "눌러서 보는 쪽", `PhoneRow` 짝). 왼쪽 이름, 오른쪽 값 — 값이 없으면 그 까닭을
   * 회색 글자로 값 자리에(모름 · 빈칸으로 바꾸지 않는다). 줄마다 툴팁이 필요하면 `tip`(손가락 = 누르면 열림).
   */
  import { tip } from '../shell/tooltip.svelte';

  let { facts, label = null }: { facts: readonly Fact[]; label?: string | null } = $props();
</script>

<dl class="facts" aria-label={label}>
  {#each facts as f, i (i)}
    <div class="fact" use:tip={f.hint ?? null}>
      <dt>{f.label}</dt>
      {#if f.value !== null}
        <dd class="tnum" class:up={f.tone === 'up'} class:down={f.tone === 'down'}>{f.value}</dd>
      {:else}
        <dd class="why">{f.why ?? '서버가 값도 사유도 보내지 않음'}</dd>
      {/if}
    </div>
  {/each}
</dl>

<style>
  .facts {
    margin: 0;
  }

  .fact {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 16px;
    min-height: 48px;
    padding: 12px 0;
    border-top: 1px solid var(--line);
    box-sizing: border-box;
  }

  /* 이름은 줄지 않고(절반까지) 값이 남은 폭을 쓴다 — 긴 값은 값 칸 안에서 줄을 바꾼다. */
  dt {
    flex: none;
    max-width: 50%;
    font-size: 15px;
    color: var(--ink2);
  }

  dd {
    margin: 0;
    flex: 1 1 0;
    min-width: 0;
    font-size: 16px;
    font-weight: 600;
    text-align: right;
    overflow-wrap: anywhere;
  }

  dd.why {
    font-size: 14px;
    font-weight: 400;
    color: var(--ink3);
  }

  dd.up {
    color: var(--up);
  }

  dd.down {
    color: var(--down);
  }
</style>
