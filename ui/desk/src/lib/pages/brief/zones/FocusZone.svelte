<script lang="ts">
  /**
   * O 집중 종목 · 진입선 근처(v2 장중, V2BriefLive) — 러너 `ui.lists.v1` 의 오늘 후보 목록(봇이 오늘 장중 관찰하는 종목) 그대로:
   * 셋업(플레이북) · 진입 상태 · 현재가 · 진입선 E · E까지 ATR(서버 `arm_distance_atr_ppm`) · 손절 H · 무효 X · 등급.
   * 정렬 = E까지 ATR 가까운 순(값 순서만 — 서버 값). 거리 · 등급 · 상태는 화면이 만들지 않는다.
   * 2026-10-25 재구성(승인 시안 BriefPC "러너 후보 · 진입선 가까운 순"): 모든 단계에서 선다. 옛 H 후보 상위 5(최근 발굴 순)는 여기로 합쳤다 —
   * 폰 메인 = 진입선 가까운 6종목 한 줄씩(이름 · 셋업 · 현재가 — 시안 Main), 전체 12행은 [전체 보기] 시트. 값이 없는 칸은 비운다
   *   (거리 · 등급 · 셋업이 없으면 그 칸을 세우지 않는다 — 10-21 공백 칸 규칙), 진입 · 손절 · 무효는 기호(E · H · X) 없이 말로.
   * 머리에 러너 열린 후보 수(ui.candidate_row.v1 러너 레인 합, 서버 값)만 남기고 같은 후보를 두 구획에 세우지 않는다(10-21 규칙).
   * 2026-10-26 정민님 폰 점검(장전 05:45 — 열린 후보 503 인데 "오늘 후보 없음 — 러너가 오늘 장중 관찰하는 종목이 없다"): 오늘 장중 관찰 목록이
   * 아직 비었으면(장전) 러너의 진입 대기 후보(`ui.runtime_auto.v1` waiting — 서버가 진입선 근접으로 거른 행)를 진입선까지 거리(서버
   * `distance.entry.distance_bp`) 가까운 순으로 보인다. 둘 다 없을 때만 짧은 한 줄. 거리 · 상태는 서버 값 — 화면은 정렬만.
   */
  import { desk } from '../../../data/client.svelte';
  import type { ListsEnvelope, ListRow } from '../../../data/lists';
  import type { CandidateRow } from '../../../data/runtime';
  import { say } from '../../../glossary';
  import { analysisPath } from '../../../nav';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { priceText } from '../../analysis/view';
  import Zone from '../Zone.svelte';

  let { market, env, error }: { market: BriefMarket; env: ListsEnvelope | null; error: string | null } = $props();

  const block = $derived(env?.data.candidate ?? null);
  /** 종목 하나 = 한 줄(2026-11-01 정민님 "SK가스 4줄" — 패키지마다 시나리오가 따로라 같은 종목이 여러 줄로 섰다).
   *  진입선이 가장 가까운 시나리오가 그 줄, 나머지 수는 `more`. 정렬·묶음만 — 값은 서버 행 그대로. */
  const grouped = $derived.by((): { row: ListRow; more: number }[] => {
    const items = [...(block?.items ?? [])].sort((a, b) => (a.arm_distance_atr_ppm ?? Infinity) - (b.arm_distance_atr_ppm ?? Infinity));
    const byKey = new Map<string, { row: ListRow; more: number }>();
    for (const r of items) {
      const key = r.symbol ?? r.instrument_id;
      const seen = byKey.get(key);
      if (seen) seen.more += 1;
      else byKey.set(key, { row: r, more: 0 });
    }
    return [...byKey.values()];
  });
  const rows = $derived(grouped.slice(0, 12).map((g) => g.row));
  const moreOf = $derived(new Map(grouped.map((g) => [g.row.candidate_id, g.more])));
  /** 러너 열린 후보 수 — 후보 모델 러너 레인 합(서버 값). 레인이 없으면 null. */
  const openCount = $derived.by(() => {
    const lanes = desk.candidates.env?.data.markets[market]?.runner?.lanes ?? null;
    return lanes === null ? null : lanes.reduce((n, l) => n + l.count, 0);
  });
  /** 진입 대기 후보(러너 원천 — 서버가 진입선 근접으로 거른 행) 중 진입선까지 거리가 있는 행, 가까운 순 12. 오늘 관찰 목록이 비었을 때 쓴다. */
  const auto = $derived(market === 'KR' ? desk.runtimeAutoKr : desk.runtimeAutoUs);
  const entryBp = (r: CandidateRow) => r.distance?.entry?.distance_bp ?? null;
  const waiting = $derived.by((): CandidateRow[] => {
    const w = auto.env?.data.waiting ?? [];
    // 한 종목에 셋업 후보가 여럿이면 진입선이 가장 가까운 하나만(같은 이름이 두 줄로 서지 않게).
    const seen = new Set<string>();
    return w
      .filter((r) => entryBp(r) !== null)
      .sort((a, b) => Math.abs(entryBp(a)!) - Math.abs(entryBp(b)!))
      .filter((r) => {
        const key = r.symbol ?? r.instrument_id;
        if (seen.has(key)) return false;
        seen.add(key);
        return true;
      })
      .slice(0, 12);
  });
  /** 오늘 관찰 목록이 있으면 그것, 비었으면 진입 대기. */
  const mode = $derived<'today' | 'waiting' | 'none'>(rows.length > 0 ? 'today' : waiting.length > 0 ? 'waiting' : 'none');
  const meta = $derived(
    env === null && mode !== 'waiting'
      ? error
        ? { tone: 'warn' as const, text: '목록을 받지 못함', tip: error }
        : ''
      : {
          tone: 'muted' as const,
          text: [openCount !== null ? `열린 후보 ${openCount.toLocaleString('ko-KR')}` : null, mode === 'today' ? `오늘 관찰 ${block?.count ?? rows.length}` : mode === 'waiting' ? `진입 대기 ${waiting.length}` : null]
            .filter(Boolean)
            .join(' · '),
          tip:
            mode === 'waiting'
              ? '열린 후보 = 러너 레인 합 · 오늘 장중 관찰 목록이 아직 비어 러너의 진입 대기 후보를 진입선까지 거리 순으로 — 거리 · 상태는 서버 값'
              : '열린 후보 = 러너 레인 합 · 오늘 관찰 = 러너 후보 목록(1분마다 게시) — 거리 · 등급 · 상태는 서버 값',
        },
  );
  /** 진입선까지 거리(서버 bp) → "+0.06%" · "−1.20%". */
  function bpText(bp: number): string {
    const sign = bp > 0 ? '+' : bp < 0 ? '−' : '';
    return `${sign}${(Math.abs(bp) / 100).toFixed(2)}%`;
  }
  const waitName = (r: CandidateRow) => r.name ?? r.symbol ?? r.instrument_id;
  /** 폰 요약 행 — `rows` 가 이미 종목당 한 줄. */
  const briefRows = $derived(rows.slice(0, 6));
  const atr = (ppm: number | null) => (ppm === null ? null : ppm / 1_000_000);
  /** 눈금 0 · 0.5 · 1.0 · 1.5 ATR 위 점 위치(배치 기하만). */
  const dotX = (d: number) => `${(Math.max(0, Math.min(1.5, d)) / 1.5) * 100}%`;
  const stateTone = (s: string) => (s === 'TRIGGERED' || s === 'ORDER_PENDING' ? 'pt' : s === 'WATCH' || s === 'ARMED' ? 'strong' : '');
