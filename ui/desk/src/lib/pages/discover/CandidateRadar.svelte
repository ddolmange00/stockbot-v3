<script lang="ts">
  /**
   * D3 [레이더] 보기(§9 089 SENTINEL — 스코프·목록 동기, 장식 스윕 없음): 각도 = 섹터 구역, 반지름 = 맥락 점수(서버 값 그대로).
   * 국장은 후보 행에 섹터 이름이 없어(서버 gaps.sector) 생산자 섹터 선도·부진 표지 세 구역으로 나눈다. 점수가 없는 행은 점을
   * 그리지 않고 수만 적는다(0 으로 두지 않는다). 점 = 단추(누르면 P-01), 밝기 = 현재가 신선도(STALE 흐림).
   */
  import type { DiscoverMarket, ScanRow } from '../../data/discover';
  import { say } from '../../glossary';
  import { radar, scoreText } from './view';

  let { rows, market, onopen }: { rows: readonly ScanRow[]; market: DiscoverMarket; onopen: (row: ScanRow, el: HTMLElement) => void } = $props();

  const r = $derived(radar(rows, market));
  const SIZE = 420;

  function zoneLabel(name: string): string {
    return market === 'KR' ? (name === '표시 없음' ? '섹터 표지 없음' : `섹터 ${say('sectorFlag', name, name)}`) : name;
  }
</script>

<figure class="radar" aria-label="후보 레이더 — 각도 섹터, 반지름 맥락 점수">
  <svg viewBox="0 0 {SIZE} {SIZE}" role="presentation">
    {#each [0.25, 0.5, 0.75, 1] as ring (ring)}
      <circle cx={SIZE / 2} cy={SIZE / 2} r={SIZE * 0.46 * ring} class="ring" />
    {/each}
    {#each r.zones as z (z.name)}
      {@const x = SIZE / 2 + SIZE * 0.49 * Math.sin(z.angle)}
      {@const y = SIZE / 2 - SIZE * 0.49 * Math.cos(z.angle)}
      <text {x} {y} class="zone" text-anchor="middle">{zoneLabel(z.name)} {z.count}</text>
    {/each}
  </svg>
  <div class="dots">
    {#each r.points as p (p.key)}
      <button
        type="button"
        class="dot"
        class:stale={p.row.current_price_stale === true}
        style:left="{p.x * 100}%"
        style:top="{p.y * 100}%"
        aria-label="{p.row.name ?? p.row.symbol} · 맥락 점수 {scoreText(p.row.scores.context)} · {zoneLabel(p.zone)}"
        title="{p.row.name ?? p.row.symbol} · 맥락 {scoreText(p.row.scores.context)}"
        onclick={(e) => onopen(p.row, e.currentTarget)}
      ></button>
    {/each}
  </div>
  <figcaption>
    바깥일수록 맥락 점수가 높다(생산자 값 0–100). {#if r.unscored > 0}점수 없는 {r.unscored}건은 점을 그리지 않았다.{/if}
  </figcaption>
</figure>

<style>
  .radar {
    position: relative;
    margin: 0;
    max-width: 520px;
    aspect-ratio: 1 / 1;
  }

  svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  .ring {
    fill: none;
    stroke: var(--line);
  }

  .zone {
    font-size: 12px;
    fill: var(--ink3);
  }

  .dots {
    position: absolute;
    inset: 0;
  }

  .dot {
    position: absolute;
    width: 10px;
    height: 10px;
    margin: -5px 0 0 -5px;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: var(--ink);
    cursor: pointer;
  }

  .dot.stale {
    background: var(--ink3);
  }

  .dot:hover,
  .dot:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  figcaption {
    position: absolute;
    left: 0;
    right: 0;
    bottom: -28px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
