<script lang="ts">
  /**
   * 지수 팝오버(P-08) — ui.index_strip.v1 항목 필드를 원문(가공 없는 값)으로 보여 준다.
   * 일봉 종가는 시각(as_of) 대신 거래일(trade_date)을, 야간선물·perp 의 등락은 등락 기준이 있을 때만 싣는다.
   * 당일 분봉 미니 차트·전일 종가·선물 기준가·만기는 §14·§15 조회 모델에 필드가 없어 계약 공백 칸(단계 1 에서도 미연결).
   */
  import { changeShown } from '../../data/contracts';
  import { desk } from '../../data/client.svelte';
  import { ago, kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Popover from '../Popover.svelte';
  import type { OverlayEntry } from '../overlay.svelte';

  let { entry, itemKey }: { entry: OverlayEntry; itemKey: string } = $props();

  const item = $derived(desk.indexStrip.env?.data.items.find((i) => i.key === itemKey) ?? null);
</script>

<Popover {entry} label="지수 {item?.label ?? itemKey}">
  {#if item}
    <p class="head">
      <span class="lbl">{item.label}</span>
      <span class="kind mono">{item.kind}</span>
      {#if item.market}<span class="kind mono">{item.market}</span>{/if}
    </p>
    <dl>
      <div><dt>값</dt><dd class="mono">{item.value ?? '—'}</dd></div>
      {#if changeShown(item)}
        <div><dt>변화</dt><dd class="mono">{item.change ?? '—'}</dd></div>
        <div><dt>변화율(%)</dt><dd class="mono">{item.change_pct ?? '—'}</dd></div>
      {:else}
        <div><dt>등락</dt><dd>— 등락 기준 없음(기준 없는 숫자는 싣지 않음)</dd></div>
      {/if}
      <div><dt>등락 기준</dt><dd>{item.change_basis ?? '—'}</dd></div>
      <div><dt>상태</dt><dd class="mono">{item.status}</dd></div>
      <div><dt>세션</dt><dd class="mono">{item.session ?? '—'}</dd></div>
      {#if item.trade_date}
        <div><dt>거래일</dt><dd class="tnum">{item.trade_date} 일봉 종가</dd></div>
      {:else}
        <div>
          <dt>as-of</dt>
          <dd class="tnum">{#if item.as_of}{kstStamp(item.as_of, now.ms)} ({ago(item.as_of, now.ms)}){:else}—{/if}</dd>
        </div>
      {/if}
      <div><dt>출처</dt><dd class="mono">{item.source ?? '—'}</dd></div>
      {#if item.blank_reason}<div><dt>빈 값 사유</dt><dd>{item.blank_reason}</dd></div>{/if}
    </dl>
  {:else}
    <p class="gone">이 항목이 최신 ui.index_strip.v1 에 없습니다(key {itemKey}).</p>
  {/if}
  <div class="gaps">
    <ContractGap field="당일 분봉 미니 차트" reason="ui.index_strip.v1 에 시계열 없음" compact />
    <ContractGap field="전일 종가 · 선물 기준가 · 만기" reason="ui.index_strip.v1 에 필드 없음" compact />
  </div>
</Popover>

<style>
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 8px;
    margin-bottom: 8px;
  }

  .lbl {
    font-weight: 600;
    font-size: var(--fs-15);
  }

  .kind {
    font-size: var(--fs-12);
    color: var(--ink3);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 0 5px;
  }

  dl {
    display: grid;
    margin: 0;
  }

  dl div {
    display: grid;
    grid-template-columns: 88px minmax(0, 1fr);
    gap: 8px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  dt {
    color: var(--ink3);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .gone {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .gaps {
    display: grid;
    gap: 6px;
    margin-top: 8px;
  }
</style>
