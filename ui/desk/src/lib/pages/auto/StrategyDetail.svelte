<script lang="ts">
  /**
   * 고른 전략 하나 — 규칙 요약(찾는 자리 · 진입 · 손절 · 익절·관리 · 허용)과 이 전략의 보유(DESK-1101 §5-7 시안 B 오른쪽 · 폰 시트 본문).
   * 규칙 문장은 서버가 그 판의 패키지 정의에서 만든 말 그대로, 문장이 없는 줄은 서버 사유를 흐리게 보인다. 셋업 이름만 용어집으로 옮긴다.
   * 보유는 포트폴리오 답과 같은 로트 · 같은 값(서버가 같은 함수로 읽음).
   */
  import type { Strategy } from '../../data/strategies';
  import type { RuntimeMarket } from '../../data/runtime';
  import { tip } from '../../shell/tooltip.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import { priceText } from '../analysis/view';
  import { lotPnl, lotSourceTip, nameOf, setupNames } from './strategy';
  import { MARKET_WORD } from './view';

  let { s, market, phone = false }: { s: Strategy; market: RuntimeMarket; phone?: boolean } = $props();

  const nm = $derived(nameOf(s));
  const setups = $derived(setupNames(s.setups));
  const shown = $derived(s.holdings);
</script>

<div class="detail" class:phone>
  {#if !phone}
    <h3 class="ttl">
      <span class:unknown={!nm.known} use:tip={nm.tip}>{nm.text}</span>
      <small>{s.version} · {s.status_text}</small>
    </h3>
  {/if}
  {#if s.status_note}<p class=note>{s.status_note}</p>{/if}

  <dl class="rules">
    {#each s.rules as r (r.id)}
      <dt>{r.label}</dt>
      <dd>
        {#if r.text !== null}{r.text}{:else}<span class="blank">{r.blank_reason}</span>{/if}
        {#if r.id === 'FIND' && setups.length > 0}
          <span class="setups">{setups.join(' · ')}</span>
        {/if}
      </dd>
    {/each}
  </dl>

  <h4 class="sub">이 전략 보유 <small>{MARKET_WORD[market]}{s.role === 'MEMBER' ? ' · 이 전략의 모든 판' : ` · ${s.version} 로 산 로트`}</small></h4>
  {#if shown.length === 0}
    <p class="blank">{MARKET_WORD[market]} 보유 로트 없음</p>
  {:else if phone}
    <!-- 폰 — 표 대신 로트 한 줄(이름 · 판 · 수량 · 평단 / 평가손익 · 수익률), 10-27 폰 문법. -->
    <ul class="plist" aria-label="이 전략 보유 {shown.length}로트">
      {#each shown as l (l.position_id)}
        {@const c = lotPnl(l)}
        <li>
          <PhoneRow
            title={l.name ?? l.symbol ?? l.instrument_id}
            line={l.held ? `${l.version} · ${priceText(l.qty)}주 · 평단 ${priceText(l.avg_price)}` : `${l.version} · 체결 전 · 지정가 ${priceText(l.avg_price)}`}
            value={c.pnl.text || null}
            valueTone={c.pnl.tone}
            note={c.pct.text || null}
            noteTone={c.pct.tone}
          />
        </li>
      {/each}
    </ul>
  {:else}
    <div class="scroll">
      <table>
        <thead>
          <tr>
            <th scope="col">종목</th>
            {#if s.role === 'MEMBER'}<th scope="col">판</th>{/if}
            <th scope="col" class="num">수량</th>
            <th scope="col" class="num">평단</th>
            <th scope="col" class="num">평가손익</th>
            <th scope="col" class="num">수익률</th>
          </tr>
        </thead>
        <tbody>
          {#each shown as l (l.position_id)}
            {@const c = lotPnl(l)}
            <tr class:wait={!l.held}>
              <td class="nm">
                <span>{l.name ?? l.symbol ?? l.instrument_id}</span>
                {#if !l.held}<small>체결 전</small>{/if}
              </td>
              {#if s.role === 'MEMBER'}<td class="ver" class:old={l.version !== s.version}>{l.version}</td>{/if}
              <td class="num tnum" use:tip={lotSourceTip(l)}>{l.held ? priceText(l.qty) : '—'}</td>
              <td class="num tnum" use:tip={lotSourceTip(l)}>{priceText(l.avg_price)}</td>
              <td class="num tnum" class:up={c.pnl.tone === 'up'} class:down={c.pnl.tone === 'down'} use:tip={c.pnl.tip}>{c.pnl.text}</td>
              <td class="num tnum" class:up={c.pct.tone === 'up'} class:down={c.pct.tone === 'down'} use:tip={c.pct.tip}>{c.pct.text}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>

<style>
  .detail {
    display: grid;
    align-content: start;
    gap: 16px;
    min-width: 0;
  }

  .ttl {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    margin: 0;
    font-size: var(--fs-18);
    font-weight: 700;
    color: var(--ink);
  }

  .ttl small {
    font-size: var(--fs-13);
    font-weight: 400;
    color: var(--ink3);
  }

  .unknown {
    color: var(--ink3);
  }

  .note {
    margin: -8px 0 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .rules {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    gap: 0;
    margin: 0;
  }

  dt,
  dd {
    padding: 10px 0;
    border-top: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    margin: 0;
    font-size: var(--fs-15);
    line-height: 1.6;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .setups {
    display: block;
    margin-top: 4px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .blank {
    margin: 0;
    font-size: var(--fs-14);
    color: var(--ink3);
  }

  .sub {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin: 8px 0 0;
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .sub small {
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .scroll {
    overflow-x: auto;
  }

  .plist {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  th {
    padding: 6px 8px;
    text-align: left;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }

  td {
    padding: 8px;
    border-bottom: 1px solid var(--line);
    vertical-align: top;
  }

  th:first-child,
  td:first-child {
    padding-left: 0;
  }

  .nm span {
    color: var(--ink);
  }

  .nm small {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ver {
    font: var(--fs-13) var(--f-mono);
    color: var(--ink2);
  }

  .ver.old {
    color: var(--ink3);
  }

  .num {
    text-align: right;
    font-family: var(--f-mono);
    white-space: nowrap;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  tr.wait td {
    color: var(--ink3);
  }

  /* 폰 시트 — 이름표 칸을 위로 올려 한 줄씩(좁은 폭에서 96px 칸이 문장을 누르지 않게). */
  .phone .rules {
    grid-template-columns: minmax(0, 1fr);
  }

  .phone dt {
    padding-bottom: 2px;
  }

  .phone dd {
    padding-top: 0;
    border-top: 0;
    font-size: var(--fs-14);
  }
</style>
