<script lang="ts">
  /**
   * A 시장 — ui.index_strip.v1 항목(§14 12개)을 한 줄 호가판으로(2026-09-24 대표님 "한줄로 쭉") — 국장 묶음 | 미장 묶음을 나란히,
   * 묶음 폭은 칸 수에 비례. 박스 없이 가는 세로선으로 종목을 나눈다. 어떤 폭에서도 한 줄 — 칸이 모자라면 줄 안에서만 가로로 민다
   * (세로로 쌓지 않는다 — 2026-09-24 대표님 "한줄로 펼치라는게 세로가 아니잖아").
   * 현물 아래 파생(2026-09-24 대표님 "선물시세는 현물시세 밑에 들어가는게 맞다"): KOSPI ← KOSPI200 야간선물·perp,
   * S&P 500 ← ES=F, NASDAQ 100 ← NQ=F. 묶음 표에 없는 항목은 제 칸에 따로 선다(버리지 않는다).
   * 공포·탐욕은 시장 줄 끝의 게이지 — 국장 = 생산자 합성 점수(KR_FEAR_GREED), 미장 = 생산자 없음(계약 공백).
   * 등락 = 한국 관례 색(기준 없는 야간선물·perp 등락은 싣지 않음), 상태·시각은 자연어 한 줄(STALE 이면 "지연 · as-of").
   * 값이 바뀐 칸만 600ms 플래시. 누르면 P-08 지수 팝오버.
   */
  import { untrack } from 'svelte';
  import { desk } from '../../../data/client.svelte';
  import { changeShown, type IndexItem } from '../../../data/contracts';
  import { ago, direction, kstStamp, level, pct, tradeDay } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import FearGreedGauge from '../../../widgets/FearGreedGauge.svelte';
  import FlowZone from './FlowZone.svelte';
  import { ZONES, type ZoneId } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import { generatedLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'A';
  const strip = $derived(desk.indexStrip);
  const meta = $derived(strip.env ? generatedLine(strip.env.generated_at, now.ms) : ZONES[ID].model);

  /** 파생 → 그 기초 현물(생산자 key). */
  const UNDER: Readonly<Record<string, string>> = { KR_NIGHT_FUTURES: 'KOSPI', KR200_PERP: 'KOSPI', US_ES: 'US_SPY', US_NQ: 'US_QQQ' };
  /** 시장 줄 끝 게이지의 생산자 key — 미장은 생산자가 없어 늘 계약 공백. */
  const GAUGE_KEY: Readonly<Record<'KR' | 'US', string>> = { KR: 'KR_FEAR_GREED', US: 'US_FEAR_GREED' };
  const MARKET_NAME: Readonly<Record<'KR' | 'US', string>> = { KR: '국장', US: '미장' };

  interface Row {
    market: 'KR' | 'US';
    mains: { item: IndexItem; subs: IndexItem[] }[];
    gauge: IndexItem | null;
  }

  const rows = $derived.by((): Row[] => {
    const items = strip.env?.data.items ?? [];
    const markets: ('KR' | 'US')[] = market === 'all' ? ['KR', 'US'] : [market];
    return markets.map((m) => {
      const mine = items.filter((it) => it.market === m);
      const keys = new Set(mine.map((it) => it.key));
      const isSub = (it: IndexItem) => Object.hasOwn(UNDER, it.key) && keys.has(UNDER[it.key]);
      const mains = mine
        .filter((it) => it.key !== GAUGE_KEY[m] && !isSub(it))
        .map((item) => ({ item, subs: mine.filter((s) => isSub(s) && UNDER[s.key] === item.key) }));
      return { market: m, mains, gauge: mine.find((it) => it.key === GAUGE_KEY[m]) ?? null };
    });
  });

  // ─── 값이 바뀐 칸의 플래시 위상(a/b 교대 — 같은 애니메이션을 다시 돌리려고) ───
  let flash = $state<Record<string, 'a' | 'b'>>({});
  let previous = new Map<string, number | null>();

  $effect(() => {
    const next = new Map<string, number | null>();
    const changed: Record<string, 'a' | 'b'> = {};
    let any = false;
    for (const it of strip.env?.data.items ?? []) {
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
    parts.push(say('status', it.status));
    return parts.join(' ');
  }

  function hint(it: IndexItem): string | null {
    const parts: string[] = [];
    if (it.change_basis) parts.push(`등락 기준: ${it.change_basis}`);
    if (it.source) parts.push(`출처 ${it.source}`);
    if (it.blank_reason) parts.push(it.blank_reason);
    return parts.length ? parts.join(' · ') : null;
  }

  /** 칸 안 시각은 초를 뺀 "MM.DD HH:MM"(나이 · 초까지의 시각은 툴팁) — 좁은 칸에서 한 줄에 들어가게. */
  const short = (iso: string) => kstStamp(iso, now.ms).replace(/:\d\d$/, '');

  /**
   * 상태·시각 한 줄 — 실시간 = 받은 시각, 지연 = "지연 〈시각〉", 마감값 = "〈거래일〉 마감", 없음 = "값 없음".
   * `full` = 툴팁 문장(초까지의 시각 · 나이).
   */
  function when(it: IndexItem): { text: string; full: string; tone: 'ok' | 'warn' | 'muted' } {
    if (it.status === 'LIVE') {
      if (it.as_of) return { text: short(it.as_of), full: `${kstStamp(it.as_of, now.ms)} · ${ago(it.as_of, now.ms)}`, tone: 'ok' };
      const t = it.trade_date ? `${tradeDay(it.trade_date)} 종가` : '실시간';
      return { text: t, full: t, tone: 'ok' };
    }
    if (it.status === 'STALE') {
      if (it.as_of) return { text: `지연 ${short(it.as_of)}`, full: `지연 · as-of ${kstStamp(it.as_of, now.ms)} (${ago(it.as_of, now.ms)})`, tone: 'warn' };
      const t = it.trade_date ? `지연 · ${tradeDay(it.trade_date)} 종가` : '지연 · 시각 없음';
      return { text: t, full: t, tone: 'warn' };
    }
    if (it.status === 'CLOSE') {
      const t = it.trade_date ? `${tradeDay(it.trade_date)} 마감` : '마감값';
      return { text: t, full: t, tone: 'muted' };
    }
    if (it.status === 'MISSING') return { text: '값 없음', full: it.blank_reason ?? '값 없음', tone: 'muted' };
    const t = say('status', it.status);
    return { text: t, full: t, tone: 'muted' };
  }

  function open(event: MouseEvent, it: IndexItem) {
    overlays.open('popover', { type: 'index', key: it.key }, { anchor: event.currentTarget as HTMLElement });
  }
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
  <TopicBody state={strip} topic="indexStrip">
    {#snippet skeleton()}<div class="ghost"></div>{/snippet}
    {#snippet children(_env)}
      <div class="line">
        {#each rows as row (row.market)}
          <div class="grp" style:--n={row.mains.length + 1}>
            <p class="gname">{MARKET_NAME[row.market]}</p>
            <div class="cells">
              {#each row.mains as { item: it, subs } (it.key)}
                {@const dir = direction(it.change_pct)}
                {@const w = when(it)}
                <div class="cell">
                  <button
                    type="button"
                    class="q"
                    class:dim={it.status === 'STALE' || it.status === 'MISSING'}
                    data-flash={flash[it.key]}
                    aria-label={describe(it)}
                    use:tip={[w.full, hint(it)].filter(Boolean).join(' · ')}
                    onclick={(e) => open(e, it)}
                  >
                    <span class="lbl">{it.label}</span>
                    <span class="val tnum">{it.value !== null ? level(it.value) : '—'}</span>
                    <span class="chg tnum {changeShown(it) && it.change_pct !== null ? dir : 'none'}">
                      {#if !changeShown(it) || it.change_pct === null}
                        등락 —
                      {:else}
                        {#if dir === 'up'}<span aria-hidden="true">▲ </span>{:else if dir === 'down'}<span aria-hidden="true">▼ </span>{/if}{pct(it.change_pct)}
                      {/if}
                    </span>
                    <span class="when tone-{w.tone}">{w.text}</span>
                  </button>
                  {#each subs as s (s.key)}
                    {@const sd = direction(s.change_pct)}
                    {@const sw = when(s)}
                    <button type="button" class="sub" class:dim={s.status === 'STALE' || s.status === 'MISSING'} data-flash={flash[s.key]} aria-label={describe(s)} use:tip={[sw.full, hint(s)].filter(Boolean).join(' · ')} onclick={(e) => open(e, s)}>
                      <span class="slbl">{s.label}</span>
                      <span class="sval tnum">{s.value !== null ? level(s.value) : '—'}</span>
                      <span class="schg tnum {changeShown(s) && s.change_pct !== null ? sd : 'none'}">{changeShown(s) && s.change_pct !== null ? pct(s.change_pct) : '—'}</span>
                      {#if s.status !== 'LIVE'}<span class="swhen tone-{sw.tone}">{sw.text}</span>{/if}
                    </button>
                  {/each}
                </div>
              {/each}
              <div class="cell gauge-cell">
                <span class="lbl">공포·탐욕</span>
                {#if row.gauge}
                  {@const g = row.gauge}
                  {@const gw = when(g)}
                  <button type="button" class="gbtn" aria-label={describe(g)} use:tip={[gw.full, hint(g)].filter(Boolean).join(' · ')} onclick={(e) => open(e, g)}>
                    <FearGreedGauge score={g.value} reason={g.blank_reason} dim={g.status === 'STALE'} />
                  </button>
                  <span class="when tone-{gw.tone}">{gw.text}</span>
                {:else}
                  <FearGreedGauge score={null} reason="{MARKET_NAME[row.market]} 공포·탐욕 생산자 없음" />
                  <span class="when tone-muted">{MARKET_NAME[row.market]} 공포·탐욕 — 아직 생산자 없음</span>
                {/if}
              </div>
            </div>
            <!-- 그 시장의 수급(2026-09-24 대표님 "수급은 국장,미장 시장 안에 같이") — 국장 = KOSPI·KOSDAQ 표, 미장 = 원천 없음 한 줄. -->
            <div class="flows"><FlowZone market={row.market} embedded /></div>
          </div>
        {/each}
      </div>
    {/snippet}
  </TopicBody>
</Zone>

<style>
  .ghost {
    height: 200px;
  }

  /* 한 줄 — 묶음(국장 · 미장)이 칸 수에 비례해 나란히. 칸 최소 폭보다 좁으면 이 줄 안에서만 가로로 민다(페이지 넘침 0). */
  .line {
    display: flex;
    min-width: 0;
    overflow-x: auto;
    overscroll-behavior-x: contain;
    scrollbar-width: thin;
    padding-bottom: 4px;
  }

  .grp {
    flex: var(--n) 1 0;
    min-width: calc(var(--n) * 108px);
    display: grid;
    align-content: start;
    gap: 10px;
  }

  .grp + .grp {
    margin-left: 18px;
    padding-left: 18px;
    border-left: 1px solid var(--line2);
  }

  .flows {
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
    min-width: 0;
  }

  .gname {
    font-size: var(--fs-12);
    font-weight: 600;
    letter-spacing: 0.04em;
    color: var(--ink3);
  }

  .cells {
    display: grid;
    grid-template-columns: repeat(var(--n), minmax(0, 1fr));
    row-gap: 16px;
  }

  .cell {
    display: grid;
    align-content: start;
    gap: 2px;
    min-width: 0;
    padding: 0 12px;
    border-left: 1px solid var(--line);
  }

  .cell:first-child {
    padding-left: 0;
    border-left: 0;
  }
  .q {
    display: grid;
    justify-items: start;
    gap: 3px;
    min-width: 0;
    text-align: left;
    border-radius: 2px;
  }

  /* 이름 자리 = 두 줄 높이 고정 — 이름이 접히는 칸("NASDAQ 100 (QQQ)")이 있어도 값의 높이가 한 줄에 맞는다. */
  .lbl {
    display: flex;
    align-items: flex-end;
    min-height: 32px;
    font-size: var(--fs-12);
    line-height: 16px;
    color: var(--ink2);
  }

  .val {
    font: 500 22px / 1.15 var(--f-mono);
    letter-spacing: -0.02em;
    color: var(--ink);
  }

  .chg {
    font: 500 var(--fs-14) / 1.3 var(--f-mono);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .none,
  .flat {
    color: var(--ink3);
  }

  .when {
    font-size: var(--fs-12);
    line-height: 16px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .tone-warn {
    color: var(--warn);
  }

  /* 파생 한 줄 = 이름(한 줄) → 값 · 등락 → 상태(지연일 때). */
  .sub {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    grid-template-areas: 'l l' 'v c' 'w w';
    column-gap: 10px;
    row-gap: 1px;
    align-items: baseline;
    min-width: 0;
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--line);
    text-align: left;
    font-size: var(--fs-12);
  }

  .sub + .sub {
    margin-top: 4px;
    padding-top: 4px;
    border-top: 0;
  }

  .slbl {
    grid-area: l;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sval {
    grid-area: v;
    font: 500 var(--fs-13) / 1.3 var(--f-mono);
    color: var(--ink2);
  }

  .schg {
    grid-area: c;
    font: 500 var(--fs-12) / 1.3 var(--f-mono);
  }

  .swhen {
    grid-area: w;
    font-size: 11px;
    line-height: 15px;
  }

  .gauge-cell {
    justify-items: start;
    gap: 6px;
  }

  .gbtn {
    border-radius: 2px;
  }

  .dim .val,
  .dim .chg,
  .dim .sval,
  .dim .schg {
    opacity: 0.6;
  }

  [data-flash='a'] {
    animation: flash-a var(--dur-flash) var(--ease);
  }

  [data-flash='b'] {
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

  @media (max-width: 760px) {
    .val {
      font-size: 20px;
    }
  }
</style>
