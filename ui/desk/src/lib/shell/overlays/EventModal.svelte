<script lang="ts">
  import { say, sourceName } from '../../glossary';
  /**
   * P-06 이벤트 모달(§6 · §15) — 사건(ui.event_radar.v1 항목) 또는 일정(ui.calendar.v1 행)을 id 로 찾아 그린다.
   * 사건: 유형·시각(처음 본 시각 따로)·출처 · 분류 칩(해석 아님) · 4단 해석(원문 기반 칸만, 빈 칸은 생산자 사유 원문) ·
   *   영향 종목 칩(→ 모달을 닫고 P-01) · 반응 · 원문 발췌(접힘) · AI 메모(제목 기반 — 4단 밖) · [원문 열기 ↗](https 만).
   * 일정: 캘린더 상세(`CalendarDetail` — DESK-1101 §5-3 시안 B, 캘린더 탭 오른쪽 칸 · 폰 시트와 같은 부품) — 오늘 화면의 달력 · 핵심 이벤트에서
   *   연 일정이 같은 상세를 본다(실제 · 이전 · 예상 · 이전 대비 · 해석 · 지난 발표 막대 · 결정론 해석 · 경제 읽기 · 반응 · 실적 · 출처).
   * 값이 없거나 최신 응답에서 사라졌으면 그렇다고 적는다(지어내지 않음).
   */
  import { demandTopics, desk, retryTopic } from '../../data/client.svelte';
  import type { CalendarRow, EventRow } from '../../data/briefing';
  import { currentError, type TopicState } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { EVENT_TYPE_LABEL } from '../../pages/brief/EventLine.svelte';
  import { calendarTitleWithRegion } from '../../pages/brief/calendar';
  import CalendarDetail from '../../pages/brief/CalendarDetail.svelte';
  import { STEP_LABELS } from '../../pages/brief/event';
  import EventDetail from '../../pages/brief/EventDetail.svelte';
  import SkKeyValues from '../../widgets/skeleton/SkKeyValues.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import Modal from '../Modal.svelte';
  import type { OverlayEntry } from '../overlay.svelte';

  let { entry, source, id }: { entry: OverlayEntry; source: 'events' | 'calendar'; id: string } = $props();
  const TONE_WORD = { GOOD: '호재', BAD: '악재', NEUTRAL: '중립' } as const;

  // 브리핑 밖에서 열려도 값이 오도록 열려 있는 동안 요구한다.
  $effect(() => demandTopics(`p06-${entry.id}`, [source === 'events' ? 'eventRadar' : 'calendar']));

  const topic = $derived<TopicState<unknown>>(source === 'events' ? desk.eventRadar : desk.calendar);
  const error = $derived(currentError(topic));
  const ev = $derived<EventRow | null>(source === 'events' ? (desk.eventRadar.env?.data.items.find((e) => e.id === id) ?? null) : null);
  const cal = $derived<CalendarRow | null>(source === 'calendar' ? (desk.calendar.env?.data.rows.find((r) => r.id === id) ?? null) : null);
  const title = $derived(ev ? (ev.title ?? ev.id) : cal ? calendarTitleWithRegion(cal) : '이벤트');
</script>

<Modal {entry} {title}>
  {#snippet subtitle()}
    <span class="meta">
      {#if ev}
        {#if ev.tone}<span class="tone {ev.tone}" title={ev.tone_terms?.join(' · ') || undefined}>{TONE_WORD[ev.tone]}</span>{/if}
        <span class="chip">{EVENT_TYPE_LABEL[ev.type]}</span>
        {#if ev.market}<span>{say('calendarRegion', ev.market, ev.market)}</span>{/if}
        <span class="tnum">{ev.at ? kstStamp(ev.at, now.ms) : (ev.date ?? '시각 없음')}</span>
        {#if ev.seen_at}<span class="dim">처음 본 시각 {kstStamp(ev.seen_at, now.ms)}</span>{/if}
        {#if ev.filed_date}<span class="dim tnum">제출일 {ev.filed_date}</span>{/if}
        {#if ev.source?.name}<span>{sourceName(ev.source.name)}</span>{/if}
        {#if ev.importance}<span class="chip">{say('importance', ev.importance, ev.importance)}</span>{/if}
      {:else if !cal}
        <span class="dim">불러오는 중</span>
      {/if}
    </span>
  {/snippet}

  <div class="ev">
    {#if ev}
      <EventDetail {ev} uid={entry.id} />
    {:else if cal}
      <!-- 일정 = 캘린더 상세 한 부품(이름은 모달 제목 — 상세의 이름 줄은 그리지 않는다). -->
      <CalendarDetail row={cal} uid={entry.id} heading={false} />
    {:else if topic.env !== null}
      <p class="dim">이 {source === 'events' ? '사건' : '일정'}은 지금 목록에 없습니다.</p>
    {:else if error}
      <ErrorState
        {error}
        retryAt={topic.kind === 'error' ? topic.retryAt : null}
        pending={topic.kind === 'loading'}
        onretry={() => retryTopic(source === 'events' ? 'eventRadar' : 'calendar')}
      />
    {:else}
      <p class="headline" aria-hidden="true"><Skeleton width="86%" height="18px" /></p>
      <SkKeyValues labels={STEP_LABELS} />
      <SkLines lines={4} />
    {/if}
  </div>

  {#snippet footer()}
    {#if ev?.source?.url}
      <div class="actions">
        <a class="act" href={ev.source.url} target="_blank" rel="noopener noreferrer">원문 열기 ↗</a>
      </div>
    {/if}
  {/snippet}
</Modal>

<style>
  .meta {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
  }

  /* 호재 · 악재 · 중립 표지(BRIEF §1.7 — 서버 판정만, 없으면 그리지 않음). */
  .tone {
    padding: 0 7px;
    border-radius: 999px;
    font-size: var(--fs-12);
    font-weight: 600;
    line-height: 1.6;
  }
  .tone.GOOD {
    color: var(--up);
    background: var(--up-soft);
  }
  .tone.BAD {
    color: var(--down);
    background: var(--down-soft);
  }
  .tone.NEUTRAL {
    color: var(--ink2);
    background: var(--s3);
  }

  .chip {
    font-size: var(--fs-12);
    color: var(--ink2);
    background: var(--s2);
    border-radius: var(--r-chip);
    padding: 0 6px;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .ev {
    display: grid;
    gap: 18px;
  }

  .headline {
    display: flex;
    align-items: center;
    height: 26px;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 14px;
  }

  .act {
    display: inline-flex;
    align-items: center;
    height: 34px;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-14);
    color: var(--ink);
  }

  /* 폰(정민님 10-26 폰 문법) — 본문 · 머리 보조 글 13px 하한(안쪽 EventDetail 까지), 원문 열기 단추 44px. */
  @media (max-width: 760px) {
    .ev,
    .meta {
      --fs-12: 13px;
    }

    .act {
      display: inline-flex;
      align-items: center;
      height: auto;
      min-height: 44px;
      font-size: 15px;
    }
  }
</style>
