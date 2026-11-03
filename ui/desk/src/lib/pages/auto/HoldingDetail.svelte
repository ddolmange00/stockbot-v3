<script lang="ts">
  /**
   * 자동매매 › 포트폴리오 — 고른 종목 상세(PC 오른쪽 패널 · 폰 아래 시트, 같은 부품). 공용 종목 상세(`StockDetail`, 시안 A+ · 정보 | AI 판단)에
   * 보유 자리의 칸을 넘긴다 — 값은 이미 받은 세 답을 이은 것(`holdings.ts` — 로트 행 · 시나리오 보드 로트 · 위험 예산 로트 몫):
   * 머리(손익) · 네 칸(수량 · 평단 · 현재가 · 평가금액) → 가격 축(익절 · 현재가 · 평단 · 진입 · 남은 사다리 다리 · 무효 X · 손절 H) 옆에 위험
   * 다섯 줄(손절 시 손실 · 진입 위험 · 걸린 주문 포함 위험 · R 배수 · 손절까지) → 진입 → 무효 → 손절 간격 → 나머지 위험(비중 · 베타 · 오늘 ·
   * 지수 대비 · 섹터 대비) 두 열 → 보유 기록(러너 관리 기록 한 줄 + 로트 기록 두 열) → 소식(공용) → [포지션 창] · [종목 분석].
   * AI 판단 탭은 진입 세션과 견준 검수(진입 때 · 보유 중 새 셋업, 없으면 서버 사유). 판정 · 점수를 만들지 않는다.
   */
  import type { RiskBudgetPosition, RuntimeMarket } from '../../data/runtime';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { priceText } from '../analysis/view';
  import NameValues from '../stock/detail/NameValues.svelte';
  import PriceAxis from '../stock/detail/PriceAxis.svelte';
  import StockDetail from '../stock/detail/StockDetail.svelte';
  import type { Cell } from '../stock/detail/detailModel';
  import type { StockFacts } from '../stock/detail/stockFacts.svelte';
  import { axisLevels, foldRepeatedWhy, recordFacts, riskFacts, type HoldingLine } from './holdings';
  import { stopLadder } from './stopLadder';
  import ThesisView from './ThesisView.svelte';

  let {
    market,
    line: l,
    pos,
    posWhy = null,
    phone = false,
    facts,
    onposition,
  }: {
    market: RuntimeMarket;
    line: HoldingLine;
    /** 위험 예산의 이 로트 몫(`risk_budget.by_position`) — 없으면 null + `posWhy`. */
    pos: RiskBudgetPosition | null;
    posWhy?: string | null;
    /** 폰 시트 · PC 패널. */
    phone?: boolean;
    /** 시험이 받은 답을 넣는다(없으면 부품이 묻는다). */
    facts?: StockFacts;
    /** [포지션 창] — 부모가 연다(시트를 닫고 여는 순서는 부모 몫). */
    onposition: (l: HoldingLine, e: Event) => void;
  } = $props();

  const axis = $derived(axisLevels(l));
  const lv = $derived(l.lot?.levels ?? null);
  const ladder = $derived(stopLadder({ entry: lv?.e ?? null, x: l.row.x ?? lv?.x ?? null, h: l.row.stop ?? lv?.h ?? null }));
  const unit = $derived(market === 'KR' ? '원' : ' USD');
  const gapLine = $derived(
    ladder.gaps
      .filter((g) => g.amount !== null)
      .map((g) => `${g.from === 'E' ? '진입 → 무효' : '무효 → 손절'} −${priceText(g.amount!.replace(/^-/, ''))}${unit}${g.pct ? ` · ${g.pct}` : ''}`)
      .join(' · '),
  );
  // 같은 사유를 줄마다 되풀이하지 않는다 — 축 아래 빈 칸 줄에 나온 사유 · 위험 줄끼리 겹친 사유는 "—" + 한 줄(foldRepeatedWhy).
  const gapWhy = $derived(new Set(axis.gaps.map((g) => g.why)));
  const riskFold = $derived(foldRepeatedWhy(riskFacts(l, pos, posWhy), gapWhy));
  /** 축 옆 다섯 줄(로트의 손실 · 위험) · 아래 두 열(시장 대비). */
  const NEAR = new Set(['손절 시 손실', '진입 위험', '걸린 주문 포함 위험', 'R 배수', '손절까지']);
  const near = $derived(riskFold.facts.filter((f) => NEAR.has(f.label)));
  const rest = $derived(riskFold.facts.filter((f) => !NEAR.has(f.label)));
  const recordFold = $derived(foldRepeatedWhy(recordFacts(l), new Set([...gapWhy, ...riskFold.whys])));
  /** 머리 줄 아래 네 칸 — 목록과 같은 칸 글자(증권사 값 · 서버 사유는 툴팁). */
  const markText = $derived(l.mark.text ? `${l.mark.text}` : null);
  const cells = $derived<Cell[]>(
    l.held
      ? [
          { label: '수량', value: l.qty.text ? `${l.qty.text}주` : null, why: '—', hint: l.qty.tip },
          { label: '평단', value: l.price.text || null, why: '—', hint: l.price.tip },
          { label: '현재가', value: markText, sub: l.mark.age, why: '—', hint: l.mark.tip },
          { label: '평가금액', value: l.evalAmt.text || null, why: '—', hint: l.evalAmt.tip },
        ]
      : [
          { label: '진입 지정가', value: l.price.text || null, why: '—', hint: l.price.tip },
          { label: '현재가', value: markText, sub: l.mark.age, why: '—', hint: l.mark.tip },
        ],
  );
  const dir = (d: string | null): 'up' | 'down' | null => (d === 'up' || d === 'down' ? d : null);
  const head = $derived({
    name: l.name,
    nameTip: l.nameTip,
    code: l.code,
    sub: `${l.strategy}${l.status.tone !== 'held' ? ` · ${l.status.text}` : ''}`,
    subTip: l.status.tone !== 'held' ? l.status.tip : null,
    big: l.held ? { text: l.pnl.text || '—', tone: dir(l.pnl.dir), hint: l.pnl.tip } : { text: l.entryGap?.text || '—', hint: l.entryGap?.tip ?? null },
    small: l.held ? { text: l.pnlPct.text, tone: dir(l.pnlPct.dir), hint: l.pnlPct.tip } : { text: '진입까지' },
  });
  const entryDay = $derived(l.held ? (l.row.thesis?.memory?.entry_date ?? null) : null);

  function toAnalysis() {
    if (l.code) router.navigate(analysisPath(market, l.code));
  }
