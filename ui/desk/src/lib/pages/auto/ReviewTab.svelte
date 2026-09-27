<script lang="ts">
  /**
   * 자동매매 · 복기·검증 — plan/UI.md §5.2 R1–R4, 원천 §18 `ui.runtime_review.v1`(요청 때 읽음, 시장 하나씩).
   * 러너가 남긴 사실만 그린다: 청산 거래(집행 커널 원장의 닫힌 로트 · 실현 손익), 미진입 기록의 사후 결과 건수, execd 의 세 갈래
   * 모의 체결 결과(IMP-80 §9), 결정 기록 세션과 봉인 장부, 등록된 trial, 닫힌 로트 집계(승률·평균/중앙 R·PF — 집행 커널 함수,
   * 표본 수와 STRATEGY §11 측정 라벨을 함께). 판정 칩·legacy 연구 지표는 서버가 칸까지 정해 보낸 공백 줄로만 — 결론을 화면이
   * 만들지 않는다. 그 시장 Shadow 계좌 주제의 스냅샷이 바뀌면 다시 읽는다.
   */
  import { demandTopics, desk, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket, RuntimeReviewEnvelope } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Term from '../../widgets/Term.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import { gapLabel, gapsIn } from './ledger';
  import Section from './Section.svelte';
  import { bpText, rText, ratioText } from '../../data/valuation';
  import { MARKET_WORD, decimalDirection, decimalText, moneyText } from './view';

  $effect(() => demandTopics('auto-review', ['runtimeAccountKr', 'runtimeAccountUs']));

  let market = $state<RuntimeMarket>('KR');
  let env = $state.raw<RuntimeReviewEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let loading = $state(false);
  let seq = 0;

  const accountTopic = $derived(market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs);
  const trigger = $derived(`${market}|${accountTopic.env?.snapshot_id ?? ''}`);

  function load() {
    const mine = ++seq;
    loading = true;
    void requestRuntime({ kind: 'review', market }).then((outcome) => {
      if (mine !== seq) return;
      loading = false;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.runtime_review.v1') env = outcome.env;
    });
  }

  $effect(() => {
    void trigger;
    load();
  });

  const d = $derived(env !== null && env.data.market === market ? env.data : null);

  function stamp(iso: string | null): string {
    return iso ? kstStamp(iso, now.minute) : '—';
  }

  function nameOf(r: { name: string | null; symbol: string | null; instrument_id: string }): string {
    return r.name ?? r.symbol ?? r.instrument_id;
  }

  function openPosition(id: string, event: Event) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: event.currentTarget as HTMLElement });
  }

  function openCandidate(id: string, event: Event) {
    overlays.open('drawer', { type: 'runtimeCandidate', id }, { returnFocus: event.currentTarget as HTMLElement });
  }

  function short(hash: string | null): string {
    return hash ? hash.slice(0, 12) : '—';
  }
</script>

