<script lang="ts">
  /**
   * O 집중 종목 · 진입선 근처(v2 장중, V2BriefLive) — 러너 `ui.lists.v1` 의 오늘 후보 목록(봇이 오늘 장중 관찰하는 종목) 그대로:
   * 셋업(플레이북) · 진입 상태 · 현재가 · 진입선 E · E까지 ATR(서버 `arm_distance_atr_ppm`) · 손절 H · 무효 X · 등급.
   * 정렬 = E까지 ATR 가까운 순(값 순서만 — 서버 값). 거리 · 등급 · 상태는 화면이 만들지 않는다.
   * 2026-10-25 재구성(승인 시안 BriefPC "러너 후보 · 진입선 가까운 순"): 모든 단계에서 선다. 옛 H 후보 상위 5(최근 발굴 순)는 여기로 합쳤다 —
   * 폰 메인 = 진입선 가까운 6종목 한 줄씩(이름 · 셋업 · 현재가 — 시안 Main), 전체 12행은 [전체 보기] 시트. 값이 없는 칸은 비운다
   *   (거리 · 등급 · 셋업이 없으면 그 칸을 세우지 않는다 — 10-21 공백 칸 규칙), 진입 · 손절 · 무효는 기호(E · H · X) 없이 말로.
   * 머리에 러너 열린 후보 수(ui.candidate_row.v1 러너 레인 합, 서버 값)만 남기고 같은 후보를 두 구획에 세우지 않는다(10-21 규칙).
   */
  import { desk } from '../../../data/client.svelte';
  import type { ListsEnvelope, ListRow } from '../../../data/lists';
  import { say } from '../../../glossary';
  import { analysisPath } from '../../../nav';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { priceText } from '../../analysis/view';
  import { V2_ZONES } from '../board';
  import Zone from '../Zone.svelte';

  let { market, env, error }: { market: BriefMarket; env: ListsEnvelope | null; error: string | null } = $props();

  const block = $derived(env?.data.candidate ?? null);
  const rows = $derived.by((): ListRow[] => {
    const items = block?.items ?? [];
    return [...items].sort((a, b) => (a.arm_distance_atr_ppm ?? Infinity) - (b.arm_distance_atr_ppm ?? Infinity)).slice(0, 12);
  });
  /** 러너 열린 후보 수 — 후보 모델 러너 레인 합(서버 값). 레인이 없으면 null. */
  const openCount = $derived.by(() => {
    const lanes = desk.candidates.env?.data.markets[market]?.runner?.lanes ?? null;
    return lanes === null ? null : lanes.reduce((n, l) => n + l.count, 0);
  });
  const meta = $derived(
    env === null
      ? error
        ? { tone: 'warn' as const, text: '목록을 받지 못함', tip: error }
        : V2_ZONES.O.model
      : {
          tone: 'muted' as const,
          text: `${openCount !== null ? `열린 후보 ${openCount} · ` : ''}오늘 후보 ${block?.count ?? '—'}`,
          tip: '열린 후보 = 러너 레인 합 · 오늘 후보 = 러너 후보 목록(1분마다 게시) — 거리 · 등급 · 상태는 서버 값',
        },
  );
  /** 폰 요약 행 — 같은 종목의 후보가 여럿이면(셋업마다 한 후보) 가장 가까운 하나만. */
  const briefRows = $derived.by(() => {
    const seen = new Set<string>();
    return rows.filter((r) => {
      const key = r.symbol ?? r.instrument_id;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    }).slice(0, 6);
  });
  const atr = (ppm: number | null) => (ppm === null ? null : ppm / 1_000_000);
  /** 눈금 0 · 0.5 · 1.0 · 1.5 ATR 위 점 위치(배치 기하만). */
  const dotX = (d: number) => `${(Math.max(0, Math.min(1.5, d)) / 1.5) * 100}%`;
  const stateTone = (s: string) => (s === 'TRIGGERED' || s === 'ORDER_PENDING' ? 'pt' : s === 'WATCH' || s === 'ARMED' ? 'strong' : '');
</script>

<Zone id="O" title="러너 후보 · 진입선 가까운 순" {meta} action={{ href: '/auto/setups', label: '자동매매 › 셋업 →' }}>
  {#snippet body(brief)}
  {#if env === null}
    {#if error}<p class="tv-gap"><span class="tv-tag">받지 못함</span><span>후보 목록 — {error}</span></p>{:else}<SkLines lines={6} />{/if}
  {:else if block === null || block.items === null}
    <p class="tv-gap"><span class="tv-tag">원천 없음</span><span>러너 후보 목록을 읽지 못함 — {block?.blank_reason ?? '서버가 사유를 싣지 않음'}</span></p>
  {:else if rows.length === 0}
    <p class="tv-mut">오늘 후보 없음 — 러너가 오늘 장중 관찰하는 종목이 없다</p>
  {:else if brief}
    <ul class="one">
      {#each briefRows as r (r.candidate_id)}
        <li>
          <span class="nm">{#if r.symbol}<button type="button" class="link" onclick={() => router.navigate(analysisPath(market, r.symbol!))}>{r.name ?? r.symbol}</button>{:else}{r.name ?? r.instrument_id}{/if}</span>
          {#if r.playbook}<span class="pb">{say('playbook', r.playbook, r.playbook)}</span>{/if}
          <span class="px tnum">{r.quote ? priceText(r.quote.price) : ''}</span>
        </li>
      {/each}
    </ul>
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
                <span class="tnum" class:near={d <= 0.4}>{d <= 0 ? 'E 넘음' : `${d.toFixed(2)} ATR`}</span>
              </span>
            {/if}
          </span>
          <span class="gr r" use:tip={r.grade === null ? null : '등급(서버)'}>{r.grade ?? ''}</span>
          <span class="sub">
            {#if r.playbook}<span>{say('playbook', r.playbook, r.playbook)}</span> · {/if}<span class="tv-tag {stateTone(r.entry_state)}">{say('entryState', r.entry_state, r.entry_state)}</span>
            {#if r.entry !== null} · <span class="tnum">진입 {priceText(r.entry)}</span>{/if}
            {#if r.stop !== null} · <span class="tnum">손절 {priceText(r.stop)}</span>{/if}
            {#if r.structure_floor !== null} · <span class="tnum">무효 {priceText(r.structure_floor)}</span>{/if}
          </span>
        </li>
      {/each}
    </ul>
    <p class="tv-mut foot">눈금 0 · 0.5 · 1.0 · 1.5 ATR · 목록 {block.count ?? rows.length}종목 중 {rows.length}</p>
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
