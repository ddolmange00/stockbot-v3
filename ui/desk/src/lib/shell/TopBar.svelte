<script lang="ts">
  import { orderCapabilityNote } from './orderCapability';
  import { NO_REASON, reasonText } from '../blank';
  import { say } from '../glossary';
  /**
   * 상단 바 — plan/UI.md §4.2. T1 마크(→ 브리핑) + 레일 접기·펼치기 아이콘 · T2 검색 캡슐(/, Ctrl K = 제자리에서 명령 팔레트로
   * 펼침, SearchPanel) · T3 지수 테이프 · T4 시계·세션·모드·요청·마스터 경보.
   * 2026-09-27 대표님: 검색 캡슐은 마크 바로 옆(왼쪽으로), 테이프는 남은 폭 전부(더 길게), 레일 접기 = 마크 오른쪽 아이콘 하나.
   * 모드 배지·요청 수·경보 램프는 ui.safety.v1 값만, 세션 칩은 ui.market_session.v1(거래소 달력) 값만 쓴다.
   * T4 칸은 폭을 고정해, 데이터가 도착해도 옆 칸이 밀리지 않는다(§4.6 레이아웃 이동 0).
   */
  import { demandTopics, desk } from '../data/client.svelte';
  import { readName } from '../data/served';
  import { describeError } from '../data/protocol';
  import { kstStamp } from '../format';
  import { now } from '../now.svelte';
  import { router } from '../router.svelte';
  import Skeleton from '../widgets/state/Skeleton.svelte';
  import AnchorPopover from './AnchorPopover.svelte';
  import { alertCentre } from './alerts.svelte';
  import { caution } from './caution.svelte';
  import IndexTape from './IndexTape.svelte';
  import { overlays } from './overlay.svelte';
  import { THEME_LABEL, prefs } from './prefs.svelte';
  import { rail } from './railState.svelte';
  import SessionChip from './SessionChip.svelte';
  import SessionClock from './SessionClock.svelte';
  import { tip } from './tooltip.svelte';

  const safety = $derived(desk.safety);
  const data = $derived(safety.env?.data ?? null);
  // 프로세스 램프(FIX-1025 E1) — 마스터 경보가 러너 · 집행기 · 시세 수집기 상태를 어느 화면에서든 보게 러너 시스템 주제를 셸이 받는다.
  $effect(() => demandTopics('shell-process-lamp', ['runtimeSystem']));

  const modeTip = $derived.by(() => {
    if (!data) return safety.kind === 'error' ? `안전 조회 실패 — ${describeError(safety.error)}` : null;
    const cap = say('capability', data.order_capability, `값 없음(${reasonText(data.blank_reason)})`);
    const reason = data.order_capability_reason ? ` — ${say('capability', data.order_capability_reason)}` : '';
    const why = data.mode_blank_reason ?? data.blank_reason;
    const blank = data.mode === null ? ` · 모드 값 없음: ${reasonText(why)}` : '';
    // 정지·실패 감독기의 마지막 문서 시각(서버 supervisor_observed_at) — "러너 정지"가 언제부터인지.
    const r = data.runner;
    const stopped = r && (r.alive === false || r.lifecycle_state === 'STOPPED') && r.supervisor_observed_at ? ` · 러너 정지 기록 ${kstStamp(r.supervisor_observed_at, now.minute)}` : '';
    // 러너 가동 여부가 null 이면(정지 기록도 아님) 그 사유 — 배지가 lifecycle 말이나 '기록 없음'만 보일 때.
    const runnerBlank = data.mode === null && r?.alive !== true && r?.alive !== false && r?.lifecycle_state !== 'STOPPED' ? ` · 러너 가동 여부 값 없음: ${reasonText(r?.blank_reason ?? data.blank_reason)}` : '';
    return `주문 ${cap}${reason}${stopped}${blank}${runnerBlank} · 누르면 운용 상태`;
  });

  /** 모드 배지의 접근 이름 — 받기 전에는 "불러오는 중", 조회 실패면 실패, 받은 뒤 null 이면 "미상". */
  const modeLabel = $derived(
    !data
      ? safety.kind === 'error'
        ? '운용 모드 — 안전 조회 실패'
        : '운용 모드 불러오는 중'
      : `운용 모드 ${say('mode', data.mode, '값 없음')}${orderCapabilityNote(data).badge ? ` · ${orderCapabilityNote(data).badge}` : ''}`,
  );

  const requests = $derived(data?.owner_requests ?? null);
  const requestsTip = $derived(
    requests
      ? `조치 요청 열림 ${requests.open ?? '값 없음'} · 주의 ${requests.attention ?? '값 없음'}${requests.blank_reason ? ` · ${requests.blank_reason}` : requests.open === null || requests.attention === null ? ` · ${NO_REASON}` : ''} · 누르면 목록`
      : data
        ? `조치 요청 정보 없음 — ${reasonText(data.blank_reason)}`
        : null,
  );

  const lampText = $derived(
    {
      unknown: '확인 중',
      // 평상에는 주의 띠가 없다(2026-10-14 D5 가) — 띠가 보이던 스냅샷 시각을 여기 남긴다.
      off: `정상 — 경보 없음${data?.surface_snapshot?.as_of ? ` · 화면 데이터 ${kstStamp(data.surface_snapshot.as_of, now.ms)}` : ''}`,
      blink: `미확인 ${caution.unacked.length}건`,
      steady: `확인됨 ${caution.view.items.length}건`,
    }[caution.lamp],
  );

  const paletteOpen = $derived(overlays.has('palette'));

  // 지난 값 목록(상단 칩) — 목록이 비면 닫는다.
  let staleBtn = $state<HTMLButtonElement | null>(null);
  let staleOpen = $state(false);
  $effect(() => {
    if (desk.staleReads.length === 0) staleOpen = false;
  });

  // DESK-1018 §3.4 알림 센터 종 — 새 응답마다 본 시각 기준점 심기 · 숨은 탭 브라우저 알림(판정은 서버, alerts.svelte.ts).
  $effect(() => {
    alertCentre.observe();
  });
  const unseen = $derived(alertCentre.unseen);
  const unseenProtect = $derived(
    alertCentre.groups.some((g) => g.tier_code === 'HOLDING_PROTECTION' && alertCentre.seenAt !== null && g.last_at !== null && g.last_at > alertCentre.seenAt),
  );
  // 조회 실패한 시장(G2-T3 L1) — 종 숫자는 받은 시장만의 수라서 실패를 '0'으로 감추지 않는다.
  const bellFailed = $derived(
    (['alertFeedKr', 'alertFeedUs'] as const).filter((id) => desk[id].kind === 'error').map((id) => (id === 'alertFeedKr' ? '국장' : '미장')),
  );
  const bellTip = $derived(
    desk.alertFeedKr.env === null && desk.alertFeedUs.env === null
      ? bellFailed.length
        ? `알림 센터 — ${bellFailed.join(' · ')} 알림 조회 실패 · 누르면 원인`
        : '알림 센터 — 불러오는 중'
      : `알림 센터 — 새 알림 ${unseen}건${unseenProtect ? ' · 보유 보호 포함' : ''}${bellFailed.length ? ` · ${bellFailed.join(' · ')} 조회 실패(그 시장은 세지 못함)` : ''} · 누르면 목록`,
  );

  function openPalette(event: MouseEvent) {
    overlays.open('modal', { type: 'palette' }, { returnFocus: event.currentTarget as HTMLElement });
  }
