<script lang="ts">
  /**
   * 자동매매 › 포트폴리오 · 섹터 · 보유(TERDIEN v2 시안 V2AutoSetups, 2026-10-21 — DESK-1101 §5-10 으로 후보에서 옮김) — 섹터별 보유 종목 수 · 평가 비중 ·
   * 평가액과 비중 도넛은 `ui.portfolio_risk.v1` `sectors[]`(러너 장부 — 시장 기본(모의) 계좌) 그대로. 답은 PortfolioTab 이 한 번 읽어 넘긴다(보유
   * 목록 · 포트 위험과 같은 답 — 두 번 읽지 않는다). 섹터 노출은 이 구획 한 곳(포트 위험의 섹터 도넛을 합침 — 같은 사실 두 정본 금지).
   * 상한 값 · 주문 대기 · 열린 후보의 섹터는 서버가 싣지 않는다 — 러너 계획기는 상한을 미진입 조건 `SECTOR_HOLD_CAP{sector,held}` 로만 내보냈고,
   * 러너 기록 세대 29부터 미진입 기록을 저장하지 않아 보류된 후보 이름도 옮길 원천이 없다. 그래서 칸(빈 자리 · n/5 · 보류 이름)을 그리지 않는다.
   * 화면이 상한을 세거나 판정하지 않는다.
   */
  import type { PortfolioRiskData } from '../../data/portfolioRisk';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import PhoneAlloc from '../../widgets/PhoneAlloc.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import Section from './Section.svelte';
  import { donutArcs } from './view';

  let {
    market,
    d,
    error = null,
    onretry,
  }: {
    market: RuntimeMarket;
    /** 그 시장의 포트 위험 답(부모가 읽음) — 받는 중이면 null. */
    d: PortfolioRiskData | null;
    error?: FetchError | null;
    onretry: () => void;
  } = $props();

  const max = $derived(Math.max(1, ...(d?.sectors ?? []).map((s) => s.holdings)));
  const pctText = (bp: number | null) => (bp === null ? '—' : `${(bp / 100).toFixed(1)}%`);
  const digits = $derived(market === 'KR' ? 0 : 2);
  const money = (v: number) => `${v < 0 ? '−' : ''}${Math.abs(v).toLocaleString('ko-KR', { minimumFractionDigits: digits, maximumFractionDigits: digits })}`;
  /** 섹터 조각 — 무채색 단계(색은 등락에만 쓴다). */
  const arcs = $derived(d ? donutArcs(d.sectors.map((s) => ({ key: s.id, share_bp: s.weight_bp }))) : []);
  const order = $derived(new Map((d?.sectors ?? []).map((s, i) => [s.id, i])));
  const shade = (i: number) => `color-mix(in srgb, var(--ink) ${Math.max(18, 92 - i * 14)}%, transparent)`;
</script>

<Section dense id="{market}-sectors" title="섹터 · 보유" meta={d ? { tone: 'muted', text: `보유 ${d.summary.holdings}종목`, tip: d.rules.sector } : null}>
  {#if error && !d}
    <ErrorState {error} {onretry} compact />
  {:else if !d}
    <SkLines lines={4} />
  {:else}
    {#if d.sectors.length === 0}
      <p class="blank">{d.account_blank_reason ?? '보유 없음 — 섹터 노출 없음'}</p>
    {:else if viewport.narrow}
      <!-- 폰(10-27 폰 시안 ← Portfolio Allocation): 평가 비중을 칸 나눈 막대 하나 + 범례 줄(섹터 · 보유 종목 수 · 비중). 비중은 서버 값 그대로. -->
      <PhoneAlloc
        label="섹터별 평가 비중"
        items={d.sectors.map((s) => ({ key: s.id, label: s.name, pct: s.weight_bp === null ? 0 : s.weight_bp / 100, aside: `${s.holdings}종목`, value: pctText(s.weight_bp) }))}
      />
    {:else}
      <div class="board">
        <!-- 가운데 글자는 SVG 밖 HTML(12px 이상 — viewBox 축척을 타지 않게). -->
        <div class="dwrap">
          <svg class="donut" viewBox="0 0 100 100" role="img" aria-label="섹터별 평가 비중 · 평가액 {money(d.summary.market_value_total)}">
            <circle cx="50" cy="50" r="42" class="track" />
            {#each arcs as a (a.key)}<path d={a.d} class="arc" style:stroke={shade(order.get(a.key) ?? 0)} />{/each}
          </svg>
          <div class="dc" aria-hidden="true">
            <span class="c1">평가액</span>
            <span class="c2 tnum">{money(d.summary.market_value_total)}</span>
          </div>
        </div>
        <div class="rows">
          <div class="sx head" aria-hidden="true"><span>섹터</span><span>보유</span><span class="r">비중</span><span class="r">평가액</span></div>
          {#each d.sectors as s, i (s.id)}
            <div class="sx">
              <span class="nm"><i class="sw" style:background={shade(i)} aria-hidden="true"></i>{s.name}</span>
              <span class="cnt"><span class="meter" aria-hidden="true"><i style:width="{(s.holdings / max) * 100}%"></i></span><span class="tnum r">{s.holdings}</span></span>
              <span class="tnum r">{pctText(s.weight_bp)}</span>
              <span class="tnum r">{money(s.market_value)}</span>
            </div>
          {/each}
        </div>
      </div>
    {/if}
  {/if}
</Section>

<style>
  .board {
    display: flex;
    flex-wrap: wrap;
    gap: 12px 20px;
    align-items: flex-start;
  }

  .rows {
    flex: 1 1 260px;
    min-width: 0;
  }

  .donut {
    width: 112px;
    height: 112px;
    flex: none;
  }

  .donut .track {
    fill: none;
    stroke: var(--line);
    stroke-width: 1;
  }

  .donut .arc {
    fill: none;
    stroke-width: 9;
    stroke-linecap: butt;
  }

  .dwrap {
    position: relative;
    flex: none;
  }

  /* 도넛 가운데 — 구멍(지름 약 84px) 안에 두 줄, 글자 12px. */
  .dc {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 1px;
    pointer-events: none;
  }

  .dc .c1 {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .dc .c2 {
    font-size: var(--fs-12);
    font-weight: 600;
    color: var(--ink);
    white-space: nowrap;
  }

  .sx {
    display: grid;
    grid-template-columns: minmax(80px, 1.2fr) minmax(80px, 1fr) 56px minmax(84px, auto);
    gap: 12px;
    align-items: center;
    padding: 7px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .sx.head {
    padding-top: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .nm {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .sw {
    display: inline-block;
    width: 8px;
    height: 8px;
    margin-right: 6px;
    border-radius: 50%;
  }

  .cnt {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 24px;
    gap: 8px;
    align-items: center;
  }

  .meter {
    position: relative;
    height: 6px;
    border-radius: 4px;
    background: var(--s3);
  }

  .meter i {
    position: absolute;
    inset: 0 auto 0 0;
    border-radius: 4px;
    background: var(--ink2);
  }

  .r {
    text-align: right;
  }

  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
