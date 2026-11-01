<script lang="ts">
  /**
   * O 오늘 후보(2026-11-01 시안 A — DESK-1101 §5-2 ③, §5-10: 옛 러너 후보 FocusZone 과 자동매매 AutoZone 을 합침). 원천 = 후보 장부
   * (`ui.ai_selection.v1`, RUN P1-2 — 아직 진입할 수 있는 단계만 `stage=` 로 물은 답, TodayBoard 가 받아 시장 판독과 같이 씀). 자동매매 › 후보 ·
   * 종목 화면과 같은 행 · 같은 칸(`candidateLedger.ts`) — 장부 행 하나 = 종목 하나 = 한 줄(따로 묶지 않음): 이름 · AI 최종 등급(있으면) · 단계 ·
   * 현재가 → 진입가 · 진입까지, 그 아래 이유 한 줄(서버 문장). 정렬 = 진입가까지 가까운 순(서버 bp, 값 순서만 — briefRows).
   * 머리 아래 한 줄 = 장부가 센 단계별 종목 수(`counts.stages` — 행과 같은 수, 러너 레인 레코드 수가 아님 · §5-11 같은 이름 다른 값 금지) ·
   * 오늘 체결 · 켜진 제어(`ui.runtime_auto.v1`). 보유 수는 싣지 않는다(브리핑에 보유 없음 — 정민님 10-25).
   * 폰 = 다섯 줄(이름 · 단계 | 진입까지), 전체는 [전체 보기] 시트.
   */
  import type { AiRow, AiSelectionData } from '../../../data/aiSelection';
  import { desk } from '../../../data/client.svelte';
  import type { FetchError } from '../../../data/protocol';
  import type { RuntimeAutoData } from '../../../data/runtime';
  import { kstHm } from '../../../format';
  import { say } from '../../../glossary';
  import { analysisPath } from '../../../nav';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { BRIEF_STAGES, briefRows, ledgerCells } from '../../auto/candidateLedger';
  import { fillsTodayText } from '../../auto/view';
  import { systemWords } from '../../system/words';
  import { V2_ZONES } from '../board';
  import Zone from '../Zone.svelte';

  let { market, ai, aiError }: { market: BriefMarket; ai: AiSelectionData | null; aiError: FetchError | null } = $props();

  const SHOWN = 8;

  const mine = $derived(ai !== null && ai.market === market ? ai : null);
  const rows = $derived(mine ? briefRows(mine.rows) : []);
  const autoData = $derived((market === 'KR' ? desk.runtimeAutoKr : desk.runtimeAutoUs).env?.data ?? null);

  const meta = $derived.by(() => {
    if (mine === null) return aiError ? { tone: 'warn' as const, text: '후보 장부를 받지 못함', tip: aiError.message } : '';
    if (mine.run?.finished_at) return { tone: 'ok' as const, text: `AI 분석 ${kstHm(mine.run.finished_at, now.minute)}`, tip: `${mine.session ?? ''} 세션 후보 장부 — 아직 진입할 수 있는 단계만` };
    if (mine.running) return { tone: 'muted' as const, text: 'AI 선정 도는 중', tip: '도는 중이라 AI 최종 등급이 아직 없는 행이 있음' };
    return { tone: 'muted' as const, text: 'AI 선정 전', tip: mine.run_blank_reason ?? mine.session_blank_reason ?? 'AI 선정 실행 기록 없음' };
  });

  function controlText(d: RuntimeAutoData): string | null {
    const k = d.control?.kill;
    if (k?.engaged) return `킬 켜짐${k.reason ? ` — ${systemWords(k.reason).text}` : ''}`;
    return d.control?.paused ? '일시정지' : null;
  }

  const nameOf = (r: AiRow) => r.name ?? r.symbol ?? r.instrument_id;
  const go = (r: AiRow) => (r.symbol ? () => router.navigate(analysisPath(market, r.symbol!)) : undefined);
</script>

