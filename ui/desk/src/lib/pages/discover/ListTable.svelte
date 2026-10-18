<script lang="ts">
  /**
   * 봇 목록 표(워치 · 후보 — `ui.lists.v1`, DESK-1018 §3.7) — 종목으로 묶은 행: 종목 · 지정 표지 · 최근 알림 점 · 현재가 · 오늘 % ·
   * 셋업(플레이북) · 등급 · 진입가까지 % · 손절선까지 %(무효선 X 는 툴팁) · 스토리 · 플레이북 · 결합 점수(서버 값) · 들어온 때 · 남은 수명 · 최신 공시/뉴스 ·
   * 다음 일정. 값이 없는 칸은 "—" 이고 툴팁에 서버 사유. 오늘 이 목록에서 빠진 종목은 회색 줄로 남기고 서버 이동 사유를 적는다.
   * 판정 · 순위를 만들지 않는다 — 서버 순서 그대로.
   */
  import type { ListMove, ListRow } from '../../data/lists';
  import { bySymbol } from '../../data/lists';
  import { kstStamp, pct } from '../../format';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { priceText } from '../analysis/view';

  let { market, rows, dropped = [], label }: { market: 'KR' | 'US'; rows: readonly ListRow[]; dropped?: readonly ListMove[]; label: string } = $props();

  const groups = $derived(bySymbol(rows));

  /** ppm 점수 → 0–1 두 자리(서버 값의 표기만). */
  const score = (ppm: number | null) => (ppm === null ? '—' : (ppm / 1_000_000).toFixed(2));
  /** bp → 부호 있는 %. */
  const bpPct = (bp: number | null) => (bp === null ? '—' : pct(bp / 100));
  const stamp = (iso: string | null) => (iso ? kstStamp(iso, now.minute) : '—');
  /** 값이 없는 칸의 서버 사유(툴팁). */
  const why = (r: ListRow, key: string) => r.why[key] ?? null;
</script>

<div class="tbl" role="table" aria-label={label}>
  <div class="tr head" role="row">
    <span role="columnheader">종목</span>
    <span class="num" role="columnheader">현재가 · 오늘</span>
    <span role="columnheader">셋업 · 등급</span>
    <span class="num" role="columnheader">진입가까지 · 손절선까지</span>
    <span class="num" role="columnheader">스토리 · 플레이북 · 결합</span>
    <span role="columnheader">들어온 때 · 남은 수명</span>
    <span role="columnheader">최신 공시 · 뉴스 · 다음 일정</span>
  </div>
  {#each groups as g (g.symbol)}
    {#each g.rows as r, i (r.candidate_id)}
      <div class="tr" role="row" class:cont={i > 0}>
        <span role="cell" class="who">
          {#if i === 0}
            <button type="button" class="link" onclick={() => router.navigate(analysisPath(market, g.symbol))}>{g.name ?? g.symbol}</button>
            <span class="dim">{g.symbol}</span>
            {#if r.flags === null}<span class="flag dim" use:tip={r.why.flags ?? null}>표지 읽지 못함</span>{:else}{#each r.flags as f (f.code)}<span class="flag" use:tip={f.text}>{f.text}</span>{/each}{/if}
            {#if r.latest_alert}<span class="alert" use:tip={`${say('alertTier', r.latest_alert.tier ?? '', '')} ${stamp(r.latest_alert.at)}`}>● {say('alertKind', r.latest_alert.kind, '알림')}</span>{/if}
          {/if}
          <span class="dim">{say('strategy', r.strategy_id, r.strategy_id)} · {say('entryState', r.entry_state, r.entry_state)}</span>
        </span>
        <span class="num tnum" role="cell" use:tip={why(r, 'quote')}>
          {#if r.quote}{priceText(r.quote.price)} <span class:up={(r.quote.change_pct ?? 0) > 0} class:down={(r.quote.change_pct ?? 0) < 0}>{#if r.quote.change_pct === null}<span class="dim" use:tip={r.quote.change_pct_blank_reason}>—</span>{:else}{pct(r.quote.change_pct)}{/if}</span>{:else}—{/if}
        </span>
        <span role="cell" use:tip={why(r, 'playbook') ?? why(r, 'grade')}>
          {r.playbook ? say('playbook', r.playbook, r.playbook) : '—'}{r.grade ? ` · ${r.grade}` : ''}{r.story_context ? ` · ${say('storyContext', r.story_context, r.story_context)}` : ''}
        </span>
        <span class="num tnum" role="cell" use:tip={why(r, 'entry_distance_bp') ?? why(r, 'stop_distance_bp') ?? `진입 ${r.entry ? priceText(r.entry) : '—'} · 무효선 X ${r.structure_floor ? priceText(r.structure_floor) : '—'} · 손절 H ${r.stop ? priceText(r.stop) : '—'}`}>{bpPct(r.entry_distance_bp)} · {bpPct(r.stop_distance_bp)}</span>
        <span class="num tnum" role="cell" use:tip={[why(r, 's_ppm'), why(r, 'p_ppm'), why(r, 'c_ppm')].filter(Boolean).join(' · ') || null}>{score(r.s_ppm)} · {score(r.p_ppm)} · {score(r.c_ppm)}</span>
        <span class="tnum" role="cell" use:tip={why(r, 'expires_at')}>{stamp(r.since)} · {r.expires_at ? stamp(r.expires_at) : '—'}</span>
        <span role="cell" class="news">
          {#if r.latest_news}<span use:tip={stamp(r.latest_news.at)}>{r.latest_news.title}</span>{:else}<span class="dim" use:tip={why(r, 'latest_news')}>—</span>{/if}
          {#if r.next_event}<span class="dim">다음 {r.next_event.date} {say('calendarKind', r.next_event.kind, r.next_event.title ?? r.next_event.kind)}</span>{/if}
        </span>
      </div>
    {/each}
  {/each}
  {#each dropped as m (m.candidate_id)}
    <div class="tr gone" role="row">
      <span role="cell" class="who"><button type="button" class="link" onclick={() => router.navigate(analysisPath(market, m.symbol))}>{m.name ?? m.symbol}</button><span class="dim">{m.symbol}</span></span>
      <span role="cell" class="why">오늘 {stamp(m.at)} 빠짐 — {m.reason}</span>
    </div>
  {/each}
</div>

<style>
  .tbl {
    display: grid;
  }

  .tr {
    display: grid;
    grid-template-columns: minmax(11rem, 2fr) minmax(7rem, 1fr) minmax(8rem, 1.3fr) minmax(8rem, 1fr) minmax(9rem, 1.1fr) minmax(8rem, 1.1fr) minmax(12rem, 2fr);
    gap: 8px;
    align-items: baseline;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .tr.cont {
    border-top: 0;
    padding-top: 0;
  }

  .tr.head {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .tr.gone {
    color: var(--ink3);
    grid-template-columns: minmax(11rem, 2fr) 1fr;
  }

  .who,
  .news {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 8px;
    align-items: baseline;
  }

  .num {
    text-align: right;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .flag {
    font-size: var(--fs-12);
    color: var(--warn, var(--ink2));
  }

  .alert {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .link {
    all: unset;
    cursor: pointer;
    font-weight: 600;
  }

  .link:focus-visible {
    outline: 2px solid var(--accent);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  @media (max-width: 720px) {
    .tr {
      grid-template-columns: 1fr 1fr;
    }

    .tr.head {
      display: none;
    }
  }
</style>