</script>

<Zone id="O" title="러너 후보 · 진입선 가까운 순" {meta} action={{ href: '/auto/candidates', label: '자동매매 › 후보 →' }}>
  {#snippet body(brief)}
  {#if brief && mode === 'waiting'}
    <!-- 폰 요약(2026-10-26 폰 문법) = 이름 | 진입선까지 거리(큰 숫자) · 셋업 한 줄. 현재가 · 진입 · 손절 · 상태는 시트. -->
    {#each waiting.slice(0, 5) as r (r.candidate_id)}
      {@const bp = entryBp(r)!}
      <PhoneRow
        title={waitName(r)}
        line={r.playbook ? say('playbook', r.playbook, r.playbook) : null}
        value={bpText(bp)}
        note="진입선까지"
        onopen={r.symbol ? () => router.navigate(analysisPath(market, r.symbol!)) : undefined}
      />
    {/each}
  {:else if brief && mode === 'today'}
    {#each briefRows.slice(0, 5) as r (r.candidate_id)}
      {@const d = atr(r.arm_distance_atr_ppm)}
      <PhoneRow
        title={r.name ?? r.symbol ?? r.instrument_id}
        line={[r.playbook ? say('playbook', r.playbook, r.playbook) : null, say('entryState', r.entry_state, r.entry_state)].filter(Boolean).join(' · ')}
        lineTone={stateTone(r.entry_state) === 'pt' ? 'accent' : 'plain'}
        value={d === null ? null : d <= 0 ? '진입선 넘음' : `${d.toFixed(2)} ATR`}
        note={r.quote ? priceText(r.quote.price) : null}
        onopen={r.symbol ? () => router.navigate(analysisPath(market, r.symbol!)) : undefined}
      />
    {/each}
  {:else if mode === 'waiting'}
    <!-- 장전 등 오늘 관찰 목록이 빈 때 = 러너 진입 대기 후보, 진입선까지 거리 가까운 순(서버 거리). -->
    <ul class="one">
      {#each brief ? waiting.slice(0, 6) : waiting as r (r.candidate_id)}
        {@const bp = entryBp(r)!}
        <li class:wide={!brief}>
          <span class="nm">{#if r.symbol}<button type="button" class="link" onclick={() => router.navigate(analysisPath(market, r.symbol!))}>{waitName(r)}</button>{:else}{waitName(r)}{/if}</span>
          {#if r.playbook}<span class="pb">{say('playbook', r.playbook, r.playbook)}</span>{:else}<span></span>{/if}
          <span class="px tnum" class:near={Math.abs(bp) <= 50}>진입선까지 {bpText(bp)}</span>
          {#if !brief}
            <span class="sub">
              {#if r.current?.price}<span class="tnum">현재가 {priceText(r.current.price)}</span>{/if}
              {#if r.distance?.entry?.price} · <span class="tnum">진입 {priceText(r.distance.entry.price)}</span>{/if}
              {#if r.scenario?.stop} · <span class="tnum">손절 {priceText(r.scenario.stop)}</span>{/if}
              {#if r.entry_state} · <span>{say('entryState', r.entry_state, r.entry_state)}</span>{/if}
            </span>
          {/if}
        </li>
      {/each}
    </ul>
  {:else if env === null}
    {#if error}<p class="tv-gap"><span class="tv-tag">받지 못함</span><span>후보 목록 — {error}</span></p>{:else}<SkLines lines={6} />{/if}
  {:else if block === null || block.items === null}
    <p class="tv-gap"><span class="tv-tag">받지 못함</span><span>러너 후보 목록 — {block?.blank_reason ?? '읽지 못함'}</span></p>
  {:else if rows.length === 0}
    <p class="tv-mut">진입선 가까운 후보 없음</p>
  {:else}
    <ul class="list">
      {#each rows as r (r.candidate_id)}
        {@const d = atr(r.arm_distance_atr_ppm)}
        <li>
          <span class="nm">{#if r.symbol}<button type="button" class="link" onclick={() => router.navigate(analysisPath(market, r.symbol!))}>{r.name ?? r.symbol}</button>{:else}<span class="name" use:tip={r.why.symbol ?? null}>{r.name ?? r.instrument_id}</span>{/if}</span>
          <span class="px r tnum" use:tip={r.quote ? r.quote.source : (r.why.quote ?? null)}>{r.quote ? priceText(r.quote.price) : '—'}</span>
          <span class="dcell" use:tip={d === null ? (r.why.arm_distance_atr ?? r.why.arm_distance_atr_ppm ?? 'E까지 거리 없음') : `진입선 E ${priceText(r.entry)}까지`}>
            {#if d !== null}
              <span class="dist">
                <span class="track" aria-hidden="true"><i class="tick" style:left="33.3%"></i><i class="tick" style:left="66.6%"></i><i class="dot" class:near={d <= 0.4} class:over={d <= 0} style:left={dotX(d)}></i></span>
                <span class="tnum" class:near={d <= 0.4}>{d <= 0 ? '진입선 넘음' : `${d.toFixed(2)} ATR`}</span>
              </span>
            {/if}
          </span>
          <span class="gr r" use:tip={r.grade === null ? null : '등급(서버)'}>{r.grade ?? ''}</span>
          <span class="sub">
            {#if r.playbook}<span>{say('playbook', r.playbook, r.playbook)}</span>{#if (moreOf.get(r.candidate_id) ?? 0) > 0}<span> 외 셋업 {moreOf.get(r.candidate_id)}</span>{/if} · {/if}<span class="tv-tag {stateTone(r.entry_state)}">{say('entryState', r.entry_state, r.entry_state)}</span>
            {#if r.entry !== null} · <span class="tnum">진입 {priceText(r.entry)}</span>{/if}
            {#if r.stop !== null} · <span class="tnum">손절 {priceText(r.stop)}</span>{/if}
            {#if r.structure_floor !== null} · <span class="tnum">무효 {priceText(r.structure_floor)}</span>{/if}
          </span>
        </li>
      {/each}
    </ul>
    {#if grouped.length > rows.length}<p class="tv-mut foot">{grouped.length}종목 중 {rows.length}</p>{/if}
  {/if}
  {/snippet}
</Zone>

<style>
  .one {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .one li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    column-gap: 12px;
    align-items: baseline;
    min-height: 40px;
    padding: 8px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .one .nm {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .one .pb {
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: right;
  }

  .one .px {
    text-align: right;
  }

  .one .px.near {
    color: var(--ink);
    font-weight: 600;
  }

  .one li.wide {
    row-gap: 2px;
  }

  .list {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .list li {
    display: grid;
    grid-template-columns: minmax(96px, 1.2fr) 88px minmax(140px, 1fr) 32px;
    column-gap: 12px;
    row-gap: 2px;
    align-items: center;
    padding: 8px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .nm {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .r {
    text-align: right;
  }

  .gr {
    color: var(--ink2);
  }

  .sub {
    grid-column: 1 / -1;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .link {
    font: inherit;
    font-weight: 600;
    color: inherit;
    text-align: left;
  }

  .link:hover {
    color: var(--pt);
  }

  .name {
    font-weight: 600;
  }

  @media (max-width: 760px) {
    .list li {
      grid-template-columns: minmax(0, 1fr) 76px 32px;
    }

    .dcell {
      grid-column: 1 / -1;
      grid-row: 2;
    }

    .sub {
      grid-row: 3;
    }
  }

  .dist {
    display: inline-flex;
    align-items: center;
    gap: 10px;
  }

  .track {
    position: relative;
    width: 96px;
    height: 10px;
    flex: none;
  }

  .track::before {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    top: 4px;
    height: 2px;
    background: var(--s3);
  }

  .tick {
    position: absolute;
    top: 1px;
    width: 1px;
    height: 8px;
    background: var(--line2);
  }

  .dot {
    position: absolute;
    top: 0;
    width: 10px;
    height: 10px;
    margin-left: -5px;
    border-radius: 50%;
    background: var(--ink3);
  }

  .dot.near {
    background: var(--ink);
  }

  .dot.over {
    background: var(--pt);
  }

  .near {
    color: var(--ink);
  }

  .foot {
    margin: 6px 0 0;
  }
</style>
