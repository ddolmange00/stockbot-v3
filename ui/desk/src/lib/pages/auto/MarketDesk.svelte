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
  import type { CandidateRow, NoTradeLatest, NoTradeReason, RuntimeMarket, TimelineRow } from '../../data/runtime';
  import { ago, kstHm, kstStamp } from '../../format';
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
  import ScenarioBoard from './ScenarioBoard.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import { gateCell } from './gates';
  import { holdingState, nearestStop, slotOf } from './holdingState';
  import { SellSlotTracker, chartSlots } from '../analysis/sellSlotChart.svelte';
  import { GatesNow } from './gatesNow.svelte';
  import { listsQuery } from '../discover/listsQuery.svelte';
  import { listGradeCell } from './listGrade';
  import { bpText, rText } from '../../data/valuation';
  import { closestEntry, closestStop } from './summary';
  import { MARKET_WORD, absentShort, controlLine, decimalDirection, decimalText, distanceCell, gapOf, heldCount, markCell, moneyText, sourceLine, stations, untilText, notHeld, notHeldNote, type Tone } from './view';

  /**
   * `board` = 자동매매 › 셋업(정보구조 v2, 2026-10-21 시안 V2AutoSetups)이 진입선 근처 아래에 끼우는 셋업 보드(SetupsTab).
   * 배치(v2): 요약 → 운용 상태 → 진행 단계 → 미진입 사유 · 섹터 → 진입선 근처 → 셋업 보드 → 오늘 판독 → 보유 · 타임라인 → 결정 기록 · 관찰.
   */
  let { market, board }: { market: RuntimeMarket; board?: Snippet } = $props();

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

  // Z4 등급 칸 — 같은 후보 id 의 러너 목록 카드 등급(`ui.lists.v1`, 러너가 1분마다 게시 → 1분마다 읽음). 자동매매 모델의 대기 행은
  // 등급 칸이 없고(`ui.runtime_auto.v1`), 후보 서랍의 자본 결정 카드는 진입 전이면 없다 — 정민님 10-20 "미장은 등급이 왜 안 나와".
  // 추적 밖에서 — 목록 조회의 받는 중 표지 쓰기가 이 효과를 다시 깨우지 않게(효과는 시장에만 묶인다).
  $effect(() => {
    const m = market;
    return untrack(() => listsQuery.follow(m));
  });
  const lists = $derived(listsQuery.env[market]?.data.market === market ? listsQuery.env[market]!.data : null);
  const gradeOf = (candidateId: string) => listGradeCell(lists, listsQuery.error[market], candidateId);

  // Z4 보기 — 표(대기 셋업) · 셋업 보드(DESK-1018 C7: 열린 로트 + 셋업 대기를 한 줄 가격 사다리로). 브라우저마다 기억(편의 상태).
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
  const TIMELINE_LABEL: Record<(typeof TIMELINE_FILTERS)[number], string> = { ALL: '전부', CANDIDATE: '셋업 상태', NO_TRADE: '미진입', FILL: '체결' };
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

  /** 타임라인 점 — 체결은 매수 빨강 · 매도 파랑, 셋업 상태는 강조, 미진입은 흐림(사실 종류의 색일 뿐 판정 아님). */
  function feedTone(r: TimelineRow): string {
    if (r.kind === 'FILL') return r.side === 'BUY' ? 'up' : r.side === 'SELL' ? 'down' : 'muted';
    return r.kind === 'CANDIDATE' ? 'pt' : 'muted';
  }

  /** 진입선 근처 — 대기 행을 서버 거리(진입까지 bp, 절댓값) 가까운 순으로. 거리가 없는 행은 뒤(서버 순서 그대로). */
  function byEntryDistance(rows: readonly CandidateRow[]): CandidateRow[] {
    const key = (r: CandidateRow) => {
      const bp = r.distance?.entry?.distance_bp;
      return bp === null || bp === undefined ? Number.POSITIVE_INFINITY : Math.abs(bp);
    };
    return rows.map((r, i) => ({ r, i, k: key(r) })).sort((a, b) => a.k - b.k || a.i - b.i).map((x) => x.r);
  }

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
          <div class="cmds"><CommandBar scope={market} owner="z1-{market}" /></div>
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
                <dd class="tnum">{d.waiting?.length ?? '—'}</dd>
                <dd class="s tnum">{d.observing?.length ? `관찰 ${d.observing.length}` : ''}</dd>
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
            <Absent what="Shadow 계좌" reason={d.account_blank_reason} {short} />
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
                  <a class="st-link" href={router.href(portfolioPath('shadow'))}>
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

        <!-- Z4 대기(셋업) -->
        <div class="z4">
          <Section dense id="{market}-z4" title={`진입선 근처${d.waiting ? ` ${d.waiting.length}` : ''}`} meta={z4View === 'table' && d.waiting ? { tone: 'muted', text: '진입까지 가까운 순 · 서버 거리' } : { tone: 'muted', text: '가격 사다리' }}>
            {#snippet tools()}
              <Segmented label="진입선 근처 보기" options={[{ id: 'table', label: '표' }, { id: 'board', label: '가격 사다리' }]} value={z4View} onchange={(v) => pickZ4(v as Z4View)} />
            {/snippet}
            <ContractGap field="대기 머리 판정 기준(…종가까지 판정 · 오늘 봉은 정규장 거래량 확정 뒤)" reason="ui.runtime_auto.v1 waiting 에 judged_through · excluded_tail 없음(overlays.setups 에만 있음)" compact />
            {#if z4View === 'board'}
              <ScenarioBoard {market} trigger={topic.env?.snapshot_id ?? ''} {short} />
            {:else if d.waiting}
              {#if d.waiting.length === 0}
                <p class="blank">셋업 대기 없음</p>
              {:else}
                <div class="tbl-wrap">
                  <table class="tbl wait">
                    <thead><tr><th>이름</th><th>셋업</th><th use:tip={'러너 계획기 게이트 0–5 가 지금 트리거되면 무엇이라 하는지 — Shadow 계좌 기준, 혼자, 중재·주문 전(러너 게이트 미리보기)'}>막힌 이유</th><th use:tip={'러너 목록 카드의 등급(트리거 전이면 미리보기) — 얼마나 크게 거는지(위험 단계), 진입 판정이 아님'}>등급</th><th class="num">가격</th><th class="num">E 진입</th><th class="num">E까지</th><th class="num">H 손절</th><th class="num">목표</th><th class="num">만료까지</th></tr></thead>
                    <tbody>
                      {#each byEntryDistance(d.waiting) as r (r.candidate_id)}
                        {@render waitingRow(r)}
                      {/each}
                    </tbody>
                  </table>
                </div>
              {/if}
              {#each [['current_price', '현재가'], ['entry_band', '진입 밴드'], ['entry_distance_pct', '진입까지 %']] as [field, label] (field)}
                {@const g = gapOf(d.gaps, field)}
                {#if g}<ContractGap field={label} reason={g.reason} compact />{/if}
              {/each}
              {#if d.observing && d.observing.length > 0}
                <details class="observing">
                  <summary>관찰 <span class="tnum">{d.observing.length}</span> · 셋업 전</summary>
                  <ul>
                    {#each d.observing as r (r.candidate_id)}
                      <li>
                        <button type="button" class="link nm" onclick={(e) => openCandidate(r, e)}>{candidateName(r)}</button>
                        <span class="sub"><Term domain="candidateState" code={r.state} /> · <span use:tip={`${r.strategy_id}@${r.strategy_version}`}><Term domain="strategy" code={r.strategy_id} /></span> · 발견 {r.created_at ? kstStamp(r.created_at, now.minute) : '—'}</span>
                      </li>
                    {/each}
                  </ul>
                </details>
              {/if}
            {:else}
              <Absent what="대기" reason={d.candidates_blank_reason} short={short ?? (d.lanes === null ? '파이프라인과 같은 까닭' : null)} />
            {/if}
          </Section>
        </div>

        {#if board}
          <!-- 셋업 보드(v2) — 일봉 셋업 표 + 러너 목록(SetupsTab) -->
          <div class="zb-board">{@render board()}</div>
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

        <!-- Z5 보유·관리 -->
        <div class="z5">
          <Section dense id="{market}-z5" title={`보유 · 관리${d.positions ? ` ${d.positions.length}` : ''}`} meta={d.positions && d.closed_positions !== null ? { tone: 'muted', text: `청산 완료 ${d.closed_positions}` } : null}>
            <ContractGap field="다 나가면 손익(시드 대비 %)" reason="로트 행 · 매도 자리에 계좌 NAV 대비 손절 손실 칸 없음 — 주문 창의 같은 숫자는 새 주문 미리보기(ui.order_preview risk)에만" compact />
            {#if d.positions}
              {#if d.positions.length === 0}
                <p class="blank">열린 포지션 없음</p>
              {:else}
                <!-- 정민님 10-19 변경 2: 가로 스크롤 없는 한 줄 — 자세한 관리는 행을 누르면 보유 관리 창. -->
                <div class="tbl-wrap">
                  <table class="tbl hold">
                    <thead><tr><th>이름</th><th>셋업</th><th>프로필 · 등급</th><th class="num">수량</th><th class="num">평단</th><th class="num">현재가</th><th class="num">손익</th><th class="num">가까운 손절까지</th><th>상태</th><th class="chev-h"><span class="vh">열기</span></th></tr></thead>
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
                          <td class="c-name"><button type="button" class="link nm" aria-haspopup="dialog" onclick={(e) => { e.stopPropagation(); open(e); }}>{candidateName(p)}</button>{#if p.symbol}<span class="code mono">{p.symbol}</span>{/if}</td>
                          <td class="c-setup">{#if prof}{say('setupFamily', prof.family, prof.family)}{:else}<span class="dim" use:tip={p.management_blank_reason ?? '서버가 관리 칸을 싣지 않음(이전 판 서버)'}>—</span>{/if}</td>
                          <td class="c-prof">
                            {#if prof}
                              {prof.undecided ? '미정' : say('tradeProfile', prof.profile, prof.profile)} · <span use:tip={prof.grade ? null : prof.grade_cause ? say('storyCause', prof.grade_cause, prof.grade_cause) : null}>{prof.grade ?? '등급 없음'}</span>
                            {:else}<span class="dim" use:tip={p.management_blank_reason ?? '서버가 관리 칸을 싣지 않음(이전 판 서버)'}>—</span>{/if}
                          </td>
                          <td class="num tnum c-qty">{decimalText(p.qty)}{#if notHeld(p)}<span class="sub" use:tip={notHeldNote(p).tip}>{notHeldNote(p).short}</span>{/if}</td>
                          <td class="num tnum c-avg" use:tip={notHeld(p) ? '체결 전 — 이 값은 진입 지정가(실제 평단 아님)' : null}>{decimalText(p.avg_price)}</td>
                          <td class="num tnum c-now" class:stale={cur.stale} use:tip={cur.tip}>{cur.text}</td>
                          <td class="num tnum c-pnl dir-{bp === null ? 'flat' : bp > 0 ? 'up' : bp < 0 ? 'down' : 'flat'}" use:tip={p.valuation ? (p.valuation.blank_reason ?? `수수료 뺀 평가 손익 ${p.valuation.unrealized_net ?? '—'} · ${rText(p.valuation.r_multiple_bp ?? null) ?? 'R —'}`) : null}>{bp === null ? '—' : `${bp > 0 ? '+' : bp < 0 ? '−' : ''}${(Math.abs(bp) / 100).toFixed(2)}%`}</td>
                          <td class="num tnum c-stop" use:tip={nearest.why ?? (nearest.stop ? `${nearest.stop.price} · ${nearest.stop.qty}주 — 서버가 견준 매수 1호가에서` : null)}>
                            {#if nearest.stop && nearest.stop.distance_bp !== null}
                              <span class:warn={nearest.stop.near === true}>{nearest.stop.distance_bp < 0 ? '선 아래 ' : '−'}{(Math.abs(nearest.stop.distance_bp) / 100).toFixed(2)}%</span> <span class="sub-i">{say('sellSlotStopKind', nearest.stop.kind, nearest.stop.kind)} {decimalText(nearest.stop.price)}</span>
                            {:else}
                              <span class="dim">거리 없음</span>
                            {/if}
                          </td>
                          <td class="c-state" class:warn-t={st.codes.includes('NEAR_STOP')} use:tip={st.tip}>{st.text}</td>
                          <td class="chev" aria-hidden="true"><svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M9 6l6 6-6 6" /></svg></td>
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                </div>
              {/if}
              {#each [['unrealized_pnl', '손익(원·R)'], ['current_price', '현재가']] as [field, label] (field)}
                {@const g = gapOf(d.gaps, field)}
                {#if g}<ContractGap field={label} reason={g.reason} compact />{/if}
              {/each}
            {:else}
              <Absent what="보유" reason={d.positions_blank_reason} {short} />
            {/if}
          </Section>
        </div>

        <!-- Z7 타임라인 -->
        <div class="z7">
          <Section dense id="{market}-z7" title="타임라인" meta={{ tone: 'muted', text: `${d.timeline.length}건` }}>
            {#snippet tools()}
              <div class="chips" role="group" aria-label="유형">
                {#each TIMELINE_FILTERS as f (f)}
                  <button type="button" class="chip" aria-pressed={timelineFilter === f} onclick={() => { timelineFilter = f; timelineLimit = TIMELINE_STEP; }}>{TIMELINE_LABEL[f]}</button>
                {/each}
              </div>
            {/snippet}
            {#if d.timeline.length === 0}
              <p class="blank">러너 사실 기록 없음</p>
            {:else}
              {@const tl = timelineShown(d.timeline)}
              <ol class="feed">
                {#each tl.slice(0, timelineLimit) as r, i (`${r.kind}-${r.at}-${i}`)}
                  <li class="feed-row">
                    <span class="t tnum" use:tip={kstStamp(r.at, now.minute)}>{kstHm(r.at, now.minute).slice(-5)}</span>
                    <span class="fdot tone-{feedTone(r)}" aria-hidden="true"></span>
                    <span class="what">
                      {#if r.kind === 'CANDIDATE'}
                        <button type="button" class="link nm" onclick={(e) => openCandidate(r, e)}>{candidateName(r)}</button>
                        <Term domain="candidateState" code={r.state} />{#if r.terminal_reason} · <Term domain="terminal" code={r.terminal_reason} />{/if}
                      {:else if r.kind === 'NO_TRADE'}
                        <button type="button" class="link nm" onclick={(e) => openCandidate(r, e)}>{candidateName(r)}</button>
                        미진입 {#each r.reasons as reason, j (reason)}{j > 0 ? ' · ' : ''}<Term domain="noTrade" code={reason} />{/each}
                      {:else}
                        <b class="nm">{candidateName(r)}</b>
                        <Term domain="side" code={r.side} /> {decimalText(r.qty)}주 {decimalText(r.price)} · 수수료 {decimalText(r.fee)}
                      {/if}
                    </span>
                  </li>
                {/each}
              </ol>
              {#if tl.length > timelineLimit}
                <button type="button" class="chip more" onclick={() => (timelineLimit += TIMELINE_STEP)}>더 보기 · {tl.length - timelineLimit}건</button>
              {/if}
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
      <RowDefects defects={d.defects} cuts={d.cuts} />
      {/if}
    {/snippet}
  </TopicBody>
  <!-- 러너 원천을 못 받는 동안에도 셋업 보드(일봉 셋업 표 — 다른 원천)는 보인다. -->
  {#if board && !topic.env}{@render board()}{/if}
</div>

{#snippet waitingRow(r: CandidateRow)}
  {@const open = (e: Event) => openCandidate(r, e)}
  {@const cur = markCell(r.current, now.ms)}
  {@const toEntry = distanceCell(r.distance?.entry ?? null, r.distance)}
  {@const gate = gateCell(gates.data, gates.error, r.candidate_id, (at) => kstStamp(at, now.minute))}
  {@const grade = gradeOf(r.candidate_id)}
  <tr class="row">
    <td class="c-name">
      <button type="button" class="link nm" onclick={open} use:tip={`${say('strategy', r.strategy_id, r.strategy_id)} · ${r.strategy_id}@${r.strategy_version}`}>{candidateName(r)}</button>{#if r.symbol}<span class="code mono">{r.symbol}</span>{/if}
    </td>
    <td class="c-setup">{#if r.family}<Term domain="family" code={r.family.family} />{:else}<Term domain="strategy" code={r.strategy_id} />{/if} <span class="sub-i"><Term domain="entryState" code={r.entry_state} /></span></td>
    <td class="gate c-gate" class:muted={gate.tone === 'muted'} use:tip={gate.tip}>{gate.text}{#if r.last_why_not}<span class="sub"><Term domain="noTrade" code={r.last_why_not} /></span>{/if}</td>
    <td class="c-grade" class:muted={!grade.grade} use:tip={grade.tip}>{grade.text}</td>
    <td class="num tnum c-now" class:stale={cur.stale} use:tip={cur.tip}>{cur.text}</td>
    <td class="num tnum c-e e">{r.scenario ? decimalText(r.scenario.entry) : '—'}</td>
    <td class="num tnum c-dist dist" use:tip={toEntry.tip}>{toEntry.text}</td>
    <td class="num tnum c-h">{r.scenario?.stop ? decimalText(r.scenario.stop) : '—'}</td>
    <td class="num tnum c-tp">{r.scenario?.target ? decimalText(r.scenario.target) : '—'}</td>
    <td class="num tnum c-exp" use:tip={r.scenario?.expiry_at ? `만료 ${kstStamp(r.scenario.expiry_at, now.minute)}` : null}>{untilText(r.scenario?.expiry_at ?? null, now.minute).replace(' 남음', '')}</td>
  </tr>
{/snippet}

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

  /* v2 배치(시안 V2AutoSetups): 운용 상태 → 진행 단계 → 미진입 사유 · 섹터 → 진입선 근처 → 셋업 보드 → 오늘 판독 → 보유 · 타임라인 → 결정 기록 · 관찰. */
  .z1,
  .z2,
  .z3,
  .z4,
  .zb-board {
    grid-column: span 12;
  }

  .z6,
  .zsec {
    grid-column: span 6;
  }

  .z5,
  .z8 {
    grid-column: span 8;
  }

  .z7,
  .zo {
    grid-column: span 4;
  }

  .z1 {
    order: 1;
  }
  .z3 {
    order: 2;
  }
  .z6 {
    order: 3;
  }
  .zsec {
    order: 4;
  }
  .z4 {
    order: 5;
  }
  .zb-board {
    order: 6;
    min-width: 0;
  }
  .z2 {
    order: 7;
  }
  .z5 {
    order: 8;
  }
  .z7 {
    order: 9;
  }
  .z8 {
    order: 10;
  }
  .zo {
    order: 11;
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

  /* 운영 명령 — 셸 CommandBar 를 이 띠 안에서는 한 줄 단추로(영향 설명 줄은 P-11 확인 창이 말한다). */
  .cmds {
    flex: 0 1 auto;
    min-width: 0;
    margin-left: auto;
  }

  .cmds :global(.cmds) {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 6px 8px;
  }

  .cmds :global(.cmds li) {
    display: block;
  }

  .cmds :global(.effect) {
    display: none;
  }

  .cmds :global(.cmd) {
    min-height: 30px;
    padding: 0 12px;
    font-size: var(--fs-12);
    border-radius: 6px;
  }

  .cmds :global(.why),
  .cmds :global(.notice),
  .cmds :global(.note) {
    display: block;
    max-width: 22em;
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

  .tbl td.e {
    color: var(--pt);
  }

  .tbl td.dist {
    font-weight: 600;
  }

  .tbl .gate {
    min-width: 10em;
    font-size: var(--fs-12);
    color: var(--ink2);
    word-break: keep-all;
  }

  .tbl .gate.muted {
    color: var(--ink3);
  }

  .tbl .c-grade {
    font-weight: 600;
  }

  .tbl .c-grade.muted {
    font-weight: 400;
    color: var(--ink3);
  }

  .row {
    transition: background var(--dur-hover) var(--ease);
  }

  .row:hover,
  .row:focus-within {
    background: var(--s2);
  }

  .nm {
    color: var(--ink);
    font-weight: 600;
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

  .sub-i {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .tbl.hold {
    width: 100%;
  }

  .row.click {
    cursor: pointer;
  }

  .chev,
  .chev-h {
    width: 14px;
    color: var(--ink3);
  }

  .vh {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }

  .warn {
    color: var(--warn);
    font-weight: 600;
  }

  .warn-t {
    color: var(--warn);
  }

  .dim {
    color: var(--ink3);
  }

  .observing,
  .fold {
    margin-top: 10px;
    font-size: var(--fs-13);
  }

  .observing summary,
  .fold summary {
    cursor: pointer;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .observing ul {
    display: grid;
    gap: 4px;
    padding: 0;
    margin: 6px 0 0;
    list-style: none;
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

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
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

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--line2);
  }

  /* ── Z7 타임라인 — 시각 · 점 · 이름 + 사실 ── */
  .feed {
    display: grid;
    padding: 0;
    margin: 0;
    list-style: none;
  }

  .feed-row {
    display: grid;
    grid-template-columns: 40px 8px minmax(0, 1fr);
    align-items: baseline;
    gap: 8px;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-12);
  }

  .feed-row .t {
    font-family: var(--f-mono);
    color: var(--ink3);
  }

  .fdot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--ink3);
  }

  .fdot.tone-up {
    background: var(--up);
  }

  .fdot.tone-down {
    background: var(--down);
  }

  .fdot.tone-pt {
    background: var(--pt);
  }

  .feed-row .what {
    line-height: 1.4;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .feed-row .what .nm {
    margin-right: 4px;
    font-size: var(--fs-12);
  }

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

    .cmds :global(.cmds) {
      justify-content: flex-start;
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

    .tbl thead {
      display: none;
    }

    .tbl.hold tr,
    .tbl.wait tr {
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      gap: 2px 12px;
      padding: 8px 0;
      border-bottom: 1px solid var(--line);
    }

    .tbl.hold td,
    .tbl.wait td {
      padding: 0;
      border: 0;
    }

    .tbl.hold td:not(.c-name, .c-pnl, .c-state, .c-stop),
    .tbl.wait td:not(.c-name, .c-dist, .c-gate, .c-e, .c-grade) {
      display: none;
    }

    .tbl .c-pnl,
    .tbl .c-dist {
      text-align: right;
    }

    .tbl .c-state,
    .tbl .c-gate {
      font-size: var(--fs-12);
    }

    .tbl .c-stop,
    .tbl .c-e {
      text-align: right;
      font-size: var(--fs-12);
    }

    .tbl .c-stop .sub-i {
      display: none;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .station,
    .row,
    .bar {
      transition: none;
    }
  }
</style>
