<script lang="ts">
  /**
   * 계약 공백 — 백엔드가 아직 만들지 않는 값(생산자 없음 · 계약 이전 서버). 정민님 2026-10-13 04:1x: 원천이 없는 항목은 메인 화면에
   * 명시하지 않는다 — 그리지 않고 시스템 › 계약 공백 목록(`shell/gaps.svelte.ts`)에 등록만 한다. 값이 생기면 화면이 그 값을 그리고
   * 이 부품을 더는 부르지 않으므로 목록에서도 빠진다(새 세션부터). `compact` 는 예전 호출과 맞추려고 받기만 한다.
   */
  import { untrack } from 'svelte';
  import { contractGaps } from '../../shell/gaps.svelte';

  let { field, reason }: { field: string; reason: string; compact?: boolean } = $props();

  $effect(() => {
    const [f, r] = [field, reason];
    // 목록 상태를 읽고 쓰는 등록은 이 효과의 의존에 넣지 않는다(무한 갱신 방지).
    untrack(() => contractGaps.register(f, r));
  });
</script>
