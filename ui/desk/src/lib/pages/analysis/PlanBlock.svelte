<script lang="ts">
  /**
   * 지금 계획 — 종목 요약 맨 위(2026-10-03 대표님 "대기대기 말고 어느 자리에서 어떤 조건을 기다리는지·근거·손절·1/2/3차").
   * 원천 = `ui.symbol_plan.v1`: 러너의 S04 규칙이 기다리는 자리·조건, 그 자리의 근거(존·구조·조건부 빈도), 손절(현행 산식 값),
   * 진입 사다리(활성 판본 · 사다리 판본 활성 시), 손익·무효화·만료, 반대 근거. 문장은 서버의 코드 틀 그대로(LLM 없음),
   * 화면은 문장을 보이고 코드를 사전 말로 옮길 뿐이다 — 판정·점수·가격을 만들지 않는다. 차트의 계획 선·상자도 서버 좌표.
   * 구성: 요약 줄(3~5) → [계획 펼쳐 보기] 조건 · 근거 통계 · 손절 · (§4-1 판본) 무효화선 X·하드 손절 H · 사다리 · 손익 · 무효화·만료 · 반대 근거.
   * §4-1 무효화 모델 판본(S04 1.3.0~)의 X·H·쿠션·종가 확인·청산 갈래·약화 기록·계획 평단은 서버 `invalidation_model`·`ladder.x_plan` 그대로.
   */
  import { NO_REASON } from '../../blank';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import type { SymbolPlanData } from '../../data/symbolPlan';
  import type { RequestError } from '../../data/http';
  import { estimateText, ladderColumns, rowPrice } from './planView';
  import { priceText } from './view';
  import { kstStamp } from '../../format';

  let {
    plan,
    error = null,
    pending = false,
    since = null,
    onretry,
    summarized = false,
  }: {
    plan: SymbolPlanData | null;
    error?: RequestError | null;
    pending?: boolean;
    since?: number | null;
    onretry: () => void;
    /**
     * 첫 화면이 이미 요약 3줄(지금 · 기다리는 자리 · 근거)과 계획 상태를 보이는가(2026-10-14 개편 — '봇 판단' 절). 그러면 여기서는 그 줄과
     * 상태 머리를 다시 그리지 않고 손절·사다리 · 손익·만료 줄과 상세만 — 같은 원천을 두 번 그리지 않는다.
     */
    summarized?: boolean;
  } = $props();

  const FIRST_SCREEN = new Set(['now', 'wait', 'evidence']);

  const columns = $derived(plan ? ladderColumns(plan) : []);
</script>

