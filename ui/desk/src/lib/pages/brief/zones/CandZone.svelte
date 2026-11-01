<script lang="ts">
  /**
   * O 오늘 후보(2026-11-01 시안 A — DESK-1101 §5-2 ③, §5-10: 옛 러너 후보 · 진입선 가까운 순 FocusZone 과 자동매매 AutoZone 을 합침):
   * 머리 아래 한 줄 = 러너 깔때기(`ui.runtime_auto.v1` — 열린 후보 › 셋업 준비 › 진입 조건 대기 › 진입 신호 › 주문 대기, 오늘 체결 · 보유 ·
   * 켜진 제어), 행 = 종목 하나 한 줄 — AI 최종 선정 행(`ui.ai_selection.v1`: 최종 후보(순위) · 관심 · 제외 · 관찰 — 서버 순서 · 묶음 그대로,
   * 이름 · 셋업 · AI 최종 등급 · 현재가 → 진입가 · 진입까지). 그 세션 AI 행이 없으면(선정 전 · 저장소 없음) 러너 후보 목록(`ui.lists.v1`
   * candidate — 진입선 가까운 순, 장전에 비었으면 러너 진입 대기 행)을 같은 한 줄로 — 그때 머리 줄이 AI 행이 없는 까닭(서버 사유)을 말한다.
   * 등급 · 거리 · 상태 · 순서는 서버 값(화면은 종목당 첫 행을 고르고 자를 뿐). 전부는 자동매매 › 후보.
   * 폰 = 종목 다섯 줄(이름 · 셋업 | 등급 · 진입까지), 전체는 [전체 보기] 시트.
   */
  import type { AiRow, AiSelectionData } from '../../../data/aiSelection';
  import { desk } from '../../../data/client.svelte';
  import type { ListRow, ListsEnvelope } from '../../../data/lists';
  import type { FetchError } from '../../../data/protocol';
  import type { CandidateRow, RuntimeAutoData } from '../../../data/runtime';
  import { kstHm } from '../../../format';
  import { say } from '../../../glossary';
  import { analysisPath } from '../../../nav';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { priceText as decimalPrice } from '../../analysis/view';
  import { fillsTodayText } from '../../auto/view';
  import { distanceText, gradeCell, nameOf, priceText, setupText, stateCell } from '../../auto/candidates';
  import { systemWords } from '../../system/words';
  import { V2_ZONES } from '../board';
  import Zone from '../Zone.svelte';

  let {
    market,
    ai,
    aiError,
    env,
    error,
  }: { market: BriefMarket; ai: AiSelectionData | null; aiError: FetchError | null; env: ListsEnvelope | null; error: string | null } = $props();

  const SHOWN = 8;

  // ── AI 선정 행(종목당 한 줄 — 서버 순서의 첫 행, 나머지 셋업 수는 `more`) ──
  const mine = $derived(ai !== null && ai.market === market ? ai : null);
  const aiRows = $derived.by((): { row: AiRow; more: number }[] => {
    const by = new Map<string, { row: AiRow; more: number }>();
    for (const r of mine?.rows ?? []) {
      const seen = by.get(r.instrument_id);
      if (seen) seen.more += 1;
      else by.set(r.instrument_id, { row: r, more: 0 });
    }
    return [...by.values()];
  });

  // ── 러너 후보 목록(AI 행이 없을 때 — 옛 FocusZone 과 같은 규칙) ──
  const block = $derived(env?.data.candidate ?? null);
  const listRows = $derived.by((): { row: ListRow; more: number }[] => {
    const items = [...(block?.items ?? [])].sort((a, b) => (a.arm_distance_atr_ppm ?? Infinity) - (b.arm_distance_atr_ppm ?? Infinity));
    const by = new Map<string, { row: ListRow; more: number }>();
    for (const r of items) {
      const key = r.symbol ?? r.instrument_id;
      const seen = by.get(key);
      if (seen) seen.more += 1;
      else by.set(key, { row: r, more: 0 });
    }
    return [...by.values()];
  });
  const auto = $derived(market === 'KR' ? desk.runtimeAutoKr : desk.runtimeAutoUs);
  const autoData = $derived(auto.env?.data ?? null);
  const entryBp = (r: CandidateRow) => r.distance?.entry?.distance_bp ?? null;
  /** 진입 대기 후보(러너 원천 — 서버가 진입선 근접으로 거른 행) 중 거리가 있는 행, 가까운 순 · 종목당 하나. 오늘 관찰 목록이 비었을 때. */
  const waiting = $derived.by((): CandidateRow[] => {
    const seen = new Set<string>();
    return (autoData?.waiting ?? [])
      .filter((r) => entryBp(r) !== null)
      .sort((a, b) => Math.abs(entryBp(a)!) - Math.abs(entryBp(b)!))
      .filter((r) => {
        const key = r.symbol ?? r.instrument_id;
        if (seen.has(key)) return false;
        seen.add(key);
        return true;
      });
  });
  const mode = $derived<'ai' | 'today' | 'waiting' | 'none'>(aiRows.length > 0 ? 'ai' : listRows.length > 0 ? 'today' : waiting.length > 0 ? 'waiting' : 'none');

  /** AI 행이 없는 까닭(서버 사유) — 받기 전이면 조회 상태. */
  const aiWhy = $derived(mine ? (mine.session_blank_reason ?? mine.run_blank_reason ?? mine.blank_reason ?? 'AI 선정 행 없음') : aiError ? `AI 선정 조회 실패 — ${aiError.message}` : '받는 중');

  const meta = $derived.by(() => {
    if (mode === 'ai' && mine) {
      const at = mine.run?.finished_at ? ` · AI 분석 ${kstHm(mine.run.finished_at, now.minute)}` : '';
      return { tone: 'ok' as const, text: `최종 후보 ${mine.counts.final}${at}`, tip: `${mine.session ?? ''} 세션 — 최종 후보 ${mine.counts.final} · 관심 ${mine.counts.watch} · 제외 ${mine.counts.reject} · 관찰 ${mine.counts.observe}` };
    }
    if (env === null && mode !== 'waiting') return error ? { tone: 'warn' as const, text: '목록을 받지 못함', tip: error } : '';
    return { tone: 'muted' as const, text: mode === 'waiting' ? `AI 선정 전 · 진입 대기 ${waiting.length}` : `AI 선정 전 · 러너 후보 ${listRows.length}`, tip: aiWhy };
  });

  // ── 러너 깔때기 한 줄(옛 AutoZone) ──
  const FUNNEL = ['CANDIDATES', 'SCENARIO_READY', 'ARMED', 'TRIGGERED', 'ORDERS_WAITING'] as const;
  const stage = (d: RuntimeAutoData, id: string) => d.funnel?.stages.find((s) => s.stage === id) ?? null;
  function controlText(d: RuntimeAutoData): string | null {
    const k = d.control?.kill;
    if (k?.engaged) return `킬 켜짐${k.reason ? ` — ${systemWords(k.reason).text}` : ''}`;
    return d.control?.paused ? '일시정지' : null;
  }

  const bpText = (bp: number) => `${bp > 0 ? '+' : bp < 0 ? '−' : ''}${(Math.abs(bp) / 100).toFixed(2)}%`;
  const atr = (ppm: number | null) => (ppm === null ? null : ppm / 1_000_000);
  const go = (symbol: string | null) => (symbol ? () => router.navigate(analysisPath(market, symbol)) : undefined);
