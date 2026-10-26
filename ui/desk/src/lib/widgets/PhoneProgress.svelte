<script lang="ts">
  /**
   * 폰 진행 한 줄 — 이름 · 지금 값 위, 가는 막대, 아래 진행 · 목표(10-27 폰 시안 ← Nerve 섹터 막대). 목표 대비 진행(대회 조건 ·
   * 예산 사용)처럼 "얼마나 찼나"가 뜻인 숫자에만 쓴다. 비율은 생산자 값(화면이 새로 계산하지 않는다).
   */
  let {
    title,
    value,
    pct,
    left = null,
    right = null,
    done = false,
    onopen,
  }: {
    title: string;
    /** 지금 값(화면 말). */
    value: string;
    /** 0–100(넘으면 100 으로 그린다). null = 막대 없음. */
    pct: number | null;
    /** 막대 아래 왼쪽 작은 글(진행 · 충족). */
    left?: string | null;
    /** 막대 아래 오른쪽 작은 글(목표). */
    right?: string | null;
    /** 목표를 채웠는지 — 막대를 잉크로. */
    done?: boolean;
    /** 누르면 여는 세부(시트). */
    onopen?: () => void;
  } = $props();
  const w = $derived(pct === null ? null : Math.min(100, Math.max(0, pct)));
</script>

{#snippet body()}
  <span class="l1"><span class="t">{title}</span><span class="v tnum">{value}</span></span>
  {#if w !== null}<span class="bar" role="img" aria-label="{title} 진행 {Math.round(w)}%"><i class:done style:width="{w}%"></i></span>{/if}
  {#if left || right}<span class="l3"><span>{left ?? ''}</span><span class="tnum">{right ?? ''}</span></span>{/if}
{/snippet}

{#if onopen}
  <button type="button" class="ph-pg press" aria-label="{title} 자세히" onclick={onopen}>{@render body()}</button>
{:else}
  <div class="ph-pg">{@render body()}</div>
{/if}

<style>
  .ph-pg {
    display: block;
    width: 100%;
    padding: 12px 0 10px;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: none;
    color: var(--ink);
    font: inherit;
    text-align: left;
  }

  button.ph-pg {
    cursor: pointer;
  }

  .bar {
    display: block;
  }

  .l1,
  .l3 {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 12px;
  }

  .t {
    min-width: 0;
    font-size: 15px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .v {
    flex: 0 0 auto;
    font-size: 16px;
    font-weight: 600;
  }

  .bar {
    height: 6px;
    margin: 8px 0 6px;
    overflow: hidden;
    border-radius: 3px;
    background: var(--s3);
  }

  .bar i {
    display: block;
    height: 100%;
    border-radius: 3px;
    background: var(--ink3);
  }

  .bar i.done {
    background: var(--ink);
  }

  .l3 {
    font-size: 12px;
    color: var(--ink3);
  }
</style>
