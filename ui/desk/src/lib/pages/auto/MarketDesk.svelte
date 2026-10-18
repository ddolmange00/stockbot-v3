<script lang="ts">
  /**
   * 자동매매 국장/미장 — plan/UI.md §5.2 Z1–Z8, 원천 = §16 `ui.runtime_auto.v1`(Rust Shadow 러너 · 읽기 전용).
   * 두 시장이 같은 배치·같은 깊이(시장 값만 다르다). 화면은 서버 값을 그린다 — 현재가·진입까지 거리·평가 손익·R·평가 NAV 는
   * 러너의 표시 평가(세대 10, `current`·`distance`·`valuation`)를 그대로 옮기고, 리스크 예산·슬리브 성과처럼 러너가 게시하지
   * 않는 값은 서버가 선언한 계약 공백(`gaps`) 줄로만 말한다. 원천이 준비되지 않으면(NOT_READY) 구획은 null 이고
   * 사유를 보인다(0·빈 목록으로 바꾸지 않음). Z1 운영 명령 단추 = §22 CommandBar(허용·사유는 서버 값, 누르면 P-11).
   */
  import { orderCapabilityNote } from '../../shell/orderCapability';
  import CommandBar from '../../shell/CommandBar.svelte';
  import { commandDesk } from '../../data/commands.svelte';
  import { demandTopics, desk, exposeLive } from '../../data/client.svelte';
  import { describeError, type RuntimeTopicId } from '../../data/protocol';
  import { errorText, reasonText } from '../../blank';
  import type { CandidateRow, NoTradeReason, RuntimeAutoEnvelope, RuntimeMarket, TimelineRow } from '../../data/runtime';
  import { ago, kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import RiskBudgetBar from './RiskBudgetBar.svelte';
  import RunnerObservations from './RunnerObservations.svelte';
  import Section from './Section.svelte';
  import ScenarioBoard from './ScenarioBoard.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import { gateCell } from './gates';
  import { holdingState, nearestStop, slotOf } from './holdingState';
  import { SellSlotTracker, chartSlots } from '../analysis/sellSlotChart.svelte';
  import { GatesNow } from './gatesNow.svelte';
  import { rText } from '../../data/valuation';
  import { MARKET_WORD, absentShort, controlLine, decimalDirection, decimalText, distanceCell, gapOf, heldCount, markCell, moneyText, sourceLine, stations, untilText, notHeld, notHeldNote, type Tone } from './view';

  let { market }: { market: RuntimeMarket } = $props();

  const topicId = $derived<RuntimeTopicId>(market === 'KR' ? 'runtimeAutoKr' : 'runtimeAutoUs');
  $effect(() => demandTopics(`auto-${market}`, [topicId, 'runtimeSystem']));
  // Z1 단추 줄의 명령 상태 — 판을 그리기 전부터 받는다(골격 동안에도).
  $effect(() => commandDesk.demand(`auto-desk-${market}`));

  const topic = $derived(market === 'KR' ? desk.runtimeAutoKr : desk.runtimeAutoUs);
  const safety = $derived(desk.safety.env?.data ?? null);
  // ⑩ 보이는 종목을 수집기가 오늘 1분봉으로 받게 알린다(정민님 결정 2026-10-13 — 수요 알림만, 판정·주문과 무관). 보유 · 대기 · 관찰.
  $effect(() => {
    const data = topic.env?.data;
    if (!data) return;
    const rows = [...(data.positions ?? []), ...(data.waiting ?? []), ...(data.observing ?? [])];
    return exposeLive('LIST', rows.flatMap((r) => (r.symbol ? [{ market, symbol: r.symbol }] : [])));
  });

  // Z5 보유 표의 가까운 손절까지 · 지금 상태(정민님 10-19 변경 2) — 이 시장 보유 종목 전부의 매도 자리(`ui.sell_slot.v1` 기호 없는 읽기),
  // 열린 로트가 있을 때만 · 보이는 동안 15초마다. 거리 · 가까움은 서버 값.
  const sellSlots = new SellSlotTracker();
  const anyLot = $derived((topic.env?.data.positions?.length ?? 0) > 0);
  $effect(() => sellSlots.setMarket(market, anyLot, 15_000));
  $effect(() => () => sellSlots.stop());
  const heldSlots = $derived(chartSlots(sellSlots.env));
  const slotsWhy = $derived(
    sellSlots.error
      ? `매도 자리를 읽지 못함 — ${sellSlots.error.message}`
      : sellSlots.env && sellSlots.env.data.runtime_source.status !== 'READY'
        ? (sellSlots.env.data.runtime_source.blank_reason ?? '러너 원천 준비 안 됨')
        : sellSlots.env
          ? null
          : '매도 자리 받는 중',
  );

  // Z4 대기 목록의 "막힌 이유 지금" — 러너 게이트 미리보기(정합 5, `ui.runtime_gates.v1`), 1분 박자로 다시 읽는다.
  const gates = new GatesNow();
  const gatesBeat = $derived(`${market}|${Math.floor(now.ms / 60_000)}`);
  $effect(() => {
    void gatesBeat;
    gates.load(market);
  });

  // Z4 보기 — 표(대기 후보) · 보드(DESK-1018 C7: 열린 로트 + 시나리오 후보를 한 줄 가격 사다리로). 브라우저마다 기억(편의 상태).
  type Z4View = 'table' | 'board';
  const Z4_KEY = 'ddolx.auto.z4View';
  function loadZ4(): Z4View {
    try {
      return localStorage.getItem(Z4_KEY) === 'board' ? 'board' : 'table';
    } catch {
      return 'table';
    }
  }
  let z4View = $state<Z4View>(loadZ4());
  function pickZ4(v: Z4View) {
    z4View = v;
    try {
      localStorage.setItem(Z4_KEY, v);
    } catch {
      /* 보기 설정만 — 저장 못 해도 화면은 그대로 */
    }
  }

  const TIMELINE_FILTERS = ['ALL', 'CANDIDATE', 'NO_TRADE', 'FILL'] as const;
  const TIMELINE_LABEL: Record<(typeof TIMELINE_FILTERS)[number], string> = { ALL: '전부', CANDIDATE: '후보 상태', NO_TRADE: '미진입', FILL: '체결' };
  let timelineFilter = $state<(typeof TIMELINE_FILTERS)[number]>('ALL');
  /** 타임라인은 처음 30건만 — 수백 건이 페이지를 수천 px 로 늘리지 않게. [더 보기]로 30건씩. */
  const TIMELINE_STEP = 30;
  let timelineLimit = $state(TIMELINE_STEP);

  function openCandidate(row: { candidate_id: string }, event: Event) {
    overlays.open('drawer', { type: 'runtimeCandidate', id: row.candidate_id }, { returnFocus: event.currentTarget as HTMLElement });
  }

  function runnerTone(alive: boolean | null | undefined): Tone {
    return alive === true ? 'ok' : alive === false ? 'crit' : 'muted';
  }

  /** 안전 스냅샷 칸이 빈 까닭 — 받은 스냅샷이 있으면 서버 사유(칸 사유 → 최상위 사유), 없으면 조회 상태(오류 · 받는 중). */
  function safetyBlank(own: string | null | undefined): string {
    if (safety) return reasonText(own ?? safety.blank_reason);
    const s = desk.safety;
    if (s.kind === 'error') return errorText('안전 스냅샷 조회', describeError(s.error));
    if (s.kind === 'loading' && s.lastError) return errorText('안전 스냅샷 조회', describeError(s.lastError));
    return s.kind === 'idle' ? '안전 스냅샷 요청 전' : '안전 스냅샷 받는 중';
  }

  function timelineShown(rows: TimelineRow[]): TimelineRow[] {
    const all = timelineFilter === 'ALL' ? rows : rows.filter((r) => r.kind === timelineFilter);
    return all;
  }

  function asOf(env: RuntimeAutoEnvelope): string {
    const at = env.data.runtime_source.as_of;
    return at ? `러너 틱 ${kstStamp(at, now.ms)} (${ago(at, now.ms)})` : `러너 틱 기록 없음`;
  }

  function candidateName(r: { name: string | null; symbol: string | null; instrument_id: string }): string {
    return r.name ?? r.symbol ?? r.instrument_id;
  }

  function maxCount(counts: { count: number }[]): number {
    return Math.max(1, ...counts.map((c) => c.count));
  }

  /** Z6 날짜별 줄 — 최근 7일. */
  const NO_TRADE_DAYS = 7;
  /** Z6 종목별 마지막 판정 — 처음 12종목, [더 보기]로 12씩. */
  const LATEST_STEP = 12;
  let latestLimit = $state(LATEST_STEP);

  /** 그날 수가 많은 사유 둘(0 은 빼고) — 서버 수를 고르기만 한다. */
  function topReasons(reasons: { reason: NoTradeReason; count: number }[]): { reason: NoTradeReason; count: number }[] {
    return reasons.filter((r) => r.count > 0).sort((a, b) => b.count - a.count).slice(0, 2);
  }
</script>

<div class="desk" data-market={market}>
  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<div class="sk"><SkLines lines={8} /></div>{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {@const src = sourceLine(d.runtime_source)}
      {@const short = absentShort(d.runtime_source)}
      {@const control = controlLine(d.control, d.account_blank_reason)}
      {@const runner = safety?.runner ?? null}
      {#if commandDesk.state.kind === 'idle'}
        <!-- 운영 명령 상태(Z1 단추 줄)가 오기 전에는 판 전체를 골격으로 — 단추 줄이 늦게 자라 아래 구획을 밀지 않게(§11 레이아웃 이동 0). -->
        <div class="sk"><SkLines lines={8} /></div>
      {:else}

      <!-- 요약(맨 위): 원천 준비 상태 · 시장을 정할 수 없는 후보 -->
      <p class="source tone-{src.tone}" use:tip={src.tip}><span class="dot" aria-hidden="true"></span>{MARKET_WORD[market]} 러너 원천 · {src.text}</p>
      {#if d.unattributed.count > 0}
        <p class="note">시장을 정할 수 없는 후보 {d.unattributed.count}건 — 배포 설정 종목 목록에 없는 종목({d.unattributed.instruments.join(', ')})은 어느 시장 탭에도 세지 않는다</p>
      {/if}

      <div class="grid">
        <!-- Z1 운용 상태 띠 -->
        <div class="z1">
          <Section id="{market}-z1" title="운용 상태" meta={{ tone: control.tone, text: control.text, tip: control.tip }}>
            <button type="button" class="band" onclick={(e) => overlays.open('drawer', { type: 'safety' }, { returnFocus: e.currentTarget })}>
              <span class="cell"><span class="k">운용</span><span class="v">{say('mode', safety?.mode, `모드 — ${safetyBlank(safety?.mode_blank_reason)}`)}{safety && orderCapabilityNote(safety).badge ? ` · ${orderCapabilityNote(safety).badge}` : ''}</span></span>
              <span class="cell">
                <span class="k">러너</span>
                <span class="v tone-{runnerTone(runner?.alive)}" use:tip={runner?.blank_reason ?? null}>
                  {runner?.alive === true ? '가동' : runner?.alive === false ? '정지' : `가동 여부 — ${safetyBlank(runner?.blank_reason)}`}
                  {#if runner?.source === 'RUST_RUNTIME'} · Rust{#if runner.lifecycle_state} · <Term domain="lifecycle" code={runner.lifecycle_state} />{/if}{/if}
                </span>
              </span>
              <span class="cell"><span class="k">브로커 쓰기</span><span class="v">{runner?.broker_write_capable === false ? '없음(러너 보고)' : runner?.broker_write_capable === true ? '있음' : safetyBlank(runner?.blank_reason)}</span></span>
              <span class="cell"><span class="k">heartbeat</span><span class="v tnum">{runner?.heartbeat_age_sec !== null && runner?.heartbeat_age_sec !== undefined ? `${runner.heartbeat_age_sec}초` : '—'}{runner?.last_check_at ? ` · 점검 ${kstStamp(runner.last_check_at, now.ms)}` : ''}</span></span>
              <span class="cell"><span class="k">기준 시각</span><span class="v tnum" use:tip={d.runtime_source.as_of_blank_reason}>{asOf(env)}</span></span>
            </button>
            <div class="cmds">
              <CommandBar scope={market} owner="z1-{market}" />
            </div>
          </Section>
        </div>

        <!-- Z2 오늘 판독줄 -->
        <div class="z2">
          <Section id="{market}-z2" title="오늘 판독줄" meta={d.today ? { tone: 'muted', text: `현지 날짜 ${d.today.date}` } : null}>
            {#if d.account}
              {@const a = d.account}
              <dl class="readout">
                <div><dt>현금</dt><dd class="tnum">{moneyText(a.cash, a.currency)}</dd></div>
                <div><dt>예약</dt><dd class="tnum">{moneyText(a.reserved, a.currency)}</dd></div>
                <div><dt>투입</dt><dd class="tnum">{moneyText(a.deployed, a.currency)}</dd></div>
                <div><dt>누적 실현 손익</dt><dd class="tnum dir-{decimalDirection(a.realized_pnl)}">{moneyText(a.realized_pnl, a.currency)}</dd></div>
                {#if d.today_realized}
                  {@const tr = d.today_realized}
                  <div><dt>오늘 실현 손익{tr.sells !== null ? ` · 매도 ${tr.sells}건` : ''}</dt><dd class="tnum dir-{decimalDirection(tr.amount)}" use:tip={tr.blank_reason}>{tr.amount !== null ? moneyText(tr.amount, tr.currency ?? a.currency) : '—'}</dd></div>
                {/if}
                <div><dt>보유</dt><dd class="tnum" use:tip={'실보유가 아닌 열린 로트(진입 대기 · 진입 매수 결과 미확인 — 서버 held)는 보유에서 따로 센다'}>{heldCount(d.positions)}</dd></div>
                <div><dt>진입 대기</dt><dd class="tnum">{d.waiting?.length ?? '—'}</dd></div>
                <div><dt>오늘 체결</dt><dd class="tnum" use:tip={d.today?.fills_blank_reason ?? null}>{d.today?.fills ? `매수 ${d.today.fills.buy} · 매도 ${d.today.fills.sell}` : '—'}</dd></div>
                <div><dt>오늘 미진입</dt><dd class="tnum">{d.today?.no_trade_total ?? '—'}</dd></div>
                <div><dt>시작 자본</dt><dd class="tnum">{moneyText(a.opening, a.currency)}</dd></div>
                {#if d.valuation}
                  {@const v = d.valuation}
                  <div><dt>평가 NAV</dt><dd class="tnum" class:stale={v.status === 'STALE'} use:tip={v.blank_reason}>{v.nav_mark ? moneyText(v.nav_mark, a.currency) : '—'}</dd></div>
                  <div><dt>평가 손익(청산 수수료 뺌)</dt><dd class="tnum dir-{decimalDirection(v.unrealized_net)}" class:stale={v.status === 'STALE'} use:tip={v.blank_reason}>{v.unrealized_net ? moneyText(v.unrealized_net, a.currency) : '—'}</dd></div>
                {/if}
              </dl>
              {#if d.valuation?.blank_reason}<p class="note">평가 — {d.valuation.blank_reason}</p>{/if}
              {#if d.today_realized?.blank_reason}<p class="note">오늘 실현 손익 — {d.today_realized.blank_reason}</p>{/if}
              <div class="risk"><RiskBudgetBar budget={d.risk_budget} blank={d.runtime_source.blank_reason ?? d.account_blank_reason} /></div>
            {:else}
              <Absent what="Shadow 계좌" reason={d.account_blank_reason} {short} />
            {/if}
            <div class="gaps">
              {#each ['unrealized_pnl'] as field (field)}
                {@const g = gapOf(d.gaps, field)}
                {#if g}<ContractGap field="평가 손익" reason={g.reason} compact />{/if}
              {/each}
            </div>
          </Section>
        </div>

        <!-- Z3 파이프라인 노선도 -->
        <div class="z3">
          <Section id="{market}-z3" title="파이프라인 노선도" meta={d.lanes ? { tone: 'muted', text: `열린 후보 ${d.lanes.open_total} · 종결 ${d.lanes.closed_total}` } : null}>
            {#if d.lanes}
              {@const all = stations(d.lanes)}
              <ol class="line" aria-label="열린 레인(커널 순서)">
                {#each all.filter((s) => !s.terminal) as s (s.key)}
                  <li>
                    <button type="button" class="station" class:empty={s.count === 0} use:tip={`원 코드 ${s.code}`}
                      onclick={(e) => overlays.open('drawer', { type: 'runtimeLane', market, lane: s.key }, { returnFocus: e.currentTarget })}>
                      <span class="count tnum">{s.count}</span>
                      <span class="name">{s.label}</span>
                    </button>
                  </li>
                {/each}
              </ol>
              <p class="side-title">종결 레인 — 건수만(목록은 누르면 페이지 단위)</p>
              <ul class="side">
                {#each all.filter((s) => s.terminal) as s (s.key)}
                  <li>
                    <button type="button" class="side-btn" use:tip={`원 코드 ${s.code}`}
                      onclick={(e) => overlays.open('drawer', { type: 'runtimeLane', market, lane: s.key }, { returnFocus: e.currentTarget })}>
                      {s.label} <span class="tnum">{s.count}</span>
                    </button>
                  </li>
                {/each}
              </ul>
            {:else}
              <Absent what="레인" reason={d.candidates_blank_reason} {short} />
            {/if}
            {#if d.funnel}
              {@const f = d.funnel}
              <p class="side-title" use:tip={f.rule}>깔때기 — 지금 열린 후보에서 오늘 주문·체결까지</p>
              <ol class="funnel" aria-label="후보 깔때기">
                {#each f.stages as s (s.stage)}
                  <li use:tip={s.blank_reason ?? (s.basis === 'TODAY' ? `시장 현지 ${f.date ?? '오늘'}` : '지금 열린 것')}>
                    <span class="f-n tnum" class:muted={s.count === null}>{s.count ?? '—'}</span>
                    <span class="f-name"><Term domain="runnerFunnel" code={s.stage} /></span>
                  </li>
                {/each}
              </ol>
            {/if}
          </Section>
        </div>

        <!-- Z4 대기 목록 -->
        <div class="z4" class:wide={z4View === 'board'}>
          <Section id="{market}-z4" title={z4View === 'board' ? '시나리오 보드' : '대기 목록'} meta={z4View === 'table' && d.waiting ? { tone: 'muted', text: `시나리오 준비 ${d.waiting.length}건 · 만료 이른 순` } : null}>
            <div class="z4view"><Segmented label="대기 목록 보기" options={[{ id: 'table', label: '표' }, { id: 'board', label: '보드' }]} value={z4View} onchange={(v) => pickZ4(v as Z4View)} /></div>
            {#if z4View === 'board'}
              <ScenarioBoard {market} trigger={topic.env?.snapshot_id ?? ''} {short} />
            {:else if d.waiting}
              {#if d.waiting.length === 0}
                <p class="blank">시나리오가 붙은 대기 후보 없음</p>
              {:else}
                <div class="tbl-wrap">
                  <table class="tbl wait">
                    <thead><tr><th>종목</th><th>진입 상태</th><th use:tip={'러너 계획기 게이트 0–5 가 지금 트리거되면 무엇이라 하는지 — Shadow 계좌 기준, 혼자, 중재·주문 전(러너 게이트 미리보기)'}>막힌 이유 지금</th><th class="num">현재가</th><th class="num">진입가</th><th class="num">진입까지</th><th class="num">손절</th><th class="num">목표</th><th>만료까지</th></tr></thead>
                    <tbody>
                      {#each d.waiting as r (r.candidate_id)}
                        {@render waitingRow(r)}
                      {/each}
                    </tbody>
                  </table>
                </div>
              {/if}
              <div class="gaps">
                {#each [['current_price', '현재가'], ['entry_band', '진입 밴드'], ['entry_distance_pct', '진입까지 %']] as [field, label] (field)}
                  {@const g = gapOf(d.gaps, field)}
                  {#if g}<ContractGap field={label} reason={g.reason} compact />{/if}
                {/each}
              </div>
              {#if d.observing && d.observing.length > 0}
                <details class="observing">
                  <summary>관찰 중 {d.observing.length}건 — 아직 시나리오 없음</summary>
                  <ul>
                    {#each d.observing as r (r.candidate_id)}
                      <li>
                        <button type="button" class="link" onclick={(e) => openCandidate(r, e)}>{candidateName(r)}</button>
                        <span class="sub"><Term domain="candidateState" code={r.state} /> · <span use:tip={`${r.strategy_id}@${r.strategy_version}`}><Term domain="strategy" code={r.strategy_id} /></span> · 발견 {r.created_at ? kstStamp(r.created_at, now.minute) : '—'}</span>
                      </li>
                    {/each}
                  </ul>
                </details>
              {/if}
            {:else}
              <Absent what="대기" reason={d.candidates_blank_reason} {short} />
            {/if}
          </Section>
        </div>

        <!-- Z5 보유·관리 -->
        <div class="z5">
          <Section id="{market}-z5" title="보유·관리" meta={d.positions ? { tone: 'muted', text: `보유 ${d.positions.length} · 청산 완료 ${d.closed_positions ?? '—'}` } : null}>
            {#if d.positions}
              {#if d.positions.length === 0}
                <p class="blank">열린 포지션 없음</p>
              {:else}
                <!-- 정민님 10-19 변경 2: 가로 스크롤 없는 한 줄 — 자세한 관리(손절선 둘 · 걸린 매도 · 익절선 · 관리 칸 · 판단 층 · 관리 기록 · 슬리브 · 무효선 · 1R · 단계)는 행을 누르면 보유 관리 창. -->
                <table class="tbl hold">
                  <thead><tr><th>종목</th><th>셋업</th><th>프로필 · 등급</th><th class="num">수량</th><th class="num">평단</th><th class="num">현재</th><th class="num">손익 %</th><th class="num">가까운 손절까지</th><th>지금 상태</th></tr></thead>
                  <tbody>
                    {#each d.positions as p (p.position_id)}
                      {@const open = (e: Event) => overlays.open('modal', { type: 'holding', market, id: p.position_id, symbol: p.symbol, name: p.name }, { returnFocus: e.currentTarget as HTMLElement })}
                      {@const cur = markCell(p.valuation?.mark ?? null, now.ms)}
                      {@const prof = p.management?.profile ?? null}
                      {@const slot = slotOf(heldSlots, p)}
                      {@const nearest = nearestStop(slot, p.position_id, slotsWhy)}
                      {@const st = holdingState(p, slot, nearest, slotsWhy)}
                      {@const bp = p.valuation?.unrealized_net_bp_of_cost ?? null}
                      <tr class="row click" onclick={open}>
                        <td><button type="button" class="link nm" onclick={(e) => { e.stopPropagation(); open(e); }}>{candidateName(p)}</button>{#if p.symbol}<span class="code mono">{p.symbol}</span>{/if}</td>
                        <td>{#if prof}{say('setupFamily', prof.family, prof.family)}{:else}<span class="dim" use:tip={p.management_blank_reason ?? '서버가 관리 칸을 싣지 않음(이전 판 서버)'}>—</span>{/if}</td>
                        <td>
                          {#if prof}
                            {prof.undecided ? '미정' : say('tradeProfile', prof.profile, prof.profile)} · <span use:tip={prof.grade ? null : prof.grade_cause ? say('storyCause', prof.grade_cause, prof.grade_cause) : null}>{prof.grade ? `등급 ${prof.grade}` : '등급 없음'}</span>
                          {:else}<span class="dim" use:tip={p.management_blank_reason ?? '서버가 관리 칸을 싣지 않음(이전 판 서버)'}>—</span>{/if}
                        </td>
                        <td class="num tnum">{decimalText(p.qty)}{#if notHeld(p)}<span class="sub" use:tip={notHeldNote(p).tip}>{notHeldNote(p).short}</span>{/if}</td>
                        <td class="num tnum" use:tip={notHeld(p) ? '체결 전 — 이 값은 진입 지정가(실제 평단 아님)' : null}>{decimalText(p.avg_price)}</td>
                        <td class="num tnum" class:stale={cur.stale} use:tip={cur.tip}>{cur.text}</td>
                        <td class="num tnum dir-{bp === null ? 'flat' : bp > 0 ? 'up' : bp < 0 ? 'down' : 'flat'}" use:tip={p.valuation ? (p.valuation.blank_reason ?? `수수료 뺀 평가 손익 ${p.valuation.unrealized_net ?? '—'} · ${rText(p.valuation.r_multiple_bp ?? null) ?? 'R —'}`) : null}>{bp === null ? '—' : `${bp > 0 ? '+' : bp < 0 ? '−' : ''}${(Math.abs(bp) / 100).toFixed(2)} %`}</td>
                        <td class="num tnum" use:tip={nearest.why ?? (nearest.stop ? `${nearest.stop.price} · ${nearest.stop.qty}주 — 서버가 견준 매수 1호가에서` : null)}>
                          {#if nearest.stop && nearest.stop.distance_bp !== null}
                            <span class:warn={nearest.stop.near === true}>{nearest.stop.distance_bp < 0 ? '선 아래 ' : '−'}{(Math.abs(nearest.stop.distance_bp) / 100).toFixed(1)} %</span> <span class="sub">{say('sellSlotStopKind', nearest.stop.kind, nearest.stop.kind)} {decimalText(nearest.stop.qty)}주</span>
                          {:else}
                            <span class="dim">거리 없음</span>
                          {/if}
                        </td>
                        <td use:tip={st.tip}>{st.text}</td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              {/if}
              <div class="gaps">
                {#each [['unrealized_pnl', '손익(원·R)'], ['current_price', '현재가']] as [field, label] (field)}
                  {@const g = gapOf(d.gaps, field)}
                  {#if g}<ContractGap field={label} reason={g.reason} compact />{/if}
                {/each}
              </div>
            {:else}
              <Absent what="보유" reason={d.positions_blank_reason} {short} />
            {/if}
          </Section>
        </div>

        <!-- Z6 왜 못 샀나 -->
        <div class="z6">
          <Section id="{market}-z6" title="왜 못 샀나" meta={d.no_trade ? { tone: 'muted', text: d.no_trade.date ? `${d.no_trade.date} · ${d.no_trade.total}건` : '기록 없음' } : null}>
            {#if d.no_trade}
              {@const nt = d.no_trade}
              {#if nt.blank_reason}<p class="blank">{nt.blank_reason}</p>{/if}
              <ul class="bars">
                {#each nt.counts as c (c.reason)}
                  {@const openReason = (e: Event) => overlays.open('drawer', { type: 'runtimeNoTrade', market, reason: c.reason as NoTradeReason }, { returnFocus: e.currentTarget as HTMLElement })}
                  <li>
                    <button type="button" class="bar-row" onclick={openReason} disabled={nt.date === null}>
                      <span class="bar-label"><Term domain="noTrade" code={c.reason} /></span>
                      <span class="bar-track"><span class="bar" style:width="{(c.count / maxCount(nt.counts)) * 100}%"></span></span>
                      <span class="bar-n tnum">{c.count}</span>
                    </button>
                  </li>
                {/each}
              </ul>
              {#if nt.date !== null}
                <button type="button" class="link" onclick={(e) => overlays.open('drawer', { type: 'runtimeNoTrade', market, reason: null }, { returnFocus: e.currentTarget })}>그날 미진입 전부 →</button>
              {/if}
              {#if nt.by_date.length > 1}
                <p class="side-title">날짜별 — 기록 · 후보 · 많은 사유</p>
                <ul class="days">
                  {#each nt.by_date.slice(0, NO_TRADE_DAYS) as day (day.date)}
                    <li>
                      <span class="tnum">{day.date.slice(5)}</span>
                      <span class="tnum">{day.total}건 · {day.candidates}종목</span>
                      <span class="what">{#each topReasons(day.reasons) as r, j (r.reason)}{j > 0 ? ' · ' : ''}<Term domain="noTrade" code={r.reason} /> {r.count}{/each}</span>
                    </li>
                  {/each}
                </ul>
              {/if}
              {#if nt.by_candidate.length}
                <p class="side-title">종목별 마지막 판정 — {nt.by_candidate_total}종목{nt.window_days ? ` · 최근 ${nt.window_days}일` : ''}</p>
                <ul class="latest">
                  {#each nt.by_candidate.slice(0, latestLimit) as r (r.candidate_id)}
                    <li>
                      <button type="button" class="link nm" onclick={(e) => openCandidate(r, e)}>{candidateName(r)}</button>
                      <span class="what">{#each r.reasons as reason, j (reason)}{j > 0 ? ' · ' : ''}<Term domain="noTrade" code={reason} />{/each}</span>
                      <span class="sub tnum">{r.decided_at ? kstStamp(r.decided_at, now.minute) : '—'} · 판정 {r.verdicts}회{#if r.open && r.state}{' · 지금 '}<Term domain="candidateState" code={r.state} />{#if r.entry_state}({say('entryState', r.entry_state)}){/if}{:else if !r.open}{' · 종결'}{/if}</span>
                    </li>
                  {/each}
                </ul>
                {#if nt.by_candidate.length > latestLimit}
                  <button type="button" class="chip more" onclick={() => (latestLimit += LATEST_STEP)}>더 보기 · {nt.by_candidate.length - latestLimit}종목 남음</button>
                {/if}
              {/if}
            {:else}
              <Absent what="미진입" reason={d.candidates_blank_reason} {short} />
            {/if}
          </Section>
        </div>

        <!-- Z7 오늘 타임라인 -->
        <div class="z7">
          <Section id="{market}-z7" title="타임라인" meta={{ tone: 'muted', text: `최근 ${d.timeline.length}건 · 러너 사실만(후보 상태 · 미진입 · 체결)` }}>
            <div class="chips" role="group" aria-label="유형">
              {#each TIMELINE_FILTERS as f (f)}
                <button type="button" class="chip" aria-pressed={timelineFilter === f} onclick={() => { timelineFilter = f; timelineLimit = TIMELINE_STEP; }}>{TIMELINE_LABEL[f]}</button>
              {/each}
            </div>
            {#if d.timeline.length === 0}
              <p class="blank">러너 사실 기록 없음</p>
            {:else}
              {@const tl = timelineShown(d.timeline)}
              <ol class="feed">
                {#each tl.slice(0, timelineLimit) as r, i (`${r.kind}-${r.at}-${i}`)}
                  <li class="feed-row">
                    <span class="t tnum">{kstStamp(r.at, now.minute)}</span>
                    {#if r.kind === 'CANDIDATE'}
                      <span class="kind">후보</span>
                      <button type="button" class="link" onclick={(e) => openCandidate(r, e)}>{candidateName(r)}</button>
                      <span class="what"><Term domain="candidateState" code={r.state} />{#if r.terminal_reason} · <Term domain="terminal" code={r.terminal_reason} />{/if}</span>
                    {:else if r.kind === 'NO_TRADE'}
                      <span class="kind">미진입</span>
                      <button type="button" class="link" onclick={(e) => openCandidate(r, e)}>{candidateName(r)}</button>
                      <span class="what">{#each r.reasons as reason, j (reason)}{j > 0 ? ' · ' : ''}<Term domain="noTrade" code={reason} />{/each}</span>
                    {:else}
                      <span class="kind">체결</span>
                      <span class="nm">{candidateName(r)}</span>
                      <span class="what"><Term domain="side" code={r.side} /> {decimalText(r.qty)} @ {decimalText(r.price)} · 수수료 {decimalText(r.fee)}</span>
                    {/if}
                  </li>
                {/each}
              </ol>
              {#if tl.length > timelineLimit}
                <button type="button" class="chip more" onclick={() => (timelineLimit += TIMELINE_STEP)}>더 보기 · {tl.length - timelineLimit}건 남음</button>
              {/if}
            {/if}
          </Section>
        </div>

        <!-- Z8 슬리브 성과 · 검증 한 줄 -->
        <div class="z8">
          <Section id="{market}-z8" title="성과 · 결정 기록" action={{ href: '/auto/review', label: '복기·검증 →' }}>
            {@const g = gapOf(d.gaps, 'sleeve_performance')}
            {#if g}<ContractGap field="슬리브 성과" reason={g.reason} compact />{/if}
            {#if d.tape}
              {#if d.tape.runs.length === 0}
                <p class="blank">이 계좌의 결정 기록(run) 없음</p>
              {:else}
                <ul class="runs">
                  {#each d.tape.runs as run (run.run_id)}
                    <li>
                      <span class="mono">{run.run_id}</span> · <Term domain="replayMode" code={run.replay_mode} /> · 링크 {run.link_count}
                      {#if run.last_kind} · 마지막 <Term domain="tapeKind" code={run.last_kind} />{/if}
                      · {run.sealed_at ? `봉인 ${kstStamp(run.sealed_at, now.minute)}` : '열림'}
                    </li>
                  {/each}
                </ul>
              {/if}
            {:else}
              <Absent what="결정 기록" reason={d.account_blank_reason ?? '계좌 없음'} {short} />
            {/if}
          </Section>
        </div>

        <!-- 러너 관측 — 지금(정합 4): 틱마다 보지만 커밋하지 않는 값(요청 때 읽음) -->
        <div class="zo">
          <RunnerObservations {market} />
        </div>
      </div>

      {#if d.row_defects.length}
        <details class="defects">
          <summary>러너 DB 에서 읽지 못한 행 {d.row_defects.length}건 제외</summary>
          <ul>{#each d.row_defects as x, i (i)}<li class="mono">{x.table} · {x.key} — {x.reason}</li>{/each}</ul>
        </details>
      {/if}
      <RowDefects defects={d.defects} cuts={d.cuts} />
      {/if}
    {/snippet}
  </TopicBody>
</div>

{#snippet waitingRow(r: CandidateRow)}
  {@const open = (e: Event) => openCandidate(r, e)}
  {@const cur = markCell(r.current, now.ms)}
  {@const toEntry = distanceCell(r.distance?.entry ?? null, r.distance)}
  {@const gate = gateCell(gates.data, gates.error, r.candidate_id, (at) => kstStamp(at, now.minute))}
  <tr class="row">
    <td>
      <button type="button" class="link nm" onclick={open}>{candidateName(r)}</button>{#if r.symbol}<span class="code mono">{r.symbol}</span>{/if}
      <span class="sub"><span use:tip={`${r.strategy_id}@${r.strategy_version}`}><Term domain="strategy" code={r.strategy_id} /></span>{#if r.family} · <Term domain="family" code={r.family.family} />{/if}</span>
    </td>
    <td><Term domain="entryState" code={r.entry_state} />{#if r.last_why_not}<span class="sub"><Term domain="noTrade" code={r.last_why_not} /></span>{/if}</td>
    <td class="gate" class:muted={gate.tone === 'muted'} use:tip={gate.tip}>{gate.text}</td>
    <td class="num tnum" class:stale={cur.stale} use:tip={cur.tip}>{cur.text}</td>
    <td class="num tnum">{r.scenario ? decimalText(r.scenario.entry) : '—'}</td>
    <td class="num tnum" use:tip={toEntry.tip}>{toEntry.text}</td>
    <td class="num tnum">{r.scenario?.stop ? decimalText(r.scenario.stop) : '—'}</td>
    <td class="num tnum">{r.scenario?.target ? decimalText(r.scenario.target) : '—'}</td>
    <td class="tnum" use:tip={r.scenario?.expiry_at ? `만료 ${kstStamp(r.scenario.expiry_at, now.minute)}` : null}>{untilText(r.scenario?.expiry_at ?? null, now.minute)}</td>
  </tr>
{/snippet}

<style>
  .desk {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .sk {
    max-width: 720px;
  }

  .source {
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .source .dot {
    display: inline-block;
    width: 7px;
    height: 7px;
    margin-right: 8px;
    border-radius: 50%;
    background: var(--ink3);
    vertical-align: 1px;
  }

  .source.tone-ok .dot {
    background: var(--ok);
  }

  .source.tone-warn {
    color: var(--ink);
  }

  .source.tone-warn .dot {
    background: var(--warn);
  }

  .note {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    column-gap: var(--sp-24);
    row-gap: var(--sp-32);
  }

  .z1,
  .z2 {
    grid-column: span 12;
  }

  .z3,
  .z7 {
    grid-column: span 7;
  }

  .z4,
  .z8 {
    grid-column: span 5;
  }

  /* 보드는 한 줄 가격 사다리라 전체 폭을 쓴다. */
  .z4.wide {
    grid-column: span 12;
  }

  .z4view {
    margin-bottom: 8px;
  }

  .z5 {
    grid-column: span 8;
  }

  .z6 {
    grid-column: span 4;
  }

  .zo {
    grid-column: span 12;
  }

  @media (max-width: 1100px) {
    .grid > div {
      grid-column: 1 / -1;
    }
  }

  .band {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 28px;
    width: 100%;
    padding: 0;
    text-align: left;
    background: none;
    border: 0;
    color: inherit;
    cursor: pointer;
  }

  .cell {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .v {
    font-size: var(--fs-15);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .tone-ok {
    color: var(--ink);
  }

  .tone-crit {
    color: var(--ink);
  }

  .tone-warn {
    color: var(--ink);
  }

  .tone-muted {
    color: var(--ink3);
  }

  .cmds {
    margin-top: 12px;
  }

  .risk {
    margin-top: 12px;
  }

  .readout {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 28px;
    margin: 0;
  }

  .readout div {
    display: grid;
    gap: 2px;
  }

  .readout dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .readout dd {
    margin: 0;
    font-size: var(--fs-16);
    color: var(--ink);
  }

  .stale,
  .readout dd.stale {
    color: var(--ink);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .gaps {
    display: grid;
    gap: 2px;
    margin-top: 10px;
  }

  .blank {
    font-size: var(--fs-14);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    gap: 0;
    padding: 0;
    margin: 0;
    list-style: none;
  }

  .line li {
    position: relative;
    flex: 1 1 88px;
    min-width: 88px;
  }

  .line li::before {
    content: '';
    position: absolute;
    top: 13px;
    left: 0;
    right: 0;
    height: 1px;
    background: var(--line2);
  }

  .station {
    position: relative;
    display: grid;
    justify-items: center;
    gap: 6px;
    width: 100%;
    padding: 0 4px 6px;
    background: none;
    border: 0;
    color: var(--ink);
    cursor: pointer;
  }

  .station .count {
    display: grid;
    place-items: center;
    min-width: 28px;
    height: 28px;
    padding: 0 6px;
    font: 600 var(--fs-13) / 1 var(--f-mono);
    background: var(--bg);
    border: 1px solid var(--ink2);
    border-radius: 999px;
  }

  .station.empty .count {
    border-color: var(--line2);
    color: var(--ink3);
  }

  .station .name {
    font-size: var(--fs-12);
    color: var(--ink2);
    text-align: center;
    overflow-wrap: anywhere;
  }

  .side-title {
    margin-top: 14px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .side {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    padding: 0;
    margin: 6px 0 0;
    list-style: none;
  }

  .side-btn,
  .link {
    padding: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 0;
    border-bottom: 1px solid transparent;
    cursor: pointer;
    text-align: left;
    overflow-wrap: anywhere;
  }

  .side-btn:hover,
  .link:hover {
    color: var(--ink);
    border-bottom-color: var(--line2);
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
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
    padding: 8px 8px 8px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
    overflow-wrap: anywhere;
  }

  .tbl .num {
    text-align: right;
    white-space: nowrap;
    overflow-wrap: normal;
  }

  /* 막힌 이유 지금 — 말줄임 없이 접어 쓴다(원문은 툴팁). */
  .tbl .gate {
    min-width: 11em;
    word-break: keep-all;
  }

  .tbl .gate.muted {
    color: var(--ink3);
  }

  /* 좁은 폭(폰 390px)에서 칸이 글자 단위로 쪼개지지 않게 — 표만 자기 상자 안에서 가로로 민다(페이지는 밀리지 않음). */
  @media (max-width: 720px) {
    .tbl {
      min-width: 640px;
    }

    /* 대기 목록은 "막힌 이유 지금" 칸만큼 넓다. */
    .tbl.wait {
      min-width: 760px;
    }
  }

  .row:hover td,
  .row:focus-within td {
    background: var(--s1);
  }

  .nm {
    color: var(--ink);
    font-weight: 500;
  }

  .code {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sub {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* Z5 보유 표(정민님 10-19 변경 2) — 내용 폭까지만(가로 스크롤 없음), 행 전체가 누름 영역(이름 단추가 키보드 길). */
  .tbl.hold {
    width: max-content;
    max-width: 100%;
  }

  .row.click {
    cursor: pointer;
  }

  .warn {
    color: var(--warn);
    font-weight: 600;
  }

  .tbl.hold .dim {
    color: var(--ink3);
  }

  .observing {
    margin-top: 14px;
    font-size: var(--fs-13);
  }

  .observing summary {
    cursor: pointer;
    color: var(--ink2);
  }

  .observing ul {
    display: grid;
    gap: 6px;
    padding: 0;
    margin: 8px 0 0;
    list-style: none;
  }

  .bars {
    display: grid;
    gap: 2px;
    padding: 0;
    margin: 0 0 8px;
    list-style: none;
  }

  .bar-row {
    display: grid;
    grid-template-columns: minmax(0, 11em) minmax(0, 1fr) 3ch;
    align-items: center;
    gap: 8px;
    width: 100%;
    min-height: 24px;
    padding: 0;
    background: none;
    border: 0;
    color: var(--ink);
    cursor: pointer;
    text-align: left;
  }

  .bar-row:disabled {
    cursor: default;
  }

  .bar-label {
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  .bar-track {
    height: 8px;
    background: var(--s2);
    border-radius: 4px;
  }

  .bar {
    display: block;
    height: 100%;
    background: var(--ink2);
    border-radius: 4px;
  }

  .bar-n {
    font-size: var(--fs-13);
    text-align: right;
  }

  .chips {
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

  .chip.more {
    margin-top: 8px;
    min-height: 40px;
    padding: 0 14px;
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
  }

  .feed {
    display: grid;
    padding: 0;
    margin: 0;
    list-style: none;
  }

  .feed-row {
    display: grid;
    grid-template-columns: 9ch 5ch minmax(0, auto) minmax(0, 1fr);
    align-items: baseline;
    gap: 10px;
    padding: 7px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  .feed-row .t {
    color: var(--ink3);
  }

  .feed-row .kind {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .feed-row .what {
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  @container (max-width: 420px) {
    .feed-row {
      grid-template-columns: 9ch minmax(0, 1fr);
    }
  }

  .runs {
    display: grid;
    gap: 6px;
    padding: 0;
    margin: 8px 0 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .defects {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .funnel {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 18px;
    padding: 0;
    margin: 6px 0 0;
    list-style: none;
  }

  .funnel li {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    min-width: 0;
  }

  .f-n {
    font: 600 var(--fs-15) / 1.2 var(--f-mono);
    color: var(--ink);
  }

  .f-n.muted {
    color: var(--ink3);
  }

  .f-name {
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .days,
  .latest {
    display: grid;
    gap: 2px;
    padding: 0;
    margin: 6px 0 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .days li {
    display: grid;
    grid-template-columns: 5ch 12ch minmax(0, 1fr);
    gap: 8px;
    padding: 4px 0;
    border-top: 1px solid var(--line);
  }

  .days .what,
  .latest .what {
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .latest li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    padding: 6px 0;
    border-top: 1px solid var(--line);
  }

  .latest .sub {
    flex-basis: 100%;
  }
</style>