<div class="rv" data-market={market}>
  <div class="toggle" role="group" aria-label="시장">
    {#each ['KR', 'US'] as const as m (m)}
      <button type="button" class="chip" aria-pressed={market === m} onclick={() => (market = m)}>{MARKET_WORD[m]}</button>
    {/each}
  </div>

  {#if error && d === null}
    <ErrorState {error} pending={loading} onretry={load} />
  {:else if d === null}
    <SkLines lines={10} />
  {:else}
    <!-- 요약(맨 위) -->
    <p class="summary">
      {MARKET_WORD[market]} Shadow 장부{d.account_id ? ` ${d.account_id}` : ''} ·
      청산 {d.closed_trades_total_count ?? '—'} ·
      세션 {d.sessions?.total_count ?? '—'}(봉인 {d.sessions?.sealed_in_rows ?? '—'}) ·
      세 갈래 결과 {d.shadow_results?.total_count ?? '—'} ·
      trial {d.trials?.total_count ?? '—'} ·
      미진입 기록 {d.outcomes?.records ?? '—'}(사후 라벨 {d.outcomes?.labeled ?? '—'})
    </p>
    {#if d.blank_reason}<p class="note warn">{d.blank_reason}</p>{/if}
    {#if error}<ErrorState {error} pending={loading} onretry={load} compact />{/if}

    <div class="grid">
      <!-- R1 오늘·이번 주 복기 -->
      <div class="r1">
        <Section id="rv-r1" eyebrow="R1" title="오늘·이번 주 복기">
          <div class="gaps">{#each gapsIn(d.gaps, 'R1') as g (g.field)}<ContractGap field={gapLabel(g.field)} reason={g.reason} compact />{/each}</div>
        </Section>
      </div>

      <!-- R2 전략 검증 — 러너 사실(청산 · 미진입 사후 · 세 갈래) + 공백 -->
      <div class="r2">
        <Section id="rv-r2" eyebrow="R2" title="전략 검증">
          <h3>닫힌 로트 집계 <span class="dim">— 수수료 차감 실현 기준 · 평균만 보지 말 것(표본 수·중앙값 함께)</span></h3>
          {#if d.performance === null}
            <p class="blank">{d.blank_reason ?? '집계 없음 — 이 조회 모델에는 집계가 없음'}</p>
          {:else}
            <div class="tbl-wrap">
              <table class="tbl">
                <thead><tr><th>코호트</th><th class="num">청산</th><th class="num">승률</th><th class="num">평균 R · 중앙 R (n)</th><th class="num">PF</th><th class="num">순손익</th><th>표본</th></tr></thead>
                <tbody>
                  {#each [...d.performance.cohorts, d.performance.all] as c (c.cohort)}
                    <tr>
                      <td><Term domain="cohort" code={c.cohort} /></td>
                      <td class="num tnum">{c.closed}</td>
                      <td class="num tnum" use:tip={c.blank_reason}>{bpText(c.win_rate_bp) ?? '—'}{c.wins !== null ? ` (${c.wins}승 ${c.losses}패${c.breakeven ? ` ${c.breakeven}무` : ''})` : ''}</td>
                      <td class="num tnum" use:tip={c.r_blank_reason ?? (c.r ? `최소 ${rText(c.r.min_bp)} · 최대 ${rText(c.r.max_bp)} · 1R 없는 로트 ${c.r.excluded}건 제외` : null)}>{c.r ? `${rText(c.r.mean_bp)} · ${rText(c.r.median_bp)} (${c.r.n})` : '—'}</td>
                      <td class="num tnum" use:tip={c.profit_factor_blank_reason}>{ratioText(c.profit_factor_bp) ?? '—'}</td>
                      <td class="num tnum dir-{decimalDirection(c.net)}">{c.net ? moneyText(c.net, d.performance.currency) : '—'}</td>
                      <td>{#if c.evidence_label}<Term domain="evidenceLabel" code={c.evidence_label} />{:else}—{/if}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
            {#if d.sessions?.drawdown}
              {@const dd = d.sessions.drawdown}
              <p class="dim">최대 낙폭(봉인 세션 장부, 원가 기준) {dd.max_drawdown !== null ? `${decimalText(dd.max_drawdown)}${dd.max_drawdown_bp !== null ? ` · ${bpText(-dd.max_drawdown_bp)}` : ''}` : '—'} · 세션 {dd.points}{dd.blank_reason ? ` — ${dd.blank_reason}` : ''}</p>
            {/if}
          {/if}

          <h3>청산 거래 <span class="dim">— 실현 손익 = 집행 커널 원장(수수료 차감)</span></h3>
          {#if d.closed_trades === null}
            <p class="blank">{d.blank_reason ?? '사유 미제공'}</p>
          {:else if d.closed_trades.length === 0}
            <p class="blank">청산된 로트 없음</p>
          {:else}
            <div class="tbl-wrap">
              <table class="tbl">
                <thead><tr><th>종목</th><th>전략</th><th>진입 → 청산</th><th class="num">체결</th><th class="num">1R</th><th class="num">R</th><th class="num">실현 손익</th></tr></thead>
                <tbody>
                  {#each d.closed_trades as t (t.position_id)}
                    <tr>
                      <td>
                        <button type="button" class="link nm" onclick={(e) => openPosition(t.position_id, e)} use:tip={t.blank_reason}>{nameOf(t)}</button>{#if t.symbol}<span class="code mono">{t.symbol}</span>{/if}
                        <span class="sub">{#if t.sleeve}<Term domain="sleeve" code={t.sleeve} /> · {/if}<Term domain="economicBook" code={t.economic_book} /> · <Term domain="intervention" code={t.intervention} /></span>
                      </td>
                      <td>{t.strategy} <span class="dim">{t.package_version}</span></td>
                      <td class="tnum">{stamp(t.opened_at)} → {stamp(t.closed_at)}</td>
                      <td class="num tnum" use:tip={t.fills.map((f) => `${f.side} ${decimalText(f.qty)} @ ${f.price ? decimalText(f.price) : '—'} (수수료 ${decimalText(f.fee)})`).join(' · ')}>{t.fills.length}</td>
                      <td class="num tnum">{t.initial_risk_1r ? decimalText(t.initial_risk_1r) : '—'}</td>
                      <td class="num tnum" use:tip={t.r_multiple_bp === null ? 'R 없음 — SWING 로트의 1R 이 관리 상태에 있을 때만' : null}>{rText(t.r_multiple_bp) ?? '—'}</td>
                      <td class="num tnum dir-{decimalDirection(t.realized_pnl)}">{moneyText(t.realized_pnl, t.currency)}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
            {#if (d.closed_trades_total_count ?? 0) > d.closed_trades.length}<p class="dim">전체 {d.closed_trades_total_count} 중 최근 {d.closed_trades.length}</p>{/if}
          {/if}

          <h3>미진입 사후 결과 <span class="dim">— 최근 {d.outcomes?.window_days ?? '—'}일</span></h3>
          {#if d.outcomes === null}
            <p class="blank">배포 설정(--shadow-config)이 없어 미진입 기록의 시장을 정할 수 없음</p>
          {:else}
            {@const o = d.outcomes}
            <ul class="reasons">
              {#each o.by_reason as r (r.reason)}
                <li class:empty={r.labeled + r.unlabeled === 0}><Term domain="noTrade" code={r.reason} /><span class="tnum">라벨 {r.labeled} · 대기 {r.unlabeled}</span></li>
              {/each}
            </ul>
            {#if o.recent.length}
              <ul class="rows">
                {#each o.recent as r (r.candidate_id + (r.decided_at ?? ''))}
                  <li><button type="button" class="link" onclick={(e) => openCandidate(r.candidate_id, e)}>{nameOf(r)}</button> · {stamp(r.decided_at)} · 사후 {rText(r.outcome?.r_multiple_bp ?? null) ?? '—'}{r.outcome?.observed_at ? ` (관측 ${stamp(r.outcome.observed_at)})` : ''}</li>
                {/each}
              </ul>
            {/if}
          {/if}

          <h3>세 갈래 모의 체결 <span class="dim">— execd 결과(IMP-80 §9 · 대표값 = 현실)</span></h3>
          {#if d.shadow_results === null}
            <p class="blank">{d.shadow_results_blank_reason ?? '사유 미제공'}</p>
          {:else if d.shadow_results.rows.length === 0}
            <p class="blank">세 갈래 결과 없음 — 이 계좌에 execd 가 가격을 매긴 주문이 아직 없음</p>
          {:else}
            <div class="tbl-wrap">
              <table class="tbl">
                <thead><tr><th>주문</th><th>갈래</th><th class="num">체결 수량</th><th class="num">평균가</th><th class="num">수수료</th><th class="num">손익(표시가 기준)</th><th class="num">MFE · MAE</th><th>근거</th></tr></thead>
                <tbody>
                  {#each d.shadow_results.rows as s (s.intent_id)}
                    {#each s.arms as a, i (a.arm)}
                      <tr class:head={a.headline}>
                        {#if i === 0}<td rowspan={s.arms.length}><span class="nm">{nameOf(s)}</span> <Term domain="side" code={s.side} /><span class="sub mono" use:tip={`결정 ${s.decision_id ?? '—'} · 경로 ${short(s.market_path_hash)}`}>{s.intent_id} · {stamp(s.simulated_at)}</span></td>{/if}
                        <td><Term domain="arm" code={a.arm} />{#if a.headline} · 대표{/if}</td>
                        <td class="num tnum">{decimalText(a.filled_qty)}</td>
                        <td class="num tnum">{a.avg_fill ? decimalText(a.avg_fill) : '—'}</td>
                        <td class="num tnum">{decimalText(a.fees)}</td>
                        <td class="num tnum dir-{decimalDirection(a.pnl)}" use:tip={'체결 뒤 마지막 표시가 기준 · 수수료 차감 — 실현 손익 아님'}>{decimalText(a.pnl)}</td>
                        <td class="num tnum">{decimalText(a.mfe)} · {decimalText(a.mae)}</td>
                        <td use:tip={`${a.fill_model_version} · ${a.cost_model_version}`}><Term domain="precisionTier" code={a.precision_tier} /></td>
                      </tr>
                    {/each}
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}

          <div class="gaps">{#each gapsIn(d.gaps, 'R2') as g (g.field)}<ContractGap field={gapLabel(g.field)} reason={g.reason} compact />{/each}</div>
        </Section>
      </div>

      <!-- R3 개선·전략 제안함 — 러너가 가진 것은 등록된 trial -->
      <div class="r3">
        <Section id="rv-r3" eyebrow="R3" title="개선·전략 제안함" meta={d.trials ? { tone: 'muted', text: `등록 trial ${d.trials.total_count}` } : null}>
          <h3>등록된 trial <span class="dim">— 봉인된 세션마다 러너가 등록(불변 기록)</span></h3>
          {#if d.trials === null}
            <p class="blank">{d.blank_reason ?? '사유 미제공'}</p>
          {:else if d.trials.rows.length === 0}
            <p class="blank">등록된 trial 없음 — 봉인된 세션이 아직 없거나 그 세션이 읽은 데이터 세대가 없음</p>
          {:else}
            <ul class="rows">
              {#each d.trials.rows as t (t.trial_spec_hash)}
                <li>
                  <span class="mono">{t.hypothesis_id ?? t.trial_id}</span> · {t.package_version ?? '—'} · 변형 {t.variants_tested ?? '—'} · {stamp(t.recorded_at)}
                  <span class="sub mono" use:tip={t.trial_spec_hash}>{t.run_id ?? t.trial_id}{t.holdout_id ? ` · 홀드아웃 ${t.holdout_id}` : ''}</span>
                  {#each t.capsules as c (c.replay_mode)}
                    <span class="sub">재현 캡슐 <Term domain="replayMode" code={c.replay_mode} /> · <Term domain="inputSnapshot" code={c.input_snapshot} /> · <span class="mono" use:tip={c.decision_tape_hash}>{short(c.decision_tape_hash)}</span></span>
                  {/each}
                </li>
              {/each}
            </ul>
          {/if}
          <div class="gaps">{#each gapsIn(d.gaps, 'R3') as g (g.field)}<ContractGap field={gapLabel(g.field)} reason={g.reason} compact />{/each}</div>
          <p class="dim">[채택/보류] — §22 운영 명령 어휘(제동·해제)에 없음 · 지금은 쓰기 없음</p>
        </Section>
      </div>

      <!-- R4 세션 감사 — 결정 기록(run)과 봉인 -->
      <div class="r4">
        <Section id="rv-r4" eyebrow="R4" title="세션 감사" meta={d.sessions ? { tone: 'muted', text: `세션 ${d.sessions.total_count} · 봉인 ${d.sessions.sealed_in_rows}` } : null}>
          {#if d.sessions === null}
            <p class="blank">{d.blank_reason ?? '사유 미제공'}</p>
          {:else if d.sessions.rows.length === 0}
            <p class="blank">이 계좌의 결정 기록(세션) 없음</p>
          {:else}
            <ul class="rows">
              {#each d.sessions.rows.slice(0, 5) as s (s.run_id)}
                <li>
                  <span class="tnum">{s.session ?? s.run_id}</span> · <Term domain="replayMode" code={s.replay_mode} /> · 링크 {s.link_count}{#if s.last_kind} · 마지막 <Term domain="tapeKind" code={s.last_kind} />{/if}
                  {#if s.sealed_at && s.books}
                    <span class="sub">봉인 {stamp(s.sealed_at)} · 실현 <span class="tnum dir-{decimalDirection(s.books.realized_pnl)}">{decimalText(s.books.realized_pnl)}</span> · 원가 기준 {decimalText(s.books.book_at_cost)} · <span class="mono" use:tip={`인과 ${s.causal_hash ?? '—'} · 회계 ${s.accounting_hash ?? '—'}`}>{short(s.causal_hash)}</span></span>
                  {:else}
                    <span class="sub">{s.blank_reason ?? '봉인 전'}</span>
                  {/if}
                </li>
              {/each}
            </ul>
            {#if d.sessions.rows.length > 5}<p class="dim">최근 5세션 · 전체 {d.sessions.total_count}(포트폴리오 P2 에 전부)</p>{/if}
          {/if}
          <div class="gaps">{#each gapsIn(d.gaps, 'R4') as g (g.field)}<ContractGap field={gapLabel(g.field)} reason={g.reason} compact />{/each}</div>
        </Section>
      </div>
    </div>

    {#if d.row_defects.length}
      <details class="defects">
        <summary>러너 DB 에서 읽지 못한 행 {d.row_defects.length}건 제외</summary>
        <ul>{#each d.row_defects as x, i (i)}<li class="mono">{x.table} · {x.key} — {x.reason}</li>{/each}</ul>
      </details>
    {/if}
    <RowDefects defects={d.defects} />
    <p class="foot">원천 RUNTIME · 요청 때 읽음(계좌 스냅샷이 바뀌면 다시 읽음) · {env ? stamp(env.generated_at) : '—'}</p>
  {/if}
</div>

<style>
  .rv {
    grid-template-columns: minmax(0, 1fr);
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  .toggle {
    display: flex;
    gap: 6px;
  }

  .chip {
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 4px 12px;
    cursor: pointer;
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
  }

  .summary {
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .note.warn {
    font-size: var(--fs-14);
    color: var(--warn);
    overflow-wrap: anywhere;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    column-gap: var(--sp-24);
    row-gap: var(--sp-32);
  }

  .r1,
  .r2 {
    grid-column: span 6;
  }

  .r3 {
    grid-column: span 7;
  }

  .r4 {
    grid-column: span 5;
  }

  @media (max-width: 1100px) {
    .grid > div {
      grid-column: 1 / -1;
    }
  }

  h3 {
    margin: 18px 0 8px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  h3:first-child {
    margin-top: 0;
  }

  .gaps {
    display: grid;
    gap: 2px;
    margin-top: 14px;
  }

  .blank,
  .dim,
  .foot {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  h3 .dim {
    font-weight: 400;
  }

  .sub {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .reasons {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(15em, 1fr));
    gap: 4px 16px;
    padding: 0;
    margin: 0 0 8px;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .reasons li {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }

  .reasons li.empty {
    color: var(--ink3);
  }

  .rows {
    display: grid;
    gap: 8px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .tbl th {
    padding: 0 8px 8px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }

  .tbl td {
    padding: 7px 8px 7px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
    overflow-wrap: anywhere;
  }

  .tbl .num {
    text-align: right;
  }

  .tbl tr.head td {
    color: var(--ink);
  }

  .nm {
    font-weight: 500;
  }

  .link {
    padding: 0;
    background: none;
    border: 0;
    color: var(--ink);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .link.nm {
    font-weight: 500;
  }

  .link:hover {
    text-decoration: underline;
  }

  .code {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .defects {
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
