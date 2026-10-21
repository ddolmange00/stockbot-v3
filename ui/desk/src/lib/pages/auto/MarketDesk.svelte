<script lang="ts">
  /**
   * 자동매매 › 셋업(국장/미장) — plan/UI.md §5.2, 원천 = §16 `ui.runtime_auto.v1`(Rust 러너 · 읽기 전용). FIX-1021 B4: 옛 Z4 진입선 근처 ·
   * Z5 보유 · Z7 타임라인과 셋업 보드는 오늘 후보 한 표(`board` = SetupsTab)로 합쳤고, 보유 자세히는 포트폴리오에만 있다.
   * 두 시장이 같은 배치·같은 깊이(시장 값만 다르다). 화면은 서버 값을 그린다 — 현재가·진입까지 거리·평가 손익·R·평가 NAV 는
   * 러너의 표시 평가(세대 10, `current`·`distance`·`valuation`)를 그대로 옮기고, 리스크 예산·슬리브 성과처럼 러너가 게시하지
   * 않는 값은 서버가 선언한 계약 공백(`gaps`) 줄로만 말한다. 원천이 준비되지 않으면(NOT_READY) 구획은 null 이고
   * 사유를 보인다(0·빈 목록으로 바꾸지 않음). Z1 = 이 시장 모의 계좌마다 자동매매 스위치(AutoSwitch — 허용·사유는 서버 값, 정민님 2026-10-21; 실거래 계좌의 스위치는 맨 위
   * 실거래 계좌 줄).
   */
  import { orderCapabilityNote } from '../../shell/orderCapability';
  import { focusLine } from '../../data/guard';
  import AutoSwitch from '../../shell/AutoSwitch.svelte';
  import { commandDesk } from '../../data/commands.svelte';
  import { orderAccountsOf } from '../../data/commands';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { describeError, type RuntimeTopicId } from '../../data/protocol';
  import { errorText, reasonText } from '../../blank';
  import type { NoTradeLatest, NoTradeReason, RuntimeMarket, TimelineRow } from '../../data/runtime';
  import { ago, kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import Condition from '../../widgets/Condition.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import { untrack, type Snippet } from 'svelte';
  import { portfolioPath } from '../../nav';
  import { router } from '../../router.svelte';
  import RiskBudgetBar from './RiskBudgetBar.svelte';
  import SectorSeats from './SectorSeats.svelte';
  import RunnerObservations from './RunnerObservations.svelte';
  import Section from './Section.svelte';
  import { nearestStop, slotOf } from './holdingState';
  import { SellSlotTracker, chartSlots } from '../analysis/sellSlotChart.svelte';
  import { listsQuery } from '../discover/listsQuery.svelte';
  import { bpText } from '../../data/valuation';
  import { closestEntry, closestStop } from './summary';
  import { MARKET_WORD, absentShort, controlLine, decimalDirection, gapOf, heldCount, moneyText, sourceLine, stations, type Tone } from './view';

  /**
   * `board` = 자동매매 › 셋업의 오늘 후보 한 표(SetupsTab — FIX-1021 B4, 옛 진입선 근처 · 셋업 보드 · 보유 · 타임라인을 합침). 인자 =
   * 러너 사실(timeline, 원천을 못 받았으면 null) · 러너 판(snapshot) id.
   * 배치: 요약 → 운용 상태 → 오늘 후보 → 진행 단계 → 미진입 사유 · 섹터 → 오늘 판독 → 결정 기록 · 관찰. 보유 자세히는 포트폴리오.
   */
  let { market, board }: { market: RuntimeMarket; board?: Snippet<[readonly TimelineRow[] | null, string]> } = $props();

  const topicId = $derived<RuntimeTopicId>(market === 'KR' ? 'runtimeAutoKr' : 'runtimeAutoUs');
  $effect(() => demandTopics(`auto-${market}`, [topicId, 'runtimeSystem']));
  // Z1 단추 줄의 명령 상태 — 판을 그리기 전부터 받는다(골격 동안에도).
  $effect(() => commandDesk.demand(`auto-desk-${market}`));
  const cmdData = $derived(
    commandDesk.state.kind === 'ready' ? commandDesk.state.env.data : commandDesk.state.kind === 'error' ? (commandDesk.state.env?.data ?? null) : null,
  );
  /** 이 시장의 모의 계좌(서버 순서) — 계좌마다 자동매매 스위치 하나(실거래 계좌는 맨 위 실거래 계좌 줄에). */
  const switchIds = $derived(cmdData ? orderAccountsOf(cmdData, market, 'PAPER').map((o) => o.account_id) : []);
  const switchBlank = $derived(
    commandDesk.state.kind === 'off'
      ? commandDesk.state.reason
      : commandDesk.state.kind === 'error' && !cmdData
        ? `운영 명령 상태를 받지 못함 — ${commandDesk.state.error.code} ${commandDesk.state.error.message}`
        : cmdData && !cmdData.configured
          ? (cmdData.blank_reason ?? '운영 명령 통로 미설정')
          : cmdData
            ? `${MARKET_WORD[market]} 모의 계좌 없음 — ${cmdData.order_accounts_blank_reason ?? '배포가 이 시장의 모의 계좌를 선언하지 않음'}`
            : null,
  );

  const topic = $derived(market === 'KR' ? desk.runtimeAutoKr : desk.runtimeAutoUs);
  const safety = $derived(desk.safety.env?.data ?? null);
  // 요약 줄의 가장 가까운 손절 — 이 시장 보유 종목 전부의 매도 자리(`ui.sell_slot.v1` 기호 없는 읽기), 열린 로트가 있을 때만 ·
  // 보이는 동안 15초마다. 거리 · 가까움은 서버 값(보유 자세히는 포트폴리오).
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

  // 진행 단계의 D 등급 수 — 러너 목록 카드(`ui.lists.v1`, 러너가 1분마다 게시 → 1분마다 읽음, 오늘 후보 표와 나눠 씀).
  // 추적 밖에서 — 목록 조회의 받는 중 표지 쓰기가 이 효과를 다시 깨우지 않게(효과는 시장에만 묶인다).
  $effect(() => {
    const m = market;
    return untrack(() => listsQuery.follow(m));
  });
  const lists = $derived(listsQuery.env[market]?.data.market === market ? listsQuery.env[market]!.data : null);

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

  // 요약 줄(맨 위) — 서버가 잰 거리 중 가장 가까운 손절 · E 를 고르기만 한다(summary.ts).
  const stopNear = $derived.by(() => {
    const ps = topic.env?.data.positions ?? [];
    return closestStop(
      ps.map((p) => {
        const n = nearestStop(slotOf(heldSlots, p), p.position_id, slotsWhy);
        return { name: candidateName(p), distance_bp: n.stop?.distance_bp ?? null, near: n.stop?.near ?? null };
      }),
    );
  });
  const entryNear = $derived(closestEntry((topic.env?.data.waiting ?? []).map((r) => ({ name: candidateName(r), distance_bp: r.distance?.entry?.distance_bp ?? null }))));

  /** 진행 단계 · D 등급 — 러너 목록 카드(`ui.lists.v1`)가 D 로 적은 후보 · 워치 행 수(서버 등급을 세기만 한다). 목록을 못 읽으면 null. */
  const dGrade = $derived.by(() => {
    if (!lists || lists.candidate.items === null || lists.watch.items === null) return null;
    return [...lists.candidate.items, ...lists.watch.items].filter((r) => r.grade === 'D').length;
  });

  /**
   * 미진입 사유 줄의 종목 — 지금 열린 후보 중 마지막 미진입 판정의 첫 사유가 그 사유인 것(서버 `by_candidate`, 후보마다 주된 사유 하나).
   * 막대 수(그날 미진입 판정 수)와 기준이 다르다 — 이름 줄은 "지금 열린 후보의 마지막 판정"이라 수와 이름 개수가 다를 수 있다. 처음 셋 + 외 n.
   */
  function namesFor(latest: readonly NoTradeLatest[], reason: NoTradeReason): { shown: NoTradeLatest[]; more: number } {
    const all = latest.filter((r) => r.open && r.reasons[0] === reason);
    return { shown: all.slice(0, 3), more: Math.max(0, all.length - 3) };
  }

  const stageCount = (f: { stages: { stage: string; count: number | null }[] } | null, stage: string) => f?.stages.find((s) => s.stage === stage)?.count ?? null;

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

      <!-- 요약(맨 위) — 그 시장의 결론 한 줄: 진입 제어 · 가장 가까운 손절 · 가장 가까운 E(서버 거리) -->
      <p class="summary">
        <span class="tone-{control.tone}" use:tip={control.tip}>{MARKET_WORD[market]} {control.text}</span>
        {#if d.funnel}
          {@const f = d.funnel}
          {#each [['CANDIDATES', '열린 후보'], ['TRIGGERED', '진입 신호'], ['ORDERS_WAITING', '주문 대기']] as [stage, word] (stage)}
            {@const n = stageCount(f, stage)}
            {#if n !== null}<span class="sep" aria-hidden="true">·</span><span>{word} <b class="tnum">{n}</b></span>{/if}
          {/each}
        {/if}
        {#if d.today && d.today.no_trade_total !== null}<span class="sep" aria-hidden="true">·</span><span>오늘 미진입 <b class="tnum">{d.today.no_trade_total}</b></span>{/if}
        {#if stopNear}<span class="sep" aria-hidden="true">·</span><span class:warn={stopNear.near}>{stopNear.name} {stopNear.text}</span>{/if}
        {#if entryNear}<span class="sep" aria-hidden="true">·</span><span>{entryNear.name} {entryNear.text}</span>{/if}
      </p>
      {#if src.tone !== 'ok'}
        <p class="source tone-{src.tone}" use:tip={src.tip}><span class="dot" aria-hidden="true"></span>{MARKET_WORD[market]} 러너 원천 · {src.text}</p>
      {/if}
      {#if d.unattributed.count > 0}
        <p class="note">시장 미정 후보 {d.unattributed.count}건 · {d.unattributed.instruments.join(', ')}</p>
      {/if}

      <div class="grid">
        <!-- Z1 운용 상태 띠 — 누르면 운용 상태 서랍, 명령 단추는 오른쪽 -->
        <section class="z1" aria-label="운용 상태">
          <button type="button" class="band" onclick={(e) => overlays.open('drawer', { type: 'safety' }, { returnFocus: e.currentTarget })}>
            <span class="cell"><span class="lamp tone-{runnerTone(runner?.alive)}" aria-hidden="true"></span><span class="k">러너</span>
              <span class="v" use:tip={runner?.blank_reason ?? null}>
                {runner?.alive === true ? '가동' : runner?.alive === false ? '정지' : safetyBlank(runner?.blank_reason)}{#if runner?.source === 'RUST_RUNTIME' && runner.lifecycle_state} · <Term domain="lifecycle" code={runner.lifecycle_state} />{/if}
              </span>
            </span>
            <span class="cell"><span class="lamp tone-{control.tone}" aria-hidden="true"></span><span class="k">진입 제어</span><span class="v" use:tip={control.tip}>{control.text}</span></span>
            <span class="cell"><span class="lamp tone-pt" aria-hidden="true"></span><span class="k">운용</span><span class="v">{say('mode', safety?.mode, safetyBlank(safety?.mode_blank_reason))}{safety && orderCapabilityNote(safety).badge ? ` · ${orderCapabilityNote(safety).badge}` : ''}</span></span>
            <span class="cell"><span class="k">브로커 쓰기</span><span class="v">{runner?.broker_write_capable === false ? '없음' : runner?.broker_write_capable === true ? '있음' : safetyBlank(runner?.blank_reason)}</span></span>
            <span class="cell"><span class="lamp tone-live" aria-hidden="true"></span><span class="k">맥박</span><span class="v tnum" use:tip={runner?.last_check_at ? `점검 ${kstStamp(runner.last_check_at, now.ms)}` : null}>{runner?.heartbeat_age_sec !== null && runner?.heartbeat_age_sec !== undefined ? `${runner.heartbeat_age_sec}초 전` : safetyBlank(runner?.blank_reason)}</span></span>
            <span class="cell"><span class="k">러너 틱</span><span class="v tnum" use:tip={d.runtime_source.as_of_blank_reason}>{d.runtime_source.as_of ? `${kstStamp(d.runtime_source.as_of, now.ms)} · ${ago(d.runtime_source.as_of, now.ms)}` : '기록 없음'}</span></span>
          </button>
          <div class="cmds" aria-label="자동매매 스위치">
            {#each switchIds as id (id)}<AutoSwitch accountId={id} />{:else}{#if switchBlank}<p class="note">{switchBlank}</p>{/if}{/each}
          </div>
        </section>

        <!-- Z2 오늘 판독줄 + 위험 예산 -->
        <section class="z2" aria-label="오늘 판독">
          {#if d.account}
            {@const a = d.account}
            {@const tr = d.today_realized}
            {@const v = d.valuation}
            <dl class="readout">
              <div>
                <dt>{tr ? '오늘 실현' : '누적 실현'}</dt>
                <dd class="tnum dir-{decimalDirection(tr?.amount ?? null)}" use:tip={tr?.blank_reason ?? null}>{tr && tr.amount !== null ? moneyText(tr.amount, tr.currency ?? a.currency) : (tr ? '—' : moneyText(a.realized_pnl, a.currency))}</dd>
                <dd class="s tnum">{tr && tr.sells !== null ? `매도 ${tr.sells}건` : ''}</dd>
              </div>
              <div>
                <dt>평가</dt>
                <dd class="tnum dir-{decimalDirection(v?.unrealized_net ?? null)}" class:stale={v?.status === 'STALE'} use:tip={v?.blank_reason ?? '청산 수수료 뺀 평가 손익'}>{v?.unrealized_net ? moneyText(v.unrealized_net, a.currency) : '—'}</dd>
                <dd class="s tnum">{v && v.unrealized_net_bp_of_book !== null ? bpText(v.unrealized_net_bp_of_book) : ''}</dd>
              </div>
              <div>
                <dt>보유</dt>
                <dd class="tnum" use:tip={'실보유가 아닌 열린 로트(진입 대기 · 진입 매수 결과 미확인 — 서버 held)는 보유에서 따로 센다'}>{heldCount(d.positions)}</dd>
                <dd class="s tnum">{v?.book_at_cost ? moneyText(v.book_at_cost, a.currency) : ''}</dd>
              </div>
              <div>
                <dt>대기</dt>
                <dd class="tnum" use:tip={focusLine(d.waiting_focus)}>{d.waiting?.length ?? '—'}{d.waiting_focus?.applied && d.waiting_focus.hidden_count > 0 ? ` / ${d.waiting_focus.total_count.toLocaleString('ko-KR')}` : ''}</dd>
                <dd class="s tnum" use:tip={focusLine(d.observing_focus)}>{d.observing?.length ? `관찰 ${d.observing.length}${d.observing_focus?.applied && d.observing_focus.hidden_count > 0 ? ` / ${d.observing_focus.total_count.toLocaleString('ko-KR')}` : ''}` : ''}</dd>
              </div>
              <div>
                <dt>체결</dt>
                <dd class="tnum" use:tip={d.today?.fills_blank_reason ?? null}>{d.today?.fills ? `${d.today.fills.buy} · ${d.today.fills.sell}` : '—'}</dd>
                <dd class="s tnum">매수 · 매도{d.today && d.today.no_trade_total !== null ? ` · 미진입 ${d.today.no_trade_total}` : ''}</dd>
              </div>
              <div>
                <dt>NAV</dt>
                <dd class="tnum" class:stale={v?.status === 'STALE'} use:tip={v?.blank_reason ?? null}>{v?.nav_mark ? moneyText(v.nav_mark, a.currency) : '—'}</dd>
                <dd class="s tnum">시작 {moneyText(a.opening, a.currency)}</dd>
              </div>
            </dl>
            <div class="risk"><RiskBudgetBar budget={d.risk_budget} compact blank={d.runtime_source.blank_reason ?? d.account_blank_reason} /></div>
          {:else}
            <Absent what="기본(모의) 계좌" reason={d.account_blank_reason} {short} />
          {/if}
          {#each ['unrealized_pnl'] as field (field)}
            {@const g = gapOf(d.gaps, field)}
            {#if g}<ContractGap field="평가 손익" reason={g.reason} compact />{/if}
          {/each}
        </section>

        <!-- Z3 진행 단계 — 러너 깔때기(서버 단계 · 수) → 보유(포트폴리오로) · D 등급(러너 목록 카드). 레인별 · 종결은 접힘. -->
        <div class="z3">
          <Section dense id="{market}-z3" title="진행 단계" meta={d.funnel ? { tone: 'muted', text: d.funnel.date ? `오늘 = 시장 현지 ${d.funnel.date}` : '지금 열린 것', tip: d.funnel.rule } : null}>
            {#if d.funnel}
              {@const f = d.funnel}
              {@const top = Math.max(1, ...f.stages.map((s) => s.count ?? 0))}
              <ol class="fun" aria-label="후보 진행 단계">
                {#each f.stages as s (s.stage)}
                  <li class="st" use:tip={s.blank_reason ?? (s.basis === 'TODAY' ? `시장 현지 ${f.date ?? '오늘'} 기준` : '지금 열린 것')}>
                    <span class="lbl"><Term domain="runnerFunnel" code={s.stage} /></span>
                    <span class="cnt tnum" class:muted={s.count === null}>{s.count ?? '—'}</span>
                    <span class="bar" aria-hidden="true"><i style:width="{Math.max(2, ((s.count ?? 0) / top) * 100)}%"></i></span>
                    <span class="sm">{s.count === null ? '값 없음' : s.basis === 'TODAY' ? '오늘' : '지금'}</span>
                  </li>
                {/each}
                <li class="st">
                  <a class="st-link" href={router.href(portfolioPath('paper'))}>
                    <span class="lbl">보유</span>
                    <span class="cnt tnum">{d.positions ? heldCount(d.positions).split(' · ')[0] : '—'}</span>
                    <span class="bar" aria-hidden="true"><i style:width="{Math.max(2, ((d.positions?.length ?? 0) / top) * 100)}%"></i></span>
                    <span class="sm">포트폴리오 →</span>
                  </a>
                </li>
                <li class="st d" use:tip={dGrade === null ? (listsQuery.error[market] ?? '러너 목록 받는 중') : '러너 목록 카드(후보 · 워치)가 D 로 적은 종목 수'}>
                  <span class="lbl">D 등급</span>
                  <span class="cnt tnum muted">{dGrade ?? '—'}</span>
                  <span class="sm">러너 목록 카드</span>
                </li>
              </ol>
            {:else}
              <Absent what="깔때기" reason={d.candidates_blank_reason} {short} />
            {/if}
            <details class="fold">
              <summary>레인별 · 종결{d.lanes ? ` · 열린 ${d.lanes.open_total} · 종결 ${d.lanes.closed_total}` : ''}</summary>
            {#if d.lanes}
              {@const all = stations(d.lanes)}
              <ol class="line" aria-label="열린 레인(커널 순서)">
                {#each all.filter((s) => !s.terminal) as s (s.key)}
                  <li>
                    <button type="button" class="station" class:empty={s.count === 0} use:tip={`원 코드 ${s.code}`}
                      onclick={(e) => overlays.open('drawer', { type: 'runtimeLane', market, lane: s.key }, { returnFocus: e.currentTarget })}>
                      <span class="count tnum">{s.count}</span>
                      <span class="node" aria-hidden="true"></span>
                      <span class="name">{s.label}</span>
                    </button>
                  </li>
                {/each}
              </ol>
              <div class="side">
                <span class="side-k">종결</span>
                {#each all.filter((s) => s.terminal) as s (s.key)}
                  <button type="button" class="side-btn" use:tip={`원 코드 ${s.code}`}
                    onclick={(e) => overlays.open('drawer', { type: 'runtimeLane', market, lane: s.key }, { returnFocus: e.currentTarget })}>
                    {s.label} <span class="tnum">{s.count}</span>
                  </button>
                {/each}
              </div>
            {:else}
              <Absent what="레인" reason={d.candidates_blank_reason} {short} />
            {/if}
            </details>
            <ContractGap field="파이프라인 역별 셋업 갈래 수(돌파 n · 눌림 n)" reason="ui.runtime_auto.v1 lanes 에 역별 셋업 갈래 분해 없음 — 시안 Z3 역 아래 줄" compact />
          </Section>
        </div>

        <!-- 옛 Z4 진입선 근처 · Z5 보유 · Z7 타임라인은 오늘 후보 표(SetupsTab) 하나로 합쳤다(FIX-1021 B4). 생산자 없는 칸은 계약 공백 목록에만. -->
        <ContractGap field="대기 머리 판정 기준(…종가까지 판정 · 오늘 봉은 정규장 거래량 확정 뒤)" reason="ui.runtime_auto.v1 waiting 에 judged_through · excluded_tail 없음(overlays.setups 에만 있음)" compact />
        {#each [['entry_band', '진입 밴드']] as [field, label] (field)}
          {@const g = gapOf(d.gaps, field)}
          {#if g}<ContractGap field={label} reason={g.reason} compact />{/if}
        {/each}

        {#if board}
          <!-- 오늘 후보 한 표(SetupsTab) — 행 펼침이 그 후보의 러너 사실(timeline)을 쓴다 -->
          <div class="zb-board">{@render board(d.timeline, topic.env?.snapshot_id ?? '')}</div>
        {/if}

        <!-- 섹터 · 보유(v2) — 미진입 사유 옆 -->
        <div class="zsec">
          <SectorSeats {market} trigger={topic.env?.snapshot_id ?? ''} latest={d.no_trade?.by_candidate ?? []} />
        </div>

        <!-- Z6 미진입 사유 -->
        <div class="z6">
          <Section dense id="{market}-z6" title="미진입 사유" meta={d.no_trade ? { tone: 'muted', text: d.no_trade.date ? `${d.no_trade.date.slice(5)} 미진입 판정 ${d.no_trade.total} · 이름 = 지금 열린 후보의 마지막 판정` : '기록 없음' } : null}>
            {#if d.no_trade}
              {@const nt = d.no_trade}
              {#if nt.blank_reason}<p class="blank">{nt.blank_reason}</p>{/if}
              <ul class="bars">
                {#each [...nt.counts].sort((a, b) => b.count - a.count) as c (c.reason)}
                  {@const openReason = (e: Event) => overlays.open('drawer', { type: 'runtimeNoTrade', market, reason: c.reason as NoTradeReason }, { returnFocus: e.currentTarget as HTMLElement })}
                  {@const who = namesFor(nt.by_candidate, c.reason)}
                  <li>
                    <button type="button" class="bar-row" class:zero={c.count === 0} onclick={openReason} disabled={nt.date === null}>
                      <span class="bar-label"><Term domain="noTrade" code={c.reason} /></span>
                      <span class="bar-n tnum">{c.count}</span>
                      <span class="bar-track" aria-hidden="true"><span class="bar" style:width="{(c.count / maxCount(nt.counts)) * 100}%"></span></span>
                    </button>
                    {#if who.shown.length}
                      <span class="who">
                        {#each who.shown as r, j (r.candidate_id)}{j > 0 ? ' · ' : ''}<button type="button" class="link" onclick={(e) => openCandidate(r, e)}>{candidateName(r)}</button>{#if r.missing_condition} <span class="cond-s"><Condition text={r.missing_condition} short /></span>{/if}{/each}{#if who.more} · 외 {who.more}{/if}
                      </span>
                    {/if}
                  </li>
                {/each}
              </ul>
              {#if nt.date !== null}
                <button type="button" class="link more-link" onclick={(e) => overlays.open('drawer', { type: 'runtimeNoTrade', market, reason: null }, { returnFocus: e.currentTarget })}>그날 미진입 전부 →</button>
              {/if}
              {#if nt.by_date.length > 1 || nt.by_candidate.length}
                <details class="fold">
                  <summary>날짜별 · 종목별</summary>
                  {#if nt.by_date.length > 1}
                    <ul class="days">
                      {#each nt.by_date.slice(0, NO_TRADE_DAYS) as day (day.date)}
                        <li>
                          <span class="tnum">{day.date.slice(5)}</span>
                          <span class="tnum">{day.total} · {day.candidates}종목</span>
                          <span class="what">{#each topReasons(day.reasons) as r, j (r.reason)}{j > 0 ? ' · ' : ''}<Term domain="noTrade" code={r.reason} /> {r.count}{/each}</span>
                        </li>
                      {/each}
                    </ul>
                  {/if}
                  {#if nt.by_candidate.length}
                    <p class="side-title">종목별 마지막 판정 · {nt.by_candidate_total}종목{nt.window_days ? ` · ${nt.window_days}일` : ''}</p>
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
                      <button type="button" class="chip more" onclick={() => (latestLimit += LATEST_STEP)}>더 보기 · {nt.by_candidate.length - latestLimit}종목</button>
                    {/if}
                  {/if}
                </details>
              {/if}
            {:else}
              <Absent what="미진입" reason={d.candidates_blank_reason} short={short ?? (d.lanes === null ? '파이프라인과 같은 까닭' : d.waiting === null ? '대기와 같은 까닭' : null)} />
            {/if}
          </Section>
        </div>

        <!-- Z8 성과 · 결정 기록 -->
        <div class="z8">
          <Section dense id="{market}-z8" title="성과 · 결정 기록" action={{ href: '/auto/review', label: '복기·검증 →' }}>
            {@const g = gapOf(d.gaps, 'sleeve_performance')}
            {#if g}<ContractGap field="슬리브 성과" reason={g.reason} compact />{/if}
            <ContractGap field="결정 기록 행(시각 · 결정 · 사유 코드 · 가격 · 수량 · R) · 최근 5거래일 승률 · 평균 R" reason="ui.runtime_auto.v1 tape 는 run 단위(run_id · 링크 수 · 봉인)만 — 결정 행 · 청산 R 요약 없음" compact />
            {#if d.tape}
              {#if d.tape.runs.length === 0}
                <p class="blank">이 계좌의 결정 기록(run) 없음</p>
              {:else}
                <div class="tbl-wrap">
                  <table class="tbl runs">
                    <thead><tr><th>run</th><th>재현</th><th class="num">링크</th><th>마지막</th><th>봉인</th></tr></thead>
                    <tbody>
                      {#each d.tape.runs as run (run.run_id)}
                        <tr>
                          <td class="mono">{run.run_id}</td>
                          <td><Term domain="replayMode" code={run.replay_mode} /></td>
                          <td class="num tnum">{run.link_count}</td>
                          <td>{#if run.last_kind}<Term domain="tapeKind" code={run.last_kind} />{:else}<span class="dim">—</span>{/if}</td>
                          <td class="tnum">{run.sealed_at ? kstStamp(run.sealed_at, now.minute) : '열림'}</td>
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                </div>
              {/if}
            {:else}
              <Absent what="결정 기록" reason={d.account_blank_reason ?? '계좌 없음'} {short} />
            {/if}
          </Section>
        </div>

        <!-- 러너 관측 — 지금(정합 4) -->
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
      {#each [['대기', focusLine(d.waiting_focus)], ['관찰', focusLine(d.observing_focus)]] as [what, line] (what)}
        {#if line}<p class="s focus-line">{what} — {line}</p>{/if}
      {/each}
      <RowDefects defects={d.defects} cuts={d.cuts} />
      {/if}
    {/snippet}
  </TopicBody>
  <!-- 러너 원천을 못 받는 동안에도 셋업 보드(일봉 셋업 표 — 다른 원천)는 보인다. -->
  {#if board && !topic.env}{@render board(null, '')}{/if}
</div>

<style>
  .desk {
    display: grid;
    gap: var(--sp-12);
    min-width: 0;
  }

  .sk {
    max-width: 720px;
  }

  .summary {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
    font-size: var(--fs-16);
    font-weight: 500;
    line-height: 1.55;
    color: var(--ink);
  }

  .summary b {
    font-weight: 500;
    font-family: var(--f-mono);
  }

  .summary .sep {
    color: var(--ink3);
  }

  .summary .warn {
    color: var(--warn);
    font-weight: 600;
  }

  .summary .tone-crit,
  .summary .tone-warn {
    color: var(--warn);
    font-weight: 600;
  }

  .source {
    font-size: var(--fs-13);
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

  .source.tone-warn .dot {
    background: var(--warn);
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    gap: 16px 28px;
  }

  /* 배치(FIX-1021 B4): 운용 상태 → 오늘 후보 → 진행 단계 → 미진입 사유 · 섹터 → 오늘 판독 → 결정 기록 · 관찰. */
  .z1,
  .z2,
  .z3,
  .zb-board {
    grid-column: span 12;
  }

  .z6,
  .zsec {
    grid-column: span 6;
  }

  .z8 {
    grid-column: span 8;
  }

  .zo {
    grid-column: span 4;
  }

  .z1 {
    order: 1;
  }
  .zb-board {
    order: 2;
    min-width: 0;
  }
  .z3 {
    order: 3;
  }
  .z6 {
    order: 4;
  }
  .zsec {
    order: 5;
  }
  .z2 {
    order: 6;
  }
  .z8 {
    order: 7;
  }
  .zo {
    order: 8;
  }

  /* ── 진행 단계(시안 .fun) — 단계 이름 · 큰 수 · 4px 막대 · 기준 ── */
  .fun {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 0;
    padding: 0;
    margin: 0;
    list-style: none;
  }

  .st {
    flex: 1 1 120px;
    min-width: 0;
  }

  .st > :not(a),
  .st-link {
    display: block;
  }

  .st,
  .st-link {
    padding: 8px 12px;
    border-radius: 8px;
  }

  .st:has(.st-link) {
    padding: 0;
  }

  .st-link {
    color: inherit;
    text-decoration: none;
  }

  .st-link > span {
    display: block;
  }

  .st-link:hover {
    background: var(--s2);
  }

  .st.d {
    margin-left: 8px;
    padding-left: 20px;
    border-left: 1px solid var(--line);
    border-radius: 0;
  }

  .st .lbl {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .st .cnt {
    font-family: var(--f-mono);
    font-size: 28px;
    font-weight: 500;
    line-height: 1.15;
  }

  .st .cnt.muted {
    color: var(--ink3);
  }

  .st .bar {
    height: 4px;
    margin: 4px 0 2px;
    border-radius: 2px;
    background: var(--s3);
  }

  .st .bar i {
    display: block;
    height: 4px;
    border-radius: 2px;
    background: var(--ink2);
  }

  .st .sm {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .fold {
    margin-top: 8px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .fold > summary {
    cursor: pointer;
    color: var(--ink3);
  }

  /* 미진입 사유 줄 아래 종목 이름(서버 by_candidate) · 빠진 조건 짧은 말 */
  .who {
    display: block;
    margin: 2px 0 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
    line-height: 1.5;
  }

  .who .link {
    font-size: var(--fs-12);
  }

  .bar-row.zero {
    color: var(--ink3);
  }

  .cond-s {
    margin-left: 6px;
    color: var(--warn);
  }

  @media (max-width: 1100px) {
    .grid > * {
      grid-column: 1 / -1;
    }
  }

  /* ── Z1 운용 상태 띠 ── */
  .z1 {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 24px;
    padding: 8px 0;
    border-bottom: 1px solid var(--line);
  }

  .band {
    display: flex;
    flex: 1 1 520px;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 24px;
    min-width: 0;
    padding: 0;
    text-align: left;
    background: none;
    border: 0;
    color: inherit;
    cursor: pointer;
    border-radius: var(--r-chip);
  }

  .band:hover .v {
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 3px;
  }

  .cell {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .lamp {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--ink3);
  }

  .lamp.tone-ok {
    background: var(--ok);
  }

  .lamp.tone-warn {
    background: var(--warn);
  }

  .lamp.tone-crit {
    background: var(--up);
  }

  .lamp.tone-pt {
    background: var(--pt);
  }

  .lamp.tone-live {
    background: var(--live);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .v {
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  /* 자동매매 스위치 — 이 시장 주문 계좌마다 한 줄(계좌 · ON/OFF · 까닭 · 단추). */
  .cmds {
    display: grid;
    flex: 0 1 auto;
    gap: 6px;
    min-width: 0;
    margin-left: auto;
  }

  .cmds .note {
    max-width: 28em;
    font-size: var(--fs-12);
  }

  /* ── Z2 오늘 판독 ── */
  .z2 {
    display: grid;
    grid-template-columns: minmax(0, auto) minmax(240px, 1fr);
    align-items: end;
    gap: 8px 40px;
  }

  @media (max-width: 1100px) {
    .z2 {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .readout {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 32px;
    margin: 0;
  }

  .readout div {
    display: grid;
    gap: 1px;
    align-content: end;
  }

  .readout dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .readout dd {
    margin: 0;
    font: 600 17px/1.25 var(--f-mono);
    color: var(--ink);
  }

  .readout dd.s {
    min-height: 16px;
    font: 400 var(--fs-12) / 1.35 var(--f-mono);
    color: var(--ink3);
  }

  .stale {
    color: var(--ink3);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  /* ── Z3 노선도 — 수 · 역 점 · 이름, 역 사이를 가는 선 하나로 잇는다 ── */
  .line {
    display: grid;
    grid-auto-columns: minmax(0, 1fr);
    grid-auto-flow: column;
    padding: 0;
    margin: 0;
    list-style: none;
  }

  .line li {
    position: relative;
    min-width: 0;
  }

  .line li::before {
    content: '';
    position: absolute;
    top: 27px;
    left: 0;
    right: 0;
    height: 1px;
    background: var(--line2);
  }

  .line li:first-child::before {
    left: 50%;
  }

  .line li:last-child::before {
    right: 50%;
  }

  .station {
    position: relative;
    display: grid;
    justify-items: center;
    gap: 2px;
    width: 100%;
    padding: 2px 4px 4px;
    background: none;
    border: 0;
    border-radius: var(--r-chip);
    color: var(--ink);
    cursor: pointer;
    transition: background var(--dur-hover) var(--ease);
  }

  .station:hover {
    background: var(--s2);
  }

  .station .count {
    font: 600 var(--fs-15) / 1.2 var(--f-mono);
  }

  .station .node {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--ink2);
    box-shadow: 0 0 0 2px var(--bg);
  }

  .station.empty .count {
    color: var(--ink3);
  }

  .station.empty .node {
    background: var(--line2);
  }

  .station .name {
    font-size: var(--fs-12);
    color: var(--ink2);
    text-align: center;
    overflow-wrap: anywhere;
  }

  .side {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 14px;
    margin-top: 8px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .side-k {
    color: var(--ink3);
  }

  .side-btn,
  .link {
    padding: 0;
    font: inherit;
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

  /* ── 표(시안 밀도: 13px · 6px 줄 · 아래 1px 선) ── */
  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .tbl th {
    padding: 6px 10px 6px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
    border-bottom: 1px solid var(--line);
  }

  .tbl td {
    padding: 6px 10px 6px 0;
    border-bottom: 1px solid var(--line);
    vertical-align: middle;
    overflow-wrap: anywhere;
  }

  .tbl .num {
    text-align: right;
    white-space: nowrap;
    overflow-wrap: normal;
    font-family: var(--f-mono);
  }

  .nm {
    color: var(--ink);
    font-weight: 600;
  }

  .sub {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .chev {
    width: 14px;
    color: var(--ink3);
  }

  .warn {
    color: var(--warn);
    font-weight: 600;
  }

  .dim {
    color: var(--ink3);
  }

  .fold {
    margin-top: 10px;
    font-size: var(--fs-13);
  }

  .fold summary {
    cursor: pointer;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  /* ── Z6 사유 막대 — 이름 · 수 / 아래 4px 막대 ── */
  .bars {
    display: grid;
    gap: 2px;
    padding: 0;
    margin: 0;
    list-style: none;
  }

  .bar-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 3ch;
    align-items: center;
    gap: 2px 8px;
    width: 100%;
    padding: 3px 0;
    background: none;
    border: 0;
    color: var(--ink);
    cursor: pointer;
    text-align: left;
    border-radius: var(--r-chip);
  }

  .bar-row:hover:not(:disabled) .bar {
    background: var(--ink);
  }

  .bar-row:disabled {
    cursor: default;
  }

  .bar-label {
    font-size: var(--fs-12);
    overflow-wrap: anywhere;
  }

  .bar-n {
    font: var(--fs-12) var(--f-mono);
    text-align: right;
  }

  .bar-track {
    height: 4px;
    background: var(--s3);
    border-radius: 2px;
  }

  .bar {
    display: block;
    height: 100%;
    background: var(--ink2);
    border-radius: 2px;
    transition: background var(--dur-hover) var(--ease);
  }

  .more-link {
    margin-top: 6px;
    font-size: var(--fs-12);
  }

  .chip {
    min-height: 24px;
    padding: 0 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
    background: none;
    border: 1px solid transparent;
    border-radius: 999px;
    cursor: pointer;
  }

  .chip.more {
    margin-top: 6px;
    min-height: 32px;
    padding: 0 12px;
    border-color: var(--line);
  }

  /* ── Z7 타임라인 — 시각 · 점 · 이름 + 사실 ── */
  .days,
  .latest {
    display: grid;
    gap: 2px;
    padding: 0;
    margin: 6px 0 0;
    list-style: none;
    font-size: var(--fs-12);
  }

  .days li {
    display: grid;
    grid-template-columns: 5ch 9ch minmax(0, 1fr);
    gap: 8px;
    padding: 3px 0;
    border-bottom: 1px solid var(--line);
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
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
  }

  .latest .sub {
    flex-basis: 100%;
  }

  .side-title {
    margin-top: 10px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .defects {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* ── 폰(≤760, 시안 PhoneAuto): 한 단 · 보유 → 대기 → 타임라인 순, 표 행은 두 줄 카드 ── */
  @media (max-width: 760px) {
    .st.d {
      margin-left: 0;
      padding-left: 12px;
      border-left: 0;
    }

    .z1 {
      gap: 6px 14px;
    }

    .band {
      flex-basis: 100%;
      gap: 4px 14px;
    }

    .cmds {
      margin-left: 0;
    }

    .readout {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 8px 12px;
    }

    .readout dd {
      font-size: var(--fs-15);
    }

    .line {
      grid-auto-flow: row;
      grid-template-columns: repeat(4, minmax(0, 1fr));
      row-gap: 10px;
    }

    .line li::before {
      display: none;
    }

  }

  @media (prefers-reduced-motion: reduce) {
    .station,
    .bar {
      transition: none;
    }
  }
</style>
