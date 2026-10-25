<script lang="ts">
  /**
   * 브리핑 기준 한 줄 — 세션 요약 이름 바로 옆(2026-09-27 대표님 "세션 · 기준일 · 기준 · as-of 를 세션 요약 옆에 작게").
   * 2026-10-26 정민님: 화면 글자는 세션 · 기준일 · 기준(사전 말)만 — as-of · 이전 원천 · 결함 표지는 기준일 툴팁으로 옮겼다(아래 옛 설명은 그 툴팁 내용).
   * 세션 = ui.market_session.v1(거래소 달력, 복제하지 않음) · 기준일 `header.session_date` · 기준 `header.basis`(사전 말) ·
   * as-of `header.export_as_of`(ui.briefing.v1). 생산자가 기준일보다 이전이라 판정한 원천(`stale_sources`)·머리줄 결함·
   * 생산자 불가는 호박 점 하나씩(Mark — 원천·날짜·사유는 올림·누름·포커스), 조회 실패는 [다시 시도].
   * 글자 폭이 바뀌어도 아래 칸이 밀리지 않게 한 줄 높이를 고정하고 줄 안에서만 접힌다.
   * 세션 칸은 가장 긴 짧은 이름 짝("국장 시가호가 · 미장 종가호가")만큼 폭을 잡아 둔다 — 골격 → 글자로 바뀔 때 같은 줄의
   * 기준일·기준·as-of 가 가로로 밀리지 않게(2026-10-11 perf-gate 1440 layout_shift, dy 0).
   */
  import { NO_REASON, reasonText } from '../../blank';
  import { desk, retryTopic } from '../../data/client.svelte';
  import { sessionRow } from '../../data/marketSession';
  import { currentError, describeError } from '../../data/protocol';
  import { ago, kstStamp, tradeDay } from '../../format';
  import { say, term } from '../../glossary';
  import { now } from '../../now.svelte';
  import { sessionView } from '../../shell/session';
  import { tip } from '../../shell/tooltip.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';

  const marketSession = $derived(desk.marketSession);
  const session = $derived.by(() => {
    const d = marketSession.env?.data;
    return d ? sessionView(d, now.ms) : null;
  });

  /** 두 시장 세션 칩이 다 비었을 때의 원인 — 서버 사유(전체 → 국장 → 미장), 없으면 국장 상태 코드. */
  const sessionBlank = $derived.by(() => {
    const d = marketSession.env?.data;
    if (!d) return NO_REASON;
    const kr = sessionRow(d, 'KR');
    return reasonText(d.blank_reason ?? kr?.blank_reason ?? sessionRow(d, 'US')?.blank_reason ?? null, kr && kr.status !== 'READY' ? kr.status : null);
  });

  const briefing = $derived(desk.briefing);
  const header = $derived(briefing.env?.data.header ?? null);
  const error = $derived(currentError(briefing));
  const failed = $derived(header === null && error !== null);
  const headerDefects = $derived(briefing.env?.data.row_defects.filter((d) => d.list.startsWith('$.data.header')) ?? []);
  const staleTip = $derived(
    header?.stale_sources?.map((s) => `${s.section} ${s.source_date ?? '—'} (기준일 ${s.session_date ?? '—'})`).join(' · ') ?? '',
  );
  /** 기준일 툴팁 — 생성 시각 · 기준 원 코드 · 이전 원천 · 생산자 상태 · 머리줄 결함(개발 정보는 화면 글자가 아니다). */
  const basisTip = $derived.by((): string | null => {
    if (!header) return null;
    const parts = [
      header.session_date ? `기준일 ${header.session_date}` : null,
      header.export_as_of ? `생성 ${kstStamp(header.export_as_of, now.ms)} (${ago(header.export_as_of, now.ms)})` : null,
      header.basis ? `기준 ${header.basis}` : null,
      header.stale_sources && header.stale_sources.length > 0 ? `기준일보다 이전 원천 ${header.stale_sources.length} — ${staleTip}` : null,
      header.status === 'UNAVAILABLE' || header.blank_reason
        ? header.status
          ? `${say('status', header.status, header.status)}${header.blank_reason ? ` — ${header.blank_reason}` : ''}`
          : reasonText(header.blank_reason)
        : null,
      headerDefects.length ? `머리줄 형식 결함 ${headerDefects.length}건 — ${headerDefects.map((d) => d.reason).join(' · ')}` : null,
    ].filter((x): x is string => x !== null);
    return parts.length ? parts.join(' · ') : null;
  });
</script>

<p class="basis" aria-busy={header === null && !failed}>
  <span class="it session" use:tip={session?.text ?? null}>
    {#if session === null}
      {#if marketSession.kind === 'error'}<span class="dim">세션 — 조회 실패</span>{:else}<Skeleton width="120px" height="12px" />{/if}
    {:else if session.kr === null}
      <span class="dim">세션 — {sessionBlank}</span>
    {:else}
      국장 {session.kr} · 미장 {session.us}
    {/if}
  </span>
  {#if header}
    <!-- 2026-10-26 정민님: 화면 = 세션 · 기준일 · 기준(말)만. export 시각 · 이전 원천 · 머리줄 결함은 기준일 툴팁(영문 as-of · 원천 수 글자 없음). -->
    <span class="it tnum" use:tip={basisTip}>기준일 {header.session_date ? tradeDay(header.session_date) : '—'}</span>
    {#if header.basis && term('basis', header.basis)?.known}<span class="it">{say('basis', header.basis)}</span>{/if}
  {:else if error}
    <button type="button" class="err" onclick={() => retryTopic('briefing')} use:tip={describeError(error)}>
      브리핑 조회 실패{briefing.kind === 'loading' ? ' — 다시 받는 중' : ' — 다시 시도'}
    </button>
  {:else}
    <Skeleton width="280px" height="12px" />
  {/if}
</p>

<style>
  .basis {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 0;
    min-height: 20px;
    font-size: var(--fs-12);
    line-height: 18px;
    color: var(--ink3);
  }

  .it {
    display: inline-flex;
    align-items: center;
    white-space: nowrap;
  }

  /* 가장 긴 짧은 이름 짝의 폭 — 설치본 화면 실측(2026-10-12, 1440·390 같음): 12px Pretendard 에서
     "국장 시가호가 · 미장 종가호가" 158.6px = 13.22em, 여유를 두고 13.5em. 짧은 이름 표 = format.ts SESSION_LABEL. */
  .session {
    min-width: 13.5em;
  }

  .it + .it::before {
    content: '·';
    margin: 0 8px;
    color: var(--line2);
  }

  .dim {
    color: var(--ink3);
  }

  .err {
    font-size: var(--fs-12);
    color: var(--ink2);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 1px 8px;
  }
</style>
