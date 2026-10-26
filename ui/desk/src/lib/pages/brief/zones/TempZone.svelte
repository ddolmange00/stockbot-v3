<script lang="ts">
  /**
   * A 시장 — ui.index_strip.v1 항목(§14 10개)을 한 줄 호가판으로(2026-09-24 대표님 "한줄로 쭉") — 국장 묶음 | 미장 묶음을 나란히,
   * 묶음 폭은 칸 수에 비례. 박스 없이 가는 세로선으로 종목을 나눈다. 어떤 폭에서도 한 줄 — 칸이 모자라면 줄 안에서만 가로로 민다
   * (세로로 쌓지 않는다 — 2026-09-24 대표님 "한줄로 펼치라는게 세로가 아니잖아").
   * 현물 아래 파생(2026-09-24 대표님 "선물시세는 현물시세 밑에 들어가는게 맞다"): KOSPI ← KOSPI200 야간선물·perp
   * (美 지수 선물 ES=F·NQ=F 는 2026-10-18 에 빠졌다 — 원천이 Yahoo 뿐, 약관이 자동 수집 금지). 묶음 표에 없는 항목은 제 칸에 따로 선다(버리지 않는다).
   * 시장 줄 끝의 게이지(누르면 마우스 옆 상세 팝오버) — 국장 = KOSPI 공포·탐욕(ui.market_context.v1 서버 산출 — 장중 실시간
   * `kr_mkt_fear_greed_kospi`, 실시간이 아직 없거나 멈춘 뒤면 더 늦은 거래일 종가 `…_daily`, market_context.ts fearGreedOf —
   * 2026-09-24 대표님 "실시간 공탐지수로 해야지 … 낮동안의 실시간으로도"), 그 아래 한 줄에 야간 심리(생산자
   * KR_FEAR_GREED = 야간선물·토큰화 perp·VIX 합성, 누르면 P-08). 나이·마감 판정은 서버 값 그대로. 미장 줄에는 게이지가 없다 —
   * CNN 공포·탐욕(`us_mkt_fear_greed_cnn`)은 2026-10-18 리드 결정으로 수집을 뺐다 — CNN 약관(§3 — 내려받은 자료는 개인 용도만,
   * 복제 금지)이 자동 이용을 허락하지 않음(약관 부록 C5). lake 에 남은 행은 그대로(owner 결정), 원천이 없는 항목은 화면에서
   * 내린다(대표님 규칙) — 빈 게이지도 그리지 않는다.
   * 국장 시장 수준 값(ui.market_context.v1, DAT-22 — 2026-09-24 대표님 "국장정보만 들어갈거면 … 그냥 시장탭에 두면 되는거
   * 아니야?")도 이 줄에: VKOSPI = 게이지 앞 칸(미장 VIX 자리와 같은 결, 장중 실시간 또는 거래일 종가 + KIS 전일 대비율, 누르면 추이
   * 팝오버), KOSPI·KOSDAQ 칸 아래 = 시장 폭(상승·보합·하락 막대 + 상승·하락 종목 수, 나머지는 툴팁)과 장이 열리기 전(서버가 낡았다고
   * 보기 전)만 장전 예상 등락률. 수급 표는 국장 탭에서만 이 줄 오른쪽 D 칸으로 선다(TodayBoard — 2026-09-27 대표님 "수급은 국장만,
   * 시장과 수급을 한 줄에"). 통합·미장 탭에는 수급이 없다.
   * 공탐 이름 = 국장 공탐지수(2026-09-27 대표님 — 원천은 상세 팝오버에만).
   * 낡은 값은 글자 "지연" 대신 시각 옆 호박 점 하나(사유·as-of 는 칸 툴팁 — §4.6 2026-09-27).
   * 등락 = 한국 관례 색(기준 없는 야간선물·perp 등락은 싣지 않음), 상태·시각은 자연어 한 줄(STALE 이면 "지연 · as-of").
   * 값이 바뀐 칸만 600ms 플래시. 누르면 P-08 지수 팝오버.
   */
  import { untrack } from 'svelte';
  import { desk } from '../../../data/client.svelte';
  import { changeShown, type IndexItem } from '../../../data/contracts';
  import {
    fearGreedOf,
    krBreadth,
    krPreopen,
    lakeIndexOf,
    type FeatureValue,
    type KrBreadth,
  } from '../../../data/market_context';
  import { ago, direction, kstDay, kstStamp, level, pct, tradeDay } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import FearGreedGauge from '../../../widgets/FearGreedGauge.svelte';
  import PhoneTiles from '../../../widgets/PhoneTiles.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import { ZONES, type ZoneId } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import { generatedLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'A';
  const strip = $derived(desk.indexStrip);
  const meta = $derived(strip.env ? generatedLine(strip.env.generated_at, now.ms) : '');

  /** 파생 → 그 기초 현물(생산자 key). */
  const UNDER: Readonly<Record<string, string>> = { KR_NIGHT_FUTURES: 'KOSPI', KR200_PERP: 'KOSPI' };
  /** 국장 줄 끝 게이지 아래 야간 심리의 생산자 key(국장 줄에만 — 미장 줄에는 게이지가 없다). */
  const GAUGE_KEY = 'KR_FEAR_GREED';
  /** 국장 줄 끝 게이지 = lake 의 KOSPI 공포·탐욕(DAT-22, 서버 산출). 미장 CNN 게이지는 2026-10-18 에 내렸다(머리 주석). */
  const GAUGE_LABEL = '국장 공탐지수';
  const GAUGE_TIP =
    'KOSPI 공포·탐욕 — 7지표(모멘텀 · 주가 강도 · 시장 폭 · 풋/콜 · 변동성 · 정크본드 수요 · 안전자산 수요), 장중 실시간 — 0 공포 · 100 탐욕. 누르면 출처·추이·구성';
  const mc = $derived(desk.marketContext.env?.data ?? null);
  /** 국장 보드 칸(생산자 key) → 시장 폭·장전 예상 보드. */
  const BOARD_OF: Readonly<Record<string, 'kospi' | 'kosdaq'>> = { KOSPI: 'kospi', KOSDAQ: 'kosdaq' };
  const boardOf = (m: 'KR' | 'US', key: string) => (m === 'KR' && Object.hasOwn(BOARD_OF, key) ? BOARD_OF[key] : null);
  const MARKET_NAME: Readonly<Record<'KR' | 'US', string>> = { KR: '국장', US: '미장' };

  interface Row {
    market: 'KR' | 'US';
    mains: { item: IndexItem; subs: IndexItem[] }[];
    gauge: IndexItem | null;
  }

  const rows = $derived.by((): Row[] => {
    const items = strip.env?.data.items ?? [];
    // 두 시장 모두(승인 시안 BriefPC 지수 띠 10 — 고른 시장 묶음이 먼저).
    const markets: ('KR' | 'US')[] = market === 'KR' ? ['KR', 'US'] : ['US', 'KR'];
    return markets.map((m) => {
      const mine = items.filter((it) => it.market === m);
      const keys = new Set(mine.map((it) => it.key));
      const isSub = (it: IndexItem) => Object.hasOwn(UNDER, it.key) && keys.has(UNDER[it.key]);
      const mains = mine
        .filter((it) => it.key !== GAUGE_KEY && !isSub(it))
        .map((item) => ({ item, subs: mine.filter((s) => isSub(s) && UNDER[s.key] === item.key) }));
      return { market: m, mains, gauge: m === 'KR' ? (mine.find((it) => it.key === GAUGE_KEY) ?? null) : null };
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
    // 낡은 값의 글자는 시각만 — "지연" 은 옆 호박 점(Mark)과 툴팁(full)이 말한다.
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
    if (it.status === 'MISSING') return { text: it.blank_label ?? '값 없음', full: it.blank_reason ?? '값 없음', tone: 'muted' };
    const t = say('status', it.status);
    return { text: t, full: t, tone: 'muted' };
  }

  function open(event: MouseEvent, it: IndexItem) {
    overlays.open('popover', { type: 'index', key: it.key }, { anchor: event.currentTarget as HTMLElement });
  }

  /** 공포·탐욕 상세 = 누른 마우스 옆(2026-09-24 대표님). 키보드로 누르면(detail 0) 게이지 옆. */
  function openFearGreed(event: MouseEvent) {
    const point = event.detail > 0 ? { x: event.clientX, y: event.clientY } : null;
    overlays.open('popover', { type: 'fearGreed', market: 'KR' }, { point, anchor: event.currentTarget as HTMLElement });
  }

  /** 방금 누른 단추(폰 행) — 팝오버 앵커. 없으면 null(팝오버가 화면 위 가운데에 선다). */
  const focused = () => (document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : null);

  /** 폰 행의 지수 팝오버(행에는 마우스 위치가 없다). */
  function openAt(it: IndexItem) {
    overlays.open('popover', { type: 'index', key: it.key }, { anchor: focused() });
  }

  /**
   * 폰 행의 회색 한 줄 — 실시간이면 없음(머리 상태 줄이 시각을 말한다), 지연 · 마감 · 값 없음만 짧게. 서버 공백 표지("확인 보류 · 원값 …")는
   * 첫 마디만 — 원값 · 사유 전문은 시트 · 팝오버.
   */
  function phoneState(it: IndexItem): string | null {
    if (it.status === 'LIVE') return null;
    if (it.status === 'MISSING') return (it.blank_label ?? '값 없음').split(' · ')[0];
    const w = when(it);
    return it.status === 'STALE' ? `지연 · ${w.text}` : w.text;
  }

  function openLake(event: MouseEvent, name: 'vkospi') {
    overlays.open('popover', { type: 'lakeIndex', name }, { anchor: event.currentTarget as HTMLElement });
  }

  function share(n: number | null, total: number): string {
    return n === null || total === 0 ? '0%' : `${((n / total) * 100).toFixed(2)}%`;
  }

  /** 시장 폭 툴팁 — 칸에 싣지 않은 수(보합 · 상한 · 하한 · 서버 상승 비율)와 기준 시각. */
  function breadthTip(b: KrBreadth): string {
    const ratio = b.ratio && b.ratio.value !== null ? `${(b.ratio.value * 100).toFixed(1)}%` : '—';
    const at = lakeWhen({ value: b.head, basis: 'live' }).text;
    return `시장 폭 — 상승 ${b.adv ?? '—'} · 보합 ${b.unch ?? '—'} · 하락 ${b.dec ?? '—'} · 상한 ${b.limitUp ?? '—'} · 하한 ${b.limitDown ?? '—'} · 상승 비율 ${ratio}(상승 ÷ (상승 + 하락), 서버 산출) · ${at}`;
  }

  /** lake 값의 시각 한 줄 — 일별 = "〈거래일〉 종가", 서버가 낡았다고 보면 "지연", 장이 닫혀 마지막 장의 값이면 "마감". */
  function lakeWhen(pick: { value: FeatureValue; basis: 'live' | 'daily' }): { text: string; full: string; tone: 'warn' | 'muted' } {
    const v = pick.value;
    const at = pick.basis === 'daily' ? `${tradeDay(kstDay(Date.parse(v.ts)))} 종가` : kstStamp(v.ts, now.ms);
    if (v.stale) return { text: at, full: `지연 · ${at}`, tone: 'warn' };
    const t = v.market_closed ? `${at} 마감` : at;
    return { text: t, full: t, tone: 'muted' };
  }
</script>

<!-- 폰 메인 = 대표 지수 두 칸 + 공탐지수(승인 시안 Main), 환율 · 파생 · 등락 종목 수 · VKOSPI 는 [전체 보기] 시트. -->
<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
  {#snippet body(brief)}
  <TopicBody state={strip} topic="indexStrip">
    {#snippet skeleton()}<div class="ghost"></div>{/snippet}
    {#snippet children(_env)}
      {#if brief}
        <!-- 폰 요약(10-27 폰 시안 문법): 대표 지수 · 공탐지수 = 2열 타일(이름 · 값(등락 색) · 등락 · 상태). 시각 · 원값 · 시장 폭 ·
             파생 · 환율 · VKOSPI 는 [전체 보기] 시트, 타일을 누르면 지수 팝오버. -->
        {@const fg = mc ? fearGreedOf(mc, 'KR') : null}
        <PhoneTiles
          label="대표 지수"
          tiles={[
            ...rows.flatMap((row) => row.mains.slice(0, 2).map(({ item: it }) => {
              const shown = changeShown(it) && it.change_pct !== null;
              const dir = shown ? direction(it.change_pct) : null;
              return {
                key: it.key,
                label: it.label,
                value: it.value !== null ? level(it.value) : null,
                tone: dir === 'up' ? ('up' as const) : dir === 'down' ? ('down' as const) : null,
                change: shown ? `${dir === 'up' ? '▲ ' : dir === 'down' ? '▼ ' : ''}${pct(it.change_pct as number)}` : null,
                note: phoneState(it),
                aria: describe(it),
                onopen: () => openAt(it),
              };
            })),
            // 공탐지수는 지수 넷(2 × 2) 아래 한 줄 전체.
            ...(rows.some((row) => row.market === 'KR')
              ? [
                  {
                    key: 'fear-greed-kr',
                    wide: true,
                    label: GAUGE_LABEL,
                    value: fg?.value.value != null ? fg.value.value.toFixed(fg.value.value % 1 === 0 ? 0 : 1) : null,
                    change: fg?.value.value != null ? '0 공포 · 100 탐욕' : null,
                    note: fg === null ? '수집 기록 없음' : fg.value.value === null ? '산출 지표가 모자라 값 없음' : fg.value.stale ? `지연 · ${lakeWhen(fg).text}` : null,
                    aria: `${GAUGE_LABEL} ${fg?.value.value ?? '값 없음'} — 누르면 추이와 구성 7지표`,
                    onopen: fg ? () => overlays.open('popover', { type: 'fearGreed', market: 'KR' }, { anchor: focused() }) : undefined,
                  },
                ]
              : []),
          ]}
        />
      {:else}
      <div class="line">
        {#each rows as row (row.market)}
          {@const vk = row.market === 'KR' && mc ? lakeIndexOf(mc, 'vkospi') : null}
          {@const k200 = row.market === 'KR' ? (desk.macroPanel.env?.data.k200_options ?? null) : null}
          <div class="grp" style:--n={row.mains.length + (row.market === 'KR' ? 1 : 0) + (vk ? 1 : 0) + (k200 ? 1 : 0)}>
            <p class="gname">{MARKET_NAME[row.market]}</p>
            <div class="cells">
              {#each brief ? row.mains.slice(0, 2) : row.mains as { item: it, subs } (it.key)}
                {@const dir = direction(it.change_pct)}
                {@const w = when(it)}
                {@const board = boardOf(row.market, it.key)}
                {@const br = board && mc ? krBreadth(mc, board) : null}
                {@const pre = board && mc ? krPreopen(mc, board) : null}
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
                    <span class="when">{#if w.tone === 'warn'}<Mark passive tone="warn" reason={w.full} />{/if}{w.text}</span>
                  </button>
                  {#if !brief && pre && pre.change.value !== null}
                    {@const pd = direction(pre.change.value)}
                    <p
                      class="pre"
                      use:tip={`장전 동시호가 예상 — 예상 상승 ${pre.adv ?? '—'} · 보합 ${pre.unch ?? '—'} · 하락 ${pre.dec ?? '—'} · ${kstStamp(pre.change.ts, now.ms)} 기준`}
                    >
                      <span>장전 예상</span>
                      <span class="pv tnum {pd ?? 'none'}">{pct(pre.change.value)}</span>
                    </p>
                  {/if}
                  {#if !brief && br}
                    {@const total = (br.adv ?? 0) + (br.unch ?? 0) + (br.dec ?? 0)}
                    <p class="breadth" class:dim={br.head.stale} use:tip={breadthTip(br)}>
                      <span class="bbar" role="img" aria-label="{it.label} 상승 {br.adv ?? '—'} · 보합 {br.unch ?? '—'} · 하락 {br.dec ?? '—'}">
                        <span class="b-up" style:width={share(br.adv, total)}></span>
                        <span class="b-flat" style:width={share(br.unch, total)}></span>
                        <span class="b-down" style:width={share(br.dec, total)}></span>
                      </span>
                      <span class="bnum tnum"><span class="up">상승 {br.adv ?? '—'}</span> · <span class="down">하락 {br.dec ?? '—'}</span></span>
                    </p>
                  {/if}
                  {#each brief ? [] : subs as s (s.key)}
                    {@const sd = direction(s.change_pct)}
                    {@const sw = when(s)}
                    <button type="button" class="sub" class:dim={s.status === 'STALE' || s.status === 'MISSING'} data-flash={flash[s.key]} aria-label={describe(s)} use:tip={[sw.full, hint(s)].filter(Boolean).join(' · ')} onclick={(e) => open(e, s)}>
                      <span class="slbl">{s.label}</span>
                      <span class="sval tnum">{s.value !== null ? level(s.value) : '—'}</span>
                      <span class="schg tnum {changeShown(s) && s.change_pct !== null ? sd : 'none'}">{changeShown(s) && s.change_pct !== null ? pct(s.change_pct) : '—'}</span>
                      {#if s.status !== 'LIVE'}<span class="swhen">{#if sw.tone === 'warn'}<Mark passive tone="warn" reason={sw.full} />{/if}{sw.text}</span>{/if}
                    </button>
                  {/each}
                </div>
              {/each}
              {#if !brief && k200}
                <!-- v2(정민님 "코스피 · 코스닥 · K200"): 지수 띠(ui.index_strip.v1)에 K200 현물 항목이 없어 옵션 체인의 기초 종가(KRX 일별 확정)를 보인다. -->
                <div class="cell">
                  <span class="q" use:tip={`KOSPI 200 — 지수 띠에 실시간 항목 없음(ui.index_strip.v1 항목 10에 K200 현물 없음) · 값은 K200 옵션 체인의 기초 종가 · ${k200.attribution}`}>
                    <span class="lbl">KOSPI 200</span>
                    <span class="val tnum">{k200.underlying !== null ? level(k200.underlying) : '—'}</span>
                    <span class="chg tnum none">{k200.underlying !== null ? '실시간 없음' : (k200.underlying_blank_reason ?? '종가 없음')}</span>
                    <span class="when">{k200.session ? `${tradeDay(k200.session)} 확정 종가` : (k200.session_blank_reason ?? '기준일 없음')}</span>
                  </span>
                </div>
              {/if}
              {#if !brief && vk && vk.value.value !== null}
                {@const vw = lakeWhen(vk)}
                {@const vc = vk.change?.value ?? null}
                {@const vd = direction(vc)}
                <div class="cell">
                  <button
                    type="button"
                    class="q"
                    class:dim={vk.value.stale}
                    aria-label="VKOSPI {level(vk.value.value)} {vc === null ? '' : pct(vc)} {vw.full} — 누르면 추이"
                    aria-haspopup="dialog"
                    use:tip={'KOSPI200 옵션 가격에 담긴 앞으로 30일 예상 변동성(연율 %) — 흔히 한국형 공포지수. 공포·탐욕 지수 안의 변동성 지표가 이 값을 쓴다'}
                    onclick={(e) => openLake(e, 'vkospi')}
                  >
                    <span class="lbl">VKOSPI</span>
                    <span class="val tnum">{level(vk.value.value)}</span>
                    <span class="chg tnum {vc !== null ? vd : 'none'}">
                      {#if vc === null}
                        등락 —
                      {:else}
                        {#if vd === 'up'}<span aria-hidden="true">▲ </span>{:else if vd === 'down'}<span aria-hidden="true">▼ </span>{/if}{pct(vc)}
                      {/if}
                    </span>
                    <span class="when">{#if vw.tone === 'warn'}<Mark passive tone="warn" reason={vw.full} />{/if}{vw.text}</span>
                  </button>
                </div>
              {/if}
              {#if row.market === 'KR'}
                {@const fg = mc ? fearGreedOf(mc, 'KR') : null}
                <div class="cell gauge-cell">
                  <span class="lbl" use:tip={GAUGE_TIP}>{GAUGE_LABEL}</span>
                  {#if fg}
                    {@const fw = lakeWhen(fg)}
                    <button
                      type="button"
                      class="gbtn"
                      aria-label="{GAUGE_LABEL} {fg.value.value ?? '—'} — 누르면 추이와 구성 7지표"
                      aria-haspopup="dialog"
                      onclick={(e) => openFearGreed(e)}
                    >
                      <FearGreedGauge score={fg.value.value} reason={fg.value.value === null ? '산출 지표가 모자라 값 없음' : null} dim={fg.value.stale} />
                    </button>
                    <span class="when">{#if fw.tone === 'warn'}<Mark tone="warn" reason={fw.full} />{/if}{fw.text}</span>
                  {:else}
                    <FearGreedGauge score={null} reason="{GAUGE_LABEL} 수집 기록 없음" />
                    <span class="when"><Mark tone="muted" text="값 없음" label={GAUGE_LABEL} reason="수집 기록 없음" /></span>
                  {/if}
                  {#if !brief && row.gauge}
                    {@const g = row.gauge}
                    {@const gw = when(g)}
                    <button type="button" class="night" aria-label={describe(g)} use:tip={['생산자 야간 합성(야간선물·토큰화 perp·VIX 등가 평균)', gw.full, hint(g)].filter(Boolean).join(' · ')} onclick={(e) => open(e, g)}>
                      <span class="nl">야간 심리</span>
                      <span class="nv tnum">{g.value !== null ? level(g.value) : '—'}</span>
                      <span class="swhen">{#if gw.tone === 'warn'}<Mark passive tone="warn" reason={gw.full} />{/if}{gw.text}</span>
                    </button>
                  {/if}
                </div>
              {/if}
            </div>
          </div>
        {/each}
      </div>
      {/if}
    {/snippet}
  </TopicBody>
  {/snippet}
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


  .gname {
    font-size: var(--fs-12);
    font-weight: 400;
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
    padding: 0 18px 0 0;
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
    color: var(--ink3);
  }

  .val {
    font: 400 15px / 1.3 var(--f-mono);
    color: var(--ink);
  }

  .chg {
    font: 400 var(--fs-12) / 1.3 var(--f-mono);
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
    font: 500 var(--fs-14) / 1.3 var(--f-mono);
    color: var(--ink2);
  }

  .schg {
    grid-area: c;
    font: 500 var(--fs-12) / 1.3 var(--f-mono);
  }

  .swhen {
    grid-area: w;
    font-size: 12px;
    line-height: 15px;
  }

  .gauge-cell {
    justify-items: start;
    gap: 6px;
  }

  .gbtn {
    border-radius: 2px;
  }

  /* 시장 폭 = 지수 칸 아래 한 줄(막대 + 상승·하락 수) — 파생 줄과 같은 가는 선 결. */
  .breadth {
    display: grid;
    gap: 4px;
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--line);
    min-width: 0;
  }

  .bbar {
    display: flex;
    height: 5px;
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

  .bnum {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .pre {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
    margin-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .pv {
    font: 500 var(--fs-12) / 1.3 var(--f-mono);
  }

  /* 야간 심리 = 게이지 아래 한 줄(이름 · 값 · 상태) — 파생 줄과 같은 결. */
  .night {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
    min-width: 0;
    padding-top: 6px;
    border-top: 1px solid var(--line);
    text-align: left;
    font-size: var(--fs-12);
  }

  .nl {
    color: var(--ink3);
  }

  .nv {
    font: 500 var(--fs-14) / 1.3 var(--f-mono);
    color: var(--ink2);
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
      font-size: 17px;
    }
  }

  /*
   * 폰(2026-09-28 대표님 폰 피드백 — 게이지 열이 잘리고 선물 값·등락이 겹치고 세로선이 칸을 가로지름): 한 줄 호가판 대신
   * 묶음(국장 · 미장)을 세로로 쌓고, 묶음 안 칸은 2열 격자. 가로 밀기 없음 · 칸 사이 세로선 없음(간격만) · 게이지 칸은 한 줄 전체.
   * 파생 줄은 값·등락이 모자라면 줄바꿈(겹치지 않게).
   */
  @media (max-width: 760px) {
    .line {
      display: grid;
      overflow-x: visible;
      padding-bottom: 0;
    }

    .grp {
      min-width: 0;
    }

    .grp + .grp {
      margin: 10px 0 0;
      padding: 10px 0 0;
      border-left: 0;
      border-top: 1px solid var(--line);
    }

    /* 시트(전체 보기)의 칸 격자 — 2026-10-26 폰 문법(정민님 "조밀조밀 보여줄 필요가 없을거같다"): 세 칸 → 두 칸 · 줄 사이 16px. */
    .cells {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      column-gap: 16px;
      row-gap: 16px;
    }

    .cell,
    .cell:first-child {
      padding: 0;
      border-left: 0;
    }

    .lbl {
      min-height: 0;
    }

    .gauge-cell {
      grid-column: 1 / -1;
      grid-template-columns: minmax(96px, 128px) minmax(0, 1fr);
      align-items: center;
      column-gap: 16px;
    }

    .gauge-cell > .lbl {
      grid-column: 1 / -1;
    }

    .gbtn {
      width: 100%;
      grid-row: span 2;
    }

    .gauge-cell > .when,
    .gauge-cell > .night {
      grid-column: 2;
    }

    .sub {
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      column-gap: 8px;
    }

    .slbl,
    .swhen {
      flex-basis: 100%;
    }
  }
</style>
