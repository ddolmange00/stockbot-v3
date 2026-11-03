<script lang="ts">
  /**
   * 폰 수익 탭의 큰 숫자(곡선 위 머리) — 평소 = 고른 기간의 총평가 변동(서버 `periods.<기간>`)과 그 두 끝 날짜(`from_session → to_session`,
   * 진행 중이면 '지금'), 곡선을 짚는 동안 = 짚은 점의 날짜 · 총평가 · 시작 대비 변동(`pickHead`, 정민님 11-03 "날짜가 차트 헤드에 안 뜸").
   * 값은 서버 글자 그대로 — 이 부품은 고르기만 한다.
   */
  import type { PnlPeriod } from '../../data/runtimePnl';
  import PhoneBig from '../../widgets/PhoneBig.svelte';
  import { headOf, pctOf, pickHead, toneOf, type CurvePick } from './pnlView';

  let {
    pick,
    span,
    periodLabel,
    money,
  }: {
    pick: CurvePick | null;
    span: PnlPeriod | null;
    periodLabel: string;
    money: (v: string | null, signed?: boolean) => string;
  } = $props();

  const head = $derived.by(() => {
    if (pick) return pickHead(pick, money);
    const change = span?.change ?? null;
    const md = (d: string) => (/^\d{4}-\d{2}-\d{2}/.test(d) ? d.slice(5, 10) : d);
    const range = span ? `${span.from_session ? md(span.from_session) : '개설'} → ${span.to_provisional ? '지금' : span.to_session ? md(span.to_session) : '—'}` : null;
    return {
      label: `${periodLabel} 총평가 변동`,
      value: change === null ? '—' : money(change, true),
      tone: toneOf(change),
      sub: change === null ? headOf(span?.change_blank_reason) : [pctOf(span?.change_pct ?? null, true), range].filter((x): x is string => x !== null).join(' · ') || null,
    };
  });
</script>

<div class="head" aria-live="polite">
  <PhoneBig label={head.label} value={head.value} tone={head.tone} sub={head.sub} />
</div>

<style>
  .head {
    min-width: 0;
  }
</style>
