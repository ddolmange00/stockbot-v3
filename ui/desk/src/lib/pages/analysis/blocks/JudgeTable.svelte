<script lang="ts">
  /**
   * G13 봇 판단 표(판단 층 설계 §14-2, `judge_view` 세대 26) — 이 종목의 대상(보유 로트 · 후보 · 진입 요청)마다 판단 층의 기계별 지금 상태.
   * 상태는 러너 표의 철자를 사전 말로 옮길 뿐(판정 없음, AGENTS §3). `gate.freeze` 가 동결이면 대상 머리에 '동결'(그 공시는 툴팁).
   * 마지막 결정 = 기계가 고른 코드 있는 행(다른 행을 고를 때까지 남는다) — 말은 사유 사전, 고른 까닭(원자 참 · 거짓 · 모름)은 툴팁.
   * 기다리는 것 = 기본 행 밖 행의 갈래마다 막는 원자들 — 마지막으로 판단한 사건 기준(같은 틱에 체결가 → 시계 순이면 시계의 기다림,
   * 설계상 그렇다 — de c800a3a93 · 리드 10-15 "이 틱의 행렬"). 사다리는 다리마다 같은 두 칸. 원자 말 = 술어 표(catalogue.toml) 사전.
   * 기계의 인자 · 기억은 러너 기록 원문(접힘).
   */
  import type { PositionRow } from '../../../data/runtime';
  import { freezeOf, freezeSourceWord, groupJudge, rungCounts, type JudgeAtom, type JudgeLast, type JudgeRow, type JudgeWait } from '../../../data/judge';
  import { kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import { conditionView } from '../../../reasons.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import ValueView from '../../brief/ValueView.svelte';

  let {
    rows,
    why,
    positions = [],
  }: {
    rows: readonly JudgeRow[] | null;
    why: string | null;
    /** 로트 대상의 이름표(수량 · 평단) — 러너 포지션 행. */
    positions?: readonly PositionRow[];
  } = $props();

  /** 한 칸에 보이는 기다림 갈래 수 — 나머지는 '외 n'(툴팁에 전부). */
  const WAITS_SHOWN = 2;

  // FIX-1025 H5 — 계획 다리의 현금 예약 범위(러너 C4 규칙의 말, 판정은 러너 `reserve_reach`).
  const REACH_FLOOR_TIP = '마지막 체결가 − 진입 ATR — 발동가가 이 값 이상인 계획 다리만 현금을 잡고 증권사에 걸린다';
  const REACH_NO_FLOOR = '러너 기록에 마지막 체결가나 진입 ATR 이 없어 하한이 없음 — 러너는 이때 계획 다리 전부를 범위 안으로 보고 현금을 잡는다';
  const REACH_OUT = '현재가에서 진입 ATR 보다 더 아래 — 현금을 잡지 않고 걸지 않음. 가격이 1 ATR 안으로 내려오면 그때 현금을 잡고 건다';
  const REACH_IN = '현재가에서 진입 ATR 안 — 이 다리 몫 현금을 잡았고 사다리가 지정가로 건다(본 진입은 늘 범위 안)';

  const groups = $derived(rows ? groupJudge(rows) : []);

  function entityLabel(kind: string, id: string): string {
    if (kind === 'LOT') {
      const p = positions.find((x) => x.position_id === id);
      if (p) return `${p.qty}주 · 평단 ${p.avg_price}`;
    }
    return say('judgeEntity', kind, '대상');
  }

  /** 로트 id 의 끝 조각 — 같은 수량 · 평단의 로트 둘도 갈라 보이게. */
  function idTail(id: string): string {
    return id.split(':').pop() ?? id;
  }

  function stateWord(r: JudgeRow): string {
    return say('judgeState', `${r.machine}.${r.state}`, '사전에 없는 상태');
  }

  function freezeTip(f: NonNullable<ReturnType<typeof freezeOf>>): string {
    const category = f.category ? say('disclosureCategory', f.category, '분류 사전에 없음') : '분류 없음';
    return [
      '불타기 동결 — 이 공시 뒤로 새 다리 · 추가 매수를 내지 않는다',
      f.title ? `공시 ${f.title}` : null,
      `분류 ${category}${f.severity !== null ? ` · 심각도 ${f.severity}` : ''}`,
      f.receipt_date ? `${f.receipt_date} 접수부터` : null,
      `읽은 곳 ${freezeSourceWord(f.source)}`,
    ]
      .filter((x) => x !== null)
      .join(' · ');
  }

  /** 원자 하나 — 술어 말 + 참 · 거짓 · 모름(원인이 있으면 그 말). 사전에 없는 술어는 이름을 그대로 두지 않고 그렇다고 말한다. */
  function atomText(a: JudgeAtom): string {
    const word = say('judgeAtom', a.atom, '술어 사전에 없는 원자');
    // 원인은 특징 층(입력 · 웜업 가족) · 관문 · 판단 층 어디의 코드든 — 소유를 좁히지 않고 하나뿐인 코드로 찾는다.
    const causes = a.causes.map((c) => {
      const v = conditionView(c, []);
      return v.known ? v.text : '원인 코드 사전에 없음';
    });
    return `${word} ${say('judgeTruth', a.truth, a.truth)}${causes.length ? `(${causes.join(' · ')})` : ''}`;
  }

  /** 행 코드의 말 — 그 기계 소유의 사유 사전. */
  function codeText(code: string | null, owner: string): string {
    if (code === null) return '코드 없는 행';
    const v = conditionView(code, [owner]);
    return v.known ? v.text : '사유 사전에 없는 코드';
  }

  function lastWord(last: JudgeLast): { text: string; tip: string } {
    return {
      text: codeText(last.code, last.owner),
      tip: [
        `행 ${last.row}`,
        last.atoms.length ? `고른 까닭 — ${last.atoms.map(atomText).join(' · ')}` : null,
        last.at ? kstStamp(last.at, now.ms) : null,
      ]
        .filter((x) => x)
        .join('\n'),
    };
  }

  /** 기다림 한 갈래 — "그 행의 말 ← 막는 원자들". */
  function waitText(w: JudgeWait): string {
    return `${codeText(w.code, w.owner)} ← ${w.blocking.length ? w.blocking.map(atomText).join(' · ') : '막는 원자 없음'}`;
  }

  function waitsTip(ws: readonly JudgeWait[]): string {
    return ws.map((w) => `행 ${w.row} — ${waitText(w)}`).join('\n');
  }
</script>

{#snippet lastCell(last: JudgeLast | null, blank: string | null)}
  {#if last}
    {@const w = lastWord(last)}
    <span use:tip={w.tip}>{w.text}</span>
  {:else}
    <span class="dim" use:tip={blank}>아직 없음</span>
  {/if}
{/snippet}

{#snippet waitCell(ws: readonly JudgeWait[] | null)}
  {#if ws === null}
    <span class="dim">아직 판단하지 않음</span>
  {:else if ws.length === 0}
    <span class="dim">—</span>
  {:else}
    <span class="waits" use:tip={waitsTip(ws)}>
      {#each ws.slice(0, WAITS_SHOWN) as w, i (i)}<span class="wait">{waitText(w)}</span>{/each}
      {#if ws.length > WAITS_SHOWN}<span class="dim">외 {ws.length - WAITS_SHOWN}</span>{/if}
    </span>
  {/if}
{/snippet}

<section class="judge" aria-label="판단 층">
  <h4>판단 층 — 기계마다 지금 상태</h4>
  {#if rows === null || groups.length === 0}
    <p class="dim">{why ?? '판단 층 행 없음'}</p>
  {:else}
    {#each groups as g (g.key)}
      {@const fz = freezeOf(g.rows)}
      <div class="ent">
        <p class="head">
          <b>{entityLabel(g.entity_kind, g.entity_id)}</b>
          <span class="mono dim" use:tip={g.entity_id}>{idTail(g.entity_id)}</span>
          <span class="dim">· {say('judgeEntity', g.entity_kind, '대상')} · {g.account_id}</span>
          {#if fz}<span class="frozen" use:tip={freezeTip(fz)}>동결</span>{/if}
        </p>
        <div class="tbl-wrap">
          <table class="tbl">
            <thead>
              <tr>
                <th>기계</th>
                <th>지금 상태</th>
                <th>마지막 결정</th>
                <th><span use:tip={'마지막으로 판단한 사건 기준 — 같은 틱에 체결가로, 다음에 시계로 판단했으면 시계 쪽 기다림(설계상 그렇다)'}>기다리는 것</span></th>
                <th>판단 시각</th>
              </tr>
            </thead>
            <tbody>
              {#each g.rows as r (r.machine)}
                {@const counts = r.machine === 'ladder' ? rungCounts(r) : []}
                <tr>
                  <td>{say('judgeMachine', r.machine, '사전에 없는 기계')}</td>
                  <td>
                    <span class:warn={r.machine === 'gate.freeze' && r.state === 'Frozen'}>{stateWord(r)}</span>
                    {#if counts.length}<span class="dim"> · {counts.map((c) => `${say('judgeState', `ladder.${c.state}`, '사전에 없는 상태')} ${c.count}`).join(' · ')}</span>{/if}
                    {#if r.machine === 'ladder' && r.rungs.some((x) => x.reach !== null)}
                      {#if r.reach_floor}
                        <span class="dim tnum" use:tip={REACH_FLOOR_TIP}> · 1 ATR 하한 {r.reach_floor}</span>
                      {:else}
                        <span class="dim" use:tip={REACH_NO_FLOOR}> · 1 ATR 하한 없음</span>
                      {/if}
                    {/if}
                    {#if r.machine === 'gate.freeze' && fz?.title}<span class="dim"> · {fz.title}</span>{/if}
                  </td>
                  <td>{@render lastCell(r.last, r.last_blank_reason)}</td>
                  <td>{@render waitCell(r.waiting)}</td>
                  <td class="tnum dim">{r.decided_at ? kstStamp(r.decided_at, now.ms) : '—'}</td>
                </tr>
                {#each r.rungs as rung (rung.id)}
                  <tr class="rung">
                    <td class="dim" use:tip={`다리 ${rung.id}`}>└ {rung.kind ? say('judgeRungKind', rung.kind, '다리') : '다리'}</td>
                    <td>
                      {say('judgeState', `ladder.${rung.state}`, '사전에 없는 상태')}{#if rung.reach === 'OUT_OF_REACH'}<span use:tip={REACH_OUT}> · 대기(1 ATR 밖)</span>{:else if rung.reach === 'IN_REACH'}<span class="dim" use:tip={REACH_IN}> · 1 ATR 안(현금 잡음)</span>{/if}{#if rung.trigger}<span class="dim tnum"> · 발동가 {rung.trigger}</span>{/if}{#if rung.qty}<span class="dim tnum"> · {rung.qty}주</span>{/if}
                    </td>
                    <td>{@render lastCell(rung.last, rung.waiting === null ? '이 다리는 아직 판단하지 않음' : '이 다리는 아직 기본 행 밖의 결정을 고른 적 없음')}</td>
                    <td>{@render waitCell(rung.waiting)}</td>
                    <td></td>
                  </tr>
                {/each}
              {/each}
            </tbody>
          </table>
        </div>
        <details>
          <summary>러너 기록 원문(기계마다 인자 · 기억 · 기다림)</summary>
          {#each g.rows as r (r.machine)}
            <div class="raw">
              <p class="dim">{say('judgeMachine', r.machine, '사전에 없는 기계')}</p>
              <ValueView value={{ 인자: r.state_args, 기억: r.memory, 기다림: r.waiting }} />
            </div>
          {/each}
        </details>
      </div>
    {/each}
  {/if}
</section>

<style>
  .judge {
    display: grid;
    gap: 8px;
  }

  h4 {
    margin: 0;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .ent {
    display: grid;
    gap: 4px;
  }

  .head {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: baseline;
  }

  .frozen {
    font-weight: 600;
    color: var(--warn);
    border-bottom: 1px dotted var(--warn);
    cursor: help;
  }

  .warn {
    color: var(--warn);
  }

  .dim {
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
  }

  .tbl-wrap {
    overflow-x: auto;
    min-width: 0;
  }

  .tbl {
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .tbl th,
  .tbl td {
    padding: 3px 12px 3px 0;
    border-bottom: 1px solid var(--line);
    text-align: left;
    vertical-align: baseline;
  }

  .tbl th {
    font-weight: 400;
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
  }

  .rung td {
    font-size: var(--fs-12);
  }

  .waits {
    display: grid;
    gap: 2px;
    max-width: 44ch;
  }

  .wait {
    overflow-wrap: anywhere;
  }

  .tnum {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  details summary {
    cursor: pointer;
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .raw {
    display: grid;
    gap: 2px;
    padding-top: 4px;
  }

  .raw p {
    margin: 0;
  }
</style>
