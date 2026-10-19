<script lang="ts">
  /**
   * 지수 팝오버(P-08) — TERDIEN 시안 OvPopovers(10-19): 머리(이름 · 값 · 변화 · 변화율, 한국 관례 색) → 기준 줄(거래일·as-of · 세션 · 상태 · 출처)
   * → 국장 KOSPI · KOSPI200 야간선물은 코스피200 옵션 체인(`K200Chain` — 한국거래소 통계정보, DESK-1018 §5.6).
   * 값은 ui.index_strip.v1 항목 그대로. 야간선물·perp 의 등락은 등락 기준이 있을 때만. 장중 미니 차트 · 전일 · 고가/저가는 지수 조회에 없어 계약 공백.
   */
  import { changeShown } from '../../data/contracts';
  import { desk } from '../../data/client.svelte';
  import { ago, kstStamp, level, signed } from '../../format';
  import { now } from '../../now.svelte';
  import { say, term } from '../../glossary';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import K200Chain from './K200Chain.svelte';
  import { tip } from '../tooltip.svelte';
  import Popover from '../Popover.svelte';
  import type { OverlayEntry } from '../overlay.svelte';

  let { entry, itemKey }: { entry: OverlayEntry; itemKey: string } = $props();

  /** 코스피200 옵션 체인을 다는 칸(코스피200 을 기초로 하거나 그 모지수인 칸). */
  const K200_ITEMS: ReadonlySet<string> = new Set(['KOSPI', 'KR_NIGHT_FUTURES']);

  const item = $derived(desk.indexStrip.env?.data.items.find((i) => i.key === itemKey) ?? null);
  const MARKET: Readonly<Record<string, string>> = { KR: '국장', US: '미장' };
  /** 코드 → 사전 말, 원 코드는 툴팁(2026-09-28 폰 점검 — "팝업에 원시 코드 금지"). 사전에 없으면 원문. */
  const codeTip = (domain: 'indexKind' | 'indexSession' | 'status', code: string | null) => {
    const t = term(domain, code);
    return t?.known ? `원 코드 ${t.code}` : null;
  };
  /** 출처 = 제공처 이름(`… · kis` 의 끝 마디, 사전에 있으면 사전 말). 수집 경로 원문은 툴팁. */
  const sourceName = $derived.by(() => {
    const src = item?.source ?? null;
    if (!src) return null;
    const parts = src.split(' · ');
    const tail = parts.length > 1 ? parts[parts.length - 1] : null;
    return tail ? say('source', tail, tail) : null;
  });
  const tone = $derived(item?.change === null || item?.change === undefined ? '' : item.change > 0 ? 'up' : item.change < 0 ? 'dn' : '');
</script>

<Popover {entry} label="지수 {item?.label ?? itemKey}">
  {#if item}
    <div class="ph">
      <b>{item.label}</b>
      {#if item.value !== null}<span class="m val">{level(item.value)}</span>{:else}<span class="mu">{item.blank_label ?? item.blank_reason ?? '값 없음'}</span>{/if}
      {#if changeShown(item)}
        {#if item.change !== null || item.change_pct !== null}
          <span class="m {tone}">{item.change !== null ? signed(item.change) : ''}{item.change_pct !== null ? ` ${signed(item.change_pct)}%` : ''}</span>
        {/if}
      {:else}
        <span class="mu sm" use:tip={'등락 기준이 없는 숫자는 싣지 않음'}>등락 기준 없음</span>
      {/if}
    </div>
    <p class="basis">
      <span use:tip={codeTip('indexKind', item.kind)}>{say('indexKind', item.kind, item.kind)}</span>
      {#if item.market} · {MARKET[item.market] ?? item.market}{/if}
      {#if item.session} · <span use:tip={codeTip('indexSession', item.session)}>{say('indexSession', item.session, item.session)}</span>{/if}
      · <span use:tip={codeTip('status', item.status)}>{say('status', item.status, item.status)}</span>
      · {#if item.trade_date}<span class="m">{item.trade_date}</span> 일봉 종가{:else if item.as_of}<span class="m">{kstStamp(item.as_of, now.ms)}</span> {ago(item.as_of, now.ms)}{:else}시각 값 없음{/if}
      {#if sourceName || item.source} · <span use:tip={item.source ? `수집 경로 ${item.source}` : null}>{sourceName ?? '출처'}</span>{/if}
    </p>
    {#if changeShown(item) && item.change_basis}<p class="basis mu">등락 기준 {item.change_basis}</p>{/if}
    {#if item.blank_reason && item.value !== null}<p class="basis mu">{item.blank_reason}</p>{/if}
  {:else}
    <p class="mu basis">이 지수가 최신 지수 목록에 없음</p>
  {/if}
  {#if K200_ITEMS.has(itemKey)}<K200Chain />{/if}
  <ContractGap field="P-08 지수 › 장중 미니 차트" reason="지수 시계열이 아직 없음" />
  <ContractGap field="P-08 지수 › 전일 · 고가 · 저가 · 선물 기준가 · 만기" reason="ui.index_strip.v1 에 없는 값" />
</Popover>

<style>
  .ph {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    padding-bottom: 6px;
  }
  .ph b {
    font-size: 14px;
    font-weight: 600;
  }
  .m {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
    font-size: 12.5px;
  }
  .m.val {
    font-size: 16px;
    font-weight: 600;
  }
  .up {
    color: var(--up);
  }
  .dn {
    color: var(--down);
  }
  .mu {
    color: var(--ink3);
  }
  .sm {
    font-size: 12px;
  }
  .basis {
    margin: 0;
    padding: 4px 0;
    border-top: 1px solid var(--line);
    font-size: 12px;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }
</style>
