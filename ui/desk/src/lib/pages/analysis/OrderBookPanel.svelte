<script lang="ts">
  /**
   * 호가(종합 오른쪽 맨 위, 2026-10-07 대표님 "웹소켓 실시간 호가") — 보는 종목의 수집기 값(`/ws/v1` live.quote) 그대로.
   * 지금 데스크까지 오는 것은 최우선 1단계(매수·매도 가격과 잔량)뿐이다 — 국장 10단계는 수집기가 받지만 데스크로 넘기는 경로가 없다.
   * 잔량 막대는 두 잔량 중 큰 쪽 = 칸 폭(같은 화면 안 비교용 그림, 판정 아님). 값이 바뀐 칸은 잠깐 밝아진다(가격 플래시 토큰).
   * 실시간 자리를 못 받으면(데스크 요청은 러너 후보·보유 다음 순위) 수집기가 밝힌 상태를 그대로 쓴다.
   */
  import type { LiveMessage } from '../../data/live';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import RollText from '../../widgets/RollText.svelte';
  import { priceText } from './view';

  let { live }: { live: LiveMessage | null } = $props();

  const q = $derived(live?.quote ?? null);
  const w = $derived(live?.watch ?? null);
  const TIER: Record<string, string> = { WS: '실시간 소켓', REST: 'REST 갱신 2초', NONE: '실시간 자리 없음' };
  const max = $derived(Math.max(q?.bid_size ?? 0, q?.ask_size ?? 0) || 1);
  const qty = new Intl.NumberFormat('ko-KR');
  const sizeText = (v: number | null) => (v === null ? '—' : qty.format(v));

  // 바뀐 칸 플래시 — 이전 값과 다를 때만(첫 값·같은 값은 그대로).
  let flash = $state<{ bid: boolean; ask: boolean }>({ bid: false, ask: false });
  let prev: { bid: string | null; ask: string | null } = { bid: null, ask: null };
  $effect(() => {
    const bid = q?.bid ?? null;
    const ask = q?.ask ?? null;
    const next = { bid: prev.bid !== null && bid !== prev.bid, ask: prev.ask !== null && ask !== prev.ask };
    prev = { bid, ask };
    if (!next.bid && !next.ask) return;
    flash = next;
    const t = setTimeout(() => (flash = { bid: false, ask: false }), 600);
    return () => clearTimeout(t);
  });
</script>

<div class="ob">
  {#if q && (q.bid || q.ask)}
    <div class="row ask" class:flash={flash.ask}>
      <span class="lbl">매도 1</span>
      <span class="px tnum down"><RollText text={priceText(q.ask)} /></span>
      <span class="bar"><i style:width="{((q.ask_size ?? 0) / max) * 100}%"></i></span>
      <span class="sz tnum">{sizeText(q.ask_size)}</span>
    </div>
    <div class="row bid" class:flash={flash.bid}>
      <span class="lbl">매수 1</span>
      <span class="px tnum up"><RollText text={priceText(q.bid)} /></span>
      <span class="bar"><i style:width="{((q.bid_size ?? 0) / max) * 100}%"></i></span>
      <span class="sz tnum">{sizeText(q.bid_size)}</span>
    </div>
    <p class="meta">
      {w ? (TIER[w.tier] ?? w.tier) : '실시간 대기'}{q.book_received_at ? ` · ${kstStamp(q.book_received_at, now.ms)} 수신` : ''}
      {#if live?.market === 'KR'} · 1단계만(10단계는 수집기 연결 뒤){/if}
    </p>
  {:else}
    <p class="meta">{w?.state === 'FAILING' ? `수집 실패 — ${w.detail ?? '사유 미제공'}` : (live?.watch_blank_reason ?? (w ? `${TIER[w.tier] ?? w.tier} — 호가 대기` : '실시간 대기'))}</p>
  {/if}
</div>

<style>
  .ob {
    display: grid;
    gap: 2px;
  }

  .row {
    display: grid;
    grid-template-columns: 44px auto minmax(0, 1fr) auto;
    align-items: center;
    gap: 10px;
    height: 32px;
    padding: 0 6px;
    border-radius: var(--r-chip);
    transition: background var(--dur-flash) var(--ease);
  }

  .row.flash {
    background: var(--s2);
    transition: none;
  }

  .lbl {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .px {
    font-size: var(--fs-16);
    font-weight: 600;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .bar {
    height: 8px;
    border-radius: 2px;
    background: var(--s2);
    overflow: hidden;
  }

  .ask .bar {
    direction: rtl;
  }

  .bar i {
    display: block;
    height: 100%;
    transition: width var(--dur-drawer) var(--ease);
  }

  .ask .bar i {
    background: var(--down-soft);
    box-shadow: inset 0 0 0 1px var(--down);
  }

  .bid .bar i {
    background: var(--up-soft);
    box-shadow: inset 0 0 0 1px var(--up);
  }

  .sz {
    min-width: 72px;
    text-align: right;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .meta {
    margin: 4px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  @media (prefers-reduced-motion: reduce) {
    .row,
    .bar i {
      transition: none;
    }
  }
</style>