{#snippet funnel(d: AiSelectionData)}
  {@const ctl = autoData ? controlText(autoData) : null}
  <p class="fn">
    {#each BRIEF_STAGES as s, i (s)}
      <span class="st"><span class="k">{say('ledgerStage', s)}</span> <span class="v tnum" class:hot={(s === 'SIGNAL' || s === 'ORDER') && d.counts.stages[s] > 0}>{d.counts.stages[s].toLocaleString('ko-KR')}</span></span>{#if i < BRIEF_STAGES.length - 1}<span class="arr" aria-hidden="true">›</span>{/if}
    {/each}
    {#if autoData}
      <span class="sep" aria-hidden="true">·</span>
      <span use:tip={autoData.today?.fills_blank_reason ?? null}><span class="k">오늘 체결</span> <span class="tnum">{autoData.today?.fills ? fillsTodayText(autoData.today.fills) : '—'}</span></span>
    {/if}
    {#if ctl}<span class="sep" aria-hidden="true">·</span><span class="ctl">{ctl}</span>{/if}
  </p>
{/snippet}

<Zone id="O" title={V2_ZONES.O.title} {meta} action={{ href: '/auto/candidates', label: '자동매매 › 후보 →' }}>
  {#snippet body(brief)}
    {#if mine === null}
      {#if aiError}<p class="tv-gap"><span class="tv-tag">받지 못함</span><span>후보 장부 — {aiError.message}</span></p>{:else}<SkLines lines={6} />{/if}
    {:else if mine.session === null}
      <p class="tv-mut">후보가 있는 세션 없음{mine.session_blank_reason ? ` — ${mine.session_blank_reason}` : ''}</p>
    {:else}
      {#if !brief}{@render funnel(mine)}{/if}
      {#if rows.length === 0}
        <p class="tv-mut">진입할 수 있는 후보 없음</p>
      {:else if brief}
        {#each rows.slice(0, 5) as r (r.key)}
          {@const c = ledgerCells(r)}
          <PhoneRow title={nameOf(r)} line={c.ai ? `${c.ai} · ${c.stage}` : c.stage} lineTone={c.hot || r.ai?.grade === 'FINAL' ? 'accent' : 'plain'} value={c.distance} note={c.distance ? '진입가까지' : c.current} onopen={go(r)} />
        {/each}
      {:else}
        <ul class="list">
          {#each rows.slice(0, SHOWN) as r (r.key)}
            {@const c = ledgerCells(r)}
            <li>
              <span class="nm">{#if r.symbol}<button type="button" class="link" onclick={go(r)}>{nameOf(r)}</button>{:else}<span use:tip={r.name_blank_reason}>{nameOf(r)}</span>{/if}</span>
              <span class="gr">
                {#if c.ai}<span class="tv-tag {r.ai?.grade === 'FINAL' ? 'pt' : r.ai?.grade === 'WATCH' ? 'strong' : ''}" use:tip={r.ai?.one_line ?? null}>{c.ai}</span>{/if}
                <span class="stg" class:hot={c.hot} use:tip={r.wait.text}>{c.stage}</span>
              </span>
              <span class="px r tnum" use:tip={r.current?.blank_reason ?? r.entry_blank_reason ?? null}>{c.current ?? '—'} → {c.entry ?? '—'}</span>
              <span class="ds r tnum" use:tip={r.entry_distance_bp === null ? r.entry_distance_bp_blank_reason : '진입가까지(기준가 대비)'}>{c.distance ?? '—'}</span>
              <span class="sub">{c.reason}</span>
            </li>
          {/each}
        </ul>
        {#if rows.length > SHOWN}<p class="tv-mut foot">{rows.length}종목 중 {SHOWN} — 전부는 자동매매 › 후보</p>{/if}
      {/if}
    {/if}
  {/snippet}
</Zone>

<style>
  /* 단계별 수 한 줄 — 단계 이름(작게) · 수(고정폭), 상자 없이 › 와 · 로만. */
  .fn {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 8px;
    margin: 0 0 10px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .v {
    font-family: var(--f-mono);
    color: var(--ink);
  }

  .v.hot,
  .stg.hot {
    color: var(--pt);
  }

  .arr,
  .sep {
    color: var(--line2);
  }

  .ctl {
    color: var(--warn);
  }

  .list {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  /* 종목 한 줄 = 이름 · AI 최종 등급 · 단계 · 현재가 → 진입가 · 진입까지, 아래 이유 한 줄(시안 A candList). */
  .list li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto 168px 76px;
    column-gap: 12px;
    row-gap: 2px;
    align-items: baseline;
    padding: 8px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .nm {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .gr {
    display: inline-flex;
    align-items: baseline;
    gap: 8px;
    justify-content: flex-end;
  }

  .stg {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .r {
    text-align: right;
  }

  .px,
  .ds {
    font-family: var(--f-mono);
    font-size: var(--fs-13);
  }

  .sub {
    grid-column: 1 / -1;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .link {
    font: inherit;
    color: inherit;
    background: none;
    border: 0;
    padding: 0;
    cursor: pointer;
    text-align: left;
    transition: color var(--dur-hover) var(--ease);
  }

  .link:hover {
    color: var(--pt);
  }

  .foot {
    margin: 6px 0 0;
  }

  @media (prefers-reduced-motion: reduce) {
    .link {
      transition: none;
    }
  }

  @media (max-width: 1100px) {
    .list li {
      grid-template-columns: minmax(0, 1fr) auto auto;
    }

    .px {
      grid-column: 1 / -1;
      grid-row: 2;
      text-align: left;
    }
  }
</style>
