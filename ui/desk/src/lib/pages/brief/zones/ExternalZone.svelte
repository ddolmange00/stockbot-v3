<script lang="ts">
  /**
   * J 외부·야간 컨텍스트 — ui.briefing.v1 `external`(서버 `authority` = 연구 전용 → 이름 옆 관측 표지). 구획마다 상태 한 줄과 규모(행 수),
   * 면책 원문은 제목 옆 작은 표지의 툴팁. 행은 구획마다 목적형 한 줄(2026-09-27 대표님 "원시값 덤프 제거"):
   * 토큰화 주식 = 이름 · 원화 환산 가격 · 등락 · 원주 종가 대비 · 거래소 간 차,
   * 외부 포지션 합의 = 이름 · 순 포지션 · 롱/숏 지갑 · 최근 순매매.
   * 행의 원 키·값은 행 툴팁에만(숨기지 않음). 값은 생산자 값 그대로 — 만들지 않는다.
   * 외부 컨텍스트 신호 · 제품 AI 요약은 퇴역 생산자(external_context_features · interpretation)와 함께 2026-10-21 지웠다(FIX-1021 B6).
   * 토큰화 시장 구획은 2026-10-18 에 내렸다 — 원천이 Bybit 뿐인데 약관 §6.3(k)가 자동 수집을 금지(원천 없는 항목은 화면에서 뺀다).
   * 2026-10-26 정민님 폰 점검: 구획마다 개수 줄(토큰화 n · 등록 n · 연결 안 됨 n · 행 n)과 접힌 상자를 없애고 행을 바로 보인다.
   * 행이 있는 구획만, 하나도 없으면 구획째 그리지 않는다. 개수 · 원천 상태는 머리 툴팁.
   * 2026-10-27 정민님 "가격만 있으면 되는게 아니라 변동성이 중요한거야": 행마다 움직임 크기 한 줄(`ui.market_direction.v1` `night` —
   * 토큰화 perp 는 그 종목 정규장 1년 하루 변동, 야간선물은 코스피 하루 변동과 견준 서버 문장)과 맨 위 K200 야간선물 행.
   */
  import { untrack } from 'svelte';
  import { desk, lookupSymbol } from '../../../data/client.svelte';
  import type { External, Row } from '../../../data/briefing';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import TextRow from '../../../widgets/TextRow.svelte';
  import { now } from '../../../now.svelte';
  import { say, term } from '../../../glossary';
  import { ZONES, type ZoneId } from '../board';
  import { sourcesLine, type ZoneLine } from '../view';
  import { tip } from '../../../shell/tooltip.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import ObserveMark from '../../../widgets/state/ObserveMark.svelte';
  import { observeOnly } from '../../../widgets/state/observe';
  import { direction, kstStamp, pct } from '../../../format';
  import Zone from '../Zone.svelte';
  import { NIGHT_FUTURE_KEY, type NightRead } from '../../../data/marketDirection';

  let { folded, ontoggle }: { folded?: boolean; ontoggle?: () => void } = $props();

  const ID = 'J' satisfies ZoneId;
  const topic = $derived(desk.briefing);
  const meta = $derived.by((): ZoneLine | string => {
    const x = topic.env?.data.external;
    if (!x) return '';
    const line = sourcesLine(
      [
        ['야간 상품', x.night_products.state],
        ['외부 포지션 합의', x.position_consensus.state],
      ],
      now.ms,
    );
    const c = x.position_consensus;
    const sizes = `토큰화 ${n(x.night_products.tokenized)} · 포지션 합의 등록 ${c.registered_count ?? '—'} · 연결 안 됨 ${c.unmapped_count ?? '—'} · 행 ${n(c.rows)}`;
    return { ...line, tip: `${line.tip} · ${sizes}` };
  });

  interface Part {
    key: 'night' | 'consensus';
    title: string;
    note: string | null;
    rows: Row[];
  }

  /** 행 값 읽기(형식 미정 행 — 숫자·글자만). */
  const nv = (r: Row, k: string): number | null => (typeof r[k] === 'number' && Number.isFinite(r[k]) ? (r[k] as number) : null);
  const sv = (r: Row, k: string): string | null => (typeof r[k] === 'string' && r[k] !== '' ? (r[k] as string) : null);
  const dayOf = (d: string | null) => (d ? `${d.slice(5, 7)}.${d.slice(8, 10)}` : '');
  /** 달러 명목 — 백만 이상은 "$9.92M"(표시 전용, 원값은 행 툴팁). */
  function usd(v: number | null): string {
    if (v === null) return '—';
    const a = Math.abs(v);
    const sign = v < 0 ? '−' : '';
    if (a >= 1e6) return `${sign}$${(a / 1e6).toFixed(2)}M`;
    if (a >= 1e3) return `${sign}$${(a / 1e3).toFixed(1)}K`;
    return `${sign}$${a.toFixed(0)}`;
  }
  /** 행 툴팁 — 종목 코드 · 거래소 · 수신 시각(KST) · 면책 원문(있는 것만). */
  function rawTip(r: Row): string | null {
    const at = sv(r, 'fetched_at_utc') ?? sv(r, 'fetched_at');
    const parts = [
      sv(r, 'symbol'),
      sv(r, 'linked_asset'),
      sv(r, 'venue'),
      at ? `수신 ${kstStamp(at, now.minute)}` : null,
      sv(r, 'disclaimer'),
      sv(r, 'blank_reason'),
      sv(r, 'judgment_reason'),
    ].filter((x): x is string => x !== null);
    return parts.length ? parts.join(' · ') : null;
  }

  /** 목록 길이 — 구획이 없어 null 이면 "—". */
  const n = (rows: Row[] | null) => (rows === null ? '—' : String(rows.length));

  /** 행이 있는 구획만(구획이 없거나 행 0 이면 뺀다 — 사유는 머리 툴팁의 원천 상태). */
  function parts(x: External): Part[] {
    const night = x.night_products;
    const all: (Omit<Part, 'rows'> & { rows: Row[] | null })[] = [
      { key: 'night', title: '토큰화 주식', note: night.source, rows: night.tokenized },
      { key: 'consensus', title: '외부 포지션 합의', note: x.position_consensus.disclaimer, rows: x.position_consensus.rows },
    ];
    return all.filter((p): p is Part => p.rows !== null && p.rows.length > 0);
  }
  const shown = $derived(topic.env ? parts(topic.env.data.external) : []);

  // ─── 폰(2026-10-26 폰 문법 — 코드 대신 이름, 값 없는 칸은 대시 없이 뺀다) ───
  /** 행 종목의 시장 — 토큰화 주식은 국장 원주, 합의는 6자리 숫자면 국장 · 아니면 미장(이름 찾기에만 쓴다). */
  const marketOf = (key: Part['key'], symbol: string) => (key === 'night' || /^\d{6}$/.test(symbol) ? 'KR' : 'US');
  /** 서버가 이름을 싣지 않은 행의 이름(종목 사전 — 급변 구획과 같은 길, PC · 폰 같은 길). */
  let looked = $state<Record<string, string>>({});
  const asked = new Set<string>();
  $effect(() => {
    for (const p of shown) {
      for (const r of p.rows) {
        const sym = sv(r, 'symbol');
        if (sym === null || sv(r, 'display_name') !== null || sv(r, 'name') !== null) continue;
        const m = marketOf(p.key, sym);
        const k = `${m}:${sym}`;
        if (asked.has(k)) continue;
        asked.add(k);
        void lookupSymbol(m, sym).then((res) => {
          const name = res.ref?.name;
          if (name) looked = { ...untrack(() => looked), [k]: name };
        });
      }
    }
  });
  /** 서버 움직임 크기(키 = 국장 종목코드 · 야간선물). */
  const nightReads = $derived(new Map<string, NightRead>((desk.marketDirection.env?.data.night ?? []).map((n) => [n.key, n])));
  const future = $derived(nightReads.get(NIGHT_FUTURE_KEY) ?? null);
  const futureValue = (n: NightRead) => (n.price === null ? null : n.price.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 }));
  const toneOfChange = (v: number) => (v === 0 ? null : v > 0 ? ('up' as const) : ('down' as const));
  /** 폰 행 — 이름 · 큰 값(원화 환산가 · 순 포지션) · 작은 값(등락 · 최근 순매매) · 시트의 회색 줄(나머지 값). 값 없는 칸은 싣지 않는다. */
  /** 행 이름 — 서버 이름 → 종목 사전 이름 → (둘 다 없으면) 종목 코드. */
  function rowName(key: Part['key'], r: Row): string {
    const sym = sv(r, 'symbol');
    return sv(r, 'display_name') ?? sv(r, 'name') ?? (sym ? (looked[`${marketOf(key, sym)}:${sym}`] ?? sym) : '이름 없음');
  }
  function phoneRow(key: Part['key'], r: Row): { name: string; value: string | null; tone: 'up' | 'down' | null; note: string | null; detail: string | null; read: string | null } {
    const sym = sv(r, 'symbol');
    const name = rowName(key, r);
    const toneOf = (v: number | null) => (v === null || v === 0 ? null : v > 0 ? ('up' as const) : ('down' as const));
    if (key === 'night') {
      const price = nv(r, 'perp_krw');
      const chg = nv(r, 'change_pct');
      const close = nv(r, 'close_krw');
      const diff = nv(r, 'cross_venue_diff_pct');
      const src = sv(r, 'source_type');
      const detail = [
        close !== null ? `원주 종가 ${Math.round(close).toLocaleString('ko-KR')}원${sv(r, 'close_date') ? ` (${dayOf(sv(r, 'close_date'))})` : ''}` : null,
        diff !== null ? `거래소 간 차 ${pct(diff)}` : null,
        src && term('source', src)?.known ? say('source', src) : null,
      ].filter((x): x is string => x !== null);
      const read = sym ? (nightReads.get(sym)?.read ?? null) : null;
      return { name, value: price === null ? null : `${Math.round(price).toLocaleString('ko-KR')}원`, tone: toneOf(chg), note: chg === null ? null : pct(chg), detail: detail.length ? detail.join(' · ') : null, read };
    }
    const net = nv(r, 'net_notional_usd');
    const recent = nv(r, 'recent_net_trade_usd');
    const long = nv(r, 'long_wallets');
    const short = nv(r, 'short_wallets');
    const detail = [long !== null ? `롱 지갑 ${long}` : null, short !== null ? `숏 지갑 ${short}` : null, recent !== null ? `최근 순매매 ${usd(recent)}` : null].filter((x): x is string => x !== null);
    return { name, value: net === null ? null : `순 ${usd(net)}`, tone: toneOf(net), note: null, detail: detail.length ? detail.join(' · ') : null, read: null };
  }
  /** 코드 모양 글(영문 · 숫자 · 기호만, 빈칸 없음) — 원천 id 묶음. 폰 시트에 글자로 올리지 않는다. */
  const CODE_LIKE = /^[A-Za-z0-9_+.:/-]+$/;
  /** 폰 요약 행 — 구획 순서(토큰화 → 합의) 그대로 이어서. */
  const phoneRows = $derived(shown.flatMap((p) => p.rows.map((row) => ({ key: p.key, title: p.title, row }))));
