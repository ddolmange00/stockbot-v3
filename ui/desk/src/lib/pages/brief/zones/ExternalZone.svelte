<script lang="ts">
  /**
   * J 외부·야간 컨텍스트 — ui.briefing.v1 `external`(서버 `authority` = 연구 전용 → 이름 옆 관측 표지). 네 구획마다 상태 한 줄과 규모(행 수),
   * 면책 원문은 제목 옆 작은 표지의 툴팁. 행은 구획마다 목적형 한 줄(2026-09-27 대표님 "원시값 덤프 제거"):
   * 토큰화 주식·GDR = 이름 · 원화 환산 가격 · 등락 · 원주 종가 대비 · 거래소 간 차, 토큰화 시장 = 이름 · 가격 · 24시간 등락,
   * 외부 포지션 합의 = 이름 · 순 포지션 · 롱/숏 지갑 · 최근 순매매, 외부 컨텍스트 신호 = 이름 · 점수 · 판정 변화 · 품질.
   * 행의 원 키·값은 행 툴팁에만(숨기지 않음). 값은 생산자 값 그대로 — 만들지 않는다. 제품 AI 요약은 "AI 보조" 표기.
   */
  import { NO_REASON, reasonText } from '../../../blank';
  import { desk } from '../../../data/client.svelte';
  import type { External, Row, SectionState } from '../../../data/briefing';
  import { now } from '../../../now.svelte';
  import SkKeyValues from '../../../widgets/skeleton/SkKeyValues.svelte';
  import { say } from '../../../glossary';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import RowDefects from '../RowDefects.svelte';
  import TopicBody from '../TopicBody.svelte';
  import { sourcesLine, stateLine, type ZoneLine } from '../view';
  import { tip } from '../../../shell/tooltip.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import ObserveMark from '../../../widgets/state/ObserveMark.svelte';
  import { observeOnly } from '../../../widgets/state/observe';
  import { direction, kstStamp, level, pct } from '../../../format';
  import Zone from '../Zone.svelte';

  let { folded, ontoggle }: { folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'J';
  const topic = $derived(desk.briefing);
  const meta = $derived.by((): ZoneLine | string => {
    const x = topic.env?.data.external;
    if (!x) return zoneMeta(ZONES[ID]);
    return sourcesLine(
      [
        ['야간 상품', x.night_products.state],
        ['토큰화 시장', x.tokenized_markets.state],
        ['외부 포지션 합의', x.position_consensus.state],
        ['외부 컨텍스트 신호', x.context_signals.state],
      ],
      now.ms,
    );
  });

  interface Part {
    key: 'night' | 'tokenized' | 'consensus' | 'context';
    title: string;
    state: SectionState;
    size: string;
    note: string | null;
    /** null = 구획 없음(사유 = 구획 상태의 blank_reason). */
    rows: Row[] | null;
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

  function parts(x: External): Part[] {
    const night = x.night_products;
    return [
      {
        key: 'night',
        title: '토큰화 주식 · GDR',
        state: night.state,
        size: `토큰화 ${n(night.tokenized)} · GDR ${n(night.gdr)}`,
        note: night.source,
        rows: night.tokenized === null && night.gdr === null ? null : [...(night.tokenized ?? []), ...(night.gdr ?? [])],
      },
      {
        key: 'tokenized',
        title: '토큰화 시장',
        state: x.tokenized_markets.state,
        size: `국장 기초 ${x.tokenized_markets.kr_underlying.length} · 현물 연동 ${x.tokenized_markets.backed_spot.length}${
          x.tokenized_markets.counts ? ` · 전체 ${x.tokenized_markets.counts.map(([k, v]) => `${say('source', k, k)} ${v}`).join(' · ')}` : ''
        }`,
        note: x.tokenized_markets.source,
        rows: [...x.tokenized_markets.kr_underlying, ...x.tokenized_markets.backed_spot],
      },
      {
        key: 'consensus',
        title: '외부 포지션 합의',
        state: x.position_consensus.state,
        size: `등록 ${x.position_consensus.registered_count ?? '—'} · 연결 안 됨 ${x.position_consensus.unmapped_count ?? '—'} · 행 ${n(x.position_consensus.rows)}`,
        note: x.position_consensus.disclaimer,
        rows: x.position_consensus.rows,
      },
      {
        key: 'context',
        title: '외부 컨텍스트 신호',
        state: x.context_signals.state,
        size: `${x.context_signals.row_count ?? '—'}행${
          x.context_signals.by_judgment ? ` · ${x.context_signals.by_judgment.map(([k, v]) => `${say('judgment', k, k)} ${v}`).join(' · ')}` : ''
        }`,
        note: x.context_signals.authority ? `권한 ${x.context_signals.authority}` : null,
        rows: x.context_signals.top,
      },
    ];
  }
</script>

{#snippet observeLead()}<ObserveMark code={topic.env?.data.external.authority ?? null} label={ZONES[ID].title} />{/snippet}

<!-- 관측 표지는 서버가 판단 권한 0 을 밝혔을 때만 — 아니면 머리 정보 칸 자체를 두지 않는다(빈 칸 없음). -->
<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle} lead={observeOnly(topic.env?.data.external.authority) ? observeLead : undefined}>
  <div class="body">
    {#snippet rowLine(key: Part['key'], r: Row)}
      {@const name = sv(r, 'display_name') ?? sv(r, 'name') ?? sv(r, 'symbol') ?? '—'}
      {#if key === 'night'}
        {@const price = nv(r, 'perp_krw') ?? nv(r, 'gdr_krw')}
        {@const chg = nv(r, 'change_pct')}
        {@const close = nv(r, 'close_krw')}
        {@const diff = nv(r, 'cross_venue_diff_pct')}
        <span class="nm">{name}</span>
        <b class="tnum">{price === null ? '—' : `${Math.round(price).toLocaleString('ko-KR')}원`}</b>
        <span class="tnum dir-{direction(chg)}">{chg === null ? '—' : pct(chg)}</span>
        {#if close !== null}<span class="dim tnum">원주 종가 {Math.round(close).toLocaleString('ko-KR')}원{#if sv(r, 'close_date')} ({dayOf(sv(r, 'close_date'))}){/if}</span>{/if}
        {#if diff !== null}<span class="dim tnum">거래소 간 차 {pct(diff)}</span>{/if}
        <span class="dim">{say('source', sv(r, 'source_type'), sv(r, 'source_type') ?? '')}</span>
      {:else if key === 'tokenized'}
        {@const last = nv(r, 'last_price')}
        {@const chg = nv(r, 'change_24h_pct')}
        <span class="nm">{name}</span>
        <b class="tnum">{last === null ? '—' : `${level(last)} ${sv(r, 'quote_coin') ?? ''}`}</b>
        <span class="tnum dir-{direction(chg)}">24시간 {chg === null ? '—' : pct(chg)}</span>
        <span class="dim">{say('source', sv(r, 'product_kind'), sv(r, 'product_kind') ?? '')}</span>
      {:else if key === 'consensus'}
        {@const net = nv(r, 'net_notional_usd')}
        {@const recent = nv(r, 'recent_net_trade_usd')}
        <span class="nm">{name}</span>
        <b class="tnum dir-{direction(net)}">순 {usd(net)}</b>
        <span class="dim tnum">롱 지갑 {nv(r, 'long_wallets') ?? '—'} · 숏 지갑 {nv(r, 'short_wallets') ?? '—'}</span>
        {#if recent !== null}<span class="tnum dir-{direction(recent)}">최근 순매매 {usd(recent)}</span>{/if}
        {#if sv(r, 'position_blank_reason')}<Mark tone="muted" label="{name} 포지션" reason={sv(r, 'position_blank_reason') ?? ''} />{/if}
      {:else}
        {@const score = nv(r, 'aggregate_score')}
        {@const delta = nv(r, 'judged_delta')}
        <span class="nm">{name}</span>
        <span class="dim">{sv(r, 'market') === 'US' ? '미장' : sv(r, 'market') === 'KR' ? '국장' : ''}</span>
        <b class="tnum">점수 {score === null ? '—' : score.toFixed(1)}</b>
        <span class="tnum dir-{direction(delta)}">판정 변화 {delta === null ? '—' : delta > 0 ? `+${delta}` : String(delta).replace('-', '−')}</span>
        <span class="dim">{say('quality', sv(r, 'quality_status'), sv(r, 'quality_status') ?? '')}</span>
      {/if}
    {/snippet}
    <TopicBody state={topic} topic="briefing">
      {#snippet skeleton()}<div class="jbody"><SkKeyValues labels={['토큰화 주식 · GDR', '토큰화 시장', '외부 포지션 합의', '외부 컨텍스트 신호', 'AI 보조']} /></div>{/snippet}
      {#snippet children(env)}
        {@const x = env.data.external}
        <!-- 골격과 값이 같은 칸 높이(다섯 줄) — 펼치기(누름)만 칸을 늘린다. -->
        <div class="jbody">
          <ul class="parts">
            {#each parts(x) as p (p.key)}
              {@const line = stateLine(p.state, now.ms)}
              <li>
                <details>
                  <summary>
                    <span class="t">{p.title}</span>
                    {#if p.note}<Mark tone="muted" label="{p.title} 원천·면책" reason={p.note} />{/if}
                    <span class="size tnum">{p.size}</span>
                    <span class="st tone-{line.tone}">{line.text}</span>
                  </summary>
                  {#if p.rows === null}
                    <p class="note">구획 없음 — {reasonText(p.state.blank_reason, p.state.health)}</p>
                  {:else if p.rows.length === 0}
                    <p class="note">행 0{p.state.blank_reason ? ` — ${p.state.blank_reason}` : ''}</p>
                  {:else}
                    <ol class="rows">
                      {#each p.rows as r, i (i)}
                        <li use:tip={rawTip(r)}>{@render rowLine(p.key, r)}</li>
                      {/each}
                    </ol>
                  {/if}
                </details>
              </li>
            {/each}
          </ul>
          <!-- 제품 AI 요약 줄은 늘 한 줄(골격의 다섯째 줄) — 값이 오거나 비어도 칸 높이가 같다. -->
          {#if x.products_ai.external_products_summary}
            <p class="ai-line"><span class="ai">AI 보조</span><span class="t1">{x.products_ai.external_products_summary}</span></p>
          {:else}
            <p class="ai-line dim"><span class="ai">AI 보조</span><span class="t1">요약 없음 — {x.products_ai.blank_reason ?? NO_REASON}</span></p>
          {/if}
          <RowDefects defects={env.data.row_defects} prefixes={['$.data.external']} />
        </div>
      {/snippet}
    </TopicBody>
  </div>
</Zone>

<style>
  .body {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  /* 골격(이름·값 5줄)과 값(구획 4줄 + AI 줄)이 같은 최소 높이 — 두 모양 중 큰 쪽(구획 줄 = 26px + 경계 1px). */
  .jbody {
    min-height: calc(var(--kv-row-h) * 5 + 4px);
    min-width: 0;
  }

  .parts {
    display: grid;
  }

  details {
    border-bottom: 1px solid var(--line);
  }

  summary {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    min-height: var(--kv-row-h);
    padding: 4px 0;
    cursor: pointer;
    font-size: var(--fs-13);
  }

  .t {
    color: var(--ink);
    font-weight: 500;
  }

  .size {
    color: var(--ink2);
    font-size: var(--fs-12);
  }

  .st {
    margin-left: auto;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 상태 색은 앞 점에만 — 글자는 흐리게(§4.6 2026-09-27 "주의 문구가 사방에 너무 많아"). */
  .tone-warn::before {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: var(--warn);
  }

  .tone-crit::before {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: var(--crit);
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    padding: 0 0 6px;
  }

  .rows {
    display: grid;
    gap: 0;
    padding: 0 0 8px;
    margin: 0;
    list-style: none;
    font-size: var(--fs-13);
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
    font-weight: 600;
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

  .ai-line {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-height: var(--kv-row-h);
    min-width: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .t1 {
    min-width: 0;
    line-height: 1.6;
    overflow-wrap: anywhere;
  }

  .ai-line.dim {
    color: var(--ink3);
  }

  .ai {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink2);
    background: var(--s2);
    border-radius: var(--r-chip);
    padding: 2px 6px;
    height: fit-content;
  }
</style>
