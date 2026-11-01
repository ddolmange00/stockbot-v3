<script lang="ts">
  /**
   * 첫 화면 요약 3줄(2026-10-14 개편, 명세 문제 14 — 긴 문단 셋이 첫 화면을 차지했다) — `ui.symbol_plan.v1` 의 요약 줄 중
   * 지금 · 기다리는 자리 · 근거만, 줄마다 이름표(흐린 글) + 서버 문장. 손절·사다리·손익·만료 줄과 계획 상세는 '봇 판단' 절(같은 원천, 한 번만).
   * 문장은 서버의 코드 틀 그대로다(LLM 없음) — 화면은 줄 앞의 "지금:" 같은 머리말을 이름표로 옮길 뿐 문장을 고치지 않는다.
   * 문장에 원 코드 · 전략 id 는 없다(백엔드 공백 G1 해소 — 서버가 사유 코드를 사전 말로 적고, 코드와 패키지 id 는 각자의 칸에 둔다).
   * 후보 단계 · 러너 후보 줄은 후보 장부가 그린다(`LedgerBlock`, DESK-1101-RUN P1-2 — 화면이 러너 상태로 단계를 정하던 것은 지웠다).
   * 장부에 이 종목 행이 있으면(`ledger`) 계획의 '지금' · '기다리는 자리' 줄과 폰의 지금 상태 · 진입선은 장부 행이 대신한다.
   */
  import type { RequestError } from '../../../data/http';
  import type { SymbolPlanData } from '../../../data/symbolPlan';
  import { say } from '../../../glossary';
  import { tip } from '../../../shell/tooltip.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import Term from '../../../widgets/Term.svelte';
  import PhoneBig from '../../../widgets/PhoneBig.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { priceText } from '../view';

  let {
    plan,
    error = null,
    pending = false,
    since = null,
    onretry,
    ledger = false,
  }: {
    plan: SymbolPlanData | null;
    error?: RequestError | null;
    pending?: boolean;
    since?: number | null;
    onretry: () => void;
    /** 후보 장부에 이 종목 행이 있다 — 지금 · 기다리는 자리는 장부 행이 말한다. */
    ledger?: boolean;
  } = $props();

  const LABEL: Record<string, string> = { now: '지금', wait: '기다리는 자리', evidence: '근거' };
  const PREFIX = /^(지금|기다리는 자리|근거(\([^)]*\))?)\s*:\s*/;
  const lines = $derived(
    (plan?.summary ?? [])
      .filter((l) => Object.hasOwn(LABEL, l.id) && !(ledger && (l.id === 'now' || l.id === 'wait')))
      .map((l) => ({ id: l.id, label: LABEL[l.id], text: l.text.replace(PREFIX, '') })),
  );
  // 폰(10-27 폰 시안 ⑤): 지금 상태 · 진입선 큰 숫자 · 근거 비율 · 마지막 스윙 구조. 단계 줄은 후보 장부(LedgerBlock).
  const nowText = $derived(lines.find((l) => l.id === 'now')?.text ?? null);
  const unit = $derived(plan?.market === 'US' ? 'USD' : '원');
  /** 진입선 — 서버 `wait.arm_price`(없으면 trigger), 거리 = 기준 종가에서 진입선까지(서버 bp). */
  const entry = $derived.by(() => {
    if (ledger) return null;
    const w = plan?.wait;
    const p = w?.arm_price ?? w?.trigger ?? null;
    if (!w || p === null) return null;
    const d = w.distance_bp;
    const dist = d === null ? null : `${d > 0 ? '+' : d < 0 ? '−' : ''}${Math.abs(d / 100).toFixed(2)}%`;
    return {
      price: priceText(p),
      sub: [dist ? `${plan?.basis?.last_trade_date ? `${plan.basis.last_trade_date.slice(5).replace('-', '.')} 종가에서 ` : ''}진입까지 ${dist}` : null, w.chase_limit ? `지정가 상한 ${priceText(w.chase_limit)}` : null]
        .filter(Boolean)
        .join(' · '),
    };
  });
  /** 근거 첫 항목 — 시장 전체 · 이 종목 비율(서버 추정 그대로, 비율이 없으면 표본 수). */
  const edge = $derived(plan?.evidence?.items[0] ?? null);
  const rateText = (r: number | null) => (r === null ? null : `${Math.round(r * 100)}`);
  const breakText = $derived.by(() => {
    const b = plan?.evidence?.last_swing_break;
    if (!b) return null;
    const dir = b.direction === 'BULL' ? '상승' : b.direction === 'BEAR' ? '하락' : '';
    const kind = b.type === 'CHOCH' ? '추세 전환' : b.type === 'BOS' ? '구조 돌파' : '';
    return { at: b.at ? b.at.slice(5).replace('-', '.') : null, text: [dir, kind].filter(Boolean).join(' ') || '스윙 구조' };
  });
