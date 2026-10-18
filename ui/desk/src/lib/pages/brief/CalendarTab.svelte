<script lang="ts">
  /**
   * 캘린더·매크로(§5.1 · §15) — 위: 월 달력(일요일 시작 · 날짜마다 건수 · 오늘 표시 · 달 넘기기, 2026-09-24 대표님 "일정은 날짜
   * 카드가 아니라 달력으로" — 누르면 그 날 목록), 아래: 그 날의 시각순 목록(서버 순서). 보이는 달 밖 행은 "이 달 밖 〈n〉건" +
   * [전체 목록]으로 닿는다(지난 발표의 결과·해석까지 — §15 화면 규칙(검수 반영)).
   * 필터 = 시장(머리줄) · 실적만. 중요도 = 일정 해석 생산자의 선언 규칙 값(§24 — 행 제목 옆 칩), 한 행도 없으면 계약 공백 칸.
   * 행을 누르면 P-06.
   * 미장 지표는 설문 예상(survey_consensus)과 모델 예측(model_nowcast)을 다른 칸으로.
   * 오늘 보드 달력 팝오버의 [자세히 보기]로 오면(calendarFocus) 그 날짜의 달·날을 골라 둔다.
   * 목록 거르개 [전체 · 보유 · 후보 · 워치 · 관심](DESK-1018 §3.6) = 서버 인자 `lists=` — 소속은 서버가 정하고 거른 행을 돌려준다
   * (`data/calendarLists.ts`). 화면은 받은 행을 그리고, 준비 안 된 목록은 서버 문장 그대로("세 목록이 생기면 켜짐") 보인다.
   * 보유를 고르면 보유 종목 배당락(ui.runtime_holding_events.v1 배당락 축)을 목록 위에 함께. 보유 실적 D-1·D-0 은 알림 ②(따로 울리지 않음).
   */
  import { untrack } from 'svelte';
  import { desk, requestRuntime } from '../../data/client.svelte';
  import type { CalendarRow } from '../../data/briefing';
  import { fetchListedCalendar, type CalendarList, type ListedCalendar } from '../../data/calendarLists';
  import type { ExDividendAxis } from '../../data/holdingEvents';
  import Segmented from '../../widgets/Segmented.svelte';
  import { currentError } from '../../data/protocol';
  import { now } from '../../now.svelte';
  import type { BriefMarket } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkTable from '../../widgets/skeleton/SkTable.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import ToggleChip from '../../widgets/ToggleChip.svelte';
  import { say } from '../../glossary';
  import { calendarInterp, calendarTitle, kstHm, withUnit } from './calendar';
  import { calendarFocus } from './calendarFocus.svelte';
  import { monthDiff } from './month';
  import MacroPanel from './MacroPanel.svelte';
  import Region from './Region.svelte';
  import RowDefects from './RowDefects.svelte';
  import TopicBody from './TopicBody.svelte';
  import { byMarket, dayLabel, generatedLine, monthDates, monthGrid, outsideDays, shiftMonth, sourcesLine, WEEKDAYS } from './view';

  let { market }: { market: BriefMarket } = $props();

  let earningsOnly = $state(false);
  let showAll = $state(false);
  let picked = $state<string | null>(null);

  const LIST_ROWS = 10;
  /** 보고 있는 달을 오늘 달에서 몇 달 옮겼나. */
  let monthShift = $state(0);
  const COLUMNS = [
    { label: '시각(KST)', width: '84px' },
    { label: '시장', width: '56px' },
    { label: '지표·실적', width: '200px' },
    { label: '예상(설문)', width: '96px', align: 'end' as const },
    { label: '모델 예측', width: '84px', align: 'end' as const },
    { label: '발표', width: '84px', align: 'end' as const },
    { label: '이전(수정)', width: '104px', align: 'end' as const },
    { label: '해석' },
    { label: '반응', width: '64px', align: 'end' as const },
  ];
  /** 전체 목록은 날짜가 섞이므로 첫 칸 = 날짜·시각. */
  const ALL_COLUMNS = [{ label: '날짜·시각(KST)', width: '132px' }, ...COLUMNS.slice(1)];

  /** §8 패리티 "매크로 일정 [PARITY] 깊이 차이 표기" — 시장별 일정 출처의 깊이. */
  const DEPTH: Record<'KR' | 'US', string> = {
    KR: '국장 — 통계청 보도계획 기준',
    US: '미장 — 컨센서스·nowcast 포함',
  };
  const depth = $derived(DEPTH[market]);

  const topic = $derived(desk.calendar);

  // ── 목록 거르개(서버 인자 lists=) ──
  type ListPick = 'ALL' | CalendarList;
  const LIST_OPTIONS: { id: ListPick; label: string }[] = [
    { id: 'ALL', label: '전체' },
    { id: 'HELD', label: '보유' },
    { id: 'CANDIDATE', label: '후보' },
    { id: 'WATCH', label: '워치' },
    { id: 'INTEREST', label: '관심' },
  ];
  const LIST_WORD: Record<CalendarList, string> = { HELD: '보유', CANDIDATE: '후보', WATCH: '워치', INTEREST: '관심' };
  let listPick = $state<ListPick>('ALL');
  let listed = $state.raw<ListedCalendar | null>(null);
  let listError = $state<string | null>(null);
  let listSeq = 0;
  // 고른 목록 · 새로 게시된 달력(snapshot) 이 바뀌면 서버에 다시 묻는다.
  $effect(() => {
    const pick = listPick;
    void topic.env?.snapshot_id;
    if (pick === 'ALL') return;
    const mine = ++listSeq;
    untrack(() => (listError = null));
    void fetchListedCalendar([pick]).then((got) => {
      if (mine !== listSeq) return;
      if (got.ok) {
        listed = got.value;
        listError = null;
      } else {
        listError = `${got.error.message}${got.error.status ? ` (HTTP ${got.error.status})` : ''}`;
      }
    });
  });
  /** 지금 고른 목록의 서버 답(다른 목록의 지난 답은 쓰지 않음). */
  const listedNow = $derived(listPick !== 'ALL' && listed?.lists?.filter?.asked.includes(listPick) ? listed : null);
  /** 고른 목록이 서버에서 준비되지 않았으면 그 문장(후보 · 워치 = T1.3b 전, 관심 = 원장 읽기 실패). */
  const listGap = $derived(listedNow?.lists?.filter?.unavailable.find((u) => u.list === listPick) ?? null);
  /** 목록 소속을 아직 싣지 않은 서버(이전 판) — 거를 수 없다고 말한다. */
  const listUnsupported = $derived(listPick !== 'ALL' && listed !== null && listed.lists === null);

  // 보유를 고르면 보유 종목 배당락(서버 보유 일정의 배당락 축 — 달력 행이 아님).
  let exDiv = $state.raw<{ market: string; axis: ExDividendAxis } | null>(null);
  let exDivError = $state<string | null>(null);
  $effect(() => {
    if (listPick !== 'HELD') return;
    const m = market;
    void topic.env?.snapshot_id;
    void requestRuntime({ kind: 'holdingEvents', market: m }).then((outcome) => {
      if (outcome.kind === 'error') {
        exDivError = outcome.error.message;
        return;
      }
      if (outcome.env.schema === 'ui.runtime_holding_events.v1') {
        exDiv = { market: m, axis: outcome.env.data.axes.ex_dividend };
        exDivError = null;
      }
    });
  });
  const exDivNow = $derived(listPick === 'HELD' && exDiv?.market === market ? exDiv.axis : null);
  /** 서버가 말한 목록 거르개의 빈 곳(배당락 = 보유만) — 보유가 아닐 때 한 줄. */
  const listGaps = $derived((listedNow?.lists?.gaps ?? []).filter((g) => !(listPick === 'HELD' && g.code === 'EX_DIVIDEND_HELD_ONLY')));

  /** 달력 머리 = 원천 구획 상태(§15 state), 원천 절이 없으면 봉투 생성 시각. */
  const line = $derived.by(() => {
    const env = topic.env;
    if (!env) return null;
    return env.data.source_states.length ? sourcesLine(env.data.source_states, now.ms) : generatedLine(env.generated_at, now.ms);
  });
  const failed = $derived(topic.env === null && currentError(topic) !== null);
  const today = $derived(topic.env?.data.today_kst ?? null);
  /** 보이는 달 = 오늘 달 + 옮긴 만큼(오늘을 모르면 null — 격자 자리만 둔다). */
  const month = $derived(today ? shiftMonth(today.slice(0, 7), monthShift) : null);
  const days = $derived(month ? monthDates(month) : []);
  const grid = $derived(month ? monthGrid(month) : Array.from({ length: 35 }, () => null));
  const monthTitle = $derived(month ? `${month.slice(0, 4)}년 ${Number(month.slice(5, 7))}월` : '달력');
  const scoped = $derived.by(() => {
    const base = listPick === 'ALL' ? (topic.env?.data.rows ?? []) : (listedNow?.env.data.rows ?? []);
    const rows = byMarket(base, market);
    return earningsOnly ? rows.filter((r) => r.kind === 'EARNINGS') : rows;
  });
  /** 날짜 → 건수 · 시장별 건수(툴팁) · 칸에 보일 앞 두 이름(서버 순서, 2026-10-11 승인 — 칸에 건수만 있어 무엇인지 안 보이던 것). */
  const perDay = $derived.by(() => {
    const map = new Map<string, { n: number; markets: Map<string, number>; names: { text: string; kind: string }[] }>();
    for (const r of scoped) {
      if (r.date === null) continue;
      const e = map.get(r.date) ?? { n: 0, markets: new Map<string, number>(), names: [] };
      e.n += 1;
      if (e.names.length < 2) e.names.push({ text: calendarTitle(r), kind: r.kind });
      e.markets.set(r.market, (e.markets.get(r.market) ?? 0) + 1);
      map.set(r.date, e);
    }
    return map;
  });
  const outside = $derived(outsideDays(scoped, days));

  // 보드 달력에서 넘어온 날짜 — 서버 오늘(today_kst)을 안 뒤에 한 번 쓰고 비운다.
  $effect(() => {
    const focus = calendarFocus.day;
    const t = today;
    if (!focus || !t) return;
    untrack(() => {
      monthShift = monthDiff(t.slice(0, 7), focus.slice(0, 7));
      picked = focus;
      showAll = false;
      calendarFocus.day = null;
    });
  });
  const day = $derived(picked !== null && days.includes(picked) ? picked : today);
  // 날짜를 고르지 않았으면 오늘부터 7일(2026-10-11 승인 — 휴장일엔 목록이 비던 것). 고르면 그 날만.
  const WEEK = 7;
  const weekEnd = $derived(today ? addDays(today, WEEK - 1) : null);
  const week = $derived(!showAll && picked === null && today !== null);
  const list = $derived(
    showAll ? scoped : week && weekEnd ? scoped.filter((r) => r.date !== null && r.date >= (today as string) && r.date <= weekEnd) : day ? scoped.filter((r) => r.date === day) : [],
  );
  const columns = $derived(showAll || week ? ALL_COLUMNS : COLUMNS);

  /** "YYYY-MM-DD" + n일(달력 날짜 계산 — 시간대 없음). */
  function addDays(date: string, n: number): string {
    const d = new Date(`${date}T00:00:00Z`);
    d.setUTCDate(d.getUTCDate() + n);
    return d.toISOString().slice(0, 10);
  }
  /** 중요도를 실은 행이 하나라도 있나(없으면 계약 공백 칸을 그대로). */
  const hasImportance = $derived((topic.env?.data.rows ?? []).some((r) => r.importance !== null));

  const v = (x: unknown, unit: unknown) => withUnit(x, unit) ?? '—';

  function previous(r: CalendarRow): string {
    if (!r.previous) return '—';
    const base = v(r.previous.value, r.unit);
    return r.previous.revised !== null && r.previous.revised !== undefined ? `${base} (수정 ${v(r.previous.revised, r.unit)})` : base;
  }

  function open(r: CalendarRow) {
    overlays.open('modal', { type: 'event', source: 'calendar', id: r.id });
  }

  function pickDay(d: string) {
    picked = d;
    showAll = false;
  }

  function dayTip(d: string): string {
    const e = perDay.get(d);
    if (!e) return `${dayLabel(d)} · 0건`;
    return `${dayLabel(d)} · ${e.n}건 — ${[...e.markets].map(([m, n]) => `${m} ${n}`).join(' · ')}`;
  }

