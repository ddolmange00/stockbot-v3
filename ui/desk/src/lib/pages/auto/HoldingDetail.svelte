<script lang="ts">
  /**
   * 자동매매 › 포트폴리오 — 고른 종목 상세(DESK-1101 §5-5 시안 B: PC 오른쪽 패널 · 폰 아래 시트, 같은 부품). 값은 이미 받은 세 답을 이은 것
   * (`holdings.ts` — 로트 행 · 시나리오 보드 로트 · 위험 예산 로트 몫): 머리(손익 · 수량 · 평단 · 현재가 · 평가금액) → 가격 축 하나(익절 · 현재가 ·
   * 평단 · 진입 · 남은 사다리 다리 · 무효 X · 손절 H, 위치는 축 위 비율 — 배치일 뿐 값이 아니다) + 진입 → 무효 → 손절 간격(`stopLadder`) →
   * 위험 → 보유 기록(러너 관리 기록 한 줄 `ThesisView` compact + 로트 기록) → [포지션 창](차트 · 걸린 주문 · 분할매수 줄) · [종목 분석].
   * 판정 · 점수를 만들지 않는다.
   */
  import type { RiskBudgetPosition, RuntimeMarket } from '../../data/runtime';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import { priceText } from '../analysis/view';
  import { axisLevels, foldRepeatedWhy, labelSlots, recordFacts, riskFacts, type HoldingLine } from './holdings';
  import { stopLadder } from './stopLadder';
  import ThesisView from './ThesisView.svelte';

  let {
    market,
    line: l,
    pos,
    posWhy = null,
    phone = false,
    onposition,
  }: {
    market: RuntimeMarket;
    line: HoldingLine;
    /** 위험 예산의 이 로트 몫(`risk_budget.by_position`) — 없으면 null + `posWhy`. */
    pos: RiskBudgetPosition | null;
    posWhy?: string | null;
    /** 폰 시트(이름–값 줄 = FactList) · PC 패널(촘촘한 줄). */
    phone?: boolean;
    /** [포지션 창] — 부모가 연다(시트를 닫고 여는 순서는 부모 몫). */
    onposition: (l: HoldingLine, e: Event) => void;
  } = $props();

  /** 글자 한 줄 높이 + 사이 — 축 글자는 이 간격보다 가깝게 붙지 않는다. */
  const GAP = 24;
  const axis = $derived(axisLevels(l));
  const height = $derived(Math.max(phone ? 200 : 248, axis.levels.length * GAP));
  const slots = $derived(labelSlots(axis.levels.map((x) => x.pos), height, GAP));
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
  const risk = $derived(riskFold.facts);
  const recordFold = $derived(foldRepeatedWhy(recordFacts(l), new Set([...gapWhy, ...riskFold.whys])));
  const record = $derived(recordFold.facts);
  /** 머리 줄 아래 네 칸 — 목록과 같은 칸 글자(증권사 값 · 서버 사유는 툴팁). */
  const heads = $derived<Fact[]>(
    l.held
      ? [
          { label: '수량', value: l.qty.text ? `${l.qty.text}주` : null, why: '—', hint: l.qty.tip },
          { label: '평단', value: l.price.text || null, why: '—', hint: l.price.tip },
          { label: '현재가', value: l.mark.text ? `${l.mark.text}${l.mark.age ? ` · ${l.mark.age}` : ''}` : null, why: '—', hint: l.mark.tip },
          { label: '평가금액', value: l.evalAmt.text || null, why: '—', hint: l.evalAmt.tip },
        ]
      : [
          { label: '진입 지정가', value: l.price.text || null, why: '—', hint: l.price.tip },
          { label: '현재가', value: l.mark.text ? `${l.mark.text}${l.mark.age ? ` · ${l.mark.age}` : ''}` : null, why: '—', hint: l.mark.tip },
        ],
  );

  function toAnalysis() {
    if (l.code) router.navigate(analysisPath(market, l.code));
  }
</script>

