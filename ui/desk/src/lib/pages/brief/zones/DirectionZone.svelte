<script lang="ts">
  /**
   * K 방향 근거(2026-11-01 시안 A '판독 먼저' — DESK-1101 §5-2 ①, 옛 시장 방향 · 근거 구획): 근거마다 한 줄 격자 = 이름(+ 서버 의미 한 줄) ·
   * 값 · 1년 중 위치 막대(서버 백분위) · 판정(우호 · 중립 · 경계). 국장은 끝에 K200 풋/콜 미결제 한 줄(`options_read` — 서버 문장 · 순위)과
   * 파생 탭 이동 — 옵션 체인 정본은 파생 탭(§5-3), 오늘은 해석 한 줄만. 판정 게이지는 AI 시장 판독이 없을 때 그 자리에(DirectionVerdict).
   * 읽는 법 · 원천 · 기준일은 줄 툴팁(값의 사유 · 출처만), 판정 규칙은 머리 툴팁. 판정 · 백분위 · 문장은 서버 `ui.market_direction.v1` 그대로.
   * 폰 = 근거마다 한 행(이름 · 의미 | 값 · 판정), 전체는 [전체 보기] 시트.
   */
  import { desk } from '../../../data/client.svelte';
  import { directionOf, evidenceValue, leanTone, type DirectionEvidence } from '../../../data/marketDirection';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import PhoneTrack from '../../../widgets/PhoneTrack.svelte';
  import LoadingNote from '../../../widgets/state/LoadingNote.svelte';
  import { DERIV_TAB, V2_ZONES } from '../board';
  import type { BriefPhase } from '../phase';
  import Zone from '../Zone.svelte';

  let { market, phase }: { market: BriefMarket; phase: BriefPhase } = $props();

  const topic = $derived(desk.marketDirection);
  const data = $derived(topic.env?.data ?? null);
  const m = $derived(directionOf(data, market));
  const opt = $derived(market === 'KR' ? (data?.options_read ?? null) : null);

  const meta = $derived.by(() => {
    if (!m) return '';
    const asOf = m.evidence.map((e) => e.as_of).filter((d): d is string => !!d).sort().at(-1);
    return { tone: 'muted' as const, text: `근거 ${m.evidence.length}${asOf ? ` · ${asOf.slice(5)} 기준` : ''}`, tip: [`판정 규칙 ${data?.rule ?? ''}`, data?.rules.verdict, data?.rules.note].filter(Boolean).join(' — ') };
  });

  /** 줄 툴팁 = 읽는 법 · 원천 · 기준일(값의 사유 · 출처). */
  const rowTip = (e: DirectionEvidence) => [e.how, `${e.source}${e.as_of ? ` · ${e.as_of}` : ''}${e.stale ? ' · 지연' : ''}`].filter(Boolean).join(' · ');
  const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
</script>

