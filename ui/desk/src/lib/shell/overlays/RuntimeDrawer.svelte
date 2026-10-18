<script lang="ts">
  /**
   * §16 러너 원천 드로어 네 가지 — P-02 후보·시나리오 · P-03 포지션 · P-04 파이프라인 레인 · P-05 미진입 사유.
   * 요청 때 읽는 모델(`ui.runtime_candidate.v1` · `ui.runtime_position.v1` · `ui.runtime_lane.v1` · `ui.runtime_no_trade.v1`)을
   * 한 번 받아 그린다. 값·판정을 만들지 않는다: 코드는 사전의 화면 말, 없는 값은 "—" + 서버 사유, 러너 문서 원문(관리 메모 ·
   * 사다리 · 할당기)은 구조 렌더러로. 목록(레인 · 미진입)은 50건씩 [더 보기].
   * P-02 후보 = 러너 자신의 기록(③ 2026-10-14): 시나리오 · 게이트 지금 · 등급·화면·검색식 13 · 발견 태그 · 자본 순위(CandidateRecord) ·
   * 종목 투자자 수급(종목분석과 같은 읽기, CandidateFlow) · 상태 기록 · 미진입 · 결정 근거. 시장 후보 목록의 후보면 [비교에 담기](P-09).
   */
  import { desk, requestRuntime } from '../../data/client.svelte';
  import { discoverState } from '../../pages/discover/state.svelte';
  import { COMPARE_MAX, rowKey } from '../../pages/discover/view';
  import { describeError, type FetchError, type RuntimeOutcome } from '../../data/protocol';
  import {
    RUNTIME_PAGE,
    type CandidateRow,
    type NoTradeReason,
    type NoTradeRow,
    type RuntimeCandidateData,
    type RuntimeLaneData,
    type RuntimeMarket,
    type RuntimeNoTradeData,
    type RuntimePositionData,
  } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import ValueView from '../../pages/brief/ValueView.svelte';
  import { bpText, rText } from '../../data/valuation';
  import { bandText, decimalText, distanceCell, markCell, raiseCell, scenarioCell, tpCell, untilText } from '../../pages/auto/view';
  import { reasonByCode } from '../../reasons.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Condition from '../../widgets/Condition.svelte';
  import Term from '../../widgets/Term.svelte';
  import Drawer from '../Drawer.svelte';
  import DecisionEvidence from './DecisionEvidence.svelte';
  import CandidateFlow from './CandidateFlow.svelte';
  import CandidateRecord from './CandidateRecord.svelte';
  import ThesisView from '../../pages/auto/ThesisView.svelte';
  import GateNow from '../../pages/auto/GateNow.svelte';
  import DecisionPath from '../../pages/auto/DecisionPath.svelte';
  import StopLadder from '../../pages/auto/StopLadder.svelte';
  import { managementLines } from '../../pages/analysis/management';
  import { overlays, type OverlayContent, type OverlayEntry } from '../overlay.svelte';
  import { tip } from '../tooltip.svelte';

  type Content = Extract<OverlayContent, { type: 'runtimeCandidate' | 'runtimePosition' | 'runtimeLane' | 'runtimeNoTrade' }>;
  let { entry, content }: { entry: OverlayEntry; content: Content } = $props();

  let loading = $state(true);
  let error = $state<FetchError | null>(null);
  let candidate = $state.raw<RuntimeCandidateData | null>(null);
  let position = $state.raw<RuntimePositionData | null>(null);
  let lane = $state.raw<RuntimeLaneData | null>(null);
  let noTrade = $state.raw<RuntimeNoTradeData | null>(null);
  let laneRows = $state.raw<CandidateRow[]>([]);
  let noTradeRows = $state.raw<NoTradeRow[]>([]);
  let date = $state<string | null>(null);

  const title = $derived(
    content.type === 'runtimeCandidate'
      ? '시나리오'
      : content.type === 'runtimePosition'
        ? '포지션'
        : content.type === 'runtimeLane'
          ? `레인 · ${laneName(content.lane)}`
          : `미진입 사유 · ${content.reason ? say('noTrade', content.reason, content.reason) : '전부'}`,
  );

  function laneName(key: string): string {
    const [state, detail] = key.split(':');
    if (!detail) return say('candidateState', state, state);
    return state === 'CLOSED' ? `종결 · ${say('terminal', detail, detail)}` : say('entryState', detail, detail);
  }

  function accept(outcome: RuntimeOutcome, append: boolean) {
    loading = false;
    if (outcome.kind === 'error') {
      error = outcome.error;
      return;
    }
    error = null;
    const env = outcome.env;
    switch (env.schema) {
      case 'ui.runtime_candidate.v1':
        candidate = env.data;
        break;
      case 'ui.runtime_position.v1':
        position = env.data;
        break;
      case 'ui.runtime_lane.v1':
        lane = env.data;
        laneRows = append ? [...laneRows, ...env.data.rows] : env.data.rows;
        break;
      case 'ui.runtime_no_trade.v1':
        noTrade = env.data;
        noTradeRows = append ? [...noTradeRows, ...env.data.rows] : env.data.rows;
        break;
    }
  }

  function load(offset: number) {
    loading = true;
    const c = content;
    const req =
      c.type === 'runtimeCandidate'
        ? ({ kind: 'candidate', id: c.id } as const)
        : c.type === 'runtimePosition'
          ? ({ kind: 'position', id: c.id } as const)
          : c.type === 'runtimeLane'
            ? ({ kind: 'lane', market: c.market, lane: c.lane, offset, limit: RUNTIME_PAGE } as const)
            : ({ kind: 'noTrade', market: c.market, reason: c.reason as NoTradeReason | null, date, offset, limit: RUNTIME_PAGE } as const);
    void requestRuntime(req).then((outcome) => accept(outcome, offset > 0));
  }

  $effect(() => {
    void content;
    void date;
    load(0);
  });

  /** P-05 날짜 선택 — 그 시장 자동매매 모델이 받은 날짜 목록(최근 23일, 서버 값). */
  const dates = $derived.by(() => {
    if (content.type !== 'runtimeNoTrade') return [];
    const env = content.market === 'KR' ? desk.runtimeAutoKr.env : desk.runtimeAutoUs.env;
    return env?.data.no_trade?.dates ?? [];
  });

  function openPosition(id: string, event: Event) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: event.currentTarget as HTMLElement });
  }

  function openCandidate(id: string, event: Event) {
    overlays.open('drawer', { type: 'runtimeCandidate', id }, { returnFocus: event.currentTarget as HTMLElement });
  }

  function nameOf(r: { name: string | null; symbol: string | null; instrument_id: string }): string {
    return r.name ?? r.symbol ?? r.instrument_id;
  }

  function stamp(iso: string | null): string {
    return iso ? kstStamp(iso, now.minute) : '—';
  }

  function marketOf(m: string | null): RuntimeMarket | null {
    return m === 'KR' || m === 'US' ? m : null;
  }

  /** P-09 바구니 키 — 이 후보가 지금 받은 시장 후보 목록(러너 열린 후보)에 있을 때만(비교 행을 지어내지 않는다). */
  function compareKeyOf(cand: RuntimeCandidateData): string | null {
    const m = marketOf(cand.market);
    if (!m) return null;
    const env = m === 'KR' ? desk.discoverKr.env : desk.discoverUs.env;
    const row = env?.data.runner.rows?.find((r) => r.candidate_id === cand.candidate.candidate_id) ?? null;
    return row ? rowKey(m, row) : null;
  }
