<script lang="ts">
  /**
   * 진행 한 줄 — "불러오는 중 · 3초"(§4.6 + 2026-09-29 대표님 "멈춘 게 아니라 진행 중이라는 걸 알 수 있게").
   * 1초 전에는 아무것도 그리지 않는다(빠른 요청은 골격만). `overlay` 면 골격 위에 겹쳐 그려 레이아웃이 뛰지 않는다.
   * 경과 시간은 `since`(요청 시각) 또는 이 줄이 나타난 시각부터 잰다.
   */
  import { progressText } from '../../data/progress';
  import { now } from '../../now.svelte';

  let {
    label = null,
    verb = '불러오는 중',
    detail = null,
    since = null,
    overlay = false,
    always = false,
  }: {
    label?: string | null;
    verb?: string;
    detail?: string | null;
    since?: number | null;
    overlay?: boolean;
    /** 1초 전에도 동사를 적는다(서버가 생성 중이라고 알려 준 상태). */
    always?: boolean;
  } = $props();

  const mountedAt = Date.now();
  const start = $derived(since ?? mountedAt);
  const text = $derived(progressText({ label, verb, detail, elapsedMs: Math.max(0, now.ms - start), always }));
</script>

{#if text}
  <p class="note tnum" class:overlay role="status"><span class="pulse" aria-hidden="true"></span>{text}</p>
{/if}

<style>
  .note {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .overlay {
    position: absolute;
    z-index: 1;
    top: 0;
    left: 0;
    max-width: 100%;
    padding: 2px 8px 2px 0;
    background: var(--bg);
  }

  .pulse {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ink3);
    animation: pulse 1.2s var(--ease) infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.25;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .pulse {
      animation: none;
    }
  }
</style>
