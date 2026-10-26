<script lang="ts">
  /**
   * 한 절의 '지금 값'(G15 — `ui.company_report_data.v1`, D1 가) — 리포트 빌더가 요청 시각에 만든 그 절의 배치 표(라이브 구획이 이미
   * 그리는 표 제외)와 빈 것의 원인 줄. 리포트가 없어도 그린다. 리포트 줄(ReportLine `tables={false}`)은 그 아래 문장만.
   * - 머리 한 줄: '지금 값 · {기준 시각}'(빌더 묶음 시각), 리스크 절은 공시 요지 상태(`digestLine` — 수는 서버 값, 원인은 레지스트리 말).
   * - 받는 중 · 실패(서버 문장 그대로 + [다시 시도]) · 그릴 표 없음(라이브가 다 그림)은 각각 한 줄.
   */
  import { kstHm } from '../../../format';
  import { digestLine } from '../../../glossary-report';
  import { now } from '../../../now.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import LoadingNote from '../../../widgets/state/LoadingNote.svelte';
  import { sectionValues, type ValuesSlot } from './reportData.svelte';
  import SectionTables from './SectionTables.svelte';
  import { partsEmpty, tableParts } from './sectionTables';

  let {
    values,
    sectionId,
    market,
    liveTables = [],
    columns = 2,
    echo = false,
    onretry,
  }: {
    /** 이 절의 조회 상태(아직 묻지 않았으면 null). */
    values: ValuesSlot | null;
    sectionId: string;
    market: 'KR' | 'US';
    /** 라이브 구획이 이미 그리는 표 id — 여기서는 그리지 않는다. */
    liveTables?: readonly string[];
    /** 표 배치 칸 수(반 칸 블록 안이면 1). */
    columns?: 1 | 2;
    /** 같은 탭의 앞 절이 이미 같은 받는 중 · 실패 줄을 보임 — 이 절은 그 줄을 쓰지 않는다(`ReportDataTracker.echoes`). */
    echo?: boolean;
    onretry: () => void;
  } = $props();

  const view = $derived(values?.status === 'ready' ? sectionValues(values.data, sectionId) : null);
  const parts = $derived(view ? tableParts(sectionId, view.tableIds, view.tables, view.inputs, liveTables) : null);
  const digest = $derived(view?.digest ? digestLine(view.digest) : null);
</script>

{#if echo && (values?.status === 'loading' || values?.status === 'failed')}
  <!-- 같은 탭 앞 절이 같은 줄을 이미 보임 — 한 번만. -->
{:else if values?.status === 'loading'}
  <div class="sv"><LoadingNote label="지금 값" verb="계산 중" since={values.since} /></div>
{:else if values?.status === 'failed'}
  <p class="sv err">
    <span use:tip={values.error.message}>지금 값 — {values.error.code === 'TIMEOUT' ? '응답 없음' : values.error.message}</span>
    <button type="button" class="act" onclick={onretry}>다시 시도</button>
  </p>
{:else if view && parts && (!partsEmpty(parts) || digest)}
  <div class="sv">
    <p class="head">
      지금 값 · {kstHm(view.as_of, now.minute)} 기준
      {#if values?.status === 'ready' && values.refreshError}
        <span class="mark" use:tip={`${values.refreshError.message} — 직전 값을 보임`}>· 갱신 실패</span>
        <button type="button" class="act" onclick={onretry}>다시 시도</button>
      {:else if values?.status === 'ready' && values.refreshing}
        <span class="mark" use:tip={'새 분석 세대를 받는 중 — 받을 때까지 직전 값을 보임'}>· 갱신 중</span>
      {/if}
    </p>
    {#if digest}<p class="digest" class:unknown={!digest.known} use:tip={digest.tip}>{digest.text}</p>{/if}
    <SectionTables {parts} evidence={view.evidence} {market} {columns} />
  </div>
{/if}

<style>
  .sv {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  p.err {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 8px;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mark {
    color: var(--ink2);
  }

  .digest {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .err {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .unknown {
    font-family: var(--f-mono);
    font-size: 0.92em;
  }

  .act {
    padding: 0 6px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .act:hover {
    border-color: var(--ink3);
  }
  /* 폰(≤ 760px): 사전에 없는 코드 글자도 13px 아래로 줄이지 않는다. */
  @media (max-width: 760px) {
    .unknown {
      font-size: max(13px, 0.92em);
    }
  }
</style>
