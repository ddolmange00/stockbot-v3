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
   */
  import { desk } from '../../../data/client.svelte';
  import type { External, Row } from '../../../data/briefing';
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
</script>

{#snippet observeLead()}<ObserveMark code={topic.env?.data.external.authority ?? null} label={ZONES[ID].title} />{/snippet}

<!-- 2026-10-26 정민님 폰 점검: "토큰화 3 · 등록 256 · 연결 안 됨 254 · 행 2" 같은 개수 대신 행 자체(이름 · 원화 환산가 · 등락 · 원주 종가 ·
     순 포지션)를 바로 보인다. 행이 하나도 없으면 구획째 서지 않는다(빈 칸 · 사유 문장 없음). 개수 · 원천 상태는 머리 툴팁. -->
{#snippet rowLine(key: Part['key'], r: Row)}
  {@const name = sv(r, 'display_name') ?? sv(r, 'name') ?? sv(r, 'symbol') ?? '—'}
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
  </Zone>
{/if}

<style>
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
