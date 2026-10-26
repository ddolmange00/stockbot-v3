<script lang="ts">
  /**
   * 첫 화면 요약 3줄(2026-10-14 개편, 명세 문제 14 — 긴 문단 셋이 첫 화면을 차지했다) — `ui.symbol_plan.v1` 의 요약 줄 중
   * 지금 · 기다리는 자리 · 근거만, 줄마다 이름표(흐린 글) + 서버 문장. 손절·사다리·손익·만료 줄과 계획 상세는 '봇 판단' 절(같은 원천, 한 번만).
   * 문장은 서버의 코드 틀 그대로다(LLM 없음) — 화면은 줄 앞의 "지금:" 같은 머리말을 이름표로 옮길 뿐 문장을 고치지 않는다.
   * 문장에 원 코드 · 전략 id 는 없다(백엔드 공백 G1 해소 — 서버가 사유 코드를 사전 말로 적고, 코드와 패키지 id 는 각자의 칸에 둔다).
   */
  import type { RequestError } from '../../../data/http';
  import type { SymbolPlanData } from '../../../data/symbolPlan';
  import { say } from '../../../glossary';
  import { tip } from '../../../shell/tooltip.svelte';
  import Term from '../../../widgets/Term.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';

  let {
    plan,
    error = null,
    pending = false,
    since = null,
    onretry,
  }: {
    plan: SymbolPlanData | null;
    error?: RequestError | null;
    pending?: boolean;
    since?: number | null;
    onretry: () => void;
  } = $props();

  const LABEL: Record<string, string> = { now: '지금', wait: '기다리는 자리', evidence: '근거' };
  const PREFIX = /^(지금|기다리는 자리|근거(\([^)]*\))?)\s*:\s*/;
  const lines = $derived((plan?.summary ?? []).filter((l) => Object.hasOwn(LABEL, l.id)).map((l) => ({ id: l.id, label: LABEL[l.id], text: l.text.replace(PREFIX, '') })));
  /**
   * 러너 열린 후보의 전략 · 상태를 이름으로 — 서버 '지금' 문장은 "러너 열린 후보 2건 — 아직 시나리오 없음"까지만 싣는다(패키지 id 는
   * `now.runner.candidates` 칸). 같은 전략 · 같은 상태는 묶어 건수로(10-26 폰 점검: "S09_VALUE_PULLBACK_BUY OBSERVING · …" 두 번).
   */
  const watching = $derived.by((): string | null => {
    const rows = plan?.now?.runner.candidates ?? [];
    if (!rows.length) return null;
    const counts = new Map<string, number>();
    for (const r of rows) {
      const key = `${say('strategy', r.strategy_id, '전략 값 없음')} ${say('candidateState', r.state, '상태 값 없음')}`;
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    return [...counts].map(([k, c]) => (c > 1 ? `${k} ${c}건` : k)).join(' · ');
  });
</script>

<div class="sum" aria-label="종목 요약">
  {#if plan}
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
          {#if l.id === 'now' && watching}<dd class="watch">러너 후보 · {watching}</dd>{/if}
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

  .lead dd.watch {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .err {
    font-size: var(--fs-13);
    color: var(--ink2);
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
