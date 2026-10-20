<script lang="ts">
  /**
   * 오류 — 코드 + 사유 + [다시 시도](§4.6). 자동 재시도는 Worker 가 지수 백오프로, 404 는 재시도하지 않는다.
   */
  import type { FetchError } from '../../data/protocol';
  import { failureHead, failureText } from '../../data/progress';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';

  let {
    error,
    retryAt = null,
    pending = false,
    onretry,
    compact = false,
  }: {
    error: FetchError;
    retryAt?: number | null;
    /** 실패 뒤 다시 받는 중 — 오류는 그대로 두고 "다시 받는 중"을 적는다(깜빡임 없음). */
    pending?: boolean;
    onretry?: () => void;
    compact?: boolean;
  } = $props();

  const code = $derived(failureHead(error));
  /** 원인 코드는 툴팁으로만(화면 글자는 사용자 말). */
  const text = $derived(failureText(error));
  /**
   * 머리말과 문장이 같은 말을 두 번 하는 종류(응답 없음 · 제한 시간 안에 응답이 없음, 정민님 10-20)는 머리말 하나만 — 문장 · 원문은 툴팁.
   * 서버가 사유를 준 HTTP 오류는 그 사유가 사실이라 그대로 둔다.
   */
  const echo = $derived(error.kind === 'timeout' || error.kind === 'network' || error.kind === 'contract' || error.kind === 'parse');
  const detail = $derived(
    [echo ? text : null, error.status !== null ? `HTTP ${error.status}` : null, text !== error.message ? error.message : null, error.path || null].filter(Boolean).join(' · ') || null,
  );
  const wait = $derived(retryAt !== null ? Math.max(0, Math.ceil((retryAt - now.ms) / 1000)) : null);
</script>

<div class="err" class:compact role="status">
  <span class="code" use:tip={detail}>{code}</span>
  {#if !echo}<span class="msg" use:tip={detail}>{text}</span>{/if}
  {#if pending}
    <span class="auto">다시 받는 중…</span>
  {:else if error.retrying && wait !== null}
    <span class="auto tnum">{wait}초 뒤 다시 시도</span>
  {/if}
  {#if onretry}
    <button type="button" class="retry" onclick={onretry}>다시 시도</button>
  {/if}
</div>

<style>
  .err {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    min-width: 0;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .compact {
    font-size: var(--fs-13);
  }

  /* 말줄임 금지 — 좁으면 줄을 바꾼다. */
  .compact .msg {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .code {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink);
  }

  .auto {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .retry {
    flex: none;
    font-size: var(--fs-13);
    color: var(--ink);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 2px 8px;
    background: var(--s1);
    transition: background var(--dur-hover) var(--ease);
  }

  .retry:hover {
    background: var(--s2);
  }
</style>
