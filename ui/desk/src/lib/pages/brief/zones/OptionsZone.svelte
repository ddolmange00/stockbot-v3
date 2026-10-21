<script lang="ts">
  /**
   * L K200 옵션(v2 브리핑 — 정민님 "옵션 데이터를 녹인다"). 원천 = `ui.macro_panel.v1.k200_options`(KRX 일별 — 한국거래소 통계정보).
   *   그림 · 사실 = K200OptionsBlock 한 곳(근월 행사가별 미결제 막대 · 등가격 IV 기간구조 · IV 스마일 · 월물 표 — FIX-1021 B7, 같은 그림을
   *   두 번 그리지 않는다) + 풋/콜 거래량 20점(변동성 칸 `kr_opt_k200_put_call` 점 — 서버 피처).
   * 맥스페인 · IV 스큐(25Δ) · 미결제 전일 대비 · 미결제 풋/콜 이력 · 장중 체인은 서버 계산 · 수집이 없어 계약 공백 목록에만.
   * `compact` = 장중 — 막대만. 미장 옵션은 허용된 원천이 없어 이 구역을 그리지 않는다(TodayBoard).
   */
  import { desk } from '../../../data/client.svelte';
  import { cellsById, expiryText } from '../../../data/macroPanel';
  import Sparkline from '../../../widgets/Sparkline.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../../widgets/state/ContractGap.svelte';
  import K200OptionsBlock from '../K200OptionsBlock.svelte';
  import { V2_ZONES } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import Zone from '../Zone.svelte';

  let { compact = false }: { compact?: boolean } = $props();

  const topic = $derived(desk.macroPanel);
  const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  const meta = $derived.by(() => {
    const k = topic.env?.data.k200_options;
    if (!k) return V2_ZONES.L.model;
    return { tone: k.stale ? ('warn' as const) : ('muted' as const), text: k.session ? `${k.session} 확정${k.chains[0] ? ` · ${expiryText(k.chains[0].expiry)}` : ''}` : (k.session_blank_reason ?? '옵션 일별 행 없음'), tip: k.attribution };
  });
</script>

<Zone id="L" title={compact ? 'K200 옵션 · 주요 행사가' : V2_ZONES.L.title} {meta}>
  <TopicBody state={topic} topic="macroPanel">
    {#snippet skeleton()}<SkLines lines={6} />{/snippet}
    {#snippet children(env)}
      <K200OptionsBlock k={env.data.k200_options} rule={env.data.rules.k200_options ?? null} {compact} />
      {#if !compact}
        {@const pc = cellsById(env.data).get('kr_opt_k200_put_call') ?? null}
        {#if pc}
          <div class="pc">
            <div class="sub"><span>풋/콜 비율 · 거래량 · {pc.points.length}거래일</span>{#if pc.value !== null}<span class="tnum">{n2(pc.value)}</span>{/if}</div>
            {#if pc.points.length >= 2}
              <Sparkline points={pc.points} height={96} label="K200 옵션 풋/콜 거래량 비율 최근 {pc.points.length}점" />
            {:else}
              <p class="tv-mut">{pc.value_blank_reason ?? '점이 둘 미만'}</p>
            {/if}
          </div>
        {/if}
      {/if}
      <ContractGap field="맥스페인 · IV 스큐(풋25Δ−콜25Δ) · 미결제 전일 대비 · 미결제 풋/콜 20일 · 장중 체인(실시간 벽 이동)" reason="서버 계산 · 장중 수집 아직 없음" />
    {/snippet}
  </TopicBody>
</Zone>

<style>
  .pc {
    margin-top: 18px;
    max-width: 520px;
  }

  .sub {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: baseline;
    gap: 4px 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
    margin-bottom: 4px;
  }
</style>
