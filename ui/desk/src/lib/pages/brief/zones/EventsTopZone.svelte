<script lang="ts">
  /**
   * F 핵심 이벤트 — 오늘 일정을 사건으로 합친 한 목록(2026-09-27 대표님 "오늘 일정은 핵심 이벤트에 합쳐"):
   * 1) 다음 발표 한 줄(발표 시각이 지금 뒤인 첫 오늘 행 — 남은 시간 · 시각 · 시장 · 이름),
   * 2) 오늘 일정(ui.calendar.v1 `date == today_kst` · 서버 순서 = 시각순) — 한 행 = 시각 · 시장 · 종류(지표발표 · 실적발표) · 이름 ·
   *    예상→발표(원문 값),
   * 3) 핵심 사건 5(ui.event_radar.v1 `top5` — 서버가 고른 순서 그대로) — 시각·유형·출처 · 제목 · 4단 해석 한 줄 · 영향 종목 칩.
   * 모두 시장 선택으로만 거른다. 행 → P-06 · 종목 칩 → P-01 · "전체 이벤트" = 칸 머리 링크. 오늘 일정 중요도 = 일정 해석 생산자의
   * 선언 규칙 값(§24 — 이름 옆 작은 글자), 값이 없는 행은 칸마다 되풀이하지 않고 캘린더 탭에만 공백 표지로 둔다.
   * 2026-10-26 정민님 폰 점검: 머리의 "원천 6/9 실시간 · 핵심 0/5 — 5건 미만(서버 top5 0건)" · 몸통의 "서버 top5 0건 중 …" 같은 개발 문구를
   * 뺐다(원천 수 · 서버 사유 · 시장 미상 수는 툴팁). 다음 발표 · 오늘 일정 · 핵심 사건이 모두 없으면 구획째 서지 않는다(일정 칸이 다음 일정을 보인다).
   */
  import { desk } from '../../../data/client.svelte';
  import type { CalendarRow } from '../../../data/briefing';
  import { currentError } from '../../../data/protocol';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import SkFeed from '../../../widgets/skeleton/SkFeed.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import Skeleton from '../../../widgets/state/Skeleton.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import { ZONES, type ZoneId } from '../board';
  import TextRow from '../../../widgets/TextRow.svelte';
  import { calendarTitle, calendarValue, kstHm } from '../calendar';
  import EventLine from '../EventLine.svelte';
  import { DOT_LABEL, dotKind } from '../month';
  import TopicBody from '../TopicBody.svelte';
  import { byMarket, generatedLine, nextRelease, remaining, sourcesLine, todayRows, topRows, unknownMarketCount, unknownMarketNote } from '../view';
  import Zone from '../Zone.svelte';

  let { market }: { market: BriefMarket } = $props();

  const ID: ZoneId = 'F';
  const topic = $derived(desk.eventRadar);
  const cal = $derived(desk.calendar);
  const rows = $derived(topic.env ? topRows(topic.env.data.items, topic.env.data.top5, market) : []);
  /** 실린 사건 중 시장 미상(인물 원문 등) — 두 탭 모두에 싣고 그 수를 밝힌다(§15 화면 규칙(검수 반영), 통합 제거 2026-10-12). */
  const unknown = $derived(unknownMarketNote(unknownMarketCount(rows)));
  /** 오늘 = 서버 `today_kst` 만(브라우저 날짜로 대신하지 않는다). */
  const today = $derived(cal.env?.data.today_kst ?? null);
  const schedule = $derived(cal.env && today ? byMarket(todayRows(cal.env.data.rows, today), market) : []);
  const next = $derived(nextRelease(schedule, now.ms));
  /**
   * 칸 머리 = 사건 원천 구획 상태(§15 state — 공시·뉴스·인물·지분·미장) + "핵심 n/5"(5건보다 적으면 그 사실) + 오늘 일정 수 +
   * 시장 미상 건수. 원천 절이 없으면 봉투 생성 시각.
   */
  const meta = $derived.by(() => {
    const env = topic.env;
    if (!env) return '';
    const extra = schedule.length ? `오늘 일정 ${schedule.length}건` : null;
    const line = env.data.sources.length ? sourcesLine(env.data.sources, now.ms, extra) : generatedLine(env.generated_at, now.ms, extra);
    const more = [`핵심 ${rows.length}/5 (서버 top5 ${env.data.top5.length}건)`, env.data.blank_reason, cal.env && !today ? '달력 today_kst 없음' : null, unknown].filter(Boolean).join(' · ');
    return { ...line, tip: `${line.tip} · ${more}` };
  });
  /** 다 받았는데 다음 발표 · 오늘 일정 · 핵심 사건이 모두 없으면 구획을 세우지 않는다. */
  const empty = $derived(topic.env !== null && cal.env !== null && next === null && schedule.length === 0 && rows.length === 0);

  function open(row: CalendarRow) {
    overlays.open('modal', { type: 'event', source: 'calendar', id: row.id });
  }
