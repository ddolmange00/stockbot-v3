<script lang="ts">
  /**
   * A 시장 체온 — ui.index_strip.v1 항목(§14 12개)을 시장 선택으로 거른 타일(응답 순서 그대로).
   * 타일 = 이름 · 값 · 등락(한국 관례 색, 기준 없는 야간선물·perp 등락은 싣지 않음) · 상태(STALE 칩 · CLOSE/MISSING 원문) ·
   * 시각 줄(STALE = as-of · LIVE = 받은 시각, 일봉이면 거래일 — 칩과 따로 한 줄이라 좁은 타일에서도 잘리지 않음).
   * 값이 바뀐 타일만 600ms 배경 플래시. 누르면 P-08 지수 팝오버.
   * 스파크라인은 계약에 시계열이 없어 계약 공백(자리만 둔다 — 골격과 같은 높이).
   */
  import { untrack } from 'svelte';
  import { desk } from '../../../data/client.svelte';
  import { changeShown, type IndexItem } from '../../../data/contracts';
  import { ago, direction, kstStamp, level, pct, tradeDay } from '../../../format';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkTiles from '../../../widgets/skeleton/SkTiles.svelte';
  import ContractGap from '../../../widgets/state/ContractGap.svelte';
  import StaleChip from '../../../widgets/state/StaleChip.svelte';
  import { TILE_COUNT, ZONES, type ZoneId } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import { byMarket, generatedLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'A';
  const strip = $derived(desk.indexStrip);
  const items = $derived(byMarket(strip.env?.data.items ?? [], market));
  const meta = $derived(strip.env ? generatedLine(strip.env.generated_at, now.ms) : ZONES[ID].model);

  // ─── 값이 바뀐 타일의 플래시 위상(a/b 교대 — 같은 애니메이션을 다시 돌리려고) ───
  let flash = $state<Record<string, 'a' | 'b'>>({});
  let previous = new Map<string, number | null>();

  $effect(() => {
    const next = new Map<string, number | null>();
    const changed: Record<string, 'a' | 'b'> = {};
    let any = false;
    for (const it of items) {
      next.set(it.key, it.value);
      const before = previous.get(it.key);
      if (before !== undefined && before !== it.value && it.value !== null) {
        changed[it.key] = untrack(() => flash[it.key]) === 'a' ? 'b' : 'a';
        any = true;
      }
    }
    previous = next;
    if (any) flash = { ...untrack(() => flash), ...changed };
  });

  function describe(it: IndexItem): string {
    const parts = [it.label, it.value !== null ? level(it.value) : `값 없음${it.blank_reason ? ` — ${it.blank_reason}` : ''}`];
    if (changeShown(it) && it.change_pct !== null) parts.push(pct(it.change_pct));
    parts.push(it.status);
    return parts.join(' ');
  }

  function hint(it: IndexItem): string | null {
    const parts: string[] = [];
    if (it.change_basis) parts.push(`등락 기준: ${it.change_basis}`);
    if (it.source) parts.push(`출처 ${it.source}`);
    if (it.blank_reason) parts.push(it.blank_reason);
    return parts.length ? parts.join(' · ') : null;
  }

  /**
   * 타일 아래 시각 줄 — STALE 이면 "as-of 〈시각〉 (〈나이〉)"(일봉이면 "〈거래일〉 종가"), LIVE 면 "〈시각〉 · 〈나이〉"(일봉이면 종가일).
   * 칩 옆이 아니라 따로 한 줄(좁은 타일에서 두 줄까지 접혀도 말줄임 없이 다 보이게). 그 밖의 상태는 상태 칩이 거래일을 싣는다.
   */
  function when(it: IndexItem): string | null {
    if (it.status === 'STALE') {
      if (it.as_of) return `as-of ${kstStamp(it.as_of, now.ms)} (${ago(it.as_of, now.ms)})`;
      return it.trade_date ? `${tradeDay(it.trade_date)} 종가` : 'as-of 없음';
    }
    if (it.status !== 'LIVE') return null;
    if (it.as_of) return `${kstStamp(it.as_of, now.ms)} · ${ago(it.as_of, now.ms)}`;
    return it.trade_date ? `${tradeDay(it.trade_date)} 종가` : null;
  }

  function open(event: MouseEvent, it: IndexItem) {
    overlays.open('popover', { type: 'index', key: it.key }, { anchor: event.currentTarget as HTMLElement });
  }
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
  <TopicBody state={strip} topic="indexStrip">
    {#snippet skeleton()}<SkTiles count={TILE_COUNT[market]} />{/snippet}
    {#snippet children(_env)}
      <div class="wrap">
        <ul class="tiles">
          {#each items as it (it.key)}
            {@const dir = direction(it.change_pct)}
            {@const w = when(it)}
            <li>
              <button
                type="button"
                class="tile"
                class:dim={it.status === 'STALE' || it.status === 'MISSING'}
                data-flash={flash[it.key]}
                aria-label={describe(it)}
                use:tip={hint(it)}
                onclick={(e) => open(e, it)}
              >
                <span class="lbl">{it.label}</span>
                <span class="val tnum">{it.value !== null ? level(it.value) : '—'}</span>
                <span class="row">
                  {#if !changeShown(it)}
                    <span class="chg none">등락 —</span>
                  {:else if it.change_pct !== null}
                    <span class="chg tnum {dir}">
                      {#if dir === 'up'}<span aria-hidden="true">▲</span>{:else if dir === 'down'}<span aria-hidden="true">▼</span>{/if}{pct(it.change_pct)}
                    </span>
                  {:else}
                    <span class="chg none">등락 —</span>
                  {/if}
                  {#if it.status === 'STALE'}
                    <StaleChip asOf={it.as_of} tradeDate={it.trade_date} asOfShown={false} />
                  {:else if it.status !== 'LIVE'}
                    <span class="st">{it.status}{#if it.trade_date}{' '}{tradeDay(it.trade_date)}{/if}</span>
                  {/if}
                </span>
                {#if w}<span class="when tnum" class:stale={it.status === 'STALE'}>{w}</span>{/if}
                <span class="spark" aria-hidden="true"></span>
              </button>
            </li>
          {/each}
        </ul>
      </div>
    {/snippet}
  </TopicBody>
  <p class="gap"><ContractGap field="스파크라인" reason="ui.index_strip.v1 에 시계열 없음" compact /></p>
</Zone>

<style>
  .wrap {
    container-type: inline-size;
  }

  /* 골격(SkTiles)과 같은 열 규칙·타일 높이 — 골격 → 값으로 바뀌어도 움직이지 않는다. */
  .tiles {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }

  @container (min-width: 480px) {
    .tiles {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }

  @container (min-width: 720px) {
    .tiles {
      grid-template-columns: repeat(4, minmax(0, 1fr));
    }
  }

  @container (min-width: 960px) {
    .tiles {
      grid-template-columns: repeat(6, minmax(0, 1fr));
    }
  }

  /*
   * 타일 높이는 고정(--tile-h — 골격과 같음, 한 줄의 타일 높이가 같다). 이름 · 시각 줄은 두 줄까지 접혀도 말줄임 없이 다 보인다 —
   * 높이는 폰 폭(2열) 최악(이름 2줄 + 시각 2줄)에 맞췄다. 남는 자리는 스파크라인 자리(계약 공백).
   */
  .tile {
    width: 100%;
    height: var(--tile-h);
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 10px 12px;
    text-align: left;
    border: 1px solid var(--line);
    border-radius: var(--r-panel);
    background: var(--bg);
    transition: border-color var(--dur-hover) var(--ease);
  }

  .tile:hover {
    border-color: var(--line2);
  }

  .tile[data-flash='a'] {
    animation: flash-a var(--dur-flash) var(--ease);
  }

  .tile[data-flash='b'] {
    animation: flash-b var(--dur-flash) var(--ease);
  }

  @keyframes flash-a {
    from {
      background: var(--s3);
    }
  }

  @keyframes flash-b {
    from {
      background: var(--s3);
    }
  }

  .dim .val,
  .dim .chg {
    opacity: 0.55;
  }

  .lbl {
    font-size: var(--fs-13);
    line-height: 16px;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .val {
    flex: none;
    font: 600 var(--fs-18) / 22px var(--f-mono);
    color: var(--ink);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 6px;
    min-height: 17px;
    min-width: 0;
  }

  .when {
    font-size: var(--fs-12);
    line-height: 15px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .when.stale {
    color: var(--warn);
  }

  .chg {
    font: 500 var(--fs-13) / 1 var(--f-mono);
  }

  .chg.up {
    color: var(--up);
  }

  .chg.down {
    color: var(--down);
  }

  .chg.none {
    color: var(--ink3);
    font-family: var(--f-sans);
  }

  .st {
    font: 500 var(--fs-12) / 1 var(--f-mono);
    color: var(--ink3);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 1px 4px;
  }

  .spark {
    flex: 1 1 0;
    min-height: 0;
  }

  .gap {
    margin-top: 8px;
  }
</style>