</script>

<div class="sum" aria-label="종목 요약">
  {#if plan && viewport.narrow}
    {#if !ledger}
      <div class="state">
        <b>{say('planStatus', plan.status)}</b>
        {#if nowText}<p>{nowText}</p>{/if}
      </div>
    {/if}
    {#if entry}
      <PhoneBig label="기다리는 자리 · 진입선" value={entry.price} {unit} sub={entry.sub || null} />
    {/if}
    {#if edge && (edge.market || edge.self)}
      <div class="edge">
        <span class="ek">근거 · {edge.label}</span>
        <div class="eg">
          <div>
            <span class="k">시장 전체</span>
            {#if edge.market && edge.market.rate !== null}
              <b class="tnum">{rateText(edge.market.rate)}<small>%</small></b>
              <span class="bar" aria-hidden="true"><i style:width="{Math.round(edge.market.rate * 100)}%"></i></span>
              <span class="s">{edge.market.n !== null ? `표본 ${edge.market.n.toLocaleString('ko-KR')}건` : ''}{edge.market.status === 'LOW_SAMPLE' ? ' · 표본 적음' : ''}</span>
            {:else}
              <span class="s">{edge.market_blank_reason ? edge.market_blank_reason.split(' — ')[0] : '비율 없음'}</span>
            {/if}
          </div>
          <div>
            <span class="k">이 종목</span>
            {#if edge.self && edge.self.rate !== null && edge.self.status !== 'NO_ESTIMATE'}
              <b class="tnum">{rateText(edge.self.rate)}<small>%</small></b>
              <span class="s">표본 {edge.self.n ?? '—'}건{edge.self.status === 'LOW_SAMPLE' ? ' · 표본 적음' : ''}</span>
            {:else if edge.self && edge.self.n !== null}
              <b class="tnum mute">{edge.self.n}<small>건</small></b>
              <span class="s">비율을 내기엔 표본이 적음</span>
            {:else}
              <span class="s">{edge.self_blank_reason ? edge.self_blank_reason.split(' — ')[0] : '같은 조건의 사건 없음'}</span>
            {/if}
          </div>
        </div>
      </div>
    {/if}
    {#if breakText}
      <p class="brk"><span class="tnum">{breakText.at ?? ''}</span> {breakText.text}<span class="bk">마지막 스윙 구조</span></p>
    {/if}
    <p class="basis ph">
      {#if plan.basis}일봉 {plan.basis.last_trade_date ?? '—'} 종가 기준{/if}
      {#if plan.basis?.fresh === false}<Mark reason="마지막 완료 일봉이 직전 거래일보다 오래됨" tone="warn" />{/if}
    </p>
  {:else if plan}
    <p class="basis">
      <b><Term domain="planStatus" code={plan.status} /></b>
      {#if plan.basis}
        <span>
          {#if plan.basis.coordinates}<Term domain="planCoordinates" code={plan.basis.coordinates} /> · {/if}일봉 {plan.basis.last_trade_date ?? '—'} 종가 기준
        </span>
        {#if plan.basis.fresh === false}<Mark reason="마지막 완료 일봉이 직전 거래일보다 오래됨" tone="warn" />{/if}
      {/if}
    </p>
    <dl>
      {#each lines as l (l.id)}
        <div class:lead={l.id === 'now'}>
          <dt>{l.label}</dt>
          <dd>{l.text}</dd>
        </div>
      {/each}
    </dl>
  {:else if error}
    <p class="err"><span use:tip={error.message}>지금 계획 — {error.code === 'TIMEOUT' ? '응답 없음' : error.message}</span> <button type="button" class="retry" onclick={onretry}>다시</button></p>
  {:else if pending}
    <SkLines lines={3} label="지금 계획" {since} />
  {/if}
</div>

<style>
  .sum {
    display: grid;
    gap: 6px;
    min-width: 0;
    padding: 12px 0;
    border-bottom: 1px solid var(--line);
  }

  .basis {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .basis b {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  /* 줄마다 한 칸(약 340px 격자 — 정민님 10-19 "가로로 길게 꾸역꾸역 화면 채우기 금지"), 칸 안은 이름 위 · 문장 아래. */
  dl {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(340px, 100%), 1fr));
    gap: 10px 28px;
  }

  dl div {
    display: grid;
    gap: 1px;
    align-content: start;
    min-width: 0;
  }

  dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    line-height: 1.55;
    color: var(--ink2);
    overflow-wrap: anywhere;
    max-width: 92ch;
  }

  .lead dd {
    font-size: var(--fs-15);
    color: var(--ink);
  }

  .err {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  /* ── 폰(10-27 폰 시안 ⑤): 상태 · 진입선 큰 숫자 · 근거 비율 · 스윙 구조. 상자 없이 글자 위계 + 가는 선. ── */
  .state {
    display: grid;
    gap: 4px;
    padding-top: 14px;
  }

  .state b {
    font-size: 24px;
    font-weight: 700;
    color: var(--ink);
  }

  .state p {
    margin: 0;
    font-size: 15px;
    line-height: 1.5;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .edge {
    display: grid;
    gap: 6px;
    padding: 12px 0 4px;
  }

  .ek {
    font-size: 14px;
    font-weight: 600;
    color: var(--ink);
  }

  .eg {
    display: grid;
    grid-template-columns: minmax(0, 1.3fr) minmax(0, 1fr);
    column-gap: 16px;
  }

  .eg > div {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .eg .k {
    font-size: 13px;
    color: var(--ink3);
  }

  .eg b {
    font-size: 36px;
    font-weight: 600;
    line-height: 1.1;
    letter-spacing: -0.02em;
    color: var(--ink);
  }

  .eg b.mute {
    color: var(--ink3);
  }

  .eg b small {
    margin-left: 2px;
    font-size: 16px;
    font-weight: 400;
    color: var(--ink3);
  }

  .eg .bar {
    display: block;
    height: 6px;
    margin: 6px 0 2px;
    overflow: hidden;
    border-radius: 3px;
    background: var(--s3);
  }

  .eg .bar i {
    display: block;
    height: 100%;
    border-radius: 3px;
    background: var(--ink2);
  }

  .eg .s {
    font-size: 13px;
    line-height: 1.4;
    color: var(--ink2);
  }

  .brk {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin: 8px 0 0;
    padding: 12px 0;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
    font-size: 15px;
    font-weight: 600;
    color: var(--ink);
  }

  .brk .tnum {
    font-weight: 400;
    color: var(--ink3);
  }

  .brk .bk {
    margin-left: auto;
    font-size: 13px;
    font-weight: 400;
    color: var(--ink3);
  }

  .basis.ph {
    font-size: 12px;
  }

  .retry {
    margin-left: 6px;
    padding: 1px 8px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--ink);
  }

</style>