</script>

<!-- TERDIEN 시안 BRIEF §1-7: 공시·뉴스 호재/악재/중립 한 줄과 항목별 표지 — 이벤트 계약(ui.event_radar.v1)에 판정 필드가 없다. -->

{#if !empty}
<Zone id={ID} title={ZONES[ID].title} {meta} action={{ href: '/brief/events', label: '전체 이벤트 →' }}>
  {#snippet body(brief)}
  {#if viewport.narrow}
    <!-- 폰(2026-10-26 폰 문법) = 다음 발표 한 줄(남은 시간 크게) + 오늘 일정 · 핵심 사건을 제목 행으로(TextRow). 요약 = 일정 2 · 사건 2,
         시트 = 전부(사건은 해석 한 줄 · 종목 이름 단추와 함께 — EventLine 폰 꼴). 행 → 이벤트 모달. -->
    <div class="stack">
      <div class="next">
        {#if cal.env === null && currentError(cal) === null}
          <Skeleton width="60%" height="16px" />
        {:else if next}
          {@const row = next.row}
          <button type="button" class="nx" onclick={() => open(row)}>
            <span class="k">다음 발표</span>
            <span class="left tnum">{remaining(next.at, now.ms)} 후</span>
            <span class="t"><span class="tnum">{kstHm(next.at)}</span> {row.market ? `${say('calendarRegion', row.market, row.market)} · ` : ''}{calendarTitle(row)}</span>
          </button>
        {:else if cal.env === null}
          <Mark tone="warn" text="일정 조회 실패" reason="캘린더를 받지 못함 — 오늘 일정은 캘린더 탭에서 다시 시도" />
        {:else}
          <p class="none">오늘 남은 발표 없음</p>
        {/if}
      </div>
      {#if schedule.length}
        <div aria-label="오늘 일정 — 시각순(KST)">
          {#each brief ? schedule.slice(0, 2) : schedule as r, i (i)}
            {@const k = dotKind(r.kind)}
            <TextRow
              title={calendarTitle(r)}
              line={[r.at ? kstHm(r.at) : '날짜만', r.market ? say('calendarRegion', r.market, r.market) : null, DOT_LABEL[k], r.importance ? say('importance', r.importance, r.importance) : null].filter(Boolean).join(' · ')}
              aside={calendarValue(r) === '—' ? null : calendarValue(r)}
              onopen={() => open(r)}
            />
          {/each}
        </div>
      {/if}
      <TopicBody state={topic} topic="eventRadar">
        {#snippet skeleton()}<SkFeed rows={brief ? 2 : 5} />{/snippet}
        {#snippet children(_env)}
          {#if rows.length === 0}
            <p class="none">핵심 사건 없음</p>
          {:else}
            <div>
              {#each brief ? rows.slice(0, 2) : rows as e, i (i)}<EventLine event={e} {brief} />{/each}
            </div>
          {/if}
        {/snippet}
      </TopicBody>
    </div>
  {:else}
  <div class="stack">
    <!-- 다음 발표 한 줄(카드 없이) — 남은 시간을 크게, 무엇인지는 그 옆에. -->
    <div class="next">
      {#if cal.env === null && currentError(cal) === null}
        <Skeleton width="60%" height="16px" />
      {:else if next}
        {@const row = next.row}
        <button type="button" class="nx" onclick={() => open(row)}>
          <span class="k">다음 발표</span>
          <span class="left tnum">{remaining(next.at, now.ms)} 후</span>
          <span class="t"><span class="tnum">{kstHm(next.at)}</span> {row.market ? `${say('calendarRegion', row.market, row.market)} · ` : ''}{calendarTitle(row)}</span>
        </button>
      {:else if cal.env === null}
        <Mark tone="warn" text="일정 조회 실패" reason="캘린더를 받지 못함 — 오늘 일정은 캘린더 탭에서 다시 시도" />
      {:else}
        <p class="none">오늘 남은 발표 없음</p>
      {/if}
    </div>

    {#if schedule.length}
      <ul class="sched" aria-label="오늘 일정 — 시각순(KST)">
        {#each schedule as r, i (i)}
          {@const k = dotKind(r.kind)}
          <li>
            <button type="button" class="srow" onclick={() => open(r)}>
              <span class="st tnum">{r.at ? kstHm(r.at) : '날짜만'}</span>
              <span class="sm">{r.market ? say('calendarRegion', r.market, r.market) : ''}</span>
              <span class="sk"><span class="dot k-{k.toLowerCase()}" aria-hidden="true"></span>{DOT_LABEL[k]}</span>
              <span class="sx">{calendarTitle(r)}{#if r.importance}<span class="imp">{say('importance', r.importance, r.importance)}</span>{/if}</span>
              <span class="sv tnum">{calendarValue(r)}</span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}

    <div class="list">
      <TopicBody state={topic} topic="eventRadar">
        {#snippet skeleton()}<SkFeed rows={5} />{/snippet}
        {#snippet children(_env)}
          {#if rows.length === 0}
            <p class="none">핵심 사건 없음</p>
          {:else}
            <ul>
              {#each rows as e, i (i)}
                <li><EventLine event={e} /></li>
              {/each}
            </ul>
          {/if}
        {/snippet}
      </TopicBody>
    </div>
  </div>
  {/if}
  {/snippet}
</Zone>
{/if}

<style>
  .stack {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  .next {
    min-height: 36px;
    display: flex;
    align-items: center;
  }

  .nx {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 14px;
    text-align: left;
  }

  .nx .k {
    font: 500 12px / 1 var(--f-mono);
    color: var(--ink3);
  }

  .nx .left {
    font: 500 20px / 1.1 var(--f-mono);
    color: var(--ink);
  }

  .nx .t {
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .nx:hover .t {
    color: var(--ink);
  }

  .sched {
    display: grid;
    border-top: 1px solid var(--line);
  }

  .srow {
    display: grid;
    grid-template-columns: 48px 32px 84px minmax(0, 1fr) auto;
    align-items: baseline;
    gap: 8px;
    width: 100%;
    padding: 8px 0;
    border-bottom: 1px solid var(--line);
    text-align: left;
    font-size: var(--fs-14);
  }

  .srow:hover .sx {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .imp {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
  }

  .st,
  .sm {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sk {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ink3);
  }

  .k-macro {
    background: var(--kind-macro);
  }

  .k-earnings {
    background: var(--kind-earnings);
  }

  .sx {
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .sv {
    font-size: var(--fs-12);
    color: var(--ink2);
    text-align: right;
  }

  /* 골격(피드 5행)과 같은 높이 — 사건이 있을 때만(0건이면 빈 칸을 남기지 않는다, 2026-10-07 "오른쪽이 비었다"). */
  .list:has(li) {
    min-height: calc(var(--feed-row-h) * 5);
  }

  ul {
    display: grid;
  }

  .list li + li {
    border-top: 1px solid var(--line);
  }

  .none {
    font-size: var(--fs-14);
    color: var(--ink3);
  }

  /* 폰은 한 열이라 옆 칸과 높이를 맞출 일이 없다 — 사건이 없을 때 피드 5행 높이의 빈 자리를 남기지 않는다. */
  @media (max-width: 760px) {
    .list,
    .list:has(li) {
      min-height: 0;
    }

    /* 폰 다음 발표 한 줄 — 누름 높이 44px, 보조 글자 13px. */
    .nx {
      min-height: 44px;
      align-items: center;
    }

    .nx .k {
      font-size: var(--fs-aux);
    }
  }

  @container (max-width: 420px) {
    .srow {
      grid-template-columns: 44px 28px minmax(0, 1fr);
    }

    .sx,
    .sv {
      grid-column: 1 / -1;
      text-align: left;
    }
  }
</style>
