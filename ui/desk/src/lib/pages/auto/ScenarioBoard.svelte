<script lang="ts">
  /**
   * 가격 사다리 한 줄(DESK-1018 §3.6 C7 · FIX-1021 B4) — 셋업 표 행을 펼치면 그 러너 후보의 줄만 그린다(옛 '셋업 보드' 한 판은 지웠다 —
   * 정민님 10-21 "셋업보드랑 진입선 근처를 굳이 왜 나눈거냐"). 원천 `ui.scenario_board.v1` 의 그 후보 행(요청은 셋업 표가 시장마다 한 번):
   * H ─ X ─ E ─ 현재가 ─ 목표, 오른쪽 = 진입까지 %(서버 거리) · 남은 수명. 가격 · 상태 · 거리는 서버 값이고 화면은 위치만 정한다(`scenarioBoard.ts`).
   */
  import type { BoardCandidate } from '../../data/scenarioBoard';
  import { bpText } from '../../data/valuation';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { boardLine, labelRows } from './scenarioBoard';
  import { decimalText, untilText } from './view';

  let { row: r }: { row: BoardCandidate } = $props();

  const legWord = (k: string) => say('judgeRungKind', k, k);
  const statusWord = (s: string) => say('rungStatus', s, s);
  const line = $derived(boardLine(r, legWord, statusWord));
  const rows = $derived(line ? labelRows(line.marks) : null);

  /** 값이 빠진 가격 칸의 서버 사유(줄 툴팁). */
  const missing = $derived.by(() => {
    const word: Record<string, string> = { e: '진입가', x: '무효선', h: '손절선', target: '목표가' };
    const parts = Object.entries(r.levels.why).map(([k, why]) => `${word[k] ?? k} — ${why}`);
    return parts.length ? parts.join('\n') : null;
  });
</script>

<!-- 그릴 가격이 둘 미만(시나리오 전)이면 줄을 그리지 않고, 진입까지 · 남은 수명도 없으면 아무것도 그리지 않는다(빈 칸을 문장으로 채우지 않음). -->
{#if (line && rows) || r.distance?.entry?.distance_bp != null || r.expiry_at}
<div class="row" class:bare={!(line && rows)}>
  {#if line && rows}
    <div class="line" use:tip={missing} role="img" aria-label="{r.name ?? r.symbol ?? r.instrument_id} 가격 줄 — {line.marks.map((m) => `${m.label} ${decimalText(m.price)}`).join(', ')}">
      <span class="axis" aria-hidden="true"></span>
      {#each line.marks as m (m.key)}
        <span class="mk {m.kind}" class:low={rows.get(m.key) === 1} style:left="{m.pos * 100}%" use:tip={m.tip} aria-hidden="true">
          <span class="tick"></span>
          <span class="lb tnum">{m.label}{m.kind === 'leg' ? '' : ` ${decimalText(m.price)}`}</span>
        </span>
      {/each}
    </div>
  {/if}
  <div class="nums tnum">
    <span class="dist" use:tip={r.distance?.blank_reason ?? '진입가까지 — 러너 기준가 대비(서버 bp)'}>{bpText(r.distance?.entry?.distance_bp ?? null) ?? ''}</span>
    <span class="dim">{r.expiry_at ? untilText(r.expiry_at, now.ms) : ''}</span>
  </div>
</div>
{/if}

<style>
  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(7em, 9em);
    gap: 12px;
    align-items: center;
    padding: 4px 0;
  }

  .line {
    position: relative;
    height: 44px;
    min-width: 0;
  }

  .row.bare {
    grid-template-columns: minmax(7em, auto);
  }

  .axis {
    position: absolute;
    left: 0;
    right: 0;
    top: 22px;
    border-top: 1px solid var(--line);
  }

  .mk {
    position: absolute;
    top: 0;
    height: 44px;
    transform: translateX(-50%);
    display: flex;
    flex-direction: column;
    align-items: center;
  }

  .mk .tick {
    position: absolute;
    top: 15px;
    height: 14px;
    border-left: 1.5px solid var(--ink3);
  }

  .mk .lb {
    position: absolute;
    top: 0;
    font-size: var(--fs-11, 11px);
    line-height: 14px;
    white-space: nowrap;
    color: var(--ink3);
  }

  .mk.low .lb {
    top: 30px;
  }

  /* 시안 셋업 보드 선: H = 주의색 잔점선 · X = 잉크2 점선 · E = 강조 실선 2px · 지금 = 아래 삼각형 */
  .mk.h .tick {
    border-left: 1.5px dotted var(--warn);
  }

  .mk.h .lb {
    color: var(--warn);
  }

  .mk.x .tick {
    border-left: 1.5px dashed var(--ink2);
  }

  .mk.x .lb {
    color: var(--ink2);
  }

  .mk.e .tick {
    top: 10px;
    height: 24px;
    border-left: 2px solid var(--pt);
  }

  .mk.e .lb {
    color: var(--pt);
    font-weight: 600;
  }

  .mk.target .tick {
    border-left-color: var(--ink2);
  }

  .mk.target .lb {
    color: var(--ink2);
  }

  .mk.target .tick {
    border-left-style: dashed;
  }

  /* TP1 guard = 절반의 손절(H 와 같은 결, 점선) · TP1·TP2 = 목표와 같은 결 */
  .mk.guard .tick {
    border-left-style: dashed;
  }

  .mk.tp .tick {
    border-left: 1.5px dashed var(--ink2);
  }

  .mk.tp .lb {
    color: var(--ink2);
  }

  .mk.mark .tick {
    top: 23px;
    height: 0;
    width: 0;
    border-left: 4.5px solid transparent;
    border-right: 4.5px solid transparent;
    border-bottom: 8px solid var(--ink);
    transform: translateX(-4.5px);
  }

  .mk.mark .lb {
    color: var(--ink);
    font-weight: 600;
  }

  .mk.leg .tick {
    top: 19px;
    height: 6px;
    width: 6px;
    border: 1.5px solid var(--ink2);
    border-radius: 50%;
    transform: translateX(-2px);
  }

  .nums {
    display: grid;
    justify-items: end;
    gap: 2px;
    font: var(--fs-13) var(--f-mono);
  }

  .nums .dist {
    font-weight: 600;
  }

  .dim {
    color: var(--ink3);
  }
</style>