<Zone id="K" title={phase === 'close' ? '내일 방향 근거' : V2_ZONES.K.title} {meta}>
  {#snippet body(brief)}
    {#if !m}
      {#if topic.kind === 'error'}
        <p class="none">{topic.error.message}</p>
      {:else}
        <LoadingNote label="방향 근거" />
      {/if}
    {:else if brief}
      {#each m.evidence as e (e.key)}
        <PhoneRow title={e.label} line={e.meaning ?? e.meaning_blank_reason} value={evidenceValue(e)} note={e.lean_word} />
      {/each}
      {#if opt?.sentence}
        <PhoneRow title="K200 풋/콜 미결제" line={opt.sentence} value={opt.put_call_oi !== null ? n2(opt.put_call_oi) : null} note={opt.lean_word} onopen={() => router.navigate(DERIV_TAB)} />
      {/if}
    {:else}
      <div class="grid" role="table" aria-label="방향 근거 — 값 · 1년 중 위치 · 판정">
        <div class="hd" role="row">
          <span role="columnheader">근거</span>
          <span role="columnheader" class="r">값</span>
          <span role="columnheader">이력 중 위치</span>
          <span role="columnheader" class="r">판정</span>
        </div>
        {#each m.evidence as e (e.key)}
          <div class="row" role="row" use:tip={rowTip(e)}>
            <span class="n" role="cell">{e.label}<small>{e.meaning ?? e.meaning_blank_reason ?? ''}</small></span>
            <span class="v tnum" role="cell">{evidenceValue(e)}{#if e.unit !== 'WORD' && e.band}<small>{e.band}</small>{/if}</span>
            <span class="p" role="cell">
              {#if e.percentile !== null}
                <PhoneTrack pos={e.percentile} label="{e.label} 이력 {e.window_points ?? ''}거래일 중 {e.percentile}%" mid={false} />
                <small class="tnum">{e.percentile}% · {e.window_points}거래일</small>
              {:else}
                <small>{e.percentile_blank_reason ?? ''}</small>
              {/if}
            </span>
            <span class="l r {leanTone(e.lean)}" role="cell">{#if e.lean_word}<i class="dot" aria-hidden="true"></i>{e.lean_word}{/if}</span>
          </div>
        {/each}
        {#if opt && (opt.sentence || opt.put_call_oi !== null)}
          <div class="row" role="row" use:tip={opt.as_of ? `KRX 옵션 일별 · ${opt.as_of}` : 'KRX 옵션 일별'}>
            <span class="n" role="cell">K200 풋/콜 미결제 · 전 월물<small>{opt.sentence ?? opt.sentence_blank_reason ?? ''}</small></span>
            <span class="v tnum" role="cell">{opt.put_call_oi !== null ? n2(opt.put_call_oi) : '—'}</span>
            <span class="p" role="cell">
              {#if opt.put_call_oi_rank !== null}<small class="tnum">최근 {opt.put_call_oi_points}거래일 중 {opt.put_call_oi_rank}번째</small>{/if}
            </span>
            <span class="l r {leanTone(opt.lean)}" role="cell">{#if opt.lean_word}<i class="dot" aria-hidden="true"></i>{opt.lean_word}{/if}</span>
          </div>
        {/if}
      </div>
      {#if market === 'KR'}
        <!-- 옵션 해석 한 줄(서버 k200_options.reading 첫 문장 — 나머지 문장은 툴팁) + 파생 탭 이동. 체인 정본은 파생 탭. -->
        {@const said = (desk.macroPanel.env?.data.k200_options?.reading?.lines ?? []).map((l) => l.text).filter((t): t is string => !!t)}
        <p class="deriv">
          {#if said.length}<span class="oi" use:tip={said.length > 1 ? said.slice(1).join(' · ') : null}>{said[0]}</span>{/if}
          <a href={router.href(DERIV_TAB)}>옵션 체인 · 행사가 분포 · IV 곡선은 파생 탭 →</a>
        </p>
      {/if}
    {/if}
  {/snippet}
</Zone>

<style>
  .grid {
    display: grid;
    min-width: 0;
  }

  .hd,
  .row {
    display: grid;
    grid-template-columns: minmax(0, 1.4fr) minmax(64px, auto) minmax(96px, 0.9fr) 52px;
    column-gap: 12px;
    align-items: center;
  }

  .hd {
    padding: 0 0 6px;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .row {
    padding: 9px 0;
    border-bottom: 1px solid var(--line);
  }

  .n {
    min-width: 0;
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  small {
    display: block;
    font-size: var(--fs-12);
    line-height: 1.4;
    color: var(--ink3);
    word-break: keep-all;
  }

  .v {
    font: 400 var(--fs-14) / 1.3 var(--f-mono);
    color: var(--ink);
    text-align: right;
  }

  .v small {
    font-family: var(--f-sans);
  }

  .p {
    display: grid;
    gap: 4px;
    min-width: 0;
  }

  .r {
    text-align: right;
  }

  .l {
    display: inline-flex;
    align-items: center;
    justify-content: flex-end;
    gap: 5px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .l.warn {
    color: var(--ink);
    font-weight: 600;
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--ink3);
  }

  .l.ok .dot {
    background: var(--ok);
  }

  .l.warn .dot {
    background: var(--warn);
  }

  .none {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .deriv {
    display: grid;
    gap: 4px;
    margin: 10px 0 0;
  }

  .oi {
    font-size: var(--fs-13);
    line-height: 1.5;
    color: var(--ink2);
    word-break: keep-all;
  }

  .deriv a {
    font-size: var(--fs-12);
    color: var(--ink2);
    transition: color var(--dur-hover) var(--ease);
  }

  .deriv a:hover {
    color: var(--pt);
  }

  @media (prefers-reduced-motion: reduce) {
    .deriv a {
      transition: none;
    }
  }
</style>
