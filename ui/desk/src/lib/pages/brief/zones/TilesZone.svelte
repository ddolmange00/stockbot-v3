<script lang="ts">
  /**
   * A 지수 타일(2026-11-01 시안 A '판독 먼저' — DESK-1101 §5-2 ④, 옛 지수 띠 TempZone 대신): 한 줄 = 고른 세션 시장의 칸만
   * (2026-11-03 정민님 "미장 브리핑세션에 왜 국장공탐지수 그런게 들어가있냐" — today.ts tileKeys): 국장 = 코스피 · 코스닥 · K200 야간선물 ·
   * 원/달러(+ 장전에만 밤사이 S&P 500 · 나스닥 100 · 다우 · VIX), 미장 = S&P 500 · 나스닥 100 · 다우 · VIX · 원/달러. 칸 = 이름 · 값 ·
   * 등락(한국 관례 색) · 상태 한 줄 · 작은 차트(서버 `spark` — 세션 종가 실선, 지금 값 점선, TileSpark). 누르면 P-08 지수 팝오버.
   * 둘째 줄 = 그 시장의 시장 수준 값. 국장 = 옛 지수 띠의 나머지(§5-10): 코스피 · 코스닥 시장 폭(상승 · 보합 · 하락 막대), 장이 열리기 전
   * 장전 예상 등락, VKOSPI(누르면 추이), KOSPI 200(옵션 체인 기초 종가), 국장 공탐지수 게이지(누르면 구성 7지표), 야간 심리 · KOSPI200
   * perp(역외). 미장 = 미장 시장 폭(서버 `us_breadth_*` 가 있을 때만) — 미장 공탐(CNN 약관 퇴출) · 지수선물(원천 없음)은 칸이 없다.
   * 값 · 상태 · 나이 판정은 서버 그대로(지수 띠 규칙 = models.rs 모듈 문서, 시장 수준 값 = ui.market_context.v1). 값이 바뀐 칸만 600ms 플래시.
   * 폰 = 고른 시장 쪽 네 칸(2 × 2, 작은 차트 포함) + 국장이면 공탐지수 한 줄, 전체는 [전체 보기] 시트.
   */
  import { untrack } from 'svelte';
  import { DEV_WORDS, headClause } from '../../../blank';
  import { desk } from '../../../data/client.svelte';
  import { changeShown, type IndexItem } from '../../../data/contracts';
  import { fearGreedOf, krBreadth, krPreopen, lakeIndexOf, usBreadth, type FeatureValue, type KrBreadth, type UsBreadth } from '../../../data/market_context';
  import { ago, direction, kstDay, kstStamp, level, marketDay, pct, tradeDay } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import FearGreedGauge from '../../../widgets/FearGreedGauge.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import { ZONES, type ZoneId } from '../board';
  import TileSpark from '../TileSpark.svelte';
  import { krDaySession, NIGHT_ONLY_KEYS } from '../../../data/marketSession';
  import type { BriefPhase } from '../phase';
  import { nightGaugeResting, secondRowItems, tileName, tilesOf } from '../today';
  import TopicBody from '../TopicBody.svelte';
  import { generatedLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, phase }: { market: BriefMarket; phase: BriefPhase } = $props();

  const ID: ZoneId = 'A';
  const strip = $derived(desk.indexStrip);
  const meta = $derived(strip.env ? generatedLine(strip.env.generated_at, now.ms) : '');
  const items = $derived(strip.env?.data.items ?? []);
  const tiles = $derived(tilesOf(items, market, phase, krDaySession(desk.marketSession.env?.data ?? null) ? NIGHT_ONLY_KEYS : []));
  const kr = $derived(market === 'KR');
  /** 국장 주간 세션(시가 동시호가 · 정규장 · 종가 동시호가) — 야간 심리가 쉬는 동안. */
  const krDay = $derived(krDaySession(desk.marketSession.env?.data ?? null));
  const mc = $derived(desk.marketContext.env?.data ?? null);
  const k200 = $derived(desk.macroPanel.env?.data.k200_options ?? null);

  const GAUGE_LABEL = '국장 공탐지수';
  const GAUGE_TIP =
    'KOSPI 공포·탐욕 — 7지표(모멘텀 · 주가 강도 · 시장 폭 · 풋/콜 · 변동성 · 정크본드 수요 · 안전자산 수요), 장중 실시간 — 0 공포 · 100 탐욕';
  const BOARDS = [
    { key: 'kospi', label: '코스피' },
    { key: 'kosdaq', label: '코스닥' },
  ] as const;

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
    const parts = [tileName(it), it.value !== null ? level(it.value) : `값 없음${it.blank_reason ? ` — ${it.blank_reason}` : ''}`];
    if (changeShown(it) && it.change_pct !== null) parts.push(pct(it.change_pct));
    parts.push(say('status', it.status));
    return parts.join(' ');
  }

  function hint(it: IndexItem): string | null {
    const parts: string[] = [];
    if (it.change_basis) parts.push(`등락 기준: ${it.change_basis}`);
    if (it.source) parts.push(`출처 ${it.source}`);
    if (it.blank_reason) parts.push(it.blank_reason);
    if (it.spark === null && it.spark_blank_reason) parts.push(`작은 차트 없음 — ${it.spark_blank_reason}`);
    return parts.length ? parts.join(' · ') : null;
  }

  /**
   * 칸 한 줄에 들어갈 사유 — 머리말(첫 ' — ' 앞)의 첫 마디, 닫히지 않은 괄호 앞까지. 원장 · 경로 이름(개발 말)뿐이면 쉬운 말.
   * 문장 전체는 칸 툴팁(`when().full`)에 그대로.
   */
  function shortReason(reason: string | null): string {
    if (!reason) return '값 없음';
    let s = headClause(reason).head.split(' · ')[0];
    const open = s.indexOf('(');
    if (open > 0 && !s.includes(')', open)) s = s.slice(0, open);
    return DEV_WORDS.test(s) ? '원천 값 없음' : s.trim();
  }

  /** 칸 안 시각은 초를 뺀 "MM.DD HH:MM"(나이 · 초까지의 시각은 툴팁). */
  const short = (iso: string) => kstStamp(iso, now.ms).replace(/:\d\d$/, '');

  /** 상태·시각 한 줄 — 실시간 = 받은 시각, 지연 = 시각 + 호박 점, 마감값 = "〈거래일〉 마감", 없음 = 서버 짧은 이름표. */
  function when(it: IndexItem): { text: string; full: string; tone: 'ok' | 'warn' | 'muted' } {
    if (it.status === 'LIVE') {
      if (it.as_of) return { text: short(it.as_of), full: `${kstStamp(it.as_of, now.ms)} · ${ago(it.as_of, now.ms)}`, tone: 'ok' };
      const t = it.trade_date ? `${tradeDay(it.trade_date)} 종가` : '실시간';
      return { text: t, full: t, tone: 'ok' };
    }
    if (it.status === 'STALE') {
      if (it.as_of) return { text: short(it.as_of), full: `지연 · as-of ${kstStamp(it.as_of, now.ms)} (${ago(it.as_of, now.ms)})`, tone: 'warn' };
      const t = it.trade_date ? `${tradeDay(it.trade_date)} 종가` : '시각 없음';
      return { text: t, full: `지연 · ${t}`, tone: 'warn' };
    }
    if (it.status === 'CLOSE') {
      const t = it.trade_date ? `${tradeDay(it.trade_date)} 마감` : '마감값';
      return { text: t, full: t, tone: 'muted' };
    }
    // 값 없는 칸 = 서버 짧은 이름표, 없으면 서버 사유의 머리말(문장 전체는 툴팁) — 맨 "값 없음"은 사유가 하나도 없을 때만.
    if (it.status === 'MISSING') return { text: it.blank_label?.split(' · ')[0] ?? shortReason(it.blank_reason), full: it.blank_reason ?? '값 없음', tone: 'muted' };
    const t = say('status', it.status);
    return { text: t, full: t, tone: 'muted' };
  }

  function open(event: MouseEvent, it: IndexItem) {
    overlays.open('popover', { type: 'index', key: it.key }, { anchor: event.currentTarget as HTMLElement });
  }

  function openFearGreed(event: MouseEvent) {
    const point = event.detail > 0 ? { x: event.clientX, y: event.clientY } : null;
    overlays.open('popover', { type: 'fearGreed', market: 'KR' }, { point, anchor: event.currentTarget as HTMLElement });
  }

  function openLake(event: MouseEvent, name: 'vkospi') {
    overlays.open('popover', { type: 'lakeIndex', name }, { anchor: event.currentTarget as HTMLElement });
  }

  const focused = () => (document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : null);

  function share(n: number | null, total: number): string {
    return n === null || total === 0 ? '0%' : `${((n / total) * 100).toFixed(2)}%`;
  }

  /** lake 값의 시각 한 줄 — 일별 = "〈거래일〉 종가", 서버가 낡았다고 보면 "지연", 장이 닫혀 마지막 장의 값이면 "마감". */
  function lakeWhen(pick: { value: FeatureValue; basis: 'live' | 'daily' }): { text: string; full: string; tone: 'warn' | 'muted' } {
    const v = pick.value;
    const at = pick.basis === 'daily' ? `${tradeDay(kstDay(Date.parse(v.ts)))} 종가` : kstStamp(v.ts, now.ms);
    if (v.stale) return { text: at, full: `지연 · ${at}`, tone: 'warn' };
    const t = v.market_closed ? `${at} 마감` : at;
    return { text: t, full: t, tone: 'muted' };
  }

  /** 시장 폭 툴팁 — 칸에 싣지 않은 수(보합 · 상한 · 하한 · 서버 상승 비율)와 기준 시각. */
  function breadthTip(b: KrBreadth): string {
    const ratio = b.ratio && b.ratio.value !== null ? `${(b.ratio.value * 100).toFixed(1)}%` : '—';
    const at = lakeWhen({ value: b.head, basis: 'live' }).text;
    return `시장 폭 — 상승 ${b.adv ?? '—'} · 보합 ${b.unch ?? '—'} · 하락 ${b.dec ?? '—'} · 상한 ${b.limitUp ?? '—'} · 하한 ${b.limitDown ?? '—'} · 상승 비율 ${ratio}(상승 ÷ (상승 + 하락), 서버 산출) · ${at}`;
  }

  /** 미장 시장 폭 툴팁 — 칸에 싣지 않은 수(보합 · 집계 종목 · 52주 신고가 · 신저가)와 그 세션(뉴욕 날짜). */
  function usBreadthTip(b: UsBreadth): string {
    const day = tradeDay(marketDay('US', Date.parse(b.head.ts)));
    const lag = b.head.stale ? '지연 · ' : '';
    return `미장 시장 폭 — 전 세션 종가 대비 상승 ${b.adv ?? '—'} · 보합 ${b.unch ?? '—'} · 하락 ${b.dec ?? '—'}(집계 ${b.members ?? '—'}종목) · 52주 신고가 ${b.newHigh ?? '—'} · 신저가 ${b.newLow ?? '—'} · ${lag}${day} 세션(뉴욕) 서버 집계`;
  }

  // 국장 값(공탐 · VKOSPI · 야간 심리 · perp)은 국장 세션에서만 읽는다 — 미장 세션은 미장 시장 폭만.
  const fg = $derived(kr && mc ? fearGreedOf(mc, 'KR') : null);
  const vk = $derived(kr && mc ? lakeIndexOf(mc, 'vkospi') : null);
  const krRow = $derived(secondRowItems(items, market));
  const usb = $derived(!kr && mc ? usBreadth(mc) : null);
