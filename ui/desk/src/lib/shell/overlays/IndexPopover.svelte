<script lang="ts">
  /**
   * 지수 팝오버(P-08) — ui.index_strip.v1 항목 필드를 원문(가공 없는 값)으로 보여 준다.
   * 일봉 종가는 시각(as_of) 대신 거래일(trade_date)을, 야간선물·perp 의 등락은 등락 기준이 있을 때만 싣는다.
   * 당일 분봉 미니 차트·전일 종가·선물 기준가·만기는 §14·§15 조회 모델에 필드가 없어 계약 공백 칸(단계 1 에서도 미연결).
   * 국장 KOSPI · KOSPI200 야간선물 칸은 아래에 코스피200 옵션 체인 표(DESK-1018 §5.6, `K200Chain` — 한국거래소 통계정보)를 단다.
   */
  import { changeShown } from '../../data/contracts';
  import { desk } from '../../data/client.svelte';
  import { ago, kstStamp } from '../../format';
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
</script>

<Popover {entry} label="지수 {item?.label ?? itemKey}">
  {#if item}
    <p class="head">
      <span class="lbl">{item.label}</span>
      <span class="kind" use:tip={codeTip('indexKind', item.kind)}>{say('indexKind', item.kind, item.kind)}</span>
      {#if item.market}<span class="kind">{MARKET[item.market] ?? item.market}</span>{/if}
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
      <div><dt>상태</dt><dd use:tip={codeTip('status', item.status)}>{say('status', item.status, item.status)}</dd></div>
      {#if item.session}<div><dt>세션</dt><dd use:tip={codeTip('indexSession', item.session)}>{say('indexSession', item.session, item.session)}</dd></div>{/if}
      {#if item.trade_date}
        <div><dt>거래일</dt><dd class="tnum">{item.trade_date} 일봉 종가</dd></div>
      {:else}
        <div>
          <dt>as-of</dt>
          <dd class="tnum">{#if item.as_of}{kstStamp(item.as_of, now.ms)} ({ago(item.as_of, now.ms)}){:else}—{/if}</dd>
        </div>
      {/if}
      <div><dt>출처</dt><dd use:tip={item.source ? `수집 경로 ${item.source}` : null}>{sourceName ?? (item.source ? '수집 경로 — 툴팁' : '—')}</dd></div>
      {#if item.blank_reason}<div><dt>빈 값 사유</dt><dd>{item.blank_reason}</dd></div>{/if}
    </dl>
  {:else}
    <p class="gone">이 지수가 최신 지수 목록에 없습니다.</p>
  {/if}
  {#if K200_ITEMS.has(itemKey)}<K200Chain />{/if}
  <div class="gaps">
    <ContractGap field="당일 분봉 미니 차트" reason="지수 시계열이 아직 없음" compact />
    <ContractGap field="전일 종가 · 선물 기준가 · 만기" reason="지수 조회에 아직 없는 값" compact />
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