</script>

<!-- DESK-1018 §3.5 C5 — 매크로 패널은 캘린더 위 구획(UI.md §3 "지수·선물·환율·변동성 = 브리핑"). -->
<MacroPanel />

<div class="cal">
  <section aria-labelledby="cal-month" class="month">
    <header class="mh">
      <h2 id="cal-month" class="mt">{monthTitle}</h2>
      <div class="nav" role="group" aria-label="달 옮기기">
        <button type="button" aria-label="이전 달" disabled={!month} onclick={() => (monthShift -= 1)}>‹</button>
        <button type="button" class="now" disabled={!month || monthShift === 0} onclick={() => (monthShift = 0)}>이번 달</button>
        <button type="button" aria-label="다음 달" disabled={!month} onclick={() => (monthShift += 1)}>›</button>
      </div>
      {#if line}<span class="gen tone-{line.tone}" use:tip={line.tip}>{line.text}</span>{/if}
    </header>
    <div class="grid" role="group" aria-label="{monthTitle} 날짜별 일정 수">
      {#each WEEKDAYS as w, i (w)}<span class="wd" class:sun={i === 0} class:sat={i === 6}>{w}</span>{/each}
      {#each grid as d, i (i)}
        {#if d}
          {@const e = perDay.get(d)}
          <button
            type="button"
            class="cell"
            class:today={d === today}
            class:sel={!showAll && d === day}
            class:past={today !== null && d < today}
            class:none={!e}
            aria-pressed={!showAll && d === day}
            aria-label={dayTip(d)}
            use:tip={dayTip(d)}
            onclick={() => pickDay(d)}
          >
            <span class="num tnum">{Number(d.slice(8, 10))}</span>
            {#if d === today}<span class="tag">오늘</span>{/if}
            {#if e}
              <span class="names">
                {#each e.names as nm, j (j)}<span class="nm"><span class="kd k-{nm.kind === 'EARNINGS' ? 'earnings' : 'macro'}" aria-hidden="true"></span>{nm.text}</span>{/each}
                {#if e.n > e.names.length}<span class="cnt tnum">외 {e.n - e.names.length}</span>{/if}
              </span>
            {/if}
          </button>
        {:else if failed || month}
          <span class="cell blank" aria-hidden="true"></span>
        {:else}
          <span class="cell blank" aria-hidden="true"><Skeleton width="18px" height="12px" /></span>
        {/if}
      {/each}
    </div>
  </section>

  <div class="bar">
    <Segmented label="목록" options={LIST_OPTIONS} value={listPick} onchange={(id) => (listPick = id as ListPick)} />
    <div class="filters" role="group" aria-label="일정 필터">
      <ToggleChip label="실적만" pressed={earningsOnly} ontoggle={() => (earningsOnly = !earningsOnly)} />
      <ToggleChip label="전체 목록" pressed={showAll} ontoggle={() => (showAll = !showAll)} />
      <span class="out tnum">{#if topic.env}{week ? `오늘부터 7일 ${list.length}건 · ` : picked !== null && !showAll ? `${picked} ${list.length}건 · ` : ''}이 달 밖 {outside}건{/if}</span>
    </div>
    {#if !hasImportance}<ContractGap field="중요도" reason="생산자 중요도 미제공" compact />{/if}
    <p class="note">{depth}</p>
  </div>

  {#if listPick !== 'ALL'}
    <!-- 목록 거르개 — 서버가 거른 결과와 그 목록의 상태(문장은 서버 그대로). -->
    <div class="lists">
      {#if listGap}
        <p class="lgap">{LIST_WORD[listGap.list]} — {listGap.blank_reason ?? '서버가 이 목록을 준비하지 못함'}<span class="dim"> · 종목 없는 시장 전체 일정만 남김</span></p>
      {:else if listUnsupported}
        <p class="lgap">목록 거르개 — 이 서버 판은 달력에 목록 소속을 싣지 않음(서버 갱신 뒤 켜짐)</p>
      {:else if listedNow?.lists?.filter}
        {@const f = listedNow.lists.filter}
        <p class="lcount tnum">{LIST_WORD[listPick]} 종목 일정 {f.kept}건 · 시장 전체 일정 {f.market_wide}건<span class="dim"> · 목록 밖 종목 일정 {f.left_out}건 뺌</span></p>
      {:else if listError}
        <p class="lgap">목록 거르개를 받지 못함 — {listError}</p>
      {/if}
      {#each listGaps as g (g.code)}
        <p class="note" use:tip={`근거 ${g.owed_by} · 코드 ${g.code}`}>{g.reason}</p>
      {/each}
      {#if listPick === 'HELD'}
        <section class="exdiv" aria-label="보유 종목 배당락">
          <h3 class="eh">보유 배당락 <span class="dim">— 보유 일정 배당락 축(배당 원장{exDivNow?.window ? ` · ${exDivNow.window.from} ~ ${exDivNow.window.to}` : ''})</span></h3>
          {#if exDivNow === null}
            <p class="note">{exDivError ? `보유 일정을 받지 못함 — ${exDivError}` : '보유 일정을 묻는 중'}</p>
          {:else if exDivNow.rows === null}
            <Blank reason={exDivNow.blank_reason} compact />
          {:else if exDivNow.rows.length === 0}
            <p class="note">창 안 배당락 0건{exDivNow.symbols_without_ledger_rows.length ? ` · 원장에 배당 행이 없는 보유 ${exDivNow.symbols_without_ledger_rows.join(' · ')}` : ''}{exDivNow.blank_reason ? ` — ${exDivNow.blank_reason}` : ''}</p>
          {:else}
            <ul class="exrows">
              {#each exDivNow.rows as x, i (`${x.instrument_id}:${x.ex_date ?? x.record_date ?? i}`)}
                <li>
                  <span class="tnum">{x.ex_date ?? '배당락일 미정'}</span>
                  <span class="nm">{x.symbol}</span>
                  <span class="tnum">{x.cash_per_share ? `주당 ${x.cash_per_share}${x.currency ? ` ${x.currency}` : ''}` : '금액 —'}</span>
                  {#if x.agreement === 'CONFLICTED'}<span class="dim">원천 충돌 {x.conflict_fields.join(' · ')}</span>{/if}
                  {#if x.blank_reason}<span class="dim" use:tip={x.blank_reason}>사유</span>{/if}
                </li>
              {/each}
            </ul>
            {#if exDivNow.blank_reason}<p class="note">{exDivNow.blank_reason}</p>{/if}
          {/if}
        </section>
      {/if}
    </div>
  {/if}

  <section aria-labelledby="cal-list">
    <h2 id="cal-list" class="visually-hidden">{showAll ? '전체 목록 — 서버 순서' : week ? '오늘부터 7일 — 서버 순서' : `시각순 목록${day ? ` — ${day}` : ''}`}</h2>
    <Region minHeight="calc(var(--row-h) * {LIST_ROWS + 1})">
      <TopicBody state={topic} topic="calendar">
        {#snippet skeleton()}<SkTable caption="일정 — 시각순(KST)" columns={COLUMNS} rows={LIST_ROWS} />{/snippet}
        {#snippet children(env)}
          {#if listPick !== 'ALL' && listedNow === null && !listUnsupported}
            <p class="none">{listError ? `목록 거르개를 받지 못함 — ${listError}` : `${LIST_WORD[listPick]} 목록 일정을 묻는 중`}</p>
          {:else if list.length === 0}
            {#if env.data.blank_reason}
              <Blank reason={env.data.blank_reason} compact />
            {:else if day === null && !showAll}
              <p class="none">서버가 오늘 날짜를 보내지 않아 달력을 만들 수 없음 — 받은 {env.data.rows.length}건은 전체 목록으로 보기</p>
            {:else}
              <p class="none">{showAll ? '전체' : day} 행 0건 — 받은 {env.data.rows.length}건 중 시장·실적 필터가 맞는 행 없음</p>
            {/if}
          {:else}
            <div class="scroll">
              <table>
                <caption class="visually-hidden">{showAll ? `일정 전체 ${list.length}건 — 서버 순서(발표 시각 → 날짜)` : `일정 — ${day} 시각순(KST)`}</caption>
                <thead>
                  <tr>{#each columns as c (c.label)}<th scope="col" class:end={c.align === 'end'} style:width={c.width}>{c.label}</th>{/each}</tr>
                </thead>
                <tbody>
                  {#each list as r, i (i)}
                    {@const interp = calendarInterp(r)}
                    {@const survey = r.expected ? v(r.expected.survey_consensus, r.unit) : '—'}
                    {@const model = r.expected ? v(r.expected.model_nowcast, r.unit) : '—'}
                    {@const actual = v(r.actual, r.unit)}
                    {@const prev = previous(r)}
                    <!-- 폰은 표를 행 묶음으로 다시 흘린다(가로 밀기 없음) — 칸 이름은 data-label, 값 없는 칸(blank)은 폰에서 숨김. -->
                    <tr>
                      <td class="tnum when">
                        {#if showAll || week}{r.date ? dayLabel(r.date) : '날짜 없음'}{r.at ? ` ${kstHm(r.at)}` : ''}{:else}{r.at ? kstHm(r.at) : '날짜만'}{/if}
                      </td>
                      <td class="mkt">{r.market}</td>
                      <td class="title"><button type="button" class="link" onclick={() => open(r)}>{calendarTitle(r)}</button>{#if r.importance}<span class="imp">{say('importance', r.importance, r.importance)}</span>{/if}</td>
                      <td class="end tnum val" class:blank={survey === '—'} data-label="예상">{survey}</td>
                      <td class="end tnum val" class:blank={model === '—'} data-label="모델">{model}</td>
                      <td class="end tnum val" class:blank={actual === '—'} data-label="발표">{actual}</td>
                      <td class="end tnum val" class:blank={prev === '—'} data-label="이전">{prev}</td>
                      <td class="interp" class:blank={interp === null} use:tip={interp}>{interp ?? '—'}</td>
                      <td class="end val" class:blank={!r.reaction} data-label="반응">{r.reaction ? '관측' : '—'}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
          <RowDefects defects={env.data.row_defects} cuts={env.data.list_cuts} />
        {/snippet}
      </TopicBody>
    </Region>
  </section>
</div>

<style>
  .imp {
    margin-left: 6px;
    padding: 0 4px;
    border-radius: 2px;
    background: var(--s2);
    color: var(--ink2);
    font-size: var(--fs-12);
    white-space: nowrap;
  }
  .cal {
    display: grid;
    gap: 16px;
    min-width: 0;
  }

  /* 달력·목록 표가 페이지를 넓히지 않게 — 넓은 표는 제 틀 안에서 가로로 밀린다. */
  .cal > * {
    min-width: 0;
  }

  .h {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    margin-bottom: 6px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }

  .gen {
    font-size: var(--fs-12);
    font-weight: 400;
  }

  /* 상태 색은 앞 점에만 — 글자는 흐리게(§4.6 2026-09-27 "주의 문구가 사방에 너무 많아"). */
  .tone-warn::before {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: var(--warn);
  }

  .tone-crit::before {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: var(--crit);
  }

  /* 월 달력 — 상자 대신 가는 선 격자(칸 사이 1px). 오늘 = 날짜 둘레 원, 선택 = 한 단계 밝은 면 + 날짜 밑줄(색에만 기대지 않음). */
  .month {
    display: grid;
    gap: 12px;
  }

  .mh {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 16px;
  }

  .mt {
    font-size: var(--fs-20);
    font-weight: 600;
    letter-spacing: -0.01em;
    color: var(--ink);
  }

  .nav {
    display: inline-flex;
    gap: 4px;
  }

  .nav button {
    min-width: 32px;
    height: 28px;
    padding: 0 8px;
    font-size: var(--fs-14);
    color: var(--ink2);
    border-radius: var(--r-chip);
    transition:
      color var(--dur-hover) var(--ease),
      background var(--dur-hover) var(--ease);
  }

  .nav button:hover:not(:disabled) {
    color: var(--ink);
    background: var(--s2);
  }

  .nav button:disabled {
    color: var(--ink3);
    opacity: 0.5;
  }

  .nav .now {
    font-size: var(--fs-13);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 1px;
    background: var(--line);
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .wd {
    padding: 8px 10px;
    font-size: var(--fs-12);
    color: var(--ink3);
    background: var(--bg);
  }

  .wd.sun {
    color: var(--up);
  }

  .wd.sat {
    color: var(--down);
  }

  .cell {
    position: relative;
    display: grid;
    align-content: space-between;
    justify-items: start;
    min-height: 76px;
    padding: 8px 10px;
    text-align: left;
    background: var(--bg);
    transition: background var(--dur-hover) var(--ease);
  }

  button.cell:hover {
    background: var(--s1);
  }

  .cell.sel {
    background: var(--s2);
  }

  /* 선택 날짜 = 잉크 면(규약 ① --acc = 잉크) — 밑줄 2px 대신. */
  .cell.sel .num {
    background: var(--ink);
    color: var(--bg);
  }

  .num {
    display: inline-grid;
    place-items: center;
    min-width: 26px;
    height: 26px;
    margin: -4px 0 0 -6px;
    border-radius: 50%;
    font: 500 var(--fs-14) / 1 var(--f-mono);
    color: var(--ink);
  }

  .cell.past .num,
  .cell.none .num {
    color: var(--ink3);
  }

  /* 오늘 = 굵기 700(규약 ① 의 유일한 700 자리) + 클레이 1px 링. 선택 날짜는 잉크 면(.cell.sel). */
  .cell.today .num {
    box-shadow: inset 0 0 0 1px var(--pt);
    color: var(--ink);
    font-weight: 700;
  }

  .tag {
    position: absolute;
    top: 10px;
    right: 10px;
    font-size: 12px;
    color: var(--ink);
    font-weight: 600;
  }

  .cnt {
    font: 500 var(--fs-12) / 1.3 var(--f-mono);
    color: var(--ink3);
  }

  /* 칸 안 이름 두 개(종류 점 + 서버 이름, 말줄임 없이 줄 바꿈) · 나머지는 "외 n". */
  .names {
    display: grid;
    gap: 2px;
    width: 100%;
    min-width: 0;
    margin-top: 6px;
  }

  .nm {
    display: flex;
    align-items: baseline;
    gap: 4px;
    font-size: var(--fs-12);
    line-height: 1.3;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .kd {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    transform: translateY(-1px);
  }

  .k-macro {
    background: var(--kind-macro);
  }

  .k-earnings {
    background: var(--kind-earnings);
  }

  .cell.blank {
    background: var(--bg);
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
  }

  .filters {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  /* 목록 거르개 줄 — 상자 없이 글 줄만(무채색, 상태는 문장). */
  .lists {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  .lgap,
  .lcount {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
  }

  .exdiv {
    display: grid;
    gap: 4px;
    padding-top: 6px;
    border-top: 1px solid var(--line);
  }

  .eh {
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink);
  }

  .exrows {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .exrows li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .exrows .nm {
    color: var(--ink);
  }

  /* 폭 고정 — 건수가 와도 막대 줄바꿈이 바뀌지 않는다. */
  .out {
    display: inline-block;
    min-width: 88px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .note,
  .none {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .scroll {
    overflow-x: auto;
    min-width: 0;
  }

  table {
    width: 100%;
    min-width: max-content;
    border-collapse: collapse;
    table-layout: fixed;
  }

  th,
  td {
    height: var(--row-h);
    padding: 0 8px;
    text-align: left;
    white-space: nowrap;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  th {
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  tbody tr:last-child td {
    border-bottom: 0;
  }

  .end {
    text-align: right;
  }

  .mkt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .interp {
    max-width: 320px;
    color: var(--ink2);
  }

  .link {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    text-align: left;
    color: var(--ink);
  }

  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  @media (max-width: 760px) {
    .cell {
      min-height: 56px;
      padding: 6px;
    }

    .tag {
      display: none;
    }

    /*
     * 일정 표 = 행마다 한 묶음(2026-09-28 폰 점검 — 9칸 표가 가로로 밀리고 칸 안 글자가 말줄임으로 잘림). 첫 줄 = 시각 · 시장 ·
     * 지표(줄바꿈), 다음 줄 = 값이 있는 칸만 "이름 값", 해석은 한 줄 전체. 머리 행은 숨기고 칸 이름은 data-label.
     */
    .scroll {
      overflow-x: visible;
    }

    table,
    tbody {
      display: block;
      min-width: 0;
    }

    thead {
      display: none;
    }

    tr {
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      column-gap: 12px;
      row-gap: 3px;
      padding: 9px 0;
      border-bottom: 1px solid var(--line);
    }

    tbody tr:last-child {
      border-bottom: 0;
    }

    th,
    td {
      display: block;
      height: auto;
      padding: 0;
      border: 0;
      white-space: normal;
      overflow: visible;
      text-overflow: clip;
      text-align: left;
    }

    td.title {
      flex: 1 1 0;
      min-width: 55%;
    }

    .link {
      white-space: normal;
      overflow: visible;
      overflow-wrap: anywhere;
    }

    td.val {
      font-size: var(--fs-12);
    }

    td.val::before {
      content: attr(data-label) ' ';
      color: var(--ink3);
    }

    td.interp {
      flex-basis: 100%;
      max-width: none;
      font-size: var(--fs-12);
    }

    td.blank {
      display: none;
    }
  }
</style>