</script>

<Drawer {entry} {title} width={560}>
  {#snippet subtitle()}원천 러너 기록 · 요청 때 읽음 · 러너 상태 DB 읽기 전용{/snippet}

  {#if error}
    <p class="err" role="status">{describeError(error)} <button type="button" class="retry" onclick={() => load(0)}>다시 시도</button></p>
  {/if}
  {#if loading && !candidate && !position && !lane && !noTrade}
    <SkLines lines={8} />
  {/if}

  {#if content.type === 'runtimeCandidate' && candidate}
    {@const c = candidate.candidate}
    {@const market = marketOf(candidate.market)}
    {@const compareKey = compareKeyOf(candidate)}
    <header class="head">
      <p class="nm">{nameOf(c)} {#if c.symbol}<span class="mono dim">{c.symbol}</span>{/if}</p>
      <p class="sub"><Term domain="candidateState" code={c.state} />{#if c.entry_state} · <Term domain="entryState" code={c.entry_state} />{/if}{#if c.terminal_reason} · <Term domain="terminal" code={c.terminal_reason} />{/if} · {c.strategy_id}@{c.strategy_version} · <Term domain="horizon" code={c.horizon} /> · 발견 축 <Term domain="discoveryAxis" code={c.discovery_axis} /></p>
      {#if c.blank_reason}<p class="dim">{c.blank_reason}</p>{/if}
    </header>
    <DecisionPath {candidate} {market} />
    {#if c.scenario}
      {@const s = c.scenario}
      <h3>시나리오 <span class="mono dim">{s.scenario_id} · 개정 {s.revision}</span></h3>
      <dl class="kv">
        {#if c.current}
          {@const cur = markCell(c.current, now.ms)}
          <div><dt>현재가(러너)</dt><dd class="tnum" use:tip={cur.tip}>{cur.text}{cur.stale ? ' · 낡음' : ''}</dd></div>
        {/if}
        <div><dt>진입가</dt><dd class="tnum">{decimalText(s.entry)}{c.distance ? ` · 까지 ${distanceCell(c.distance.entry, c.distance).text}` : ''}</dd></div>
        <div><dt>진입 · 무효선 · 손절</dt><dd><StopLadder entry={s.entry} x={s.structure_floor} h={s.stop} unit={c.market === 'US' ? ' USD' : '원'} />{#if c.distance?.stop}<span class="dim">현재가에서 H 까지 {distanceCell(c.distance.stop, c.distance).text}</span>{/if}</dd></div>
        <div><dt>목표</dt><dd class="tnum">{s.target ? decimalText(s.target) : '—'}{c.distance?.target ? ` · 까지 ${distanceCell(c.distance.target, c.distance).text}` : ''}</dd></div>
        <div><dt>기다리는 것</dt><dd>{s.wait_label}</dd></div>
        <div><dt>만료</dt><dd class="tnum">{stamp(s.expiry_at)} · {untilText(s.expiry_at, now.minute)}</dd></div>
        <div><dt>시장 문장</dt><dd>{s.market_sentence}</dd></div>
        <div><dt>진입 기회</dt><dd class="mono">{s.entry_opportunities.join(' · ') || '—'}</dd></div>
        <div><dt>무효 조건</dt><dd>{#each s.invalidation as inv, i (i)}<span class="inv"><Term domain="invalidation" code={inv.kind} /> <span class="mono">{inv.spec}</span></span>{/each}</dd></div>
        <div><dt>정책 버전</dt><dd class="mono">{s.policy_version}</dd></div>
      </dl>
    {:else}
      <p class="dim">시나리오 없음 — 아직 {say('candidateState', c.state, c.state)} 단계</p>
    {/if}
    {#if market}<GateNow {market} candidateId={c.candidate_id} />{/if}
    <CandidateRecord grade={candidate.candidate_grade} tags={candidate.tags} rank={candidate.capital_rank} {market} />
    <CandidateFlow {market} symbol={c.symbol} />
    <h3>상태 기록</h3>
    <dl class="kv">
      <div><dt>발견</dt><dd class="tnum">{stamp(c.created_at)}</dd></div>
      <div><dt>관찰 시작</dt><dd class="tnum">{stamp(c.observing_at)}</dd></div>
      <div><dt>시나리오 준비</dt><dd class="tnum">{stamp(c.ready_at)}</dd></div>
      <div><dt>종결</dt><dd class="tnum">{stamp(c.ended_at)}</dd></div>
      <div><dt>마지막 결정</dt><dd>{c.decision ? `${stamp(c.decision.at)} · ${c.decision.read}` : '—'}</dd></div>
      <div><dt>주문</dt><dd class="mono">{c.order ? `${c.order.intent_id} · ${stamp(c.order.at)}` : '—'}</dd></div>
      <div><dt>마지막 미진입</dt><dd><Term domain="noTrade" code={c.last_why_not} /></dd></div>
      <div><dt>가격 행동 유형</dt><dd>{#if c.family}<Term domain="family" code={c.family.family} /> · {stamp(c.family.at)}{:else}—{/if}</dd></div>
    </dl>
    <h3>미진입 기록 {candidate.no_trades.length}</h3>
    {#if candidate.no_trades.length === 0}<p class="dim">없음</p>{/if}
    <ul class="rows">
      {#each candidate.no_trades as r, i (i)}
        <li>{stamp(r.decided_at)} · {#each r.reasons as reason, j (reason)}{j > 0 ? ' · ' : ''}<Term domain="noTrade" code={reason} />{/each} · <Term domain="counterfactual" code={r.counterfactual} /> · 데이터 <Term domain="dataQuality" code={r.data_quality} />{#if r.missing_condition} · 빠진 조건 <Condition text={r.missing_condition} />{/if}</li>
      {/each}
    </ul>
    <h3>결정 근거 {candidate.decision_evidence.link_count}</h3>
    <DecisionEvidence evidence={candidate.decision_evidence} {stamp} />
    {#if candidate.positions.length}
      <h3>이 종목의 포지션</h3>
      <ul class="rows">
        {#each candidate.positions as p (p.position_id)}
          <li><button type="button" class="link" onclick={(e) => openPosition(p.position_id, e)}>{p.position_id}</button></li>
        {/each}
      </ul>
    {/if}
    {#if (market && c.symbol) || compareKey}
      <p class="acts">
        {#if market && c.symbol}<a class="link" href={router.href(analysisPath(market, c.symbol))}>종목분석 열기 →</a>{/if}
        {#if compareKey}
          {@const inBasket = discoverState.compare.includes(compareKey)}
          {@const full = !inBasket && discoverState.compare.length >= COMPARE_MAX}
          {#if market && c.symbol}<span class="dim"> · </span>{/if}
          <button
            type="button"
            class="link"
            aria-pressed={inBasket}
            aria-disabled={full}
            use:tip={full ? `비교 바구니는 최대 ${COMPARE_MAX}종목` : null}
            onclick={() => !full && discoverState.toggleCompare(compareKey)}>{inBasket ? '비교에서 빼기' : '비교에 담기'}{discoverState.compare.length ? ` (${discoverState.compare.length}/${COMPARE_MAX})` : ''}</button
          >
        {/if}
      </p>
    {/if}
  {/if}

  {#if content.type === 'runtimePosition' && position}
    {@const p = position.position}
    {@const raise = raiseCell(p)}
    {@const sc = scenarioCell(p)}
    {@const tc = tpCell(p)}
    <header class="head">
      <p class="nm">{nameOf(p)} {#if p.symbol}<span class="mono dim">{p.symbol}</span>{/if}</p>
      <p class="sub"><Term domain="positionPhase" code={p.phase} /> · <Term domain="sleeve" code={p.sleeve} /> · 관리 전략 {p.strategy} · 패키지 {p.package_version} · KILL <Term domain="killState" code={p.kill} /></p>
    </header>
    <dl class="kv">
      <div><dt>수량</dt><dd class="tnum">{decimalText(p.qty)}</dd></div>
      <div><dt>평단</dt><dd class="tnum">{decimalText(p.avg_price)}</dd></div>
      <div><dt>원가</dt><dd class="tnum">{decimalText(p.cost_basis)}</dd></div>
      {#if p.valuation}
        {@const v = p.valuation}
        {@const cur = markCell(v.mark, now.ms)}
        <div><dt>현재가(러너)</dt><dd class="tnum" use:tip={cur.tip}>{cur.text}{cur.stale ? ' · 낡음' : ''}</dd></div>
        <div><dt>평가액</dt><dd class="tnum">{v.market_value ? decimalText(v.market_value) : '—'}</dd></div>
        <div><dt>평가 손익(원가 대비 · 청산 수수료 뺌)</dt><dd class="tnum" use:tip={v.blank_reason}>{v.unrealized_gross ? decimalText(v.unrealized_gross) : '—'} · {v.unrealized_net ? decimalText(v.unrealized_net) : '—'}{v.unrealized_net_bp_of_cost !== null ? ` (${bpText(v.unrealized_net_bp_of_cost)})` : ''}</dd></div>
        <div><dt>R 배수</dt><dd class="tnum" use:tip={v.r_blank_reason}>{rText(v.r_multiple_bp) ?? '—'}</dd></div>
      {/if}
      <div><dt>관리 기준가</dt><dd class="tnum">{p.mark ? decimalText(p.mark) : '—'}</dd></div>
      <div><dt>손절 최초 → 현재</dt><dd class="tnum">{p.initial_stop ? decimalText(p.initial_stop) : '—'} → {p.stop ? decimalText(p.stop) : '—'}</dd></div>
      {#if raise}<div><dt>최근 손절 상향</dt><dd use:tip={raise.tip}>{raise.text}</dd></div>{/if}
      <!-- FLOW-1018 §1-7: 절반 몫의 손절선(guard)과 TP1 · TP2 — 서버 값 그대로, 없으면 서버 사유. -->
      <div><dt>TP1 guard · TP 선</dt><dd class="tnum">{#if tc}<span use:tip={tc.tip}>{tc.text}</span>{:else}<span class="dim">{p.tp_lines_blank_reason ?? p.tp1_guard_blank_reason ?? '—'}</span>{/if}</dd></div>
      <!-- FLOW-1018 §1-7 '프로필'(T1): 관리 프로필 · 강한 저항대 판단 · 급등 · 과열 봉 · 재매수 대기 — 러너 기록 그대로(표시 전용). -->
      {#if p.management}
        {#each managementLines(p.management) as l (l.label)}
          <div><dt>{l.label}</dt><dd class="tnum" class:dim={l.blank}><span use:tip={l.tip}>{l.text}</span></dd></div>
        {/each}
      {:else if p.management_blank_reason}
        <div><dt>관리 프로필 · 저항대</dt><dd class="dim">{p.management_blank_reason}</dd></div>
      {/if}
      {#if p.zone}
        {@const z = p.zone}
        <div><dt>존 기계(개정 {z.rev})</dt><dd class="tnum">X {z.x !== null ? decimalText(z.x) : '—'} · 계획 H {z.h !== null ? decimalText(z.h) : '—'}</dd></div>
        <div><dt>지지(마지막 돌파 띠)</dt><dd class="tnum" use:tip={z.support?.id ? `띠 id ${z.support.id}` : null}>{z.support ? bandText(z.support) : (z.support_blank_reason ?? '—')}</dd></div>
        <div><dt>지켜보는 띠</dt><dd class="tnum">{z.watch ? bandText(z.watch) : (z.watch_blank_reason ?? '—')}{z.watch && z.touched !== null ? (z.touched ? ' · 닿음 — 거부 판정 가능' : ' · 아직 안 닿음') : ''}</dd></div>
        {#if z.pending_add}<div><dt>요청한 불타기</dt><dd><Term domain="zoneAdd" code={z.pending_add} /></dd></div>{/if}
        <div><dt>기록만 한 존 사건</dt><dd>{#if z.noted}<Term domain="zoneNoted" code={z.noted} />{:else}<span class="dim">{z.noted_blank_reason ?? '—'}</span>{/if}</dd></div>
        <div><dt>보유 중 개정</dt><dd class="tnum">{#if z.revision_link}링크 {z.revision_link}{:else}<span class="dim">{z.revision_link_blank_reason ?? '—'}</span>{/if}</dd></div>
      {:else if p.zone_blank_reason}
        <div><dt>존 기계</dt><dd class="dim">{p.zone_blank_reason}</dd></div>
      {/if}
      <div><dt>주당 위험</dt><dd class="tnum">{p.per_share_risk ? decimalText(p.per_share_risk) : '—'}</dd></div>
      <div><dt>1R</dt><dd class="tnum">{decimalText(p.initial_risk_1r)}</dd></div>
      <div><dt>보호 기한</dt><dd class="tnum">{stamp(p.protection_due_at)}</dd></div>
      <div><dt>청산 주문</dt><dd class="tnum">{p.exit_orders}</dd></div>
      <div><dt>시나리오</dt><dd class="mono" use:tip={sc.tip}>{sc.text}</dd></div>
      <div><dt>진입 결정</dt><dd class="mono">{p.entry_decision_id}</dd></div>
      <div><dt>반영 커서 · 행 버전</dt><dd class="tnum">{p.applied_cursor} · {p.row_version}</dd></div>
      <div><dt>갱신</dt><dd class="tnum">{stamp(p.updated_at)}</dd></div>
    </dl>
    <h3>논지 — 러너 관리 기록</h3>
    <ThesisView thesis={p.thesis} />
    {#if p.capital_actions.length}
      <!-- LIVE-12 — 리듀서가 이 로트에 반영한 분할·병합 재기준(러너 상태 그대로). 잠정 = 브로커 보유 수량이 아직 기대 수량이 아님. -->
      <h3>기업행동 재기준 {p.capital_actions.length}</h3>
      <ul class="rows">
        {#each p.capital_actions as a (a.action_id)}
          <li>
            <Term domain="rebaseStatus" code={a.status} /> · 권리락 {a.ex_date} · 수량 ×{a.qty_factor}{a.price_factor !== a.qty_factor ? ` · 가격 ÷${a.price_factor}` : ''}
            · {a.qty_before !== null ? decimalText(a.qty_before) : '—'} → {a.expected_qty !== null ? decimalText(a.expected_qty) : '—'}주{a.fraction_rem ? ` · 단주 대금 원가 ${a.removed_cost !== null ? decimalText(a.removed_cost) : '—'}` : ''}{a.corrections ? ` · 정정 ${a.corrections}회` : ''}
            <span class="mono dim" use:tip={`원장 개정 ${a.revision}`}>{a.action_id}</span>
          </li>
        {/each}
      </ul>
    {/if}
    {#if p.rebase_notes === null}
      {#if p.rebase_notes_blank_reason}<p class="dim">재기준 알림 — {p.rebase_notes_blank_reason}</p>{/if}
    {:else if p.rebase_notes.length}
      <!-- T1.7: 자본 행위가 사람의 익절선을 옮기거나 관리 기억을 지웠다는 알림(러너 기록 그대로 — 말은 사유 사전). -->
      <h3>재기준 알림 {p.rebase_notes.length}</h3>
      <ul class="rows">
        {#each p.rebase_notes as n, i (i)}
          <li>{stamp(n.decided_at)} · {reasonByCode(n.code, ['pm'])?.ko ?? n.code}{#if n.text} · <span class="mono dim">{n.text}</span>{:else if n.text_blank_reason}<span class="dim"> · {n.text_blank_reason}</span>{/if}</li>
        {/each}
      </ul>
    {/if}
    <h3>결정 근거 {position.decision_evidence.link_count}</h3>
    <DecisionEvidence evidence={position.decision_evidence} {stamp} />
    <h3>관리 메모(러너 원문)</h3>
    <ValueView value={p.sidecar} />
    <h3>사다리 · 청산 주문 · 체결 원장(러너 원문)</h3>
    <ValueView value={{ ladder: p.ladder, exit_orders: p.exit_order_list, fills: p.fill_ledger }} />
    <h3>체결 {position.fills?.length ?? '—'}</h3>
    {#if position.fills === null}<p class="dim">{position.fills_blank_reason}</p>{/if}
    <ul class="rows">
      {#each position.fills ?? [] as f (f.fill_id)}
        <li>{stamp(f.occurred_at)} · <Term domain="side" code={f.side} /> {decimalText(f.qty)} @ {decimalText(f.price)} · 수수료 {decimalText(f.fee)} · <Term domain="attribution" code={f.attribution} /></li>
      {/each}
    </ul>
    <h3>로트 변동 {position.lot_events.length}</h3>
    <ul class="rows">
      {#each position.lot_events as e (e.causal_seq)}
        <li><span class="tnum">#{e.causal_seq}</span> · <span class="mono dim">{e.fill_id}</span> · 가격 {decimalText(e.price)}</li>
      {/each}
    </ul>
    <p class="dim">수동 청산 단추는 실거래 전까지 두지 않는다.</p>
  {/if}

  {#if content.type === 'runtimeLane' && lane}
    <p class="sub">{lane.total_count}건 · {lane.lane.startsWith('CLOSED') ? '끝난 늦은 순' : '발견 늦은 순'}{#if lane.blank_reason} · {lane.blank_reason}{/if}</p>
    <ul class="rows">
      {#each laneRows as r (r.candidate_id)}
        <li>
          <button type="button" class="link" onclick={(e) => openCandidate(r.candidate_id, e)}>{nameOf(r)}</button>
          <span class="dim">{r.strategy_id}@{r.strategy_version} · <Term domain="candidateState" code={r.state} />{#if r.entry_state} · <Term domain="entryState" code={r.entry_state} />{/if}{#if r.terminal_reason} · <Term domain="terminal" code={r.terminal_reason} /> {stamp(r.ended_at)}{:else} · 발견 {stamp(r.created_at)}{/if}{#if r.scenario} · 진입 {decimalText(r.scenario.entry)}{/if}</span>
        </li>
      {/each}
    </ul>
    {#if laneRows.length < lane.total_count}
      <button type="button" class="more" disabled={loading} onclick={() => load(laneRows.length)}>더 보기 ({laneRows.length}/{lane.total_count})</button>
    {/if}
  {/if}

  {#if content.type === 'runtimeNoTrade' && noTrade}
    {#if dates.length}
      <div class="dates" role="group" aria-label="날짜(최근 23일)">
        {#each dates as d (d.date)}
          <button type="button" class="chip" aria-pressed={(date ?? noTrade.date) === d.date} onclick={() => (date = d.date)}>{d.date.slice(5)} <span class="tnum">{d.total}</span></button>
        {/each}
      </div>
    {/if}
    <p class="sub">{noTrade.date ?? '날짜 없음'} · {noTrade.total_count}건{#if noTrade.blank_reason} · {noTrade.blank_reason}{/if}</p>
    <ul class="rows">
      {#each noTradeRows as r, i (i)}
        <li>
          <button type="button" class="link" onclick={(e) => openCandidate(r.candidate_id, e)}>{nameOf(r)}</button>
          <span class="dim">{stamp(r.decided_at)} · {#each r.reasons as reason, j (reason)}{j > 0 ? ' · ' : ''}<Term domain="noTrade" code={reason} />{/each} · 데이터 <Term domain="dataQuality" code={r.data_quality} />{#if r.missing_condition} · 빠진 조건 <Condition text={r.missing_condition} />{/if}{#if r.outcome} · 사후 {rText(r.outcome.r_multiple_bp) ?? '—'} (수수료 전){/if}</span>
        </li>
      {/each}
    </ul>
    {#if noTradeRows.length < noTrade.total_count}
      <button type="button" class="more" disabled={loading} onclick={() => load(noTradeRows.length)}>더 보기 ({noTradeRows.length}/{noTrade.total_count})</button>
    {/if}
  {/if}
</Drawer>

<style>
  .err {
    margin-bottom: 12px;
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .retry,
  .more {
    margin-left: 8px;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line);
    border-radius: var(--r-chip);
    padding: 3px 10px;
    cursor: pointer;
  }

  .more {
    margin: 12px 0 0;
  }

  .head {
    display: grid;
    gap: 4px;
    margin-bottom: 12px;
  }

  .nm {
    font-size: var(--fs-18);
    font-weight: 600;
    color: var(--ink);
  }

  .sub {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  h3 {
    margin: 18px 0 8px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  .kv {
    display: grid;
    margin: 0;
  }

  .kv div {
    display: grid;
    grid-template-columns: 128px minmax(0, 1fr);
    gap: 12px;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  dt {
    color: var(--ink3);
  }

  dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .inv {
    display: block;
  }

  .rows {
    display: grid;
    gap: 6px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .rows li {
    display: grid;
    gap: 2px;
  }

  .link {
    justify-self: start;
    padding: 0;
    font-size: var(--fs-14);
    color: var(--ink);
    background: none;
    border: 0;
    border-bottom: 1px solid var(--line2);
    cursor: pointer;
    text-align: left;
  }

  .acts {
    margin-top: 16px;
  }

  .dates {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 10px;
  }

  .chip {
    font-size: var(--fs-12);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 3px 10px;
    cursor: pointer;
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
  }
</style>