<div class="plan" aria-label="지금 계획">
  {#if !summarized}
  <p class="head">
    <span class="eyebrow">지금 계획</span>
    {#if plan}
      <b><Term domain="planStatus" code={plan.status} /></b>
      {#if plan.basis}
        <span class="k">
          {#if plan.basis.coordinates}<Term domain="planCoordinates" code={plan.basis.coordinates} /> ·{/if}
          일봉 {plan.basis.last_trade_date ?? '—'} 종가 기준
        </span>
        {#if plan.basis.fresh === false}<Mark reason="마지막 완료 일봉이 직전 거래일보다 오래됨" tone="warn" />{/if}
      {/if}
      {#if plan.prepared?.basis === 'PREMARKET_BATCH'}
        <span class="k" use:tip={'러너 후보가 아닌 종목의 계획은 장전에 한 번 계산함(정민님 10-20) — 장중에는 다시 계산하지 않음'}>장전 계산{plan.prepared.computed_at ? ` ${kstStamp(plan.prepared.computed_at)}` : ''}</span>
      {/if}
    {/if}
  </p>
  {/if}
  {#if plan?.basis?.account?.text}
    <!-- 정합 6: 이 계획의 수량은 늘 참조 계좌의 것 — 러너 후보면 실계좌 수량은 아래 "러너 게이트 지금"(서버 문장 그대로). -->
    <p class="account" use:tip={plan.basis.account.blank_reason}>{plan.basis.account.text}</p>
  {/if}

  {#if plan}
    <ul class="lines">
      {#each plan.summary.filter((l) => !summarized || !FIRST_SCREEN.has(l.id)) as line (line.id)}
        <li class:lead={line.id === 'now'}>{line.text}</li>
      {/each}
    </ul>

    {#if plan.desk_pattern && plan.desk_pattern.status !== 'RUNNER_FIRST'}
      {@const dp = plan.desk_pattern}
      <!-- 종목 패턴 시나리오(정민님 2026-10-13): 러너 후보 아님 · 표시 전용 — 러너와 같은 공장의 값 그대로, 화면은 옮기기만. -->
      <div class="pattern" aria-label="종목 패턴 시나리오">
        <p class="head">
          <span class="eyebrow"><Term domain="planCoordinates" code="DESK_PATTERN" /></span>
          <span class="k"
            >러너 후보 아님 · 표시 전용 · 셋업 판정 일봉 {dp.as_of ?? '—'} · 기준가 {dp.last_price ? priceText(dp.last_price) : '—'}
            {#if dp.last_price_basis}(<Term domain="lastPriceBasis" code={dp.last_price_basis} />{#if dp.last_price_at_ns !== null}
                {kstStamp(new Date(dp.last_price_at_ns / 1e6).toISOString())}{/if}){/if}</span
          >
          {#if dp.last_price_skipped.length > 0}<Mark
              reason={dp.last_price_skipped.map((c) => `${say('deskPatternCause', c.code)} — ${c.text}`).join(' · ')}
              tone="muted"
            />{/if}
          {#if dp.levels_cause}<Mark reason={`${say('deskPatternCause', dp.levels_cause.split(':')[0])}${dp.levels_cause.includes(':') ? ` · ${dp.levels_cause.split(':').slice(1).join(':')}` : ''}`} tone="muted" />{/if}
          {#if dp.levels_input === 'RUNNER_CONFLUENCE'}<span class="k">레벨 = 러너가 게시한 합류 띠 {dp.levels_bands ?? '—'}개</span>{/if}
        </p>
        {#if dp.scenarios.length === 0}
          {#each dp.causes as c (c.code)}
            <p class="dim"><Term domain="deskPatternCause" code={c.code} /> — {c.text}</p>
          {/each}
          {#if dp.nearest_setup}
            {@const ns = dp.nearest_setup}
            <!-- 02 SB-69: 가장 가까운 셋업과 걸린 조건 — 서버 값 그대로(거리 = 종가 − 진입선, ATR 배수). -->
            {#if ns.code === 'NEAREST_MISS' && ns.setup}
              <p class="near">
                가장 가까운 셋업 <Term domain="setup" code={ns.setup} />{#if ns.timing} · <Term domain="setupTiming" code={ns.timing} />{/if}
                — {ns.text}{#if ns.distance_atr !== null} · 진입선까지 {ns.distance_atr} ATR{/if}
                <span class="dim">(진입 {ns.entry ?? '—'} · 무효 {ns.invalidation ?? '—'} · 손절 {ns.hard_stop ?? '—'} · 종가 {ns.close ?? '—'}{#if ns.misses !== null} · 가드에 걸린 쌍 {ns.misses}{/if})</span>
              </p>
            {:else}
              <p class="dim">{ns.text}</p>
            {/if}
          {/if}
          {#if dp.absent_setups.length > 0}
            <details class="absent">
              <summary>구조가 서지 않은 셋업 {dp.absent_setups.length} — 검출기의 첫 실패 조건</summary>
              <ul>
                {#each dp.absent_setups as a (a.setup)}
                  <li><Term domain="setup" code={a.setup} /> — <span use:tip={a.detail}><Term domain="setupAbsentCause" code={a.cause} /></span></li>
                {/each}
              </ul>
            </details>
          {/if}
        {:else}
          <table class="ptab">
            <thead><tr><th>셋업</th><th>방식</th><th>진입 E</th><th>무효화 X</th><th>손절 H</th><th>패키지</th></tr></thead>
            <tbody>
              {#each dp.scenarios as s (`${s.setup}-${s.timing}`)}
                <tr>
                  <td><Term domain="setup" code={s.setup} /> · <Term domain="setupTiming" code={s.timing} /></td>
                  <td>{#if s.playbook}<Term domain="playbook" code={s.playbook} />{:else}—{/if}</td>
                  {#if s.status === 'SCENARIO'}
                    <td>{priceText(s.entry)}</td>
                    <td>{priceText(s.invalidation)}</td>
                    <td>{priceText(s.hard_stop)}</td>
                    <td class="dim">{s.package ?? '—'}{#if s.weekly_atr_blank_reason}<Mark reason={`주봉 손절 폭 검사 못 함 — ${s.weekly_atr_blank_reason}`} tone="muted" />{/if}</td>
                  {:else}
                    <td colspan="4" class="dim">{#if s.cause}<Term domain="deskPatternCause" code={s.cause.code} /> — {s.cause.text}{:else}{NO_REASON}{/if}</td>
                  {/if}
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      </div>
    {/if}

    {#if plan.status !== 'NOT_READY'}
      <details class="why">
        <summary>{summarized ? '계획 상세' : '계획 펼쳐 보기'} — 상태 · 조건 · 근거 통계 · 손절 · 사다리 · 손익 · 반대 근거</summary>

        {#if plan.now}
          {@const st = plan.now}
          <h3 class="sub">지금 상태</h3>
          <dl class="read">
            <div>
              <dt>시나리오</dt>
              <dd>{#if st.scenario_state}<Term domain="scenarioState" code={st.scenario_state} />{:else}<span class="dim">{plan.status_reason?.reason ?? '—'}</span>{/if}</dd>
            </div>
            <div>
              <dt>러너 후보</dt>
              <dd>
                {#if st.runner.state}<Term domain="candidateState" code={st.runner.state} />{#if st.runner.entry_state}<span> · <Term domain="entryState" code={st.runner.entry_state} /></span>{/if}
                {:else}<span class="dim">{st.runner.candidate_blank_reason ?? '—'}</span>{/if}
              </dd>
            </div>
            <div>
              <dt>가격 행동 유형</dt>
              <dd>
                {#if st.runner.family}<Term domain="family" code={st.runner.family} />{#if st.runner.family_eligible === false}<span class="dim"> · 이 패키지의 진입 유형 아님</span>{/if}
                {:else}<span class="dim">{st.runner.family_blank_reason ?? '—'}</span>{/if}
              </dd>
            </div>
            <div>
              <dt>후보 등급</dt>
              <dd>
                {#if st.grade.grade}
                  <b>{st.grade.grade}</b>
                  {#if st.grade.playbook_score !== null}<span class="tnum">플레이북 {st.grade.playbook_score.toFixed(1)}</span>{/if}
                  {#each st.grade.axes_hit as a (a)}<span>적중 · <Term domain="gradeAxisRule" code={a} /></span>{/each}
                {:else}<span class="dim">{st.grade.blank_reason ?? '—'}</span>{/if}
              </dd>
            </div>
            {#if st.grade.axes_missing.length}
              <div>
                <dt>결손 축</dt>
                <dd>{#each st.grade.axes_missing as m (m.axis)}<span><Term domain="gradeAxisRule" code={m.axis} />{#if m.why}<span class="dim"> — {m.why}</span>{/if}</span>{/each}</dd>
              </div>
            {/if}
          </dl>
        {/if}

        {#if plan.wait?.conditions.length}
          <h3 class="sub">기다리는 조건 <span class="dim">— 패키지 조건식 그대로(15분봉·장중 값은 러너가 판정)</span></h3>
          <ol class="steps">
            {#each plan.wait.conditions as c (c.code)}
              <li>
                <span class="tag"><Term domain="planCondition" code={c.code} /></span>
                {#if c.text}{c.text}{:else}<span class="mono">{c.expression ?? '—'}</span> <span class="dim">{c.blank_reason ?? ''}</span>{/if}
              </li>
            {/each}
          </ol>
        {/if}

        {#if plan.evidence}
          <h3 class="sub">그 자리의 근거 <span class="dim">— 조건부 빈도는 관측 통계(진입·사이징 입력 아님)</span></h3>
          {#if plan.wait?.zone}
            {@const z = plan.wait.zone}
            <p class="line">
              기다리는 자리 {priceText(z.lo)} ~ {priceText(z.hi)} · 접촉 {z.touches}회 · 강도 {z.strength}
              {#if z.structure_sources.length} · 시장구조 {z.structure_sources.length}건{/if}
            </p>
          {:else if plan.wait?.zone_blank_reason}
            <p class="line dim">{plan.wait.zone_blank_reason}</p>
          {/if}
          {#if plan.evidence.last_swing_break}
            {@const br = plan.evidence.last_swing_break}
            <p class="line">마지막 스윙 구조 {br.at ?? '—'} {br.direction === 'BULL' ? '상승' : br.direction === 'BEAR' ? '하락' : br.direction} {br.type === 'CHOCH' ? 'CHoCH' : br.type} · {priceText(br.level)}</p>
          {/if}
          <dl class="read">
            {#each plan.evidence.items as it (it.id)}
              <div>
                <dt use:tip={it.meaning}>{it.label}</dt>
                <dd>
                  {#if it.self || it.market}
                    <span class="tnum">이 종목 {estimateText(it.self)}</span>
                    {#if it.self_blank_reason}<Mark reason={it.self_blank_reason} tone="muted" />{/if}
                    <span class="tnum">시장 단면 {it.market ? estimateText(it.market) : it.market_blank_reason ? '없음' : NO_REASON}</span>
                    {#if !it.market && it.market_blank_reason}<Mark reason={it.market_blank_reason} tone="muted" />{/if}
                  {:else}
                    <span class="dim">{it.text}</span>
                  {/if}
                </dd>
              </div>
            {/each}
          </dl>
          {#if plan.evidence.rule}<p class="src" use:tip={plan.evidence.rule}>통계 규칙 — 올리면 전문</p>{/if}
        {/if}

        {#if plan.stop?.price}
          <h3 class="sub">손절 <span class="dim">— 현행 산식 값 그대로(이 화면은 손절을 바꾸지 않음)</span></h3>
          <p class="line">{plan.stop.text}</p>
          {#if plan.stop.zone}<p class="line dim">근거 존 {priceText(plan.stop.zone.lo)} ~ {priceText(plan.stop.zone.hi)} · 접촉 {plan.stop.zone.touches}회</p>{/if}
          {#if plan.stop.formula}<p class="line dim">{plan.stop.formula}</p>{/if}
        {/if}

        {#if plan.invalidation_model}
          {@const im = plan.invalidation_model}
          <h3 class="sub">무효화선 X · 하드 손절 H <span class="dim">— <Term domain="planModel" code={plan.package?.plan_model ?? 'X_MODEL'} />, 값은 러너 규칙 그대로</span></h3>
          {#if im.text}<p class="line">{im.text}</p>{:else if im.blank_reason}<p class="line dim">{im.blank_reason}</p>{/if}
          <dl class="read">
            <div>
              <dt>무효화선 X</dt>
              <dd><span class="tnum">{im.x ? priceText(im.x) : '—'}</span>{#if im.cushion}<span class="tnum">쿠션 {priceText(im.cushion)}{#if im.cushion_atr !== null} · {im.cushion_atr} ATR{/if}</span>{/if}</dd>
            </div>
            <div>
              <dt>하드 손절 H</dt>
              <dd><span class="tnum">{im.hard_stop ? priceText(im.hard_stop) : '—'}</span>{#if im.hard_stop_spec}<span><Term domain="planInvalidation" code={im.hard_stop_spec} /></span>{/if}</dd>
            </div>
            <div>
              <dt><Term domain="planInvalidation" code={im.rule_spec ?? 'invalidation_line_close_break'} /></dt>
              <dd>
                {#if im.confirm.status}<span><Term domain="planInvalidation" code={im.confirm.status} /></span>{/if}
                {#if im.confirm.below}<span class="tnum">종가 {priceText(im.confirm.below)} 미만</span>{/if}
                {#if im.confirm.blank_reason}<span class="dim">{im.confirm.blank_reason}</span>{/if}
              </dd>
            </div>
            {#each im.exits as ex (ex.code)}
              <div>
                <dt><Term domain="planInvalidation" code={ex.code} /></dt>
                <dd>{ex.when}</dd>
              </div>
            {/each}
            {#if plan.package?.plan_model !== 'SETUP_LADDER'}
            <!-- 약화 문장은 S04 무효화 모델의 것 — 셋업 시나리오에는 쓰지 않는다(리드 46, G-01 후속) -->
            <div>
              <dt><Term domain="planInvalidation" code={im.weakening.code ?? 'SCENARIO_WEAKENED'} /></dt>
              <dd>
                {#if im.weakening.state}<span><Term domain="planInvalidation" code={im.weakening.state} /></span>{:else if im.weakening.blank_reason}<span class="dim">{im.weakening.blank_reason}</span>{/if}
                {#if im.weakening_text}<span class="dim">{im.weakening_text}</span>{/if}
              </dd>
            </div>
            {/if}
          </dl>
        {/if}

        {#each columns as col (col.title)}
          <h3 class="sub">진입 사다리 · {col.title}</h3>
          <div class="ladder">
            {#each col.rows as r (r.leg)}
              <div class="rung">
                <span class="leg"><Term domain="planLeg" code={r.leg} /></span>
                <span class="px tnum">{rowPrice(r)}</span>
                <span class="share" use:tip={r.risk_share ? `계획 위험 중 ${r.risk_share}` : null}>{r.share}</span>
                <span class="cond">{r.condition}{#if r.source && r.leg !== 'MAIN' && r.leg !== 'STARTER'} · {say('planLegSource', r.source)}{/if}</span>
              </div>
            {/each}
          </div>
          {#if col.note}<p class="line dim">스타터·2·3차 — {col.note}</p>{/if}
        {/each}
        {#if plan.ladder?.x_plan?.text}<p class="line">{plan.ladder.x_plan.text}</p>{/if}
        {#if plan.ladder?.single_entry}<p class="line dim">{plan.ladder.single_entry.text}</p>{/if}
        {#if plan.ladder?.share_rule}<p class="line dim">{plan.ladder.share_rule}</p>{/if}

        {#if plan.reward?.text}
          <h3 class="sub">손익</h3>
          <p class="line">{plan.reward.text}</p>
        {/if}

        {#if plan.invalidation.length || plan.expiry?.text}
          <h3 class="sub">무효화 · 만료</h3>
          <ul class="list">
            {#each plan.invalidation as inv (inv.spec)}<li class:dim={!inv.evaluated_by_runner}>{inv.text}</li>{/each}
            {#if plan.expiry?.text}<li>{plan.expiry.text}</li>{/if}
          </ul>
        {/if}

        {#if plan.against.length}
          <h3 class="sub">반대 근거</h3>
          <ul class="list">
            {#each plan.against as a (a.code + a.text)}<li><span class="tag"><Term domain="planAgainst" code={a.code} /></span>{a.text}</li>{/each}
          </ul>
        {/if}

        {#if plan.observations.length}
          <h3 class="sub">관측(판정 아님)</h3>
          <ul class="list">
            {#each plan.observations as a (a.code + a.text)}<li class="dim"><span class="tag"><Term domain="planAgainst" code={a.code} /></span>{a.text}</li>{/each}
          </ul>
        {/if}

        {#if plan.gaps.length}
          <p class="src">{plan.gaps.map((g) => g.reason).join(' · ')}</p>
        {/if}
      </details>
    {/if}
  {:else if pending}
    <SkLines lines={4} label="지금 계획" {since} />
  {:else if error}
    <p class="line dim">지금 계획을 받지 못함 — {error.message} <button type="button" class="ask" onclick={onretry}>다시</button></p>
  {/if}
</div>

<style>
  .plan {
    display: grid;
    gap: 8px;
    min-width: 0;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--line);
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    min-width: 0;
  }

  .account {
    margin: 2px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .eyebrow {
    font-family: var(--f-mono);
    font-size: var(--fs-11, 11px);
    color: var(--ink3);
  }

  b {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .k,
  .dim,
  .src {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .src {
    cursor: help;
  }

  .lines {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  .lines li {
    font-size: var(--fs-14);
    line-height: 1.6;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .lines li.lead {
    font-weight: 600;
  }

  .why {
    min-width: 0;
  }

  .why > summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .sub {
    margin-top: 14px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .line {
    font-size: var(--fs-13);
    line-height: 1.55;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .line.dim {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .steps,
  .list {
    display: grid;
    gap: 4px;
    margin: 4px 0 0 18px;
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .list li.dim {
    color: var(--ink3);
  }

  .tag {
    margin-right: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
  }

  .read {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .read div {
    display: grid;
    grid-template-columns: minmax(0, 12em) minmax(0, 1fr);
    gap: 8px;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
    align-items: baseline;
  }

  .read dt {
    font-size: var(--fs-13);
    color: var(--ink3);
    cursor: help;
  }

  .read dd {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
    min-width: 0;
  }

  .ladder {
    display: grid;
    min-width: 0;
  }

  /* 종목 패턴 시나리오 — 러너 계획과 구분(무채색, 상자 없이 흐린 글자·밑줄). */
  .pattern {
    display: grid;
    gap: 4px;
    min-width: 0;
  }

  /* 02 SB-69: 가장 가까운 셋업 한 줄 · 구조가 서지 않은 셋업 목록(접힘). */
  .near {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .absent summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .absent ul {
    margin: 4px 0 0;
    padding-left: 16px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .ptab {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .ptab th {
    text-align: left;
    font-weight: 500;
    color: var(--ink3);
    border-bottom: 1px solid var(--line);
    padding: 3px 8px 3px 0;
  }

  .ptab td {
    padding: 4px 8px 4px 0;
    border-bottom: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  .rung {
    display: grid;
    grid-template-columns: 4.5em minmax(7em, auto) 4.5em minmax(0, 1fr);
    gap: 2px 10px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    align-items: baseline;
    font-size: var(--fs-13);
  }

  .leg {
    color: var(--ink2);
  }

  .px {
    color: var(--ink);
    font-weight: 500;
  }

  .share {
    color: var(--ink2);
  }

  .cond {
    color: var(--ink3);
    font-size: var(--fs-12);
    overflow-wrap: anywhere;
    min-width: 0;
  }

  .ask {
    margin-left: 8px;
    padding: 2px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--ink);
    background: var(--s1);
  }

  @media (max-width: 640px) {
    .read div {
      grid-template-columns: minmax(0, 1fr);
      row-gap: 2px;
    }

    .rung {
      grid-template-columns: 4.5em minmax(0, 1fr) auto;
    }

    .cond {
      grid-column: 1 / -1;
    }
  }
</style>
