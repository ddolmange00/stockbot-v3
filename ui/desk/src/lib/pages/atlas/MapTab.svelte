<script lang="ts">
  /**
   * 시장 지도 서브탭 = 흐름 지도(plan/UI.md §5.7.1 · 2026-10-08 대표님 "지금의 지도 섹터맵을 이거로 대체").
   * 옛 전 종목 캔버스(`MapCanvas`)의 구획은 §5.7.1 "기존 구획 → 새 자리" 표대로 흐름 지도 안으로 옮겼고, 전 종목 한눈 배치는 관계망 서브탭이 가진다.
   */
  import FlowMap from './flow/FlowMap.svelte';
</script>

<FlowMap />
