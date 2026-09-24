<script lang="ts">
  /**
   * G 봇 한 줄 — 모드·러너·진입은 ui.safety.v1(셸과 같은 값 — 진입은 KILL 도 반영), 보유·대기·오늘 체결·레인은 ui.automation.v1
   * 요약(시장별). as-of 는 시장마다 근거와 함께(국장 export 시각 기준 · 미장 파일 수정 시각 — §15 검수 반영).
   * 통합이면 "국장 n · 미장 m". 값을 모르면 "—" + 사유(툴팁 · 키보드 포커스). 개수를 모르는 레인은 0 이 아니라 생산자 레인
   * 선언(lane_status — status · 빠진 능력)을 그대로 보인다. 누르면 자동매매(칸 머리 링크).
   */
  import { desk } from '../../../data/client.svelte';
  import type { AutomationMarket, Market } from '../../../data/briefing';
  import { ago, kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkKeyValues from '../../../widgets/skeleton/SkKeyValues.svelte';
  import { say } from '../../../glossary';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import { basisLabel, laneSummary, type ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'G';
  const MARKET_LABEL: Record<Market, string> = { KR: '국장', US: '미장' };
  const topic = $derived(desk.automation);
  const safety = $derived(desk.safety.env?.data ?? null);
  const markets = $derived<Market[]>(market === 'all' ? ['KR', 'US'] : [market]);
  /** 골격 줄 = 값 줄과 같은 수(모드·러너·진입·보유·대기·오늘 체결 + 시장마다 레인·as-of). */
  const labels = $derived(['운용', '러너', '진입', '보유', '진입 대기', '오늘 체결', ...markets.flatMap((m) => [`시나리오 ${MARKET_LABEL[m]}`, `기준 시각 ${MARKET_LABEL[m]}`])]);

  const meta = $derived.by((): ZoneLine | string => {
    const env = topic.env;
    if (!env) return zoneMeta(ZONES[ID]);
    const stamps = markets
      .map((m) => env.data.markets[m]?.as_of)
      .filter((s): s is string => typeof s === 'string')
      .sort();
    const at = stamps.at(-1) ?? null;
    const text = at ? `최근 기록 ${kstStamp(at, now.ms)} (${ago(at, now.ms)})` : '요약 기록 시각 없음';
    return { tone: at ? 'ok' : 'muted', text, tip: text };
  });

  function yesNo(v: boolean | null | undefined, yes: string, no: string): string {
    return v === null || v === undefined ? '확인 불가' : v ? yes : no;
  }

  /** 진입 — KILL 이 켜져 있으면 진입 정지 여부와 무관하게 "차단 · KILL"(셸 안전 값 그대로). */
  const entry = $derived.by((): { text: string; tone: 'crit' | 'warn' | 'ok' | 'muted'; tip: string | null } => {
    const kill = safety?.kill ?? null;
    const e = safety?.entry ?? null;
    if (kill?.active === true) return { text: '차단 · KILL', tone: 'crit', tip: kill.reason ?? kill.blank_reason };
    const killUnknown = kill === null || kill.active === null;
    const why = [killUnknown ? `KILL 미상 — ${kill?.blank_reason ?? 'kill 구획 없음'}` : null, e?.reason ?? e?.blank_reason ?? null]
      .filter((x): x is string => !!x)
      .join(' · ');
    if (e?.paused === true) return { text: '정지', tone: 'warn', tip: why || null };
    if (e?.paused === false) return { text: killUnknown ? '개방 · KILL 미상' : '개방', tone: killUnknown ? 'muted' : 'ok', tip: why || null };
    return { text: '확인 불가', tone: 'muted', tip: why || '진입 상태 미상' };
  });

  type Count = 'holding_count' | 'waiting_count' | 'today_fill_count';

  function perMarket(get: Record<Market, AutomationMarket | null>, key: Count): { text: string; tip: string | null } {
    const parts = markets.map((m) => {
      const a = get[m];
      const v = a ? a[key] : null;
      return { m, v, why: a ? a.blank_reason : `${MARKET_LABEL[m]} 요약 없음` };
    });
    const text = parts.map((p) => `${markets.length > 1 ? `${MARKET_LABEL[p.m]} ` : ''}${p.v ?? '확인 불가'}`).join(' · ');
    const why = parts.filter((p) => p.why).map((p) => `${MARKET_LABEL[p.m]}: ${p.why}`);
    return { text, tip: why.length ? why.join(' · ') : null };
  }

  /**
   * 레인 — 레인별 개수(서버 순서). 개수를 모르는 레인은 0 이 아니라 "—(생산자 status · 빠진 능력)"(§15 검수 반영 lane_status),
   * 레인 구획이 없으면 사유 원문.
   */
  function lanes(a: AutomationMarket | null, m: Market): { text: string; tip: string | null } {
    if (!a) return { text: '—', tip: `${MARKET_LABEL[m]} 요약 없음` };
    if (a.lane_counts === null) return { text: `레인 — ${a.blank_reason ?? '사유 미제공'}`, tip: a.blank_reason };
    const s = laneSummary(a.lane_counts, a.lane_status);
    return { text: s.text, tip: s.unknown > 0 && a.blank_reason ? `${s.text} · ${a.blank_reason}` : s.text };
  }

  /** as-of + 근거(국장 EXPORT_CUTOFF = export 시각 기준 · 미장 FILE_MTIME = 파일 수정 시각). */
  function asOf(a: AutomationMarket | null, m: Market): { text: string; tip: string | null } {
    if (!a) return { text: '—', tip: `${MARKET_LABEL[m]} 요약 없음` };
    const basis = basisLabel(a.as_of_basis) ?? '근거 미제공';
    if (!a.as_of) return { text: `— · ${basis}`, tip: a.blank_reason };
    const text = `${kstStamp(a.as_of, now.ms)} (${ago(a.as_of, now.ms)}) · ${basis}`;
    return { text, tip: `${MARKET_LABEL[m]} as-of ${text}${a.trading_date ? ` · 거래일 ${a.trading_date}` : ''}` };
  }
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle} action={{ href: market === 'US' ? '/auto/us' : '/auto/kr', label: '자동매매 →' }}>
  <TopicBody state={topic} topic="automation">
    {#snippet skeleton()}<SkKeyValues {labels} />{/snippet}
    {#snippet children(env)}
      {@const holding = perMarket(env.data.markets, 'holding_count')}
      {@const waiting = perMarket(env.data.markets, 'waiting_count')}
      {@const fills = perMarket(env.data.markets, 'today_fill_count')}
      <dl class="kv">
        <div><dt>운용</dt><dd>{say('mode', safety?.mode, '확인 불가')}{safety?.order_capability === 'DISABLED' ? ' · 주문 없음' : ''}</dd></div>
        <div><dt>러너</dt><dd><span use:tip={safety?.runner?.blank_reason ?? null}>{yesNo(safety?.runner?.alive, '가동', '정지')}</span></dd></div>
        <div><dt>진입</dt><dd><span class="tone-{entry.tone}" use:tip={entry.tip}>{entry.text}</span></dd></div>
        <div><dt>보유</dt><dd class="tnum"><span use:tip={holding.tip}>{holding.text}</span></dd></div>
        <div><dt>진입 대기</dt><dd class="tnum"><span use:tip={waiting.tip}>{waiting.text}</span></dd></div>
        <div><dt>오늘 체결</dt><dd class="tnum"><span use:tip={fills.tip}>{fills.text}</span></dd></div>
        {#each markets as m (m)}
          {@const a = env.data.markets[m]}
          {@const l = lanes(a, m)}
          {@const t = asOf(a, m)}
          <!-- 긴 값(레인 목록 · as-of + 근거)은 좁은 칸에서 이름 아래 전폭 줄로 — 말줄임 없이 접힌다. -->
          <div class="wide"><dt>시나리오 {MARKET_LABEL[m]}</dt><dd><span use:tip={l.tip}>{l.text}</span></dd></div>
          <div class="wide"><dt>기준 시각 {MARKET_LABEL[m]}</dt><dd class="tnum"><span use:tip={t.tip}>{t.text}</span></dd></div>
        {/each}
      </dl>
    {/snippet}
  </TopicBody>
</Zone>

<style>
  .kv {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    column-gap: 12px;
    margin: 0;
  }

  .kv div {
    display: contents;
  }

  /* 값은 말줄임 없이 접힌다(줄 높이 = 최소 --kv-row-h). */
  dt,
  dd {
    display: flex;
    align-items: center;
    min-height: var(--kv-row-h);
    font-size: var(--fs-13);
    line-height: 18px;
  }

  dt {
    color: var(--ink3);
    white-space: nowrap;
  }

  dd {
    margin: 0;
    color: var(--ink);
    min-width: 0;
    overflow-wrap: anywhere;
  }

  /* 좁은 칸(300px 이하 — 390 폭 등): 레인 · as-of 는 이름 줄 아래 전폭 값 줄. */
  @container (max-width: 300px) {
    .wide dt,
    .wide dd {
      grid-column: 1 / -1;
    }

    .wide dt {
      min-height: 0;
      padding-top: 4px;
    }

    .wide dd {
      min-height: 0;
      padding-bottom: 4px;
    }
  }

  .tone-crit {
    color: var(--crit);
    font-weight: 600;
  }

  .tone-warn {
    color: var(--warn);
  }

  .tone-muted {
    color: var(--ink3);
  }
</style>
