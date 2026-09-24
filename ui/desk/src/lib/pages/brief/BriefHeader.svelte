<script lang="ts">
  /**
   * 브리핑 머리줄(§5.1) — [통합 · 국장 · 미장] 선택(주소 `?m=`, 네 서브탭 공통) · 세션(ui.safety.v1 market_session 원문 —
   * 복제하지 않음) · 기준일 `header.session_date` · 기준 `header.basis` · as-of `header.export_as_of`(ui.briefing.v1).
   * 생산자가 기준일보다 이전이라 판정한 원천(`stale_sources`)은 호박 칩 한 개로(원천·날짜는 툴팁).
   */
  import { say } from '../../glossary';
  import { desk, retryTopic } from '../../data/client.svelte';
  import { currentError, describeError } from '../../data/protocol';
  import { ago, kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { router, type BriefMarket } from '../../router.svelte';
  import { sessionView } from '../../shell/session';
  import { tip } from '../../shell/tooltip.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';

  const MARKETS: readonly { id: BriefMarket; label: string }[] = [
    { id: 'all', label: '통합' },
    { id: 'KR', label: '국장' },
    { id: 'US', label: '미장' },
  ];

  const safety = $derived(desk.safety);
  const session = $derived.by(() => {
    const d = safety.env?.data;
    return d ? sessionView(d, now.ms) : null;
  });
  const sessionTip = $derived(
    session?.text ?? (safety.kind === 'error' ? `안전 조회 실패 — ${describeError(safety.error)}` : '세션 불러오는 중'),
  );

  const briefing = $derived(desk.briefing);
  const header = $derived(briefing.env?.data.header ?? null);
  /** 마지막 실패(실패 뒤 다시 받는 중에도 유지 — 깜빡임 없음). */
  const error = $derived(currentError(briefing));
  /** 값 없이 실패로 끝났으면 골격 대신 "—"(실패 사유·다시 시도는 표지 칸). */
  const failed = $derived(header === null && error !== null);
  const headerDefects = $derived(briefing.env?.data.row_defects.filter((d) => d.list.startsWith('$.data.header')) ?? []);
  const staleTip = $derived(
    header?.stale_sources?.map((s) => `${s.section} ${s.source_date ?? '—'} (기준일 ${s.session_date ?? '—'})`).join(' · ') ?? null,
  );
</script>

<div class="bh">
  <Segmented label="시장" options={MARKETS} value={router.briefMarket} onchange={(m) => router.setBriefMarket(m)} />

  <p class="sess" use:tip={sessionTip}>
    <span class="k">세션</span>
    {#if session === null}
      {#if safety.kind === 'error'}
        <span class="dim">안전 조회 실패</span>
      {:else}
        <Skeleton width="112px" height="12px" />
      {/if}
    {:else if session.kr === null}
      <span class="dim">미상</span>
    {:else}
      <span>국장 {session.kr} · 미장 {session.us}</span>
    {/if}
  </p>

  <dl class="basis" aria-busy={header === null && !failed}>
    <div>
      <dt>기준일</dt>
      <dd class="tnum">{#if header}{header.session_date ?? '—'}{:else if failed}—{:else}<Skeleton width="84px" height="12px" />{/if}</dd>
    </div>
    <div>
      <dt>기준</dt>
      <dd use:tip={header?.basis ? `원 코드 ${header.basis}` : null}>{#if header}{say('basis', header.basis)}{:else if failed}—{:else}<Skeleton width="148px" height="12px" />{/if}</dd>
    </div>
    <div>
      <dt>as-of</dt>
      <dd class="tnum">
        {#if header}
          {header.export_as_of ? `${kstStamp(header.export_as_of, now.ms)} (${ago(header.export_as_of, now.ms)})` : '—'}
        {:else if failed}
          —
        {:else}
          <Skeleton width="64px" height="12px" />
        {/if}
      </dd>
    </div>
  </dl>

  <!-- 표지 칸은 늘 자리를 잡아 둔다(빈 칸 = 폭 0 · 높이 한 줄) — 값이 온 뒤 표지가 생겨도 아래 칸이 밀리지 않는다(CLS 0). -->
  <div class="flags">
    {#if header}
      {#if header.status === 'UNAVAILABLE' || header.blank_reason}
        <span class="warn" use:tip={header.blank_reason}>{say('status', header.status, '상태 미상')}{header.blank_reason ? ` — ${header.blank_reason}` : ''}</span>
      {/if}
      {#if header.stale_sources && header.stale_sources.length > 0}
        <span class="warn" use:tip={staleTip}>기준일보다 이전 원천 {header.stale_sources.length}</span>
      {/if}
      {#if headerDefects.length}
        <span class="warn" use:tip={headerDefects.map((d) => d.reason).join(' · ')}>머리줄 형식 결함 {headerDefects.length}건</span>
      {/if}
    {:else if error}
      <button type="button" class="err" onclick={() => retryTopic('briefing')} use:tip={describeError(error)}>
        브리핑 조회 실패{briefing.kind === 'loading' ? ' — 다시 받는 중' : ' — 다시 시도'}
      </button>
    {/if}
  </div>
</div>

<style>
  .bh {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 20px;
    min-width: 0;
  }

  .sess {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 184px;
    height: 34px;
    font-size: var(--fs-14);
    color: var(--ink);
    white-space: nowrap;
  }

  .k,
  dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .dim {
    color: var(--ink3);
  }

  .basis {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 16px;
    margin: 0;
  }

  .basis div {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 34px;
  }

  /* 값 칸 폭 고정 — 골격 → 값으로 바뀌어도 옆 칸이 움직이지 않는다(§4.6). 넘치면 말줄임, 전문은 툴팁. */
  dd {
    margin: 0;
    display: flex;
    align-items: center;
    /* 높이 고정 — 골격(12px) → 글자(한 줄)로 바뀌어도 칸 자체가 움직이지 않는다. */
    height: 20px;
    font-size: var(--fs-14);
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .basis div:nth-child(1) dd {
    width: 88px;
  }

  .basis div:nth-child(2) dd {
    width: 216px;
  }

  .basis div:nth-child(3) dd {
    width: 168px;
  }

  /* 기준 폭 0 이라 줄바꿈 위치가 표지 유무와 무관하다 — 남은 폭을 채우고, 넘치는 표지는 말줄임(전문은 툴팁). */
  .flags {
    flex: 1 1 0;
    min-width: 0;
    min-height: 22px;
    display: flex;
    align-items: center;
    gap: 6px;
    overflow: hidden;
  }

  .warn,
  .err {
    flex: 0 1 auto;
    min-width: 0;
    height: 22px;
    line-height: 18px;
    font-size: var(--fs-12);
    color: var(--warn);
    border-radius: var(--r-chip);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .warn {
    background: var(--warn-soft);
    padding: 2px 6px;
  }

  .err {
    border: 1px solid var(--line2);
    padding: 1px 8px;
  }
</style>
