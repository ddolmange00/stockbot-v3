<script lang="ts">
  /**
   * 셋업 성과판(DESK-1018 §3.6 C8, 복기·검증 R2) — `ui.setup_performance.v1` 을 요청 때 읽는다. 두 덩어리, 섞지 않는다(정민님
   * 2026-10-12 "백테스트 = 검색식 선정력만", 리드 10-18):
   * 1. 검색식 선정력(S1 — 무작위 대비): 서버가 읽을 계약 산출물이 없으면 계약 공백 한 줄 + 무엇을 재는가와 연구 출처(숫자는 옮기지 않음).
   * 2. 실체결 — 러너 계좌마다(모의 · 실거래 · 퇴역한 Shadow 장부 따로) 셋업 × 타이밍 행: 청산 수 · 승률 · 순 R(수수료 · 세금 뺀) · 순손익 ·
   *    보유 기간 · 기대값 판정과 표본(n/N — 게이트 미달은 표본 부족). 일봉 하네스 R 은 싣지 않는다.
   * 값 · 판정 문장은 서버 그대로 — 화면은 배치와 단위 표기만.
   */
  import { requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { ReviewPeriod } from '../../data/attribution';
  import type { RuntimeMarket } from '../../data/runtime';
  import type { BoardRow, SetupPerformanceEnvelope } from '../../data/setupPerformance';
  import { pairOfKey } from '../../data/setups';
  import { setupName } from '../analysis/setups';
  import { NO_REASON } from '../../blank';
  import { rText } from '../../data/valuation';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Term from '../../widgets/Term.svelte';
  import { shareText } from './ledger';
  import Section from './Section.svelte';
  import { decimalDirection, moneyText } from './view';

  let { market, period }: { market: RuntimeMarket; period: ReviewPeriod } = $props();

  let env = $state.raw<SetupPerformanceEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let loading = $state(false);
  let seq = 0;

  function load(m: RuntimeMarket, p: ReviewPeriod) {
    const mine = ++seq;
    loading = true;
    void requestRuntime({ kind: 'setupPerformance', market: m, period: p }).then((outcome) => {
      if (mine !== seq) return;
      loading = false;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.setup_performance.v1') env = outcome.env;
    });
  }

  $effect(() => load(market, period));

  const d = $derived(env?.data ?? null);
  /** 선정력 칸 밖의 공백(일봉 경로 · 진입일 축) — 선정력은 위 칸이 이미 적는다. */
  const otherGaps = $derived(d?.gaps.filter((g) => g.field !== 'selection_power') ?? []);

  /** 행 이름 — 셋업 쌍이면 셋업(타이밍), 검출기 · 발굴 축이면 그 이름(용어집, 복기 표와 같은 말). */
  function rowName(r: BoardRow): string {
    if (r.setup && r.timing) return setupName({ setup: r.setup, timing: r.timing });
    const p = r.path;
    if (p.kind === 'DETECTOR') return say('detector', p.code, p.code);
    if (p.kind === 'DISCOVERY_AXIS') return say('discoveryAxis', p.code, p.code);
    const pair = p.kind === 'SETUP' ? pairOfKey(p.code) : null;
    if (pair) return setupName(pair);
    return p.blank_reason ? `경로 판정 불가 — ${p.blank_reason}` : `경로 판정 불가 — ${NO_REASON}`;
  }

  /** 기대값 판정 하나(양 · 음 · 표본 부족) — 서버 판정 그대로. */
  function verdictOf(r: BoardRow) {
    return r.verdicts.find((v) => v.status === 'FIRED') ?? r.verdicts.find((v) => v.status === 'INSUFFICIENT_SAMPLE') ?? null;
  }
</script>

<Section dense id="rv-setup" title="셋업 성과판" meta={d ? { tone: 'muted', text: `${say('reviewScope', d.market)} · ${d.period.basis}` } : null}>
  {#if error && d === null}
    <ErrorState {error} pending={loading} onretry={() => load(market, period)} />
  {:else if d === null}
    <SkLines lines={6} />
  {:else}
    {#if error}<ErrorState {error} pending={loading} onretry={() => load(market, period)} compact />{/if}
    <!-- 1. 검색식 선정력 — 무작위 대비(S1). 실체결과 섞지 않는다. -->
    <div class="block">
      <h3>검색식 선정력 <span class="dim">— 같은 날 · 같은 변동성의 무작위 종목 대비</span></h3>
      {#if d.selection_power === null}
        <!-- 서버 문장을 본문에(G2-T3 L2) — 계약 공백 목록에만 두지 않는다. -->
        <p class="why">{d.selection_power_blank_reason ?? '서버가 선정력 값을 싣지 않음'}</p>
        <ContractGap field="검색식 선정력(S1)" reason={d.selection_power_blank_reason ?? '서버가 선정력 값을 싣지 않음'} compact />
      {/if}
      <p class="sub">{d.selection_power_method.text}</p>
      <p class="sub" use:tip={`${d.selection_power_method.research.script}`}>연구 기록 {d.selection_power_method.research.document} · {d.selection_power_method.research.run} · {d.selection_power_method.research.markets.map((m) => say('reviewScope', m, m)).join(' · ')}만</p>
    </div>

    <!-- 2. 실체결 — 계좌마다 -->
    <div class="block">
      <h3>실체결 <span class="dim">— {d.fills.basis}</span></h3>
      <p class="sub">{d.fills.r_basis} · 판정 표본 {d.fills.sample_gate.required}건부터</p>
      {#if d.fills.accounts.length === 0}
        <p class="blank">{d.fills.accounts_blank_reason ?? '실체결 원장이 있는 계좌 없음'}</p>
      {/if}
      {#each d.fills.accounts as acct (acct.account_id ?? acct.venue)}
        <div class="acct">
          <p class="ah">
            <b>{say('venue', acct.venue, acct.venue)}</b>
            <span class="dim tnum">청산 {acct.closed_lots} · 보유 중 {acct.open_lots}{acct.currency ? ` · ${acct.currency}` : ''}</span>
          </p>
          {#if acct.rows.length === 0}
            <p class="blank">이 기간에 청산된 로트 없음</p>
          {:else}
            <div class="tbl" role="table" aria-label="{say('venue', acct.venue, acct.venue)} 셋업별 실체결">
              <div class="tr head" role="row">
                <span role="columnheader">셋업 · 타이밍</span>
                <span class="num" role="columnheader">청산</span>
                <span class="num" role="columnheader">승률</span>
                <span class="num" role="columnheader">순 R 평균 · 중앙</span>
                <span class="num" role="columnheader">순손익</span>
                <span class="num" role="columnheader">보유(세션 중앙)</span>
                <span role="columnheader">판정</span>
              </div>
              {#each acct.rows as r (r.path.kind + r.path.code)}
                {@const p = r.performance}
                {@const v = verdictOf(r)}
                <div class="tr" role="row">
                  <span role="cell" use:tip={r.packages.length ? `패키지 ${r.packages.join(' · ')}` : (r.setup_blank_reason ?? null)}>{rowName(r)}</span>
                  <span class="num tnum" role="cell">{p.closed}</span>
                  <span class="num tnum" role="cell">{shareText(p.win_rate_bp)}</span>
                  <span class="num tnum" role="cell" use:tip={p.r_blank_reason}>{p.r ? `${rText(p.r.mean_bp) ?? '—'} · ${rText(p.r.median_bp) ?? '—'}` : '—'}</span>
                  <span class="num tnum" role="cell">{#each p.money as mo, i (mo.currency)}{#if i} · {/if}<span class="dir-{decimalDirection(mo.net)}" use:tip={`수수료·세금 ${moneyText(mo.fees, mo.currency)} 차감`}>{moneyText(mo.net, mo.currency)}</span>{:else}—{/each}</span>
                  <span class="num tnum" role="cell">{p.holding.median_sessions ?? '—'}</span>
                  <span class="badges" role="cell">
                    {#if v}<span class="badge" use:tip={v.text}><Term domain="verdict" code={v.code} /></span>{/if}
                    <span class="badge sample" class:short={r.sample.eligible < r.sample.required} use:tip={'표본 = R 이 있는 청산 수 / 판정 게이트'}>표본 {r.sample.eligible}/{r.sample.required}</span>
                  </span>
                </div>
              {/each}
            </div>
          {/if}
        </div>
      {/each}
    </div>

    {#each otherGaps as g (g.code)}
      <ContractGap field={g.reason} reason={g.owed_by} compact />
    {/each}
    {#each d.bars.filter((b) => b.status !== 'OK' && b.status !== 'NOT_NEEDED') as b (b.market)}
      <ContractGap field={`${say('reviewScope', b.market)} 일봉`} reason={b.blank_reason ?? `완료 일봉 ${b.with_bars}/${b.instruments} 종목 — 없는 종목은 진입 경로를 정하지 못함`} compact />
    {/each}
    {#if d.row_defects.length}
      <details class="defects">
        <summary>러너 DB 에서 읽지 못한 행 {d.row_defects.length}건 제외</summary>
        <ul>{#each d.row_defects as x, i (i)}<li class="mono">{x.table} · {x.key} — {x.reason}</li>{/each}</ul>
      </details>
    {/if}
  {/if}
</Section>

<style>
  .block {
    display: grid;
    gap: 4px;
    padding: 6px 0 10px;
  }

  h3 {
    margin: 0;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .dim,
  .sub {
    color: var(--ink3);
    font-size: var(--fs-12);
    font-weight: 400;
  }

  .why {
    margin: 0;
    color: var(--ink2);
    font-size: var(--fs-13);
  }

  .sub {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .blank {
    margin: 0;
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .acct {
    display: grid;
    gap: 4px;
    padding-top: 6px;
  }

  .ah {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 4px 10px;
    align-items: baseline;
  }

  .tbl {
    display: grid;
  }

  .tr {
    display: grid;
    grid-template-columns: minmax(10rem, 2fr) repeat(5, minmax(4.5rem, 1fr)) minmax(8rem, 1.4fr);
    gap: 8px;
    align-items: baseline;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  .tr.head {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .num {
    text-align: right;
  }

  .badges {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .badge {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .badge.sample.short {
    color: var(--warn, var(--ink3));
  }

  .defects {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  @media (max-width: 720px) {
    .tr {
      grid-template-columns: 1fr 1fr;
    }

    .tr.head {
      display: none;
    }
  }
</style>
