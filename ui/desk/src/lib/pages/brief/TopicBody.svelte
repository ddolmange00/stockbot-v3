<script lang="ts" generics="E">
  /**
   * 주제 한 개를 칸 몸통으로 — 값이 있으면 값(갱신 실패면 위에 오류 한 줄 + 마지막 값 그대로), 값 없이 실패면 오류 + [다시 시도],
   * 그 밖(받는 중·아직 요구 전)은 최종 모양의 골격(§4.6). 값을 0·빈칸으로 바꾸지 않는다.
   * 실패 뒤 다시 받는 중(`loading` + `lastError`)에도 오류를 그대로 둔다 — 재시도마다 오류 줄이 깜빡이지 않게.
   */
  import type { Snippet } from 'svelte';
  import { retryTopic } from '../../data/client.svelte';
  import { currentError, type TopicId, type TopicState } from '../../data/protocol';
  import ErrorState from '../../widgets/state/ErrorState.svelte';

  let {
    state,
    topic,
    skeleton,
    children,
  }: {
    state: TopicState<E>;
    topic: TopicId;
    skeleton: Snippet;
    children: Snippet<[E]>;
  } = $props();

  const error = $derived(currentError(state));
  const retryAt = $derived(state.kind === 'error' ? state.retryAt : null);
  const pending = $derived(state.kind === 'loading');
</script>

{#if state.env !== null}
  {#if error}
    <div class="refresh-err"><ErrorState {error} {retryAt} {pending} onretry={() => retryTopic(topic)} compact /></div>
  {/if}
  {@render children(state.env)}
{:else if error}
  <ErrorState {error} {retryAt} {pending} onretry={() => retryTopic(topic)} />
{:else}
  {@render skeleton()}
{/if}

<style>
  .refresh-err {
    margin-bottom: 8px;
  }
</style>
