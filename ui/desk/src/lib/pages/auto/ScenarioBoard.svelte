<script lang="ts">
  /**
   * 셋업 보드(TERDIEN 시안 10-19, 옛 이름 시나리오 보드) — DESK-1018 §3.6 C7, 원천 `ui.scenario_board.v1`(요청 때 읽음, 시장 하나). 열린 로트와 시나리오 준비 후보 전부를 한 줄
   * 가격 사다리로: H ─ X ─ 다리 ─ E(평단) ─ 현재가 ─ 목표, 로트는 지지 · 지켜보는 띠를 옅게. 오른쪽 = 진입까지 %(서버 거리) · 남은
   * 수명 / R · 평가 손익. 가격 · 상태 · 거리는 서버 값이고 화면은 위치만 정한다(`scenarioBoard.ts`). 다음 조건 한 줄 · TP1 절반 손절선은
   * 생산자 전이라 그리지 않는다(서버 `gaps` — 시스템 › 계약 공백). 이름을 누르면 러너 서랍.
   */
  import { requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import type { BoardRow, ScenarioBoardEnvelope } from '../../data/scenarioBoard';
  import { bpText, rText } from '../../data/valuation';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import { boardLine, labelRows } from './scenarioBoard';
  import { listsQuery } from '../discover/listsQuery.svelte';
  import { listGradeCell } from './listGrade';
  import { decimalDirection, decimalText, untilText } from './view';

  let { market, trigger, short = null }: { market: RuntimeMarket; trigger: string; short?: string | null } = $props();

  let env = $state.raw<ScenarioBoardEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let seq = 0;

  function load() {
    const mine = ++seq;
    void requestRuntime({ kind: 'scenarioBoard', market }).then((outcome) => {
      if (mine !== seq) return;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.scenario_board.v1') env = outcome.env;
    });
  }

  $effect(() => {
    void trigger;
    load();
  });

  const d = $derived(env !== null && env.data.market === market ? env.data : null);
  // 셋업 후보의 등급 — 같은 후보 id 의 러너 목록 카드(`listGrade.ts`, 목록은 부모 MarketDesk 가 1분마다 읽는다).
  const lists = $derived(listsQuery.env[market]?.data.market === market ? listsQuery.env[market]!.data : null);
  const legWord = (k: string) => say('judgeRungKind', k, k);
  const statusWord = (s: string) => say('rungStatus', s, s);

  function open(r: BoardRow, event: Event) {
    overlays.open('drawer', r.kind === 'LOT' ? { type: 'runtimePosition', id: r.id } : { type: 'runtimeCandidate', id: r.id }, { returnFocus: event.currentTarget as HTMLElement });
  }

  function stateText(r: BoardRow): string {
    if (r.kind === 'CANDIDATE') return r.state ? say('entryState', r.state, r.state) : '진입 상태 전';
    if (r.held === false) return '진입 대기(수량 0)';
    return r.state ? say('positionPhase', r.state, r.state) : '보유';
  }

  /** 값이 빠진 가격 칸의 서버 사유(줄 툴팁). */
  function missing(r: BoardRow): string | null {
    const parts = Object.entries(r.levels.why).map(([k, why]) => `${k.toUpperCase()} — ${why}`);
    return parts.length ? parts.join('\n') : null;
  }
</script>

{#if error && !d}
  <ErrorState {error} pending={false} onretry={load} />
{:else if !d}
  <SkLines lines={6} />
{:else if d.blank_reason && d.rows.length === 0}
  <Absent what="셋업 보드" reason={d.blank_reason} {short} />
{:else if d.rows.length === 0}
  <p class="blank">열린 로트도 셋업 대기도 없음</p>
{:else}
  <p class="meta dim">로트 {d.lot_count} · 후보 {d.candidate_count} · {d.order}</p>
  <ul class="board">
    {#each d.rows as r (r.kind + r.id)}
      {@const line = boardLine(r, legWord, statusWord)}
      {@const rows = line ? labelRows(line.marks) : null}
      <li class="row" class:lot={r.kind === 'LOT'}>
        <div class="who">
          <button type="button" class="link nm" onclick={(e) => open(r, e)}>{r.name ?? r.symbol ?? r.instrument_id}</button>
          {#if r.symbol}<span class="code mono">{r.symbol}</span>{/if}
          <span class="st">{r.kind === 'LOT' ? '보유' : '셋업'} · {stateText(r)}</span>
          {#if r.kind === 'CANDIDATE'}
            {@const g = listGradeCell(lists, listsQuery.error[market], r.id)}
            {#if g.grade}<span class="st grade" use:tip={g.tip}>등급 {g.grade}</span>{/if}
          {/if}
        </div>
        {#if line && rows}
          <div class="line" use:tip={missing(r)} role="img" aria-label="{r.name ?? r.symbol ?? r.instrument_id} 가격 줄 — {line.marks.map((m) => `${m.label} ${decimalText(m.price)}`).join(', ')}">
            <span class="axis" aria-hidden="true"></span>
            {#each line.bands as b (b.key)}
              <span class="band {b.key}" style:left="{b.from * 100}%" style:width="{Math.max(0.4, (b.to - b.from) * 100)}%" use:tip={b.tip} aria-hidden="true"></span>
            {/each}
            {#each line.marks as m (m.key)}
              <span class="mk {m.kind}" class:low={rows.get(m.key) === 1} style:left="{m.pos * 100}%" use:tip={m.tip} aria-hidden="true">
                <span class="tick"></span>
                <span class="lb tnum">{m.label}{m.kind === 'leg' ? '' : ` ${decimalText(m.price)}`}</span>
              </span>
            {/each}
          </div>
        {:else}
          <div class="line none dim" use:tip={[missing(r), '가격이 둘 미만이라 줄을 그릴 수 없음'].filter(Boolean).join('\n')}>가격 줄 없음</div>
        {/if}
        <div class="nums tnum">
          {#if r.kind === 'CANDIDATE'}
            <span class="dist" use:tip={r.distance?.blank_reason ?? '진입가까지 — 러너 기준가 대비(서버 bp)'}>{bpText(r.distance?.entry?.distance_bp ?? null) ?? '—'}</span>
            <span class="dim">{untilText(r.expiry_at, now.ms)}</span>
          {:else}
            <span>R {rText(r.r_multiple_bp) ?? '—'}</span>
            <span class="dir-{decimalDirection(r.unrealized_net)}">{r.unrealized_net !== null ? decimalText(r.unrealized_net) : '—'}</span>
          {/if}
        </div>
      </li>
    {/each}
  </ul>
{/if}

<style>
  .meta {
    margin: 0 0 6px;
    font-size: var(--fs-12);
  }

  .board {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .row {
    display: grid;
    grid-template-columns: minmax(9em, 14em) minmax(0, 1fr) minmax(7em, 9em);
    gap: 12px;
    align-items: center;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
  }

  @media (max-width: 720px) {
    .row {
      grid-template-columns: minmax(0, 1fr) auto;
    }
    .line {
      grid-column: 1 / -1;
      grid-row: 2;
    }
  }

  .who {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 6px;
    min-width: 0;
  }

  .nm {
    font-weight: 600;
  }

  .st.grade {
    color: var(--ink);
    font-weight: 600;
  }

  .code,
  .st {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .line {
    position: relative;
    height: 44px;
    min-width: 0;
  }

  .line.none {
    display: flex;
    align-items: center;
    font-size: var(--fs-12);
  }

  .axis {
    position: absolute;
    left: 0;
    right: 0;
    top: 22px;
    border-top: 1px solid var(--line);
  }

  /* 영역 = 옅은 강조색(시안 --zone; 토큰이 생기기 전까지 강조색 10%). */
  .band {
    position: absolute;
    top: 14px;
    height: 16px;
    background: var(--zone, color-mix(in srgb, var(--pt) 10%, transparent));
  }

  .band.watch {
    background: transparent;
    border: 1px dashed color-mix(in srgb, var(--ink) 35%, transparent);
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

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .dim {
    color: var(--ink3);
  }

  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