</script>

<header class="topbar">
  <div class="t1">
    <a class="mark" href={router.href('/brief')} aria-label="TERDIEN STOCK TRADING DESK — 브리핑으로">
      <span class="word">TERDIEN</span>
    </a>
    <button
      type="button"
      class="rail-toggle"
      onclick={() => rail.toggle()}
      aria-controls="desk-rail"
      aria-expanded={!rail.collapsed}
      aria-label={rail.collapsed ? '레일 펼치기' : '레일 접기'}
      use:tip={rail.collapsed ? '레일 펼치기' : '레일 접기'}
    >
      <svg viewBox="0 0 20 20" width="18" height="18" aria-hidden="true">
        <rect x="2.75" y="3.75" width="14.5" height="12.5" rx="2" fill="none" stroke="currentColor" stroke-width="1.4" />
        <path d="M7.5 4v12" stroke="currentColor" stroke-width="1.4" />
        <path d={rail.collapsed ? 'm11 8 2 2-2 2' : 'm13 8-2 2 2 2'} fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
    {#if desk.fixture}
      <span class="fixture" use:tip={'고정 예제 데이터(개발 빌드 ?fixtures=, Rust 골든) — 실데이터가 아닙니다'}>
        FIXTURE<span class="visually-hidden">{' — '}고정 예제 데이터, 실데이터 아님</span>
      </span>
    {/if}
  </div>

  <div class="t2">
    <button
      type="button"
      id="desk-search"
      class="search"
      class:open={paletteOpen}
      onclick={openPalette}
      aria-keyshortcuts="/ Control+K"
      aria-haspopup="dialog"
      aria-expanded={paletteOpen}
      aria-label="검색 — 종목·페이지 (/ 또는 Ctrl K)"
    >
      <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><circle cx="11" cy="11" r="7" fill="none" stroke="currentColor" stroke-width="2" /><path d="M20 20l-3.5-3.5" stroke="currentColor" stroke-width="2" stroke-linecap="round" /></svg>
      <span class="ph">종목·페이지 검색</span>
      <span class="keys" aria-hidden="true"><kbd>/</kbd><kbd>Ctrl K</kbd></span>
    </button>
  </div>

  <div class="t3">
    <IndexTape />
  </div>

  <div class="t4">
    {#if desk.staleReads.length}
      <!-- 서버가 새 계산을 기다리는 동안 지난 값으로 답한 곳 — 폰은 툴팁이 없어 눌러서 목록을 연다. -->
      <button
        type="button"
        class="stale-reads"
        bind:this={staleBtn}
        aria-expanded={staleOpen}
        aria-label="지난 값으로 보이는 곳 {desk.staleReads.length}곳 — 목록 열기"
        onclick={() => (staleOpen = !staleOpen)}
      >
        지난 값 {desk.staleReads.length}
      </button>
      {#if staleOpen && staleBtn}
        <AnchorPopover anchor={staleBtn} label="지난 값으로 보이는 곳" side="below" width={300} onclose={() => (staleOpen = false)}>
          <p class="stale-h">새 계산이 끝날 때까지 지난 값을 보여 주는 곳</p>
          <ul class="stale-list">
            {#each desk.staleReads as r (r.path)}
              <li><b>{readName(r.path)}</b> <span>{r.line}</span></li>
            {/each}
          </ul>
        </AnchorPopover>
      {/if}
    {/if}
    <span class="hide-md"><SessionClock /></span>
    <span class="hide-md"><SessionChip /></span>

    <button
      type="button"
      class="mode"
      onclick={() => overlays.open('drawer', { type: 'safety' })}
      use:tip={modeTip}
      aria-label="{modeLabel} — 운용 상태 열기"
    >
      {#if !data}
        {#if safety.kind === 'error'}
          <span class="m none">모드 —</span>
        {:else}
          <Skeleton width="64px" height="10px" />
        {/if}
      {:else if data.mode === null}
        <!-- 모드를 모르면 빈 상자 대신 러너 상태(서버 runner.alive) + 주문 능력 — 2026-10-11 D5. 모드 미상 사유는 툴팁. -->
        <span class="ring" aria-hidden="true"></span>
        <span class="m none">러너 {data.runner?.alive === true ? '가동' : data.runner?.alive === false || data.runner?.lifecycle_state === 'STOPPED' ? '정지' : data.runner === null ? '기록 없음' : say('lifecycle', data.runner.lifecycle_state, '가동 여부 값 없음')}</span>
        {#if orderCapabilityNote(data).badge}<span class="oc">· {orderCapabilityNote(data).badge}</span>{/if}
      {:else}
        <span class="pulse" aria-hidden="true"></span>
        <span class="m">{say('mode', data.mode)}</span>
        {#if orderCapabilityNote(data).badge}<span class="oc">· {orderCapabilityNote(data).badge}</span>{/if}
      {/if}
    </button>

    <button
      type="button"
      class="req hide-sm"
      onclick={() => overlays.open('drawer', { type: 'caution', focus: 'requests' })}
      use:tip={requestsTip}
      aria-label={!data
        ? safety.kind === 'error'
          ? '조치 요청 — 안전 조회 실패 — 목록 열기'
          : '조치 요청 불러오는 중 — 목록 열기'
        : requests && requests.open !== null ? `조치 요청 ${requests.open}건 — 목록 열기` : `조치 요청 수 값 없음 — ${reasonText(requests?.blank_reason ?? data.blank_reason)} — 목록 열기`}
    >
      요청 <span class="tnum">{requests?.open ?? '—'}</span>
    </button>

    <!-- 폰에서는 종이 들어갈 폭을 위해 테마 단추를 접는다 — 같은 전환이 더보기 시트에 있다. -->
    <button
      type="button"
      class="theme hide-sm"
      onclick={() => prefs.cycleTheme()}
      use:tip={`화면 테마 — 지금 ${THEME_LABEL[prefs.theme]} · 누르면 다크 → 라이트 → 시스템`}
      aria-label="화면 테마 {THEME_LABEL[prefs.theme]} — 바꾸기"
    >
      <svg viewBox="0 0 20 20" width="18" height="18" aria-hidden="true">
        {#if prefs.theme === 'light'}
          <circle cx="10" cy="10" r="3.6" fill="currentColor" />
          <g stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
            <path d="M10 1.8v2.2M10 16v2.2M1.8 10H4M16 10h2.2M4.2 4.2l1.6 1.6M14.2 14.2l1.6 1.6M4.2 15.8l1.6-1.6M14.2 5.8l1.6-1.6" />
          </g>
        {:else if prefs.theme === 'system'}
          <circle cx="10" cy="10" r="7" fill="none" stroke="currentColor" stroke-width="1.4" />
          <path d="M10 3a7 7 0 0 1 0 14Z" fill="currentColor" />
        {:else}
          <path d="M15.5 12.6A6.6 6.6 0 0 1 7.4 4.5 6.6 6.6 0 1 0 15.5 12.6Z" fill="currentColor" />
        {/if}
      </svg>
    </button>

    <button
      type="button"
      class="bell"
      class:protect={unseenProtect}
      class:failed={bellFailed.length > 0}
      onclick={(event) => overlays.open('drawer', { type: 'alerts' }, { returnFocus: event.currentTarget as HTMLElement })}
      use:tip={bellTip}
      aria-label="{bellTip}"
    >
      <svg viewBox="0 0 20 20" width="18" height="18" aria-hidden="true">
        <path d="M10 2.6a5 5 0 0 0-5 5v3.2l-1.4 2.5h12.8L15 10.8V7.6a5 5 0 0 0-5-5Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
        <path d="M8 15.6a2 2 0 0 0 4 0" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
      </svg>
      {#if bellFailed.length || unseen > 0}<span class="count tnum" aria-hidden="true">{bellFailed.length ? '!' : unseen > 99 ? '99+' : unseen}</span>{/if}
    </button>

    <button
      type="button"
      class="lamp"
      data-lamp={caution.lamp}
      onclick={() => overlays.open('drawer', { type: 'caution', focus: 'all' })}
      use:tip={`마스터 경보 — ${lampText}`}
      aria-label="마스터 경보: {lampText} — 주의 목록 열기"
    >
      <span class="bulb" aria-hidden="true"></span>
    </button>
  </div>
</header>

<style>
  /* TERDIEN 시안 상단 바(Main.dc.html .top): 높이 52 · 글자 마크 · 둥근 검색 캡슐 228 · 남은 폭 = 지수 테이프 · 오른쪽 12.5px 한 줄. */
  .topbar {
    display: grid;
    grid-template-columns: auto 228px minmax(0, 1fr) auto;
    align-items: center;
    gap: 14px;
    height: var(--topbar-h);
    padding: 0 14px;
    background: var(--glass);
    backdrop-filter: blur(16px) saturate(140%);
    -webkit-backdrop-filter: blur(16px) saturate(140%);
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }

  @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
    .topbar {
      background: var(--bg);
    }
  }

  @media (prefers-reduced-transparency: reduce) {
    .topbar {
      backdrop-filter: none;
      -webkit-backdrop-filter: none;
      background: var(--bg);
    }
  }

  .t1,
  .t2,
  .t3,
  .t4 {
    min-width: 0;
    display: flex;
    align-items: center;
  }

  .t1 {
    gap: 4px;
  }

  .t3 {
    height: 100%;
  }

  .t4 {
    gap: 8px;
    justify-content: flex-end;
    font-size: 12.5px;
  }

  .mark {
    display: inline-flex;
    align-items: center;
    height: 32px;
    padding: 0 4px;
    border-radius: var(--r-chip);
    color: var(--ink);
  }

  .word {
    font: 600 14px / 1 var(--f-mono);
    letter-spacing: 0.08em;
  }

  .rail-toggle,
  .theme {
    flex: none;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    color: var(--ink2);
    border-radius: var(--r-ctl);
    transition:
      color var(--dur-hover) var(--ease),
      background var(--dur-hover) var(--ease);
  }

  .rail-toggle {
    color: var(--ink3);
  }

  .rail-toggle:hover,
  .theme:hover {
    color: var(--ink);
    background: var(--s2);
  }

  /* 서버가 보관본으로 답한 러너 조회 — 오래된 값을 현재처럼 보이지 않게(served.ts). */
  .stale-reads {
    flex: none;
    font: 600 var(--fs-12) / 1 var(--f-sans);
    white-space: nowrap;
    color: var(--ink);
    background: none;
    border: 1px solid var(--warn);
    border-radius: var(--r-chip);
    padding: 4px 6px;
    cursor: pointer;
  }

  .stale-h {
    margin: 0 0 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .stale-list {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .stale-list b {
    font-weight: 600;
  }

  .stale-list span {
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .fixture {
    flex: none;
    font: 600 var(--fs-12) / 1 var(--f-mono);
    letter-spacing: 0.06em;
    color: var(--ink);
    border: 1px dashed var(--warn);
    border-radius: var(--r-chip);
    padding: 4px 6px;
  }

  /* 검색 캡슐 — 둥근 알약(시안 .cap). 펼치면 SearchPanel 이 이 자리에서 640px 로 열린다(MotionPalette). */
  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    min-width: 0;
    height: 32px;
    padding: 0 6px 0 12px;
    border: 1px solid var(--line2);
    border-radius: 999px;
    background: transparent;
    color: var(--ink3);
    text-align: left;
    transition:
      border-color var(--dur-hover) var(--ease),
      background var(--dur-hover) var(--ease);
  }

  .search:hover {
    background: var(--s2);
  }

  .search:active {
    transform: scale(0.98);
  }

  /* 펼친 검색 패널이 캡슐 자리를 덮는 동안 캡슐은 숨긴다(닫히며 패널이 캡슐 모양으로 접히면 다시 보인다). */
  .search.open {
    opacity: 0;
  }

  .search svg {
    flex: none;
    color: var(--ink3);
  }

  .ph {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .keys {
    flex: none;
    display: flex;
    gap: 4px;
  }

  .keys kbd {
    font: 400 10.5px / 16px var(--f-mono);
    padding: 0 5px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: none;
    color: var(--ink3);
  }

  /* 모드 배지(시안 .badge) — 면 --s3 · 고정폭 11px · 넓은 자간 · 맥박 점(고리 1→2.6, 2.4s). */
  .mode {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: 22px;
    padding: 0 8px;
    border-radius: var(--r-chip);
    background: var(--s3);
    white-space: nowrap;
    transition: background var(--dur-hover) var(--ease);
  }

  .mode:hover {
    background: var(--line2);
  }

  .m {
    font: 600 11px / 1 var(--f-mono);
    letter-spacing: 0.08em;
    color: var(--ink);
  }

  /* 한글 상태 말은 고정폭이 아니라 본문 서체로. */
  .m.none {
    font: 500 var(--fs-12) / 1 var(--f-sans);
    letter-spacing: 0;
    color: var(--ink2);
  }

  .oc {
    font: 500 11px / 1 var(--f-sans);
    color: var(--ink2);
  }

  .mode .oc {
    flex: none;
  }

  .ring {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    border: 1.5px solid var(--ink3);
  }

  .pulse {
    position: relative;
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--live);
  }

  .pulse::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: 50%;
    border: 1px solid var(--live);
    animation: ring var(--dur-pulse) var(--ease) infinite;
  }

  @keyframes ring {
    from {
      transform: scale(1);
      opacity: 0.9;
    }
    to {
      transform: scale(2.6);
      opacity: 0;
    }
  }

  /* 요청 n — 상자 없는 글자 단추(시안 .req). */
  .req {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 26px;
    padding: 0 8px;
    border-radius: var(--r-chip);
    font-size: 12.5px;
    color: var(--ink2);
    white-space: nowrap;
    transition: background var(--dur-hover) var(--ease);
  }

  .req:hover {
    background: var(--s2);
  }

  .req .tnum {
    min-width: 1ch;
    font-family: var(--f-mono);
    color: var(--ink);
  }

  /* 알림 종 — 새 알림 수는 종 오른쪽 위 작은 원(시안). 새 보유 보호·조회 실패 = 주의 색. */
  .bell {
    position: relative;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: var(--r-ctl);
    color: var(--ink2);
    transition:
      color var(--dur-hover) var(--ease),
      background var(--dur-hover) var(--ease);
  }

  .bell:hover {
    color: var(--ink);
    background: var(--s2);
  }

  .bell .count {
    position: absolute;
    top: 3px;
    right: 2px;
    min-width: 14px;
    height: 14px;
    padding: 0 3px;
    border-radius: 7px;
    background: var(--up);
    color: #fff;
    font: 600 9.5px / 14px var(--f-mono);
    text-align: center;
  }

  .bell.protect .count,
  .bell.failed .count {
    background: var(--warn);
  }

  /* 마스터 경보 램프(시안 .lamp) — 8px 점: 미확인 = 주의 색 깜빡(1.1s) · 확인됨 = 주의 색 고정 · 정상 = 빈 원 · 확인 중 = 점선 원. */
  .lamp {
    display: inline-grid;
    place-items: center;
    width: 28px;
    height: 32px;
    border-radius: var(--r-ctl);
    transition: background var(--dur-hover) var(--ease);
  }

  .lamp:hover {
    background: var(--s2);
  }

  .bulb {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    border: 1.5px solid var(--line2);
  }

  [data-lamp='unknown'] .bulb {
    border-style: dashed;
  }

  [data-lamp='blink'] .bulb,
  [data-lamp='steady'] .bulb {
    border-color: var(--warn);
    background: var(--warn);
  }

  [data-lamp='blink'] .bulb {
    animation: blink var(--dur-lamp) steps(1, end) infinite;
  }

  @keyframes blink {
    50% {
      opacity: 0.25;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .pulse::after {
      display: none;
    }
  }

  :global(:root[data-motion='reduce']) .pulse::after {
    display: none;
  }

  /* 단축키 표기는 넓은 화면에서만(시안 1440 = 보임) — 그보다 좁으면 캡슐을 좁혀 테이프에 폭을 준다. */
  @media (max-width: 1360px) {
    .keys {
      display: none;
    }

    .topbar {
      grid-template-columns: auto 176px minmax(0, 1fr) auto;
    }
  }

  @media (max-width: 1100px) {
    .topbar {
      grid-template-columns: auto auto minmax(0, 1fr) auto;
    }

    .ph,
    .hide-md {
      display: none;
    }

    .search {
      flex: none;
      width: 32px;
      padding: 0;
      justify-content: center;
    }
  }

  /* 폰(시안 PhoneBrief): 위 줄 [마크 | 검색 | 모드·종·램프] 52px + 테이프 한 줄 40px. */
  @media (max-width: 760px) {
    .topbar {
      grid-template-columns: auto minmax(36px, 1fr) auto;
      grid-template-areas:
        't1 t2 t4'
        't3 t3 t3';
      height: auto;
      column-gap: var(--sp-8);
      row-gap: 0;
      padding: env(safe-area-inset-top, 0px) 12px 0;
    }

    .t1 {
      grid-area: t1;
      height: 44px;
    }

    .t2 {
      grid-area: t2;
      justify-content: flex-end;
    }

    .t3 {
      grid-area: t3;
      height: 34px;
      border-top: 1px solid var(--line);
      margin: 0 -12px;
      padding: 0 8px;
    }

    .t4 {
      grid-area: t4;
      gap: 2px;
    }

    .hide-sm,
    .oc,
    .rail-toggle {
      display: none;
    }

    /* 폰 검색 = 남은 폭 전부 쓰는 알약(시안 PhoneBrief). */
    .search {
      width: 100%;
      height: 30px;
      padding: 0 10px;
      justify-content: flex-start;
    }

    .search .ph {
      display: block;
      font-size: var(--fs-12);
    }

    /* 손가락 누름 영역 36px(2026-09-28 폰 점검 40 → 2026-10-21 밀도 — 머리 높이 44 에 맞춤). */
    .theme,
    .lamp,
    .bell {
      width: 36px;
      height: 36px;
    }

    .mode {
      height: 24px;
      gap: 5px;
      padding: 0 6px;
    }

    .m.none {
      font-size: 11.5px;
    }

    .mark {
      min-height: 36px;
    }

    .word {
      font-size: 13px;
      letter-spacing: 0.06em;
    }
  }
</style>