</script>

{#snippet funnel(d: RuntimeAutoData)}
  {@const ctl = controlText(d)}
  <p class="fn" use:tip={d.funnel?.rule ?? d.candidates_blank_reason ?? null}>
    {#if d.funnel}
      {#each FUNNEL as id, i (id)}
        {@const s = stage(d, id)}
        <span class="st" use:tip={s?.blank_reason ?? null}><span class="k">{say('runnerFunnel', id)}</span> <span class="v tnum" class:hot={id === 'TRIGGERED' && (s?.count ?? 0) > 0}>{s?.count ?? '—'}</span></span>{#if i < FUNNEL.length - 1}<span class="arr" aria-hidden="true">›</span>{/if}
      {/each}
    {:else}
      <span class="k">후보 단계 정보 없음</span>
    {/if}
    <span class="sep" aria-hidden="true">·</span>
    <span use:tip={d.today?.fills_blank_reason ?? null}><span class="k">오늘 체결</span> <span class="tnum">{d.today?.fills ? fillsTodayText(d.today.fills) : '—'}</span></span>
    <span class="sep" aria-hidden="true">·</span>
    <span use:tip={d.positions === null ? d.positions_blank_reason : null}><span class="k">보유</span> <span class="tnum">{d.positions === null ? '—' : `${d.positions.length}종목`}</span></span>
    {#if ctl}<span class="sep" aria-hidden="true">·</span><span class="ctl">{ctl}</span>{/if}
  </p>
{/snippet}

{#snippet aiLine(x: { row: AiRow; more: number })}
  {@const r = x.row}
  {@const g = gradeCell(r)}
  {@const st = stateCell(r)}
  <li>
    <span class="nm">
      {#if r.symbol}<button type="button" class="link" onclick={go(r.symbol)}>{nameOf(r)}</button>{:else}<span use:tip={r.name_blank_reason}>{nameOf(r)}</span>{/if}
      <small>{setupText(r)}{#if x.more > 0} 외 셋업 {x.more}{/if}</small>
    </span>
    <span class="gr"><span class="tv-tag {g.tone === 'final' ? 'pt' : g.tone === 'watch' ? 'strong' : ''}" use:tip={g.tip ?? r.ai?.one_line ?? null}>{g.text}</span></span>
    <span class="px r tnum" use:tip={st.tip ?? st.text}>{priceText(r.current?.price ?? null) ?? '—'} → {priceText(r.entry) ?? '—'}</span>
    <span class="ds r tnum" use:tip={r.entry_distance_bp === null ? r.entry_distance_bp_blank_reason : '진입가까지(기준가 대비)'}>{distanceText(r.entry_distance_bp) ?? '—'}</span>
  </li>
{/snippet}

<Zone id="O" title={V2_ZONES.O.title} {meta} action={{ href: '/auto/candidates', label: '자동매매 › 후보 →' }}>
  {#snippet body(brief)}
    {#if !brief && autoData}{@render funnel(autoData)}{/if}
    {#if brief && mode === 'ai'}
      {#each aiRows.slice(0, 5) as x (x.row.key)}
        {@const g = gradeCell(x.row)}
        <PhoneRow title={nameOf(x.row)} line={setupText(x.row)} value={g.text} note={distanceText(x.row.entry_distance_bp)} onopen={go(x.row.symbol)} />
      {/each}
    {:else if brief && mode === 'today'}
      {#each listRows.slice(0, 5) as x (x.row.candidate_id)}
        {@const d = atr(x.row.arm_distance_atr_ppm)}
        <PhoneRow
          title={x.row.name ?? x.row.symbol ?? x.row.instrument_id}
          line={[x.row.playbook ? say('playbook', x.row.playbook, x.row.playbook) : null, say('entryState', x.row.entry_state, x.row.entry_state)].filter(Boolean).join(' · ')}
          value={d === null ? null : d <= 0 ? '진입선 넘음' : `${d.toFixed(2)} ATR`}
          note={x.row.quote ? decimalPrice(x.row.quote.price) : null}
          onopen={go(x.row.symbol)}
        />
      {/each}
    {:else if brief && mode === 'waiting'}
      {#each waiting.slice(0, 5) as r (r.candidate_id)}
        <PhoneRow title={r.name ?? r.symbol ?? r.instrument_id} line={r.playbook ? say('playbook', r.playbook, r.playbook) : null} value={bpText(entryBp(r)!)} note="진입선까지" onopen={go(r.symbol)} />
      {/each}
    {:else if mode === 'ai'}
      <ul class="list">
        {#each aiRows.slice(0, SHOWN) as x (x.row.key)}{@render aiLine(x)}{/each}
      </ul>
      {#if aiRows.length > SHOWN}<p class="tv-mut foot">{aiRows.length}종목 중 {SHOWN} — 전부는 자동매매 › 후보</p>{/if}
    {:else if mode === 'today'}
      <p class="why" use:tip={aiWhy}>AI 선정 행 없음 — 러너 후보 목록(진입선 가까운 순)</p>
      <ul class="list">
        {#each listRows.slice(0, SHOWN) as x (x.row.candidate_id)}
          {@const r = x.row}
          {@const d = atr(r.arm_distance_atr_ppm)}
          <li>
            <span class="nm">
              {#if r.symbol}<button type="button" class="link" onclick={go(r.symbol)}>{r.name ?? r.symbol}</button>{:else}<span use:tip={r.why.symbol ?? null}>{r.name ?? r.instrument_id}</span>{/if}
              <small>{r.playbook ? say('playbook', r.playbook, r.playbook) : ''}{#if x.more > 0} 외 셋업 {x.more}{/if}</small>
            </span>
            <span class="gr"><span class="tv-tag" use:tip={r.grade === null ? null : `셋업 카드 등급 ${r.grade}`}>{say('entryState', r.entry_state, r.entry_state)}</span></span>
            <span class="px r tnum" use:tip={[r.stop !== null ? `손절 ${decimalPrice(r.stop)}` : null, r.structure_floor !== null ? `무효 ${decimalPrice(r.structure_floor)}` : null].filter(Boolean).join(' · ') || null}>{r.quote ? decimalPrice(r.quote.price) : '—'} → {r.entry !== null ? decimalPrice(r.entry) : '—'}</span>
            <span class="ds r tnum" use:tip={d === null ? (r.why.arm_distance_atr ?? r.why.arm_distance_atr_ppm ?? '진입선까지 거리 없음') : '진입선까지(ATR 배수, 서버)'}>{d === null ? '—' : d <= 0 ? '진입선 넘음' : `${d.toFixed(2)} ATR`}</span>
          </li>
        {/each}
      </ul>
      {#if listRows.length > SHOWN}<p class="tv-mut foot">{listRows.length}종목 중 {SHOWN}</p>{/if}
    {:else if mode === 'waiting'}
      <p class="why" use:tip={aiWhy}>AI 선정 행 없음 — 러너 진입 대기 후보(진입선 가까운 순)</p>
      <ul class="list">
        {#each waiting.slice(0, SHOWN) as r (r.candidate_id)}
          <li>
            <span class="nm">
              {#if r.symbol}<button type="button" class="link" onclick={go(r.symbol)}>{r.name ?? r.symbol}</button>{:else}{r.name ?? r.instrument_id}{/if}
              <small>{r.playbook ? say('playbook', r.playbook, r.playbook) : ''}</small>
            </span>
            <span class="gr">{#if r.entry_state}<span class="tv-tag">{say('entryState', r.entry_state, r.entry_state)}</span>{/if}</span>
            <span class="px r tnum" use:tip={r.scenario?.stop ? `손절 ${decimalPrice(r.scenario.stop)}` : null}>{r.current?.price ? decimalPrice(r.current.price) : '—'} → {r.distance?.entry?.price ? decimalPrice(r.distance.entry.price) : '—'}</span>
            <span class="ds r tnum">{bpText(entryBp(r)!)}</span>
          </li>
        {/each}
      </ul>
    {:else if env === null && aiError === null && ai === null}
      <SkLines lines={6} />
    {:else}
      <p class="tv-gap"><span class="tv-tag">후보 없음</span><span>{block?.blank_reason ?? error ?? aiWhy}</span></p>
    {/if}
  {/snippet}
</Zone>

<style>
  /* 깔때기 한 줄 — 단계 이름(작게) · 수(고정폭), 상자 없이 › 와 · 로만. */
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

  .v.hot {
    color: var(--pt);
  }

  .arr,
  .sep {
    color: var(--line2);
  }

  .ctl {
    color: var(--warn);
  }

  .why {
    margin: 0 0 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .list {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  /* 종목 한 줄 = 이름(+ 셋업 작게) · 등급 · 현재가 → 진입가 · 진입까지(시안 A candList). */
  .list li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 88px 168px 76px;
    column-gap: 12px;
    align-items: center;
    min-height: 44px;
    padding: 6px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .nm {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .nm small {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .r {
    text-align: right;
  }

  .px,
  .ds {
    font-family: var(--f-mono);
    font-size: var(--fs-13);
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
      row-gap: 2px;
    }

    .ds {
      grid-column: 3;
    }

    .px {
      grid-column: 1 / -1;
      text-align: left;
    }
  }
</style>