</script>

{#snippet tile(it: IndexItem, phone: boolean)}
  {@const shown = changeShown(it) && it.change_pct !== null}
  {@const dir = shown ? direction(it.change_pct) : null}
  {@const w = when(it)}
  <button
    type="button"
    class="tile"
    class:dim={it.status === 'STALE' || it.status === 'MISSING'}
    data-flash={flash[it.key]}
    aria-label={describe(it)}
    use:tip={[w.full, hint(it)].filter(Boolean).join(' · ')}
    onclick={(e) => (phone ? overlays.open('popover', { type: 'index', key: it.key }, { anchor: focused() }) : open(e, it))}
  >
    <span class="lbl">{tileName(it)}</span>
    <span class="val tnum">{it.value !== null ? level(it.value) : '—'}</span>
    <span class="chg tnum {dir ?? 'none'}">
      {#if !shown}
        등락 —
      {:else}
        {#if dir === 'up'}<span aria-hidden="true">▲ </span>{:else if dir === 'down'}<span aria-hidden="true">▼ </span>{/if}{pct(it.change_pct as number)}
      {/if}
    </span>
    <span class="spk"><TileSpark item={it} w={phone ? 120 : 160} h={phone ? 26 : 32} /></span>
    <span class="when">{#if w.tone === 'warn'}<Mark passive tone="warn" reason={w.full} />{/if}{w.text}</span>
  </button>
{/snippet}

{#snippet more()}
  {#if kr}
    <!-- 둘째 줄(국장) — 옛 지수 띠의 시장 폭 · 장전 예상 · VKOSPI · K200 · 공탐지수 · 야간 심리 · perp(값은 서버 그대로). -->
    <div class="more" role="group" aria-label="시장 폭 · 변동성 · 심리">
      {#if mc}
        {#each BOARDS as b (b.key)}
          {@const br = krBreadth(mc, b.key)}
          {@const pre = krPreopen(mc, b.key)}
          {#if br}
            {@const total = (br.adv ?? 0) + (br.unch ?? 0) + (br.dec ?? 0)}
            <div class="m" class:dim={br.head.stale} use:tip={breadthTip(br)}>
              <span class="mk">{b.label} 시장 폭</span>
              <span class="bbar" role="img" aria-label="{b.label} 상승 {br.adv ?? '—'} · 보합 {br.unch ?? '—'} · 하락 {br.dec ?? '—'}">
                <span class="b-up" style:width={share(br.adv, total)}></span>
                <span class="b-flat" style:width={share(br.unch, total)}></span>
                <span class="b-down" style:width={share(br.dec, total)}></span>
              </span>
              <span class="mv tnum"><span class="up">상승 {br.adv ?? '—'}</span> · <span class="down">하락 {br.dec ?? '—'}</span></span>
            </div>
          {/if}
          {#if pre && pre.change.value !== null}
            {@const pd = direction(pre.change.value)}
            <div class="m" use:tip={`장전 동시호가 예상 — 예상 상승 ${pre.adv ?? '—'} · 보합 ${pre.unch ?? '—'} · 하락 ${pre.dec ?? '—'} · ${kstStamp(pre.change.ts, now.ms)} 기준`}>
              <span class="mk">{b.label} 장전 예상</span>
              <span class="mv tnum {pd ?? 'none'}">{pct(pre.change.value)}</span>
            </div>
          {/if}
        {/each}
      {/if}
      {#if vk && vk.value.value !== null}
        {@const vw = lakeWhen(vk)}
        {@const vc = vk.change?.value ?? null}
        {@const vd = direction(vc)}
        <button
          type="button"
          class="m"
          class:dim={vk.value.stale}
          aria-label="VKOSPI {level(vk.value.value)} {vc === null ? '' : pct(vc)} {vw.full} — 누르면 추이"
          aria-haspopup="dialog"
          use:tip={'KOSPI200 옵션 가격에 담긴 앞으로 30일 예상 변동성(연율 %) — 흔히 한국형 공포지수'}
          onclick={(e) => openLake(e, 'vkospi')}
        >
          <span class="mk">VKOSPI</span>
          <span class="mv tnum">{level(vk.value.value)} <span class={vc !== null ? vd : 'none'}>{vc === null ? '' : pct(vc)}</span></span>
          <span class="mw">{#if vw.tone === 'warn'}<Mark passive tone="warn" reason={vw.full} />{/if}{vw.text}</span>
        </button>
      {/if}
      {#if k200}
        <div class="m" use:tip={`KOSPI 200 — 지수 띠에 실시간 항목이 없어 K200 옵션 체인의 기초 종가(KRX 일별 확정) · ${k200.attribution}`}>
          <span class="mk">KOSPI 200</span>
          <span class="mv tnum">{k200.underlying !== null ? level(k200.underlying) : '—'}</span>
          <span class="mw">{k200.session ? `${tradeDay(k200.session)} 확정 종가` : (k200.session_blank_reason ?? '기준일 없음')}</span>
        </div>
      {/if}
      <div class="m gauge">
        <span class="mk" use:tip={GAUGE_TIP}>{GAUGE_LABEL}</span>
        {#if fg}
          {@const fw = lakeWhen(fg)}
          <button type="button" class="gbtn" aria-label="{GAUGE_LABEL} {fg.value.value ?? '—'} — 누르면 추이와 구성 7지표" aria-haspopup="dialog" onclick={(e) => openFearGreed(e)}>
            <FearGreedGauge score={fg.value.value} reason={fg.value.value === null ? '산출 지표가 모자라 값 없음' : null} dim={fg.value.stale} />
          </button>
          <span class="mw">{#if fw.tone === 'warn'}<Mark tone="warn" reason={fw.full} />{/if}{fw.text}</span>
        {:else}
          <FearGreedGauge score={null} reason="{GAUGE_LABEL} 수집 기록 없음" />
          <span class="mw"><Mark tone="muted" text="값 없음" label={GAUGE_LABEL} reason="수집 기록 없음" /></span>
        {/if}
      </div>
      {#each krRow as s (s.key)}
        {@const sw = when(s)}
        {@const sd = direction(s.change_pct)}
        {@const resting = nightGaugeResting(s, krDay)}
        <button type="button" class="m" class:dim={s.status === 'STALE' || s.status === 'MISSING'} data-flash={flash[s.key]} aria-label={describe(s)} use:tip={[s.key === 'KR_FEAR_GREED' ? '생산자 야간 합성(야간선물·토큰화 perp·VIX 등가 평균)' : null, resting ? '국장 정규장 동안은 세 재료가 모두 빠져 계산하지 않음 — 장 마감 뒤 다시' : null, sw.full, hint(s)].filter(Boolean).join(' · ')} onclick={(e) => open(e, s)}>
          <span class="mk">{s.key === 'KR_FEAR_GREED' ? '야간 심리' : s.label}</span>
          <span class="mv tnum">{s.value !== null ? level(s.value) : resting ? '장중 쉼' : '—'}{#if changeShown(s) && s.change_pct !== null} <span class={sd ?? 'none'}>{pct(s.change_pct)}</span>{/if}</span>
          <span class="mw">{#if resting}장 마감 뒤 다시{:else}{#if sw.tone === 'warn'}<Mark passive tone="warn" reason={sw.full} />{/if}{sw.text}{/if}</span>
        </button>
      {/each}
    </div>
  {:else if usb}
    {@const total = (usb.adv ?? 0) + (usb.unch ?? 0) + (usb.dec ?? 0)}
    <!-- 둘째 줄(미장) — 미장 시장 폭(서버 `us_breadth_*`, 완료 세션 하나). 국장 시장 폭 칸과 같은 꼴, 수 · 세션은 툴팁. -->
    <div class="more" role="group" aria-label="미장 시장 폭">
      <div class="m" class:dim={usb.head.stale} use:tip={usBreadthTip(usb)}>
        <span class="mk">미장 시장 폭</span>
        <span class="bbar" role="img" aria-label="미장 상승 {usb.adv ?? '—'} · 보합 {usb.unch ?? '—'} · 하락 {usb.dec ?? '—'}">
          <span class="b-up" style:width={share(usb.adv, total)}></span>
          <span class="b-flat" style:width={share(usb.unch, total)}></span>
          <span class="b-down" style:width={share(usb.dec, total)}></span>
        </span>
        <span class="mv tnum"><span class="up">상승 {usb.adv ?? '—'}</span> · <span class="down">하락 {usb.dec ?? '—'}</span></span>
      </div>
    </div>
  {/if}
{/snippet}

<Zone id={ID} title={ZONES[ID].title} {meta}>
  {#snippet body(brief)}
    <TopicBody state={strip} topic="indexStrip">
      {#snippet skeleton()}<div class="ghost"></div>{/snippet}
      {#snippet children(_env)}
        {#if brief}
          <!-- 폰 요약(시안 A todayPhone) = 고른 시장 쪽 네 칸(2 × 2, 작은 차트 포함) + 국장이면 공탐지수 한 줄. 나머지는 [전체 보기] 시트. -->
          <div class="tiles ph" role="group" aria-label="대표 지수">
            {#each tiles.slice(0, 4) as it (it.key)}{@render tile(it, true)}{/each}
          </div>
          {#if kr}
            <PhoneRow
              title={GAUGE_LABEL}
              line={fg === null ? '수집 기록 없음' : fg.value.value === null ? '산출 지표가 모자라 값 없음' : fg.value.stale ? `지연 · ${lakeWhen(fg).text}` : '0 공포 · 100 탐욕'}
              value={fg?.value.value != null ? fg.value.value.toFixed(fg.value.value % 1 === 0 ? 0 : 1) : null}
              onopen={fg ? () => overlays.open('popover', { type: 'fearGreed', market: 'KR' }, { anchor: focused() }) : undefined}
            />
          {/if}
        {:else}
          <div class="tiles" role="group" aria-label="지수 · 환율 · 변동성" style:--n={tiles.length}>
            {#each tiles as it (it.key)}{@render tile(it, false)}{/each}
          </div>
          {@render more()}
        {/if}
      {/snippet}
    </TopicBody>
  {/snippet}
</Zone>

<style>
  .ghost {
    height: 132px;
  }

  /* 8칸 한 줄 — 칸 사이 가는 세로선, 위아래 가는 선(시안 A .tiles). 좁으면 4칸 × 2줄. */
  .tiles {
    display: grid;
    grid-template-columns: repeat(var(--n, 8), minmax(0, 1fr));
    border-block: 1px solid var(--line);
  }

  .tile {
    display: grid;
    align-content: start;
    gap: 2px;
    min-width: 0;
    padding: 10px 14px;
    text-align: left;
    border-right: 1px solid var(--line);
    border-radius: 0;
  }

  .tile:last-child {
    border-right: 0;
  }

  .tile:hover .lbl {
    color: var(--ink2);
  }

  .lbl {
    font-size: var(--fs-12);
    line-height: 16px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .val {
    font: 500 18px / 1.3 var(--f-mono);
    color: var(--ink);
  }

  .chg {
    font: 400 var(--fs-13) / 1.3 var(--f-mono);
  }

  .spk {
    display: block;
    margin: 4px 0 2px;
    min-height: 28px;
  }

  .when {
    font-size: var(--fs-12);
    line-height: 16px;
    color: var(--ink3);
    overflow-wrap: anywhere;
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

  .dim .val,
  .dim .chg,
  .dim .mv {
    opacity: 0.6;
  }

  /* 둘째 줄 — 이름(작게) · 값 · 시각, 칸 사이 여백만(상자 없음). */
  .more {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: 12px 32px;
    padding: 12px 0 0;
  }

  .m {
    display: grid;
    align-content: start;
    gap: 2px;
    min-width: 0;
    text-align: left;
    border-radius: 2px;
  }

  .mk {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mv {
    font: 400 var(--fs-14) / 1.3 var(--f-mono);
    color: var(--ink);
  }

  .mw {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .bbar {
    display: flex;
    width: 148px;
    height: 5px;
    margin: 4px 0 2px;
    border-radius: 2px;
    overflow: hidden;
    background: var(--s2);
  }

  .b-up {
    background: var(--up);
  }

  .b-flat {
    background: var(--line2);
  }

  .b-down {
    background: var(--down);
  }

  .gauge {
    grid-template-columns: 112px auto;
    column-gap: 12px;
    align-items: center;
  }

  .gauge > .mk {
    grid-column: 1 / -1;
  }

  .gbtn {
    border-radius: 2px;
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

  @media (prefers-reduced-motion: reduce) {
    [data-flash='a'],
    [data-flash='b'] {
      animation: none;
    }
  }

  @media (max-width: 1280px) {
    .tiles {
      grid-template-columns: repeat(4, minmax(0, 1fr));
    }

    .tile:nth-child(4n) {
      border-right: 0;
    }

    .tile:nth-child(n + 5) {
      border-top: 1px solid var(--line);
    }

    /* 칸 수가 4의 배수가 아니면(국장 낮 = 야간선물 뺀 7칸) 마지막 칸이 남은 자리를 채운다 — 줄 끝에 빈 칸이 생기지 않게. */
    .tile:nth-child(4n + 3):last-child {
      grid-column: span 2;
      border-right: 0;
    }

    .tile:nth-child(4n + 1):last-child {
      grid-column: 1 / -1;
    }

    .tile:nth-child(4n + 2):last-child {
      grid-column: span 3;
      border-right: 0;
    }

    .spk {
      max-width: 240px;
    }
  }

  /* 폰(시트 포함) — 두 칸씩, 칸 사이 세로선 없이 간격만(2026-09-28 폰 피드백). */
  @media (max-width: 760px) {
    .tiles,
    .tiles.ph {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      column-gap: 16px;
      border-bottom: 0;
    }

    .tile,
    .tile:nth-child(4n) {
      padding: 10px 0;
      border-right: 0;
      border-bottom: 1px solid var(--line);
    }

    .tile:nth-child(n + 5) {
      border-top: 0;
    }

    /* 두 칸 줄 — 짝수 칸은 그대로 채워진다(넷 줄의 '셋 칸 채움'을 되돌림). */
    .tile:nth-child(4n + 2):last-child {
      grid-column: auto;
    }

    .val {
      font-size: 17px;
    }

    .more {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 16px;
    }

    .gauge {
      grid-column: 1 / -1;
    }
  }
</style>
