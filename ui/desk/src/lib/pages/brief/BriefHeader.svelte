<script lang="ts">
  /**
   * 브리핑 머리줄(§5.1) — [국장 · 미장] 선택(주소 `?m=`, 네 서브탭 공통). 통합은 없다(2026-10-12 정민님 — 시장마다 전용 구성).
   * 주소에 시장이 없으면 백엔드 세션이 한 번 고른다(TodayBoard → router.followSession). 세션 · 기준일 · 기준 · as-of 는 오늘 보드의
   * 세션 요약 이름 옆 한 줄(BriefBasis — 2026-09-27 대표님)로 옮겼다. 캘린더·이벤트·세션 리포트 탭은 제 원천 시각을 제 머리에 둔다.
   */
  import { router, type BriefMarket } from '../../router.svelte';
  import Segmented from '../../widgets/Segmented.svelte';

  const MARKETS: readonly { id: BriefMarket; label: string }[] = [
    { id: 'KR', label: '국장' },
    { id: 'US', label: '미장' },
  ];
</script>

<div class="bh">
  <Segmented label="시장" options={MARKETS} value={router.briefMarket} onchange={(m) => router.setBriefMarket(m)} />
</div>

<style>
  .bh {
    display: flex;
    align-items: center;
    min-width: 0;
  }
</style>
