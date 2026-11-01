<script lang="ts">
  /**
   * 자동매매 › 후보(국장/미장, 옛 셋업 — DESK-1101 §5-4) — plan/UI.md §5.2, 원천 = §16 `ui.runtime_auto.v1`(Rust 러너 · 읽기 전용). 진행 단계가 판
   * 맨 위, 후보 표는 AI 최종 선정(`board` = CandidatesTab), 섹터 · 보유는 포트폴리오로 옮겼다(§5-10). FIX-1021 B4: 옛 Z4 진입선 근처 ·
   * Z5 보유 · Z7 타임라인과 셋업 보드는 오늘 후보 한 표(`board` = SetupsTab)로 합쳤고, 보유 자세히는 포트폴리오에만 있다.
   * 두 시장이 같은 배치·같은 깊이(시장 값만 다르다). 화면은 서버 값을 그린다 — 현재가·진입까지 거리·평가 손익·R·평가 NAV 는
   * 러너의 표시 평가(세대 10, `current`·`distance`·`valuation`)를 그대로 옮긴다. 측정 전용이던 미진입 사유(Z6) · 성과 · 결정 기록(Z8) ·
   * 러너 관측 · 계약 공백 줄은 FIX-1025 E8 로 지웠다. 원천이 준비되지 않으면(NOT_READY) 구획은 null 이고
   * 사유를 보인다(0·빈 목록으로 바꾸지 않음). Z1 = 이 시장 모의 계좌마다 자동매매 스위치(AutoSwitch — 허용·사유는 서버 값, 정민님 2026-10-21; 실거래 계좌의 스위치는 맨 위
   * 실거래 계좌 줄).
   * 폰(정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다"): 요약 줄 · 운용 상태 띠 = 행 몇 개(진입 제어 · 러너, 가장 가까운
   * 진입선 · 손절) — 띠의 여섯 칸은 [운용] 시트. 오늘 판독 = 오늘 실현 · 총평가금액 · 위험 예산 세 행 → 시트, 진행 단계 = 장부 단계 흐름 한 줄 →
   * 시트(장부 단계 수 · 러너 레인 기록 수 · 레인 · 끝난 후보). 데스크 폭은 옛 배치 그대로.
   * 진행 단계의 수 = 후보 장부(`ui.ai_selection.v1` counts.stages — 브리핑 › 오늘 후보와 같은 수), 러너 레인 기록 수는 '단계별 자세히' 안에 기준과
   * 함께(한 화면 "후보" 수 정의 하나 — 11-01 화면 검수).
   */
  import { orderCapabilityNote } from '../../shell/orderCapability';
  import { focusLine } from '../../data/guard';
  import AutoSwitch from '../../shell/AutoSwitch.svelte';
  import { commandDesk } from '../../data/commands.svelte';
  import { orderAccountsOf } from '../../data/commands';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { describeError, type RuntimeTopicId } from '../../data/protocol';
  import { errorText, headClause, reasonText } from '../../blank';
  import type { RuntimeAutoData, RuntimeMarket } from '../../data/runtime';
  import { ago, kstHm, kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import PhoneStats from '../../widgets/PhoneStats.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import type { Snippet } from 'svelte';
  import { portfolioPath } from '../../nav';
  import { router } from '../../router.svelte';
  import RiskBudgetBar from './RiskBudgetBar.svelte';
  import Section from './Section.svelte';
  import { nearestStop, slotOf } from './holdingState';
  import { viewport } from '../../shell/viewport.svelte';
  import { fact } from './phoneFact';
  import { SellSlotTracker, chartSlots } from '../analysis/sellSlotChart.svelte';
  import { closestEntry, closestStop } from './summary';
  import { untrack } from 'svelte';
  import { AiSelectionFeed } from './aiSelectionFeed.svelte';
  import { BRIEF_STAGES } from './candidateLedger';
  import { MARKET_WORD, absentShort, controlLine, decimalDirection, fillsTodayText, heldCount, moneyText, sourceLine, stations, type Tone } from './view';

  /**
   * `board` = 자동매매 › 후보 표(CandidatesTab — AI 최종 선정 · 최종 후보 · 관심 · 제외 · 관찰, 제 원천을 스스로 읽는다).
   * 배치: 진행 단계 → 요약 → 운용 상태 → 후보 → 오늘 판독. 보유 자세히 · 섹터 · 보유는 포트폴리오.
   */
  let { market, board }: { market: RuntimeMarket; board?: Snippet<[AiSelectionFeed]> } = $props();

  /**
   * 후보 장부(`ui.ai_selection.v1`) 한 벌 — 진행 단계 머리(장부가 센 단계별 종목 수, 브리핑 › 오늘 후보와 같은 수)와 후보 표(`board`)가 같은
   * 답을 쓴다. 처음 · 분마다 다시 읽는다(AI 판정은 장전에 한 번, 현재가는 러너 기준가 — 1분이면 충분).
   */
  const feed = new AiSelectionFeed(() => market);
  const beat = $derived(Math.floor(now.ms / 60_000));
  $effect(() => {
    void beat;
    untrack(feed.load);
  });
  /** 이 시장의 장부 답(다른 시장 답은 쓰지 않는다). */
  const ledger = $derived(feed.data !== null && feed.data.market === market ? feed.data : null);
  const ledgerMeta = $derived(
    ledger?.session ? { tone: 'muted' as const, text: `${ledger.session.slice(5).replace('-', '.')} 세션`, tip: `후보 장부 ${ledger.session} 세션 — 단계별 종목 수` } : null,
  );

  const topicId = $derived<RuntimeTopicId>(market === 'KR' ? 'runtimeAutoKr' : 'runtimeAutoUs');
  // 계좌 주제 = 오늘 판독의 총평가금액(증권사 그대로, FIX-1025 E5).
  const accountTopicId = $derived<RuntimeTopicId>(market === 'KR' ? 'runtimeAccountKr' : 'runtimeAccountUs');
  $effect(() => demandTopics(`auto-${market}`, [topicId, accountTopicId, 'runtimeSystem']));
  // Z1 단추 줄의 명령 상태 — 판을 그리기 전부터 받는다(골격 동안에도).
  $effect(() => commandDesk.demand(`auto-desk-${market}`));
  const cmdData = $derived(
    commandDesk.state.kind === 'ready' ? commandDesk.state.env.data : commandDesk.state.kind === 'error' ? (commandDesk.state.env?.data ?? null) : null,
  );
  /** 이 시장의 모의 계좌(서버 순서) — 계좌마다 자동매매 스위치 하나(실거래 계좌는 맨 위 실거래 계좌 줄에). */
  const switchIds = $derived(cmdData ? orderAccountsOf(cmdData, market, 'PAPER').map((o) => o.account_id) : []);
  /** 스위치가 없을 때의 짧은 말 + 서버 사유(툴팁) — 화면에는 사유 문장을 늘어놓지 않는다(정민님 10-26). */
  const switchBlank = $derived<{ text: string; tip: string | null } | null>(
    commandDesk.state.kind === 'off'
      ? { text: '자동매매 스위치 없음', tip: commandDesk.state.reason }
      : commandDesk.state.kind === 'error' && !cmdData
        ? { text: '자동매매 스위치 상태를 받지 못함', tip: commandDesk.state.error.message }
        : cmdData && !cmdData.configured
          ? { text: '자동매매 스위치 없음', tip: cmdData.blank_reason ?? '운영 명령 통로 미설정' }
          : cmdData
            ? { text: `${MARKET_WORD[market]} 모의 계좌 없음`, tip: cmdData.order_accounts_blank_reason ?? '배포가 이 시장의 모의 계좌를 선언하지 않음' }
            : null,
  );

  const topic = $derived(market === 'KR' ? desk.runtimeAutoKr : desk.runtimeAutoUs);
  /** 증권사가 적은 계좌(계좌 주제의 `broker_book`) — 없으면 null + 사유. `c` = 그 현금 · 총평가 블록. */
  const brokerBook = $derived.by(() => {
    const a = (market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs).env?.data ?? null;
    if (a === null) return { book: null, why: '계좌 주제를 받는 중' };
    return { book: a.broker_book, why: a.broker_book ? a.broker_book.cash_blank_reason : a.broker_book_blank_reason };
  });
  const c = $derived(brokerBook.book?.cash ?? null);
  const bk = $derived(brokerBook.book);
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

  // 요약 줄(맨 위) — 서버가 잰 거리 중 가장 가까운 손절 · 진입선을 고르기만 한다(summary.ts).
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

  /** 대기 · 관찰 수 — 서버가 센 전체(`*_focus.total_count`), 거름이 없으면 받은 행 수. 받은 행 · 거른 까닭은 툴팁. */
  const countOf = (rows: readonly unknown[] | null, focus: { applied: boolean; total_count: number } | null | undefined): number | null =>
    focus?.applied ? focus.total_count : (rows?.length ?? null);
  /** 날짜 `2026-10-26` → `10.26`. */
  const md = (date: string) => date.slice(5).replace('-', '.');

  // ── 폰 시트 셋(운용 · 오늘 판독 · 진행 단계) ──
  let opsOpen = $state(false);
  let readOpen = $state(false);
  let funnelOpen = $state(false);
  /** 시트에서 서랍을 열 때 — 시트를 닫고 연다(서랍이 시트 밑에 깔리지 않게). */
  function fromSheet(close: () => void, content: Parameters<typeof overlays.open>[1]) {
    close();
    overlays.open('drawer', content, { returnFocus: null });
  }
  /** 러너 한 줄(폰 운용 행의 회색 줄) — 가동 · 정지와 응답 나이, 모르면 안전 스냅샷 사유. */
  function runnerLine(runner: NonNullable<typeof safety>['runner'] | null): string {
    const alive = runner?.alive === true ? '러너 가동' : runner?.alive === false ? '러너 정지' : `러너 — ${headClause(safetyBlank(runner?.blank_reason)).head}`;
    const age = runner?.heartbeat_age_sec !== null && runner?.heartbeat_age_sec !== undefined ? ` · 응답 ${runner.heartbeat_age_sec}초 전` : '';
    return `${alive}${age}`;
  }
  const pct2 = (bp: number | null) => (bp === null ? null : `${(bp / 100).toFixed(2)}%`);

  /** 폰 [운용] 시트 줄 — 데스크 운용 상태 띠의 여섯 칸 + 가장 가까운 손절 · 진입선 + 원천 · 시장 미정 후보(값 · 사유는 서버 그대로). */
  function opsFacts(d: RuntimeAutoData, runner: NonNullable<typeof safety>['runner'] | null): Fact[] {
    const control = controlLine(d.control, d.account_blank_reason);
    const src = sourceLine(d.runtime_source);
    const life = runner?.source === 'RUST_RUNTIME' && runner.lifecycle_state ? say('lifecycle', runner.lifecycle_state, runner.lifecycle_state) : null;
    const facts: Fact[] = [
      fact('진입 제어', control.text, null, control.tip),
      fact('러너', runner?.alive === true ? `가동${life ? ` · ${life}` : ''}` : runner?.alive === false ? `정지${life ? ` · ${life}` : ''}` : null, safetyBlank(runner?.blank_reason)),
      fact('운용', `${say('mode', safety?.mode, headClause(safetyBlank(safety?.mode_blank_reason)).head)}${safety && orderCapabilityNote(safety).badge ? ` · ${orderCapabilityNote(safety).badge}` : ''}`),
      fact('주문 권한', runner?.broker_write_capable === false ? '없음' : runner?.broker_write_capable === true ? '있음' : null, safetyBlank(runner?.blank_reason)),
      fact(
        '러너 응답',
        runner?.heartbeat_age_sec !== null && runner?.heartbeat_age_sec !== undefined ? `${runner.heartbeat_age_sec}초 전` : null,
        safetyBlank(runner?.blank_reason),
        runner?.last_check_at ? `점검 ${kstStamp(runner.last_check_at, now.ms)}` : null,
      ),
      fact(
        '마지막 틱',
        d.runtime_source.as_of ? kstHm(d.runtime_source.as_of, now.ms) : '기록 없음',
        null,
        d.runtime_source.as_of ? `${kstStamp(d.runtime_source.as_of, now.ms)} (${ago(d.runtime_source.as_of, now.ms)}) — 장이 열려 있지 않으면 틱이 쉰다` : d.runtime_source.as_of_blank_reason,
      ),
    ];
    // 단계별 수는 맨 위 진행 단계(후보 장부) 한 곳 — 러너 레인 수는 그 시트의 '러너 레인' 묶음(같은 화면에 "후보" 수 정의 둘 금지, 11-01).
    if (stopNear) facts.push({ label: '가장 가까운 손절', value: `${stopNear.name} ${stopNear.text}` });
    if (entryNear) facts.push({ label: '가장 가까운 진입선', value: `${entryNear.name} ${entryNear.text}` });
    if (src.tone !== 'ok') facts.push({ label: '봇 기록', value: say('runtimeSource', d.runtime_source.status, d.runtime_source.status), hint: [src.text, src.tip].join(' · ') });
    if (d.unattributed.count > 0) facts.push({ label: '시장을 정하지 못한 후보', value: `${d.unattributed.count}건`, hint: d.unattributed.instruments.join(', ') });
    return facts;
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

      <!-- 진행 단계(맨 위 — DESK-1101 §5-4 정민님 "진행단계를 맨 위로") — 후보 장부가 센 단계별 종목 수(`counts.stages` — 브리핑 › 오늘 후보와
           같은 수 · 같은 이름, 아래 후보 표와 같은 답) → 보유(포트폴리오로). 러너 레인 기록 수(옛 깔때기)는 '단계별 자세히' 안에 그 기준 이름과 함께
           — 한 화면에 "후보" 수 정의가 셋이던 결함(11-01 화면 검수). D 등급 칸은 지움(정민님 10-26 — 등급은 A · B 만). -->
      <div class="z3">
        {#if viewport.narrow}
          {@const f = d.funnel}
          {@const held = d.positions ? heldCount(d.positions).split(' · ')[0] : null}
          <!-- 폰(10-27 폰 시안): 진행 단계 = 장부 단계 흐름(0 이 아닌 단계의 이름 위 · 수 아래, 끝은 보유 — 클레이), 누르면 단계 시트
               (장부 단계 수 전부 · 포트폴리오 · 러너 레인 기록 수 · 레인 · 끝난 후보). -->
          <PhoneHead title="진행 단계" aside={ledgerMeta?.text ?? null} />
          {#if ledger && ledger.session !== null}
            {@const L = ledger}
            {@const steps = BRIEF_STAGES.filter((s) => L.counts.stages[s] > 0)}
            <button type="button" class="ph-flow press" aria-label="진행 단계 자세히" onclick={() => (funnelOpen = true)}>
              {#each steps as s (s)}
                <span class="fs"><span class="fk">{say('ledgerStage', s)}</span><span class="fv tnum">{L.counts.stages[s].toLocaleString('ko-KR')}<span class="ar" aria-hidden="true">›</span></span></span>
              {/each}
              <span class="fs last"><span class="fk">보유</span><span class="fv tnum">{held ?? '—'}</span></span>
            </button>
            {#if steps.length === 0}<p class="ph-sub">모든 단계 0</p>{/if}
          {:else if ledger}
            <PhoneRow title="진행 단계" line="후보가 있는 세션 없음" label="진행 단계 자세히" onopen={() => (funnelOpen = true)} />
          {:else if feed.error}
            <PhoneRow title="진행 단계" line="후보 장부를 받지 못함" label="진행 단계 자세히" onopen={() => (funnelOpen = true)} />
          {:else}
            <SkLines lines={2} />
          {/if}
          <Sheet open={funnelOpen} onclose={() => (funnelOpen = false)} label="진행 단계">
            {#snippet head()}<div class="sh-head"><span class="sh-t">진행 단계</span>{#if ledgerMeta}<span class="sh-a">{ledgerMeta.text}</span>{/if}</div>{/snippet}
            <div class="psheet">
              {#if ledger && ledger.session !== null}
                {@const L = ledger}
                <FactList label="후보 진행 단계" facts={BRIEF_STAGES.map((s) => fact(say('ledgerStage', s), `${L.counts.stages[s].toLocaleString('ko-KR')}종목`))} />
              {:else if ledger}
                <p class="ph-sub" use:tip={ledger.session_blank_reason}>후보가 있는 세션 없음</p>
              {:else if feed.error}
                <p class="ph-sub" use:tip={feed.error.message}>후보 장부를 받지 못함</p>
              {/if}
              <a class="ps-btn" href={router.href(portfolioPath('paper'))} onclick={() => (funnelOpen = false)}>보유 {held ?? '—'} — 포트폴리오에서 보기 →</a>
              <h4 class="ps-h">러너 레인 <span class="ps-sub">레인 기록 수{f?.date ? ` · ${md(f.date)} 기준` : ''}</span></h4>
              {#if f}
                <FactList
                  label="러너 레인 단계"
                  facts={f.stages.map((s) =>
                    fact(
                      say('runnerFunnel', s.stage, s.stage),
                      s.count === null ? null : `${s.count} · ${s.basis === 'TODAY' ? '오늘' : '지금'}`,
                      s.blank_reason,
                      s.basis === 'TODAY' ? `시장 현지 ${f.date ?? '오늘'} 기준${f.rule ? ` · ${f.rule}` : ''}` : '지금 열린 것',
                    ),
                  )}
                />
              {:else}
                <Absent what="러너 레인" reason={d.candidates_blank_reason} {short} />
              {/if}
              {#if d.lanes}
                {@const all = stations(d.lanes)}
                <h4 class="ps-h">진행 중 레인 <span class="ps-sub">{d.lanes.open_total.toLocaleString('ko-KR')}건</span></h4>
                {#each all.filter((s) => !s.terminal) as s (s.key)}
                  <PhoneRow title={s.label} value="{s.count}건" label="{s.label} 레인 목록" onopen={() => fromSheet(() => (funnelOpen = false), { type: 'runtimeLane', market, lane: s.key })} />
                {/each}
                <h4 class="ps-h">끝난 후보 <span class="ps-sub">{d.lanes.closed_total.toLocaleString('ko-KR')}건</span></h4>
                {#each all.filter((s) => s.terminal) as s (s.key)}
                  <PhoneRow title={s.label} value="{s.count}건" label="{s.label} 목록" onopen={() => fromSheet(() => (funnelOpen = false), { type: 'runtimeLane', market, lane: s.key })} />
                {/each}
              {:else}
                <Absent what="레인" reason={d.candidates_blank_reason} {short} />
              {/if}
            </div>
          </Sheet>
        {:else}
        <Section dense id="{market}-z3" title="진행 단계" meta={ledgerMeta}>
          {#if ledger && ledger.session !== null}
            {@const L = ledger}
            {@const top = Math.max(1, ...BRIEF_STAGES.map((s) => L.counts.stages[s]), d.positions?.length ?? 0)}
            <ol class="fun" aria-label="후보 진행 단계 — 후보 장부 종목 수">
              {#each BRIEF_STAGES as s (s)}
                {@const n = L.counts.stages[s]}
                <li class="st">
                  <span class="lbl">{say('ledgerStage', s)}</span>
                  <span class="cnt tnum" class:hot={(s === 'SIGNAL' || s === 'ORDER') && n > 0}>{n.toLocaleString('ko-KR')}</span>
                  <span class="bar" aria-hidden="true"><i style:width="{Math.max(2, (n / top) * 100)}%"></i></span>
                  <span class="sm">종목</span>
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
            </ol>
          {:else if ledger}
            <p class="note" use:tip={ledger.session_blank_reason}>후보가 있는 세션 없음</p>
          {:else if feed.error}
            <p class="note" use:tip={feed.error.message}>후보 장부를 받지 못함</p>
          {:else}
            <SkLines lines={2} />
          {/if}
          <details class="fold">
            <summary use:tip={d.lanes ? `진행 중 ${d.lanes.open_total.toLocaleString('ko-KR')} · 끝난 후보 ${d.lanes.closed_total.toLocaleString('ko-KR')}` : null}>단계별 자세히</summary>
            <!-- 러너 레인 기록 수(옛 깔때기 — 러너 원천 `funnel`, 열린 것은 지금 · 주문 · 체결은 시장 현지 오늘). 장부의 종목 수와 기준이 달라 이름에 기준을 붙인다. -->
            <p class="fold-cap">러너 레인 기록 수{d.funnel?.date ? ` · ${md(d.funnel.date)} 기준` : ''}</p>
            {#if d.funnel}
              {@const f = d.funnel}
              {@const ftop = Math.max(1, ...f.stages.map((s) => s.count ?? 0))}
              <ol class="fun lanefun" aria-label="러너 레인 단계 — 레인 기록 수">
                {#each f.stages as s (s.stage)}
                  <li class="st" use:tip={s.blank_reason ?? (s.basis === 'TODAY' ? `시장 현지 ${f.date ?? '오늘'} 기준${f.rule ? ` · ${f.rule}` : ''}` : '지금 열린 것')}>
                    <span class="lbl"><Term domain="runnerFunnel" code={s.stage} /></span>
                    <span class="cnt tnum" class:muted={s.count === null}>{s.count ?? '—'}</span>
                    <span class="bar" aria-hidden="true"><i style:width="{Math.max(2, ((s.count ?? 0) / ftop) * 100)}%"></i></span>
                    <span class="sm">{s.count === null ? '값 없음' : s.basis === 'TODAY' ? '오늘' : '지금'}</span>
                  </li>
                {/each}
              </ol>
            {:else}
              <Absent what="러너 레인" reason={d.candidates_blank_reason} {short} />
            {/if}
          {#if d.lanes}
            {@const all = stations(d.lanes)}
            <ol class="line" aria-label="열린 레인(커널 순서)">
              {#each all.filter((s) => !s.terminal) as s (s.key)}
                <li>
                  <button type="button" class="station" class:empty={s.count === 0}
                    onclick={(e) => overlays.open('drawer', { type: 'runtimeLane', market, lane: s.key }, { returnFocus: e.currentTarget })}>
                    <span class="count tnum">{s.count}</span>
                    <span class="node" aria-hidden="true"></span>
                    <span class="name">{s.label}</span>
                  </button>
                </li>
              {/each}
            </ol>
            <div class="side">
              <span class="side-k">끝난 후보</span>
              {#each all.filter((s) => s.terminal) as s (s.key)}
                <button type="button" class="side-btn"
                  onclick={(e) => overlays.open('drawer', { type: 'runtimeLane', market, lane: s.key }, { returnFocus: e.currentTarget })}>
                  {s.label} <span class="tnum">{s.count}</span>
                </button>
              {/each}
            </div>
          {:else}
            <Absent what="레인" reason={d.candidates_blank_reason} {short} />
          {/if}
          </details>
        </Section>
        {/if}
      </div>

      {#if viewport.narrow}
        <!-- 폰 머리 — 진입 제어 · 러너(누르면 운용 시트: 띠 여섯 칸 · 원천), 가장 가까운 진입선 · 손절은 한 행씩. 단계 수는 위 진행 단계 한 곳. -->
        <div class="ph-top">
          <PhoneRow title={control.text} line={runnerLine(runner)} label="{MARKET_WORD[market]} 운용 상태 자세히" onopen={() => (opsOpen = true)} />
          {#if entryNear}<PhoneRow title={entryNear.name} line="가장 가까운 진입선" value={entryNear.value} note={entryNear.label} />{/if}
          {#if stopNear}<PhoneRow title={stopNear.name} line="가장 가까운 손절" lineTone={stopNear.near ? 'accent' : 'plain'} value={stopNear.value} note={stopNear.label} />{/if}
        </div>
        {#if src.tone !== 'ok'}
          <p class="source tone-{src.tone}" use:tip={[src.text, src.tip].join(' · ')}><span class="dot" aria-hidden="true"></span>{MARKET_WORD[market]} 봇 기록 {say('runtimeSource', d.runtime_source.status, d.runtime_source.status)}</p>
        {/if}
        <div class="cmds ph-cmds" aria-label="자동매매 스위치">
          {#each switchIds as id (id)}<AutoSwitch accountId={id} />{:else}{#if switchBlank}<p class="note" use:tip={switchBlank.tip}>{switchBlank.text}</p>{/if}{/each}
        </div>
        <Sheet open={opsOpen} onclose={() => (opsOpen = false)} label="{MARKET_WORD[market]} 운용 상태">
          {#snippet head()}<div class="sh-head"><span class="sh-t">{MARKET_WORD[market]} 운용 상태</span></div>{/snippet}
          <div class="psheet">
            <FactList facts={opsFacts(d, runner)} label="{MARKET_WORD[market]} 운용 상태" />
            <button type="button" class="ps-btn" onclick={() => fromSheet(() => (opsOpen = false), { type: 'safety' })}>운용 상태 자세히 →</button>
          </div>
        </Sheet>
      {:else}
      <!-- 요약(맨 위) — 그 시장의 결론 한 줄: 진입 제어 · 가장 가까운 손절 · 가장 가까운 진입선(서버 거리). 단계 수는 바로 위 진행 단계 한 곳
           (러너 레인 수 "봇 후보 · 진입 신호 · 주문 대기" 를 여기 다시 적어 "후보" 수가 둘이던 것을 지움, 11-01). -->
      <p class="summary">
        <span class="tone-{control.tone}" use:tip={control.tip}>{MARKET_WORD[market]} {control.text}</span>
        {#if stopNear}<span class="sep" aria-hidden="true">·</span><span class:warn={stopNear.near}>{stopNear.name} {stopNear.text}</span>{/if}
        {#if entryNear}<span class="sep" aria-hidden="true">·</span><span>{entryNear.name} {entryNear.text}</span>{/if}
      </p>
      {#if src.tone !== 'ok'}
        <p class="source tone-{src.tone}" use:tip={[src.text, src.tip].join(' · ')}><span class="dot" aria-hidden="true"></span>{MARKET_WORD[market]} 봇 기록 {say('runtimeSource', d.runtime_source.status, d.runtime_source.status)}</p>
      {/if}
      {#if d.unattributed.count > 0}
        <p class="note" use:tip={d.unattributed.instruments.join(', ')}>시장을 정하지 못한 후보 {d.unattributed.count}건</p>
      {/if}
      {/if}

      <div class="grid">
        {#if !viewport.narrow}
        <!-- Z1 운용 상태 띠 — 누르면 운용 상태 서랍, 명령 단추는 오른쪽(폰은 맨 위 행 · [운용] 시트) -->
        <section class="z1" aria-label="운용 상태">
          <button type="button" class="band" onclick={(e) => overlays.open('drawer', { type: 'safety' }, { returnFocus: e.currentTarget })}>
            <span class="cell"><span class="lamp tone-{runnerTone(runner?.alive)}" aria-hidden="true"></span><span class="k">러너</span>
              <span class="v" use:tip={runner?.blank_reason ?? null}>
                {runner?.alive === true ? '가동' : runner?.alive === false ? '정지' : safetyBlank(runner?.blank_reason)}{#if runner?.source === 'RUST_RUNTIME' && runner.lifecycle_state} · <Term domain="lifecycle" code={runner.lifecycle_state} />{/if}
              </span>
            </span>
            <span class="cell"><span class="lamp tone-{control.tone}" aria-hidden="true"></span><span class="k">진입 제어</span><span class="v" use:tip={control.tip}>{control.text}</span></span>
            <span class="cell"><span class="lamp tone-pt" aria-hidden="true"></span><span class="k">운용</span><span class="v">{say('mode', safety?.mode, safetyBlank(safety?.mode_blank_reason))}{safety && orderCapabilityNote(safety).badge ? ` · ${orderCapabilityNote(safety).badge}` : ''}</span></span>
            <span class="cell"><span class="k">주문 권한</span><span class="v">{runner?.broker_write_capable === false ? '없음' : runner?.broker_write_capable === true ? '있음' : safetyBlank(runner?.blank_reason)}</span></span>
            <span class="cell"><span class="lamp tone-live" aria-hidden="true"></span><span class="k">러너 응답</span><span class="v tnum" use:tip={runner?.last_check_at ? `점검 ${kstStamp(runner.last_check_at, now.ms)}` : null}>{runner?.heartbeat_age_sec !== null && runner?.heartbeat_age_sec !== undefined ? `${runner.heartbeat_age_sec}초 전` : safetyBlank(runner?.blank_reason)}</span></span>
            <!-- 러너 틱 시각(장 밖에는 틱이 쉰다 — "1시간 전"은 고장처럼 읽혀 시각으로, 정민님 10-26). 살아 있음은 옆 '러너 응답'. -->
            <span class="cell"><span class="k">마지막 틱</span><span class="v tnum" use:tip={d.runtime_source.as_of ? `${kstStamp(d.runtime_source.as_of, now.ms)} (${ago(d.runtime_source.as_of, now.ms)}) — 장이 열려 있지 않으면 틱이 쉰다` : d.runtime_source.as_of_blank_reason}>{d.runtime_source.as_of ? kstHm(d.runtime_source.as_of, now.ms) : '기록 없음'}</span></span>
          </button>
          <div class="cmds" aria-label="자동매매 스위치">
            {#each switchIds as id (id)}<AutoSwitch accountId={id} />{:else}{#if switchBlank}<p class="note" use:tip={switchBlank.tip}>{switchBlank.text}</p>{/if}{/each}
          </div>
        </section>
        {/if}

        <!-- Z2 오늘 판독줄 + 위험 예산 -->
        <section class="z2" aria-label="오늘 판독">
          {#if d.account && viewport.narrow}
            {@const a = d.account}
            {@const tr = d.pnl?.realized_today ?? null}
            {@const cum = d.pnl?.realized_since_opening ?? null}
            {@const v = d.valuation}
            {@const nWait = countOf(d.waiting, d.waiting_focus)}
            {@const nObs = countOf(d.observing, d.observing_focus)}
            {@const rb = d.risk_budget}
            {@const realized = tr && tr.amount !== null ? moneyText(tr.amount, d.pnl?.currency ?? a.currency) : null}
            {@const rdir = decimalDirection(tr?.amount ?? null)}
            {@const cdir = decimalDirection(cum?.amount ?? null)}
            <!-- 폰(10-27 폰 시안): 오늘 판독 = 숫자 칸 한 줄(오늘 실현 · 총평가금액 · 위험 예산 사용) + 아래 한 줄(매도 · 보유 · 대기),
                 칸을 누르면 판독 시트(다섯 칸 전부 + 위험 예산 막대). -->
            <div class="ph-rows">
              <PhoneHead title="오늘" aside={MARKET_WORD[market]} />
              <PhoneStats
                label="오늘 판독"
                stats={[
                  { label: tr?.label ?? '오늘 실현', value: realized, tone: rdir === 'up' || rdir === 'down' ? rdir : null, why: headClause(tr?.blank_reason ?? d.pnl_blank_reason ?? '값 없음').head, onopen: () => (readOpen = true) },
                  { label: '총평가금액', value: c?.total_eval ? moneyText(c.total_eval, bk?.currency ?? a.currency) : null, why: c?.total_eval === null ? '증권사가 비워 둠' : '값 없음', onopen: () => (readOpen = true) },
                  { label: '위험 예산 사용', value: rb ? (pct2(rb.used_bp) ?? null) : null, why: rb ? '값 없음' : '예산 없음', onopen: () => (readOpen = true) },
                ]}
              />
              <p class="ph-sub">{[tr && tr.sells !== null ? `매도 ${tr.sells}건` : null, `보유 ${heldCount(d.positions)}`, nWait !== null ? `대기 ${nWait.toLocaleString('ko-KR')}` : null, c?.orderable_cash ? `주문가능 ${moneyText(c.orderable_cash, bk?.currency ?? a.currency)}` : null].filter(Boolean).join(' · ')}</p>
            </div>
            <Sheet open={readOpen} onclose={() => (readOpen = false)} label="오늘 판독">
              {#snippet head()}<div class="sh-head"><span class="sh-t">오늘 판독</span></div>{/snippet}
              <div class="psheet">
                <FactList
                  label="오늘 판독"
                  facts={[
                    fact(tr?.label ?? '오늘 실현', realized, tr?.blank_reason ?? d.pnl_blank_reason, null, rdir === 'up' || rdir === 'down' ? rdir : null),
                    ...(tr && tr.sells !== null ? [fact('오늘 매도', `${tr.sells}건`)] : []),
                    fact(cum?.label ?? '누적 실현', cum && cum.amount !== null ? moneyText(cum.amount, d.pnl?.currency ?? a.currency) : null, cum?.blank_reason ?? d.pnl_blank_reason, null, cdir === 'up' || cdir === 'down' ? cdir : null),
                    fact('보유', heldCount(d.positions), null, '실보유가 아닌 열린 로트(진입 대기 · 진입 매수 결과 미확인 — 서버 held)는 보유에서 따로 센다'),
                    ...(v?.book_at_cost ? [fact('보유 원가', moneyText(v.book_at_cost, a.currency))] : []),
                    fact('대기', nWait === null ? null : nWait.toLocaleString('ko-KR'), focusLine(d.waiting_focus), focusLine(d.waiting_focus)),
                    ...(nObs ? [fact('관찰', nObs.toLocaleString('ko-KR'), null, focusLine(d.observing_focus))] : []),
                    fact('오늘 체결', d.today?.fills ? fillsTodayText(d.today.fills) : null, d.today?.fills_blank_reason),
                    fact('총평가금액', c?.total_eval ? moneyText(c.total_eval, bk?.currency ?? a.currency) : null, c ? (c.total_eval === null ? reasonText(c.total_eval_blank_reason) : c.usable_now ? null : reasonText(c.blank_reason)) : reasonText(brokerBook.why), '증권사 잔고의 총평가금액 — 증권사가 계산한 계좌 전체'),
                    ...(c && c.total_eval && !c.usable_now ? [fact('총평가금액 상태', null, reasonText(c.blank_reason))] : []),
                    ...(c && c.total_eval && c.total_eval_provisional_reason ? [fact('총평가금액 상태', '정산 전 잠정', null, c.total_eval_provisional_reason)] : []),
                    ...(c?.orderable_cash ? [fact('주문가능', moneyText(c.orderable_cash, bk?.currency ?? a.currency))] : []),
                  ]}
                />
                <h4 class="ps-h">위험 예산</h4>
                <RiskBudgetBar budget={d.risk_budget} compact blank={d.runtime_source.blank_reason ?? d.account_blank_reason} />
              </div>
            </Sheet>
          {:else if d.account}
            {@const a = d.account}
            {@const tr = d.pnl?.realized_today ?? null}
            {@const cum = d.pnl?.realized_since_opening ?? null}
            {@const cur = d.pnl?.currency ?? a.currency}
            {@const v = d.valuation}
            {@const nWait = countOf(d.waiting, d.waiting_focus)}
            {@const nObs = countOf(d.observing, d.observing_focus)}
            <dl class="readout">
              <div>
                <dt>{tr?.label ?? '오늘 실현'}</dt>
                <dd class="tnum dir-{decimalDirection(tr?.amount ?? null)}" use:tip={tr?.blank_reason ?? d.pnl_blank_reason}>{tr && tr.amount !== null ? moneyText(tr.amount, cur) : '—'}</dd>
                <dd class="s tnum">{tr && tr.sells !== null ? `매도 ${tr.sells}건` : ''}</dd>
              </div>
              <div>
                <dt>{cum?.label ?? '누적 실현'}</dt>
                <dd class="tnum dir-{decimalDirection(cum?.amount ?? null)}" use:tip={cum?.blank_reason ?? d.pnl_blank_reason}>{cum && cum.amount !== null ? moneyText(cum.amount, cur) : '—'}</dd>
                <dd class="s tnum">{cum && cum.sells !== null ? `매도 ${cum.sells}건` : ''}</dd>
              </div>
              <div>
                <dt>보유</dt>
                <dd class="tnum" use:tip={'실보유가 아닌 열린 로트(진입 대기 · 진입 매수 결과 미확인 — 서버 held)는 보유에서 따로 센다'}>{heldCount(d.positions)}</dd>
                <dd class="s tnum">{v?.book_at_cost ? moneyText(v.book_at_cost, a.currency) : ''}</dd>
              </div>
              <div>
                <dt use:tip={'진입선이 정해져 진입을 기다리는 후보 · 아래는 셋업을 지켜보는 관찰 후보'}>대기</dt>
                <dd class="tnum" use:tip={focusLine(d.waiting_focus)}>{nWait === null ? '—' : nWait.toLocaleString('ko-KR')}</dd>
                <dd class="s tnum" use:tip={focusLine(d.observing_focus)}>{nObs ? `관찰 ${nObs.toLocaleString('ko-KR')}` : ''}</dd>
              </div>
              <div>
                <dt>체결</dt>
                <dd class="tnum" use:tip={d.today?.fills_blank_reason ?? null}>{d.today?.fills ? fillsTodayText(d.today.fills) : '—'}</dd>
                <dd class="s tnum">오늘</dd>
              </div>
              <div>
                <!-- 계좌 = 증권사 그대로(FIX-1025 E5) — 러너 NAV 대신 증권사 잔고의 총평가금액. -->
                <dt use:tip={'증권사 잔고의 총평가금액 — 증권사가 계산한 계좌 전체'}>총평가금액</dt>
                <dd class="tnum" class:stale={c !== null && !c.usable_now} use:tip={c ? (c.total_eval === null ? reasonText(c.total_eval_blank_reason) : c.usable_now ? c.total_eval_provisional_reason : reasonText(c.blank_reason)) : reasonText(brokerBook.why)}>{c?.total_eval ? moneyText(c.total_eval, bk?.currency ?? a.currency) : '—'}</dd>
                <dd class="s tnum">{c?.orderable_cash ? `주문가능 ${moneyText(c.orderable_cash, bk?.currency ?? a.currency)}` : ''}</dd>
              </div>
            </dl>
            <div class="risk"><RiskBudgetBar budget={d.risk_budget} compact blank={d.runtime_source.blank_reason ?? d.account_blank_reason} /></div>
          {:else}
            <Absent what="기본(모의) 계좌" reason={d.account_blank_reason} {short} />
          {/if}
        </section>



        {#if board}
          <!-- 후보(AI 최종 선정 — CandidatesTab, 후보 장부 `ui.ai_selection.v1` — 진행 단계 머리와 같은 답 `feed`) -->
          <div class="zb-board">{@render board(feed)}</div>
        {/if}

      </div>

      {/if}
    {/snippet}
  </TopicBody>
  <!-- 러너 원천을 못 받는 동안에도 후보 표(AI 선정 — 다른 원천)는 보인다. -->
  {#if board && !topic.env}{@render board(feed)}{/if}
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

  /* 배치(DESK-1101 §5-4): 진행 단계(판 맨 위, 격자 밖) → 운용 상태 → 후보 → 오늘 판독. 섹터 · 보유는 포트폴리오(§5-10). */
  .z1,
  .z2,
  .zb-board {
    grid-column: span 12;
  }

  .z1 {
    order: 1;
  }
  .zb-board {
    order: 2;
    min-width: 0;
  }
  .z2 {
    order: 3;
  }

  .z3 {
    min-width: 0;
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

  /* 진입 신호 · 주문이 있을 때만 강조색(브리핑 › 오늘 후보와 같은 규칙). */
  .st .cnt.hot {
    color: var(--pt);
  }

  /* 단계별 자세히 안의 러너 레인 수 — 기준 이름 한 줄 + 작은 수(맨 위 장부 수보다 낮은 위계). */
  .fold-cap {
    margin: 8px 0 2px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lanefun .cnt {
    font-size: 19px;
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

  .side-btn {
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

  .side-btn:hover {
    color: var(--ink);
    border-bottom-color: var(--line2);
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

  .bar {
    display: block;
    height: 100%;
    background: var(--ink2);
    border-radius: 2px;
    transition: background var(--dur-hover) var(--ease);
  }

  /* ── 폰(≤760, 10-27 폰 시안): 머리 행 몇 개 · 오늘 = 숫자 칸 한 줄 · 진행 단계 = 단계 흐름 + 시트. 띠 · 판독 칸 · 노선도는 폰에서
     그리지 않는다(마크업 분기). ── */
  @media (max-width: 760px) {
    .grid {
      gap: 16px;
    }

    .ph-top,
    .ph-rows {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      min-width: 0;
    }

    .ph-sub {
      margin: 6px 0 0;
      font-size: 12px;
      color: var(--ink3);
    }

    .ph-flow {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 10px 4px;
      width: 100%;
      padding: 10px 0 12px;
      border: 0;
      border-top: 1px solid var(--line);
      border-bottom: 1px solid var(--line);
      background: none;
      color: var(--ink);
      font: inherit;
      text-align: left;
      cursor: pointer;
    }

    .fs {
      display: flex;
      flex-direction: column;
      gap: 3px;
      min-width: 0;
    }

    .fk {
      font-size: 12px;
      color: var(--ink3);
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
    }

    .fv {
      font-size: 19px;
      font-weight: 600;
      white-space: nowrap;
    }

    .fs.last .fv {
      color: var(--pt-ink);
    }

    .ar {
      margin-left: 4px;
      font-weight: 400;
      color: var(--ink3);
    }

    .ph-cmds {
      margin-left: 0;
    }

    .ph-cmds .note,
    .note {
      font-size: var(--fs-13);
    }

    .source {
      font-size: var(--fs-13);
    }

    .sh-head {
      display: flex;
      align-items: baseline;
      gap: 8px;
      width: 100%;
      min-width: 0;
    }

    .sh-t {
      min-width: 0;
      font-size: 19px;
      font-weight: 600;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .sh-a {
      flex: none;
      font-size: 13px;
      color: var(--ink3);
    }

    .psheet {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 4px;
      padding: 0 16px 20px;
    }

    .ps-h {
      margin: 16px 0 4px;
      font-size: var(--fs-16);
      font-weight: 600;
      color: var(--ink);
    }

    .ps-sub {
      margin-left: 6px;
      font-size: 13px;
      font-weight: 400;
      color: var(--ink3);
    }

    .ps-btn {
      display: flex;
      align-items: center;
      min-height: 48px;
      padding: 0;
      font-size: var(--fs-15);
      color: var(--ink);
      text-align: left;
      text-decoration: none;
      background: none;
      border: 0;
      border-top: 1px solid var(--line);
      cursor: pointer;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .station,
    .bar {
      transition: none;
    }
  }
</style>
