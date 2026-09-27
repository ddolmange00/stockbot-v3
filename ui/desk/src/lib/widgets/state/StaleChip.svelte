<script lang="ts">
  /**
   * 지연(STALE) 표지 — §4.6(2026-09-27 대표님 "주의 문구가 사방에 너무 많아"): 호박 점 하나(Mark), 사유 전문
   * "지연 · as-of 10:03 (42분 전)"(일봉 값이면 "· 09.22 종가")은 올림·누름·포커스로. 값은 호출 쪽에서 흐리게 유지한다
   * (0·빈칸으로 바꾸지 않음). `asOfShown = false` = 호출 쪽이 시각을 따로 보이는 칸 — 사유에서 시각을 빼고 "지연"만.
   */
  import { ago, kstStamp, tradeDay } from '../../format';
  import { now } from '../../now.svelte';
  import Mark from './Mark.svelte';

  let { asOf, tradeDate = null, asOfShown = true }: { asOf: string | null; tradeDate?: string | null; asOfShown?: boolean } = $props();

  const reason = $derived.by(() => {
    if (!asOfShown) return '지연 — 서버가 낡았다고 판정한 값';
    if (asOf) return `지연 · as-of ${kstStamp(asOf, now.ms)} (${ago(asOf, now.ms)})`;
    if (tradeDate) return `지연 · ${tradeDay(tradeDate)} 종가`;
    return '지연 · as-of 없음';
  });
</script>

<Mark {reason} tone="warn" />