<div class="hd" class:phone>
  <header class="head">
    <div class="who">
      <p class="nm" use:tip={l.nameTip}>{l.name}{#if l.code}<span class="code tnum">{l.code}</span>{/if}</p>
      <p class="sub">{l.strategy}{#if l.status.tone !== 'held'} · <span class="st-{l.status.tone}" use:tip={l.status.tip}>{l.status.text}</span>{/if}</p>
    </div>
    <div class="pl">
      {#if l.held}
        <span class="big tnum dir-{l.pnl.dir}" use:tip={l.pnl.tip}>{l.pnl.text || '—'}</span>
        <span class="pct tnum dir-{l.pnlPct.dir}" use:tip={l.pnlPct.tip}>{l.pnlPct.text}</span>
      {:else}
        <span class="big tnum" use:tip={l.entryGap?.tip ?? null}>{l.entryGap?.text || '—'}</span>
        <span class="pct">진입까지</span>
      {/if}
    </div>
  </header>

  <dl class="heads" class:two={!l.held}>
    {#each heads as f (f.label)}
      <div use:tip={f.hint ?? null}><dt>{f.label}</dt><dd class="tnum">{f.value ?? f.why}</dd></div>
    {/each}
  </dl>

  <section class="axis" aria-label="{l.name} 가격 축">
    {#if axis.levels.length}
      <div class="plot" style:height="{height}px">
        <svg class="ticks" width="28" height={height} viewBox="0 0 28 {height}" aria-hidden="true">
          <line x1="6" x2="6" y1="0" y2={height} class="rail" />
          {#each axis.levels as a, i (a.key)}
            {@const ty = Math.round((1 - a.pos) * (height - 1)) + 0.5}
            <line x1="1" x2="11" y1={ty} y2={ty} class="t {a.tone}" />
            <polyline points="11,{ty} 18,{ty} 26,{slots[i]}" class="c {a.tone}" />
          {/each}
        </svg>
        <ol class="labs">
          {#each axis.levels as a, i (a.key)}
            <li class="lab {a.tone}" style:top="{slots[i]}px" use:tip={a.hint}>
              <span class="ln">{a.label}</span><span class="px tnum">{priceText(a.price)}</span>
            </li>
          {/each}
        </ol>
      </div>
    {/if}
    {#if gapLine}<p class="gapline tnum" use:tip={'진입 → 무효(종가 판정) → 손절(장중 즉시) 사이 간격 — 위쪽 가격 대비'}>{gapLine}</p>{/if}
    {#each axis.gaps as g (g.label)}<p class="miss">{g.label} — {g.why}</p>{/each}
  </section>

  <section class="grp" aria-label="위험">
    <h4>위험</h4>
    {#if phone}
      <FactList facts={risk} label="{l.name} 위험" />
    {:else}
      <dl class="facts">
        {#each risk as f (f.label)}
          <div use:tip={f.hint ?? null}><dt>{f.label}</dt>{#if f.value !== null}<dd class="tnum dir-{f.tone ?? 'flat'}">{f.value}</dd>{:else}<dd class="why">{f.why}</dd>{/if}</div>
        {/each}
      </dl>
    {/if}
    {#each riskFold.notes as n (n)}<p class="miss">{n}</p>{/each}
  </section>

  <section class="grp" aria-label="보유 기록">
    <h4>보유 기록</h4>
    {#if l.row.thesis?.memory}<p class="thesis"><ThesisView thesis={l.row.thesis} compact /></p>{/if}
    {#if phone}
      <FactList facts={record} label="{l.name} 보유 기록" />
    {:else}
      <dl class="facts">
        {#each record as f (f.label)}
          <div use:tip={f.hint ?? null}><dt>{f.label}</dt>{#if f.value !== null}<dd>{f.value}</dd>{:else}<dd class="why">{f.why}</dd>{/if}</div>
        {/each}
      </dl>
    {/if}
    {#each recordFold.notes as n (n)}<p class="miss">{n}</p>{/each}
  </section>

  <div class="acts">
    <button type="button" class="act press" onclick={(e) => onposition(l, e)}>포지션 창 — 차트 · 걸린 주문</button>
    <button type="button" class="act press" disabled={!l.code} onclick={toAnalysis}>종목 분석</button>
  </div>
</div>

<style>
  .hd {
    display: grid;
    gap: 16px;
    min-width: 0;
  }

  .head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
  }

  .who {
    min-width: 0;
  }

  .nm {
    margin: 0;
    font-size: var(--fs-18);
    font-weight: 600;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .code {
    margin-left: 8px;
    font: 400 var(--fs-13) var(--f-mono);
    color: var(--ink3);
  }

  .sub {
    margin: 2px 0 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .st-check {
    color: var(--warn);
  }

  .pl {
    display: grid;
    justify-items: end;
    flex: none;
  }

  .big {
    font: 500 var(--fs-20) / 1.2 var(--f-mono);
    color: var(--ink);
  }

  .pct {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .heads {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 8px 16px;
    margin: 0;
    padding: 8px 0;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .heads.two {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .heads dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .heads dd {
    margin: 2px 0 0;
    font: var(--fs-14) var(--f-mono);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  /* 가격 축 — 왼쪽 세로선 위 눈금(실제 위치), 글자는 겹치지 않게 민 자리(꺾인 가는 선으로 잇는다). 색은 뜻에만: 익절 = 상승색 · 손절 = 하락색 ·
     현재가 = 지금 선(클레이), 나머지는 잉크 단계. */
  /* 위 · 아래 끝 글자가 축 밖으로 반 줄 나가므로 그만큼 띄운다. */
  .plot {
    position: relative;
    margin: 12px 0;
  }

  .ticks {
    position: absolute;
    left: 0;
    top: 0;
    overflow: visible;
  }

  .rail {
    stroke: var(--line2);
    stroke-width: 2;
  }

  .t {
    stroke-width: 2;
    stroke: var(--ink2);
  }

  .c {
    fill: none;
    stroke-width: 1;
    stroke: var(--line2);
  }

  .t.tp {
    stroke: var(--up);
  }

  .t.h {
    stroke: var(--down);
  }

  .t.now {
    stroke: var(--pt);
  }

  .t.avg {
    stroke: var(--ink3);
  }

  .t.e {
    stroke: var(--ink);
  }

  .labs {
    position: absolute;
    inset: 0 0 0 32px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .lab {
    position: absolute;
    left: 0;
    right: 0;
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 12px;
    transform: translateY(-50%);
    font-size: var(--fs-14);
    line-height: 20px;
    white-space: nowrap;
  }

  .ln {
    color: var(--ink2);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .px {
    font-family: var(--f-mono);
    color: var(--ink);
  }

  .lab.tp .px {
    color: var(--up);
  }

  .lab.h .px {
    color: var(--down);
  }

  .lab.now .ln,
  .lab.now .px {
    color: var(--pt-ink);
  }

  .lab.e .ln {
    color: var(--ink);
  }

  .lab.avg .ln,
  .lab.avg .px {
    color: var(--ink2);
  }

  .gapline,
  .miss {
    margin: 4px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .grp h4 {
    margin: 0 0 4px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }

  .thesis {
    margin: 0 0 4px;
  }

  .facts {
    margin: 0;
  }

  .facts div {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 16px;
    padding: 6px 0;
    border-top: 1px solid var(--line);
  }

  .facts dt {
    flex: none;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .facts dd {
    margin: 0;
    min-width: 0;
    font-size: var(--fs-14);
    color: var(--ink);
    text-align: right;
    overflow-wrap: anywhere;
  }

  .facts dd.tnum {
    font-family: var(--f-mono);
  }

  .facts dd.why {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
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

  /* 폰 시트 — 머리 숫자 칸은 둘씩, 단추는 한 줄을 나눠 44px. */
  .hd.phone .heads {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .hd.phone .lab {
    font-size: var(--fs-15);
  }

  .hd.phone .act {
    flex: 1 1 0;
    min-height: 44px;
    font-size: var(--fs-15);
  }
</style>