</script>

{#snippet observeLead()}<ObserveMark code={topic.env?.data.external.authority ?? null} label={ZONES[ID].title} />{/snippet}

<!-- 2026-10-26 정민님 폰 점검: "토큰화 3 · 등록 256 · 연결 안 됨 254 · 행 2" 같은 개수 대신 행 자체(이름 · 원화 환산가 · 등락 · 원주 종가 ·
     순 포지션)를 바로 보인다. 행이 하나도 없으면 구획째 서지 않는다(빈 칸 · 사유 문장 없음). 개수 · 원천 상태는 머리 툴팁. -->
{#snippet rowLine(key: Part['key'], r: Row)}
  {@const name = rowName(key, r)}
  {#if key === 'night'}
    {@const price = nv(r, 'perp_krw')}
    {@const chg = nv(r, 'change_pct')}
    {@const close = nv(r, 'close_krw')}
    {@const diff = nv(r, 'cross_venue_diff_pct')}
    {@const src = sv(r, 'source_type')}
    <span class="nm">{name}</span>
    <b class="tnum">{price === null ? '—' : `${Math.round(price).toLocaleString('ko-KR')}원`}</b>
    <span class="tnum dir-{direction(chg)}">{chg === null ? '' : pct(chg)}</span>
    {#if close !== null}<span class="dim tnum">원주 종가 {Math.round(close).toLocaleString('ko-KR')}원{#if sv(r, 'close_date')} ({dayOf(sv(r, 'close_date'))}){/if}</span>{/if}
    {#if diff !== null}<span class="dim tnum">거래소 간 차 {pct(diff)}</span>{/if}
    {#if src && term('source', src)?.known}<span class="dim">{say('source', src)}</span>{/if}
    {@const read = nightReads.get(sv(r, 'symbol') ?? '')?.read}
    {#if read}<span class="rd">{read}</span>{/if}
  {:else if key === 'consensus'}
    {@const net = nv(r, 'net_notional_usd')}
    {@const recent = nv(r, 'recent_net_trade_usd')}
    <span class="nm">{name}</span>
    <b class="tnum dir-{direction(net)}">순 {usd(net)}</b>
    <span class="dim tnum">롱 지갑 {nv(r, 'long_wallets') ?? '—'} · 숏 지갑 {nv(r, 'short_wallets') ?? '—'}</span>
    {#if recent !== null}<span class="tnum dir-{direction(recent)}">최근 순매매 {usd(recent)}</span>{/if}
  {/if}
{/snippet}
{#if shown.length}
  <!-- 관측 표지는 서버가 판단 권한 0 을 밝혔을 때만 — 아니면 머리 정보 칸 자체를 두지 않는다(빈 칸 없음). -->
  <Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle} lead={observeOnly(topic.env?.data.external.authority) ? observeLead : undefined}>
    {#snippet body(brief)}
    {#if brief}
      <!-- 폰 요약(2026-10-26 폰 문법) = 앞 세 행: 종목 이름 | 원화 환산가 · 등락(토큰화) 또는 순 포지션(합의). 나머지 값 · 원천 · 면책은 시트. -->
      {#if future}
        <PhoneRow title={future.name} line={future.read ?? future.basis} value={futureValue(future)} valueTone={toneOfChange(future.change_pct)} note={pct(future.change_pct)} />
      {/if}
      {#each phoneRows.slice(0, future ? 2 : 3) as x, i (i)}
        {@const pr = phoneRow(x.key, x.row)}
        <PhoneRow title={pr.name} line={pr.read ?? x.title} value={pr.value} valueTone={pr.tone} note={pr.note} />
      {/each}
    {:else if viewport.narrow}
      <!-- 시트 = 구획마다 원천 · 면책 한 줄 + 행 전부(값 · 원주 종가 · 거래소 간 차 · 지갑 수 · 최근 순매매를 회색 줄로). -->
      {#if future}
        <TextRow title={future.name} line={[future.read ?? future.read_blank_reason, future.basis].filter(Boolean).join(' · ')} value={futureValue(future)} valueTone={toneOfChange(future.change_pct)} aside={pct(future.change_pct)} />
      {/if}
      {#each shown as p (p.key)}
        <section class="pp">
          <h3 class="t">{p.title}</h3>
          <!-- 원천 · 면책 문장만 글자로(원천 id 묶음 "binance+…+kis" 같은 코드 모양은 화면 글자가 아니다). -->
          {#if p.note && !CODE_LIKE.test(p.note)}<p class="pn">{p.note}</p>{/if}
          {#each p.rows as r, i (i)}
            {@const pr = phoneRow(p.key, r)}
            <TextRow title={pr.name} line={[pr.read, pr.detail].filter(Boolean).join(' · ') || null} value={pr.value} valueTone={pr.tone} aside={pr.note} />
          {/each}
        </section>
      {/each}
    {:else}
    {#if future}
      <p class="fut"><span class="nm">{future.name}</span> <b class="tnum">{futureValue(future) ?? '—'}</b> <span class="tnum dir-{direction(future.change_pct)}">{pct(future.change_pct)}</span> <span class="rd">{future.read ?? future.read_blank_reason ?? ''}</span></p>
    {/if}
    <ul class="parts">
      {#each shown as p (p.key)}
        <li>
          <h3 class="t">{p.title}{#if p.note}<Mark tone="muted" label="{p.title} 원천·면책" reason={p.note} />{/if}</h3>
          <ol class="rows">
            {#each p.rows as r, i (i)}
              <li use:tip={rawTip(r)}>{@render rowLine(p.key, r)}</li>
            {/each}
          </ol>
        </li>
      {/each}
    </ul>
    {/if}
    {/snippet}
  </Zone>
{/if}

<style>
  /* 움직임 크기 한 줄(서버 문장) · 맨 위 야간선물 행. */
  .rd {
    color: var(--ink2);
  }

  .fut {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    margin: 0 0 12px;
  }

  /* 폰 시트의 구획(토큰화 주식 · 외부 포지션 합의) — 제목 · 원천 · 면책 한 줄 · 행. */
  .pp + .pp {
    margin-top: 20px;
  }

  .pp .t {
    margin: 8px 0 2px;
    font-size: var(--fs-aux);
  }

  .pn {
    margin: 0 0 4px;
    font-size: var(--fs-aux);
    line-height: 1.45;
    color: var(--ink3);
  }

  .parts {
    display: grid;
    gap: 12px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .t {
    display: flex;
    align-items: baseline;
    gap: 6px;
    margin: 0 0 2px;
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .rows {
    display: grid;
    gap: 0;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .rows li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 12px;
    padding: 4px 0;
    border-top: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  .rows .nm {
    min-width: 96px;
    color: var(--ink);
  }

  .rows b {
    font-weight: 400;
    color: var(--ink);
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }
</style>
