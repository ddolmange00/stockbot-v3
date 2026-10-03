<script lang="ts" module>
  /** 미장 상장 거래소 → TradingView 거래소 접두(모르면 접두 없이 — TradingView 가 고른다). */
  const TV_EXCHANGE: Readonly<Record<string, string>> = { NAS: 'NASDAQ', NYS: 'NYSE', AMS: 'AMEX' };

  /** TradingView 심볼 — `NASDAQ:AAPL` · 거래소를 모르면 `AAPL`. 클래스 주식 `BRK.B` 는 TradingView 표기 `BRK.B` 그대로. */
  export function tvSymbol(symbol: string, listing: string | null): string {
    const exchange = listing ? TV_EXCHANGE[listing] : undefined;
    return exchange ? `${exchange}:${symbol}` : symbol;
  }

  /** 위젯 주소 — TradingView 공식 임베드가 만드는 것과 같은 모양(설정은 # 뒤 JSON). 스크립트를 우리 페이지에 넣지 않고 iframe 만 둔다. */
  export function tvWidgetUrl(symbol: string, interval: string): string {
    const settings = {
      symbol,
      interval,
      timezone: 'Asia/Seoul', // 데스크 표시 기준 KST(대표님 2026-10-04) — 미장도 한국시간으로
      theme: 'dark',
      style: '1',
      locale: 'kr',
      allow_symbol_change: false,
      hide_side_toolbar: true,
      withdateranges: true,
      save_image: false,
      calendar: false,
      support_host: 'https://www.tradingview.com',
    };
    return `https://www.tradingview-widget.com/embed-widget/advanced-chart/?locale=kr#${encodeURIComponent(JSON.stringify(settings))}`;
  }
</script>

<script lang="ts">
  /**
   * 미장 보조 차트 — TradingView 무료 위젯(교차 출처 iframe, 자기 데이터·자기 표시). 우리 차트가 기본이고 이것은 보조다:
   * 값은 TradingView 것이며 러너·lake 와 무관하다(출처 줄에 명시). 우리 페이지에 제3자 스크립트를 넣지 않는다.
   */
  let { symbol, listing, interval = '1', height = 380 }: { symbol: string; listing: string | null; interval?: string; height?: number } = $props();

  const tv = $derived(tvSymbol(symbol, listing));
  const src = $derived(tvWidgetUrl(tv, interval));
</script>

<div class="tv">
  <iframe
    title="TradingView 차트 — {tv}"
    {src}
    style:height="{height}px"
    loading="lazy"
    referrerpolicy="origin"
    sandbox="allow-scripts allow-same-origin allow-popups"
  ></iframe>
  <p class="src">
    TradingView 제공 차트(보조 · 자체 데이터) — {tv}{listing ? '' : ' · 거래소 미확인(심볼만)'} ·
    <a href="https://www.tradingview.com/symbols/{tv.replace(':', '-')}/" target="_blank" rel="noopener noreferrer">TradingView 에서 열기</a>
  </p>
</div>

<style>
  .tv {
    display: grid;
    gap: 4px;
  }

  iframe {
    display: block;
    width: 100%;
    border: 0;
    border-radius: var(--r-chip);
    background: var(--s1, transparent);
  }

  .src {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .src a {
    color: var(--ink2);
  }
</style>