</script>

<StockDetail {market} symbol={l.code ?? l.instrumentId} place="held" {phone} {head} {cells} {entryDay} mark={l.row.valuation?.mark?.price ?? null} {facts}>
  {#snippet top()}
    <section class="risk" aria-label="{l.name} 가격 축 · 위험">
      <div class="split" class:solo={!near.length}>
        <PriceAxis levels={axis.levels} label="{l.name} 가격 축" minHeight={150} />
        {#if near.length}<NameValues facts={near} label="{l.name} 위험" />{/if}
      </div>
      {#if gapLine}<p class="gapline tnum" use:tip={'진입 → 무효(종가 판정) → 손절(장중 즉시) 사이 간격 — 위쪽 가격 대비'}>{gapLine}</p>{/if}
      {#each axis.gaps as g (g.label)}<p class="miss">{g.label} — {g.why}</p>{/each}
      <NameValues facts={rest} cols={2} label="{l.name} 시장 대비" />
      {#each riskFold.notes as n (n)}<p class="miss">{n}</p>{/each}
    </section>
    <section class="grp" aria-label="보유 기록">
      <h4>보유 기록</h4>
      {#if l.row.thesis?.memory}<p class="thesis"><ThesisView thesis={l.row.thesis} compact /></p>{/if}
      <NameValues facts={recordFold.facts} cols={2} label="{l.name} 보유 기록" />
      {#each recordFold.notes as n (n)}<p class="miss">{n}</p>{/each}
    </section>
  {/snippet}
  {#snippet acts()}
    <button type="button" class="act press" onclick={(e) => onposition(l, e)}>포지션 창 — 차트 · 걸린 주문</button>
    <button type="button" class="act press" disabled={!l.code} onclick={toAnalysis}>종목 분석</button>
  {/snippet}
</StockDetail>

<style>
  .risk,
  .grp {
    display: grid;
    gap: 4px;
    min-width: 0;
  }

  /* 축 | 위험 다섯 — 시안 A 두 칸(폰 시트는 위아래). */
  .split {
    display: grid;
    grid-template-columns: minmax(0, 0.9fr) minmax(0, 1.1fr);
    gap: 16px;
    align-items: start;
  }

  .split.solo {
    grid-template-columns: minmax(0, 1fr);
  }

  .split :global(.nv > div:first-child) {
    border-top: 0;
  }

  .gapline,
  .miss {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .grp h4 {
    margin: 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  .thesis {
    margin: 0 0 4px;
  }

  .act {
    min-height: 36px;
    padding: 0 14px;
    font: inherit;
    font-size: var(--fs-14);
    color: var(--ink);
    background: var(--s2);
    border: 0;
    border-radius: var(--r-ctl);
    cursor: pointer;
  }

  .act:disabled {
    color: var(--ink3);
    cursor: default;
  }

  .act:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  @container stock-detail (max-width: 440px) {
    .split {
      grid-template-columns: minmax(0, 1fr);
    }

    .split :global(.nv > div:first-child) {
      border-top: 1px solid var(--line);
    }
  }
</style>
