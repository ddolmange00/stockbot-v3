<script lang="ts">
  /**
   * K200 옵션 구획(DESK-1018 §3.5 C5 · §5.6 · FIX-1021 B7 — 정민님 10-21 "옵션은 왜 그냥 표만 띡 나오냐") — 매크로 패널 · 브리핑 옵션 구역 안.
   * 위에서부터: 기준 · 코스피 200 · 풋/콜(거래량 · 미결제) 한 줄 → 근월 행사가별 미결제 막대(콜 위 · 풋 아래, 등가격 이름표 · 코스피 200
   * 종가 세로선) → 등가격 IV 기간구조 선 · 근월 IV 스마일(콜 실선 · 풋 점선) → 월물 표(등가격 · 콜/풋 IV — 빈 칸은 서버 사유 문장 · 최대 미결제 행사가와 그 수량 · 풋/콜 미결제,
   * 표본 적은 월물 표지) → 출처 "한국거래소 통계정보"(KRX 약관 제10조③ — 이 값을 보이는 화면마다). 값 · 판정은 서버
   * (`surface_http/options_chain.rs`), 화면은 막대 높이 · 선 자리(`k200View.ts`)와 표기만. 옛 '미결제 상위 행사가' 표(K200OiTop)와 브리핑 옵션
   * 구역의 따로 그린 막대 · 스마일은 이 한 곳으로 합쳤다(같은 그림 두 번 그리지 않음). `compact` = 장중 브리핑 — 막대만.
   * `layout = 'brief'`(2026-10-25 승인 시안 BriefPC): 두 열 격자 — 왼쪽 미결제 막대 · 월물 표, 오른쪽 IV 그림 둘(위아래) · `aside`(해석 칸).
   * 막대 색 = 콜 빨강 · 풋 파랑(시안), 행사가가 많아도 막대 칸이 줄어들어 가로로 넘치지 않는다.
   * `layout = 'deriv'`(DESK-1101 브리핑 › 파생, 시안 A — 정본): 사실 줄 없이(위 숫자 줄이 대신) 미결제 막대 전폭 → 왼쪽 IV 그림 둘 · 오른쪽 월물 표.
   * 막대 제목에 서버가 실은 행사가 범위와 개수, 기간구조는 IV 가 있는 월물만(몇 월물 중인지 제목에), 표에 최종거래일 · 풋/콜 거래량.
   */
  import type { Snippet } from 'svelte';
  import { expiryText, type K200Options, type OptionExpiry, type OptionMaxOi, type OptionRatio } from '../../data/macroPanel';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import { ivBlank, ivSmile, ivTerm, oiBars } from './k200View';
  import TextRow from '../../widgets/TextRow.svelte';

  let {
    k,
    rule = null,
    compact = false,
    layout = 'stack',
    aside,
  }: {
    k: K200Options;
    rule?: string | null;
    /** 장중 브리핑 — 근월 미결제 막대만(사실 줄 · 기간구조 · 스마일 · 표 없이). */
    compact?: boolean;
    /** 'brief' = 브리핑 두 열 격자(시안 BriefPC), 'stack' = 위아래, 'deriv' = 파생 탭(막대 전폭 → IV 그림 | 월물 표). */
    layout?: 'stack' | 'brief' | 'deriv';
    /** 격자의 덧붙임 칸(해석 · 풋/콜 추이) — 브리핑 오른쪽 아래, 파생 맨 아래 전폭. */
    aside?: Snippet;
  } = $props();

  const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  const strike = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
  const count = (v: number) => v.toLocaleString('ko-KR');
  const ratioTip = (r: OptionRatio, what: string) =>
    `풋 ${what} ${count(r.put)} ÷ 콜 ${what} ${count(r.call)}${r.rows_without_value > 0 ? ` · 값이 빈 행 ${r.rows_without_value}개는 더하지 않음` : ''}`;
  /** 한 줄 요약의 두 비율(거래량 · 미결제약정) — 서버 값 그대로. */
  const ratios = $derived([
    { what: '거래량', r: k.put_call_volume, why: k.put_call_volume_blank_reason },
    { what: '미결제', r: k.put_call_oi, why: k.put_call_oi_blank_reason },
  ]);
  const staleReason = $derived(`${k.session ?? '기준일 없음'} 값 — ${say('macroStaleRule', k.stale_rule, k.stale_rule ?? '판정 규칙 없음')}`);
  /** 막대 = 근월물 전 행사가 미결제(`front_oi`), 스마일 = 근월 체인 표(등가격 ± 행사가의 IV — `chains[0]`). */
  const front = $derived(k.front_oi);
  const chain = $derived(k.chains[0] ?? null);
  const bars = $derived(oiBars(front, k.expiries.find((e) => e.expiry === front?.expiry)?.atm_strike ?? null, k.underlying));
  const smile = $derived(ivSmile(chain, k.underlying));
  const THIN_TIP = '콜 쪽 합이 100계약 미만 — 서버가 비율은 그대로 계산했지만 표본이 적다';
  /** 기간구조 = IV 가 하나라도 있는 월물만(빈 월물 자리를 두지 않는다 — 빈 까닭은 표). */
  const withIv = $derived(k.expiries.filter((e) => e.call_iv !== null || e.put_iv !== null));
  const term = $derived(ivTerm(withIv));
  /** 막대 제목의 행사가 범위 — 그린 범위(`k200View` OI_WINDOW) · 그 밖으로 둔 행사가 수와 미결제 몫(숨기지 않음). */
  const span = $derived(
    bars && bars.bars.length > 1
      ? `${strike(bars.bars[0].strike)}–${strike(bars.bars[bars.bars.length - 1].strike)} · 행사가 ${count(bars.bars.length)}개` +
          (bars.outside.count > 0
            ? ` · 범위 밖 ${count(bars.outside.count)}개${bars.outside.share === null ? '' : `(미결제 ${(bars.outside.share * 100).toFixed(1)}%)`}`
            : '')
      : null,
  );
  const day = (d: string) => `${Number(d.slice(5, 7))}-${d.slice(8, 10)}`;
  /** 최종거래일 칸 — 서버 날짜 · 남은 거래일(개장일 15:30 전이면 오늘 포함, 최종거래일 포함). 없으면 서버 사유. */
  const expiryCell = (e: OptionExpiry) =>
    e.expiry_date === null ? null : `${day(e.expiry_date)}${e.sessions_to_expiry === null ? '' : e.sessions_to_expiry === 0 ? ' · 오늘 마감' : ` · ${e.sessions_to_expiry}거래일`}`;
  /** 등가격 열 번호 — 그 이름표와 겹치는 주기 이름표는 뺀다(862.5 · 810.0 이 겹쳐 읽히던 것, 10-25). */
  const atmIdx = $derived(bars ? bars.bars.findIndex((b) => b.atm) : -1);
  /** 막대 칸 폭(px) — 이름표 간격을 폭에 맞춘다(이름표 하나 ≈ 64px, 폰에서 겹치던 것). */
  let barsW = $state(0);
  const every = $derived(bars ? Math.max(bars.labelEvery, barsW > 0 ? Math.ceil(bars.bars.length / Math.max(3, Math.floor(barsW / 64))) : 1) : 1);
  const showLabel = (i: number, atm: boolean, every: number) =>
    atm || (i % every === 0 && (atmIdx < 0 || Math.abs(i - atmIdx) * 2 >= Math.max(2, every)));
  /** 월물 표의 IV 빈 사유 — 같은 사유는 한 번만(표 아래 각주), 칸에는 "IV 없음 ①" 꼴. */
  const ivNotes = $derived.by(() => {
    const out: string[] = [];
    for (const e of k.expiries) {
      const iv = ivBlank(e);
      for (const r of [iv.both, iv.call, iv.put]) if (r !== null && !out.includes(r)) out.push(r);
    }
    return out;
  });
  const MARKS = ['①', '②', '③', '④', '⑤', '⑥', '⑦', '⑧', '⑨'];
  const noteMark = (r: string) => MARKS[ivNotes.indexOf(r)] ?? `(${ivNotes.indexOf(r) + 1})`;
  /** 기간구조 가로 이름표 — 한 해 안이면 "11월물", 해를 넘으면 "26.11"(두 해의 12월물이 같은 글자로 읽히지 않게). */
  const yearsSpan = $derived(new Set(withIv.map((e) => e.expiry.slice(0, 4))).size > 1);
  const short = (expiry: string) => (yearsSpan ? `${expiry.slice(2, 4)}.${expiry.slice(4, 6)}` : `${Number(expiry.slice(4, 6))}월물`);
  /** 폰 월물 행의 회색 줄 — 등가격 IV(빈 칸은 각주 표지) · 최대 미결제 행사가(계약 수). 값 · 사유는 서버 그대로. */
  function phoneLine(e: OptionExpiry): string {
    const iv = ivBlank(e);
    const ivText =
      iv.both !== null
        ? `IV 없음 ${noteMark(iv.both)}`
        : `IV 콜 ${iv.call !== null ? `없음 ${noteMark(iv.call)}` : n2(e.call_iv ?? 0)} · 풋 ${iv.put !== null ? `없음 ${noteMark(iv.put)}` : n2(e.put_iv ?? 0)}`;
    const max = (m: OptionMaxOi, side: string) =>
      m.strike === null ? `${side} ${m.strike_blank_reason ?? '미결제 없음'}` : `${side} ${strike(m.strike)}${m.open_interest !== null ? `(${count(m.open_interest)}계약)` : ''}`;
    const atm = e.atm_strike === null ? `등가격 — ${e.atm_strike_blank_reason ?? '서버가 등가격 행사가를 싣지 않음'} · ` : '';
    const last = expiryCell(e);
    return `${last ? `최종거래일 ${last} · ` : ''}${atm}${ivText} · 최대 미결제 ${max(e.max_oi_call, '콜')} · ${max(e.max_oi_put, '풋')}`;
  }
  /** 폰 월물 행 오른쪽 작은 글 — 풋/콜 미결제(표본 적으면 그 표지). */
  const phoneRatio = (e: OptionExpiry) =>
    e.put_call_oi.value === null ? null : `풋/콜 ${n2(e.put_call_oi.value)}${e.put_call_oi.thin_sample ? ' · 표본 적음' : ''}`;
  const barTip = (b:{ strike: number; call: number | null; put: number | null; callWhy: string | null; putWhy: string | null; atm: boolean }) =>
    `행사가 ${strike(b.strike)}${b.atm ? ' · 등가격' : ''}\n콜 미결제 ${b.call === null ? (b.callWhy ?? '값 없음') : `${count(b.call)}계약`}\n풋 미결제 ${b.put === null ? (b.putWhy ?? '값 없음') : `${count(b.put)}계약`}`;
</script>

<div class="k200" class:compact class:brief={layout === 'brief'} class:deriv={layout === 'deriv'}>
  {#if !compact && layout === 'stack'}<h3 class="st">코스피200 옵션 · 월물</h3>{/if}
  {#if k.session === null}
    <p class="dim">{k.session_blank_reason ?? '옵션 일별 행이 아직 없음'}</p>
  {:else}
    {#if !compact && layout !== 'deriv'}
      <p class="facts">
        <span class="fact" use:tip={k.available_at ? `KRX 응답 수신 ${kstStamp(k.available_at, now.ms)}` : null}>
          <span class="k">기준</span><b class="tnum" class:dim={k.stale === true}>{k.session}</b>
          {#if k.stale}<Mark reason={staleReason} label="K200 옵션 기준일" />{/if}
        </span>
        <span class="fact">
          <span class="k">코스피 200</span>
          {#if k.underlying === null}
            <Mark reason={k.underlying_blank_reason ?? '종가 없음'} tone="muted" label="코스피 200 종가" text="없음" />
          {:else}<b class="tnum">{n2(k.underlying)}</b>{/if}
        </span>
        {#each ratios as { what, r, why } (what)}
          <span class="fact" use:tip={r && r.value !== null ? ratioTip(r, what) : null}>
            <span class="k">풋/콜 {what}</span>
            {#if r === null || r.value === null}
              <Mark reason={r?.value_blank_reason ?? why ?? '비율 없음'} tone="muted" label="풋/콜 {what}" text="없음" />
            {:else}<b class="tnum" class:dim={r.thin_sample === true}>{n2(r.value)}</b>{#if r.thin_sample}<span class="thin" use:tip={THIN_TIP}>표본 적음</span>{/if}{/if}
          </span>
        {/each}
      </p>
    {/if}

    <figure class="oi" aria-label="근월 행사가별 미결제약정">
      <figcaption>
        <span class="cap">{front ? `${expiryText(front.expiry)} 행사가별 미결제` : '근월 행사가별 미결제'}{#if span}<span class="span tnum"> · {span}</span>{/if}</span>
        <span class="leg"><i class="sw call" aria-hidden="true"></i>콜 위 <i class="sw put" aria-hidden="true"></i>풋 아래{#if bars?.underlyingX != null} <i class="sw spot" aria-hidden="true"></i>코스피 200 {n2(k.underlying ?? 0)}{/if}</span>
      </figcaption>
      {#if bars && bars.max !== null}
        <div class="scale tnum"><span>막대 끝 = {count(bars.max)}계약(이 월물 최대)</span></div>
        <div class="bars" bind:clientWidth={barsW} style:--n={bars.bars.length} role="img" aria-label="콜 · 풋 미결제약정, 행사가 {strike(bars.bars[0].strike)}–{strike(bars.bars[bars.bars.length - 1].strike)}">
          {#each bars.bars as b, i (b.strike)}
            <div class="col" class:atm={b.atm} use:tip={barTip(b)}>
              <span class="up">{#if b.callH !== null}<i class="bar call" style:height="{Math.max(1, b.callH * 100)}%"></i>{/if}</span>
              <span class="mid" aria-hidden="true"></span>
              <span class="dn">{#if b.putH !== null}<i class="bar put" style:height="{Math.max(1, b.putH * 100)}%"></i>{/if}</span>
              <span class="lb tnum">{showLabel(i, b.atm, every) ? strike(b.strike) : ''}</span>
            </div>
          {/each}
          {#if bars.underlyingX !== null}<span class="spot" style:left="{bars.underlyingX * 100}%" aria-hidden="true"></span>{/if}
        </div>
      {:else}
        <p class="dim">{front ? '행사가 미결제 값 없음' : '근월물 행사가별 미결제를 서버가 싣지 않음'}</p>
      {/if}
    </figure>

    {#if !compact}
      <div class="charts">
        <figure class="term" aria-label="등가격 내재변동성 기간구조">
          <figcaption>
            <span class="cap">등가격 IV 기간구조{#if withIv.length < k.expiries.length}<span class="span tnum"> · IV 있는 {withIv.length}/{k.expiries.length} 월물</span>{/if}</span>
            <span class="leg"><i class="ln call" aria-hidden="true"></i>콜 <i class="ln put" aria-hidden="true"></i>풋</span>
          </figcaption>
          {#if term}
            <div class="plot">
              <span class="yl hi tnum">{n2(term.hi)}</span>
              <span class="yl lo tnum">{n2(term.lo)}</span>
              <svg viewBox="0 0 100 100" preserveAspectRatio="none" role="img" aria-label="월물별 등가격 콜 · 풋 IV — {term.points.map((p) => `${short(p.expiry)} 콜 ${p.call === null ? '없음' : n2(p.call)} 풋 ${p.put === null ? '없음' : n2(p.put)}`).join(', ')}">
                <path class="call" d={term.callPath} vector-effect="non-scaling-stroke" />
                <path class="put" d={term.putPath} vector-effect="non-scaling-stroke" />
              </svg>
              {#each term.points as p (p.expiry)}
                {#if p.callY !== null}<span class="dot call" style:left="{p.x * 100}%" style:top="{100 - p.callY * 100}%" use:tip={`${expiryText(p.expiry)} 콜 IV ${n2(p.call ?? 0)}`}></span>{/if}
                {#if p.putY !== null}<span class="dot put" style:left="{p.x * 100}%" style:top="{100 - p.putY * 100}%" use:tip={`${expiryText(p.expiry)} 풋 IV ${n2(p.put ?? 0)}`}></span>{/if}
              {/each}
            </div>
            <div class="xl tnum">{#each term.points as p (p.expiry)}<span style:left="{p.x * 100}%">{short(p.expiry)}</span>{/each}</div>
          {:else}
            <p class="dim">IV 값이 둘 미만 — 선을 그릴 수 없음(빈 까닭은 아래 표)</p>
          {/if}
        </figure>

        <figure class="smile" aria-label="근월 행사가별 내재변동성">
          <figcaption>
            <span class="cap">{chain ? `${expiryText(chain.expiry)} IV 스마일` : 'IV 스마일'}</span>
            <span class="leg"><i class="ln call" aria-hidden="true"></i>콜 <i class="ln put" aria-hidden="true"></i>풋</span>
          </figcaption>
          {#if smile}
            <div class="plot">
              <span class="yl hi tnum">{n2(smile.hi)}</span>
              <span class="yl lo tnum">{n2(smile.lo)}</span>
              <svg viewBox="0 0 100 100" preserveAspectRatio="none" role="img" aria-label="행사가 {strike(smile.first)}–{strike(smile.last)} 콜 · 풋 IV">
                <path class="call" d={smile.callPath} vector-effect="non-scaling-stroke" />
                <path class="put" d={smile.putPath} vector-effect="non-scaling-stroke" />
              </svg>
              {#if smile.underlyingX !== null}<span class="spot" style:left="{smile.underlyingX * 100}%" aria-hidden="true"></span>{/if}
            </div>
            <div class="xl ends tnum"><span style:left="0%">{strike(smile.first)}</span><span style:left="100%">{strike(smile.last)}</span></div>
          {:else}
            <p class="dim">{chain?.rows_blank_reason ?? '행사가 IV 값이 둘 미만 — 체인 행에 IV 없음'}</p>
          {/if}
        </figure>
      </div>
    {/if}

    {#if !compact && k.expiries.length > 0 && viewport.narrow}
      <!-- 폰(2026-10-26 폰 문법 — 7칸 표가 오른쪽에서 잘리던 것): 월물마다 한 행 = 월물 | 등가격 · 풋/콜 미결제, 회색 줄 = IV · 최대 미결제. -->
      <div class="prows">
        {#each k.expiries as e (e.expiry)}
          <TextRow title={expiryText(e.expiry)} line={phoneLine(e)} value={e.atm_strike === null ? null : `등가격 ${strike(e.atm_strike)}`} aside={phoneRatio(e)} />
        {/each}
        {#each ivNotes as r (r)}<p class="foot">{noteMark(r)} {r}</p>{/each}
      </div>
    {:else if !compact && k.expiries.length > 0}
      <div class="rows">
        <table>
          <thead>
            <tr>
              <th scope="col">월물</th>
              <th scope="col" use:tip={'최종거래일(둘째 목요일, 휴장이면 앞 개장일) · 오늘 다음 개장일부터 그날까지 거래일'}>최종거래일</th>
              <th scope="col" class="r">등가격</th>
              <th scope="col" class="r" use:tip={'내재변동성 — KRX 표기 그대로(단위 문서 없음)'}>콜 IV</th>
              <th scope="col" class="r" use:tip={'내재변동성 — KRX 표기 그대로(단위 문서 없음)'}>풋 IV</th>
              <th scope="col" class="r">최대 미결제 콜</th>
              <th scope="col" class="r">최대 미결제 풋</th>
              <th scope="col" class="r">풋/콜 미결제</th>
              <th scope="col" class="r">풋/콜 거래량</th>
            </tr>
          </thead>
          <tbody>
            {#each k.expiries as e (e.expiry)}
              {@const iv = ivBlank(e)}
              <tr>
                <th scope="row">{expiryText(e.expiry)}</th>
                <td class="tnum">
                  {#if e.expiry_date === null}<Mark reason={e.expiry_date_blank_reason ?? '최종거래일 없음'} tone="muted" label="최종거래일" text="—" />{:else}{expiryCell(e)}{/if}
                </td>
                <td class="r tnum">
                  {#if e.atm_strike === null}<Mark reason={e.atm_strike_blank_reason ?? '등가격 없음'} tone="muted" label="등가격 행사가" text="—" />{:else}{strike(e.atm_strike)}{/if}
                </td>
                {#if iv.both !== null}
                  <td class="r dimc" colspan="2" use:tip={iv.both}>IV 없음 {noteMark(iv.both)}</td>
                {:else}
                  <td class="r tnum" class:dimc={iv.call !== null} use:tip={iv.call}>{iv.call !== null ? `없음 ${noteMark(iv.call)}` : n2(e.call_iv ?? 0)}</td>
                  <td class="r tnum" class:dimc={iv.put !== null} use:tip={iv.put}>{iv.put !== null ? `없음 ${noteMark(iv.put)}` : n2(e.put_iv ?? 0)}</td>
                {/if}
                {#each [e.max_oi_call, e.max_oi_put] as m, i (i)}
                  <td class="r tnum">
                    {#if m.strike === null}<Mark reason={m.strike_blank_reason ?? '미결제 없음'} tone="muted" label="최대 미결제 행사가" text="—" />{:else}{strike(m.strike)}{#if m.open_interest !== null}<span class="qty"> · {count(m.open_interest)}계약</span>{/if}{/if}
                  </td>
                {/each}
                <td class="r tnum" use:tip={e.put_call_oi.value === null ? null : ratioTip(e.put_call_oi, '미결제')}>
                  {#if e.put_call_oi.value === null}<Mark reason={e.put_call_oi.value_blank_reason ?? '비율 없음'} tone="muted" label="풋/콜 미결제" text="—" />{:else}<span class:dim={e.put_call_oi.thin_sample === true}>{n2(e.put_call_oi.value)}</span>{#if e.put_call_oi.thin_sample}<span class="thin" use:tip={THIN_TIP}>표본 적음</span>{/if}{/if}
                </td>
                <td class="r tnum" use:tip={e.put_call_volume.value === null ? null : ratioTip(e.put_call_volume, '거래량')}>
                  {#if e.put_call_volume.value === null}<Mark reason={e.put_call_volume.value_blank_reason ?? '비율 없음'} tone="muted" label="풋/콜 거래량" text="—" />{:else}<span class:dim={e.put_call_volume.thin_sample === true}>{n2(e.put_call_volume.value)}</span>{#if e.put_call_volume.thin_sample}<span class="thin" use:tip={THIN_TIP}>표본 적음</span>{/if}{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#each ivNotes as r (r)}<p class="foot">{noteMark(r)} {r}</p>{/each}
      </div>
    {/if}
    {#if aside}<div class="aside">{@render aside()}</div>{/if}
  {/if}
  <p class="note" use:tip={rule}>{compact ? '그림은 전 거래일 확정 체인 · ' : ''}{k.attribution} · KRX 일별 월물 정규장(위클리·야간 제외)</p>
  {#if k.skipped_month}<p class="note warn">{k.skipped_month}</p>{/if}
</div>

<style>
  .k200 {
    margin-top: var(--sp-16);
  }
  .st {
    font-size: var(--fs-14);
    color: var(--ink2);
    margin: 0 0 var(--sp-4);
    font-weight: 600;
  }
  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-4) var(--sp-16);
    margin: 0 0 var(--sp-8);
    font-size: var(--fs-14);
  }
  .fact {
    display: inline-flex;
    gap: var(--sp-4);
    align-items: baseline;
  }
  .k,
  .note,
  .dim {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  /* 막대 한 줄(전폭) 아래 선 그림 둘 — 넓으면 나란히, 좁으면 위아래. 상자 없이 캡션 + 가는 기준선만. */
  .charts {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--sp-16) var(--sp-24);
    margin: 0 0 var(--sp-16);
  }
  figure.oi {
    margin-bottom: var(--sp-16);
  }
  .compact figure.oi {
    margin-bottom: 0;
  }
  figure {
    margin: 0;
    min-width: 0;
  }
  figcaption {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 4px 12px;
    margin-bottom: var(--sp-8);
    font-size: var(--fs-12);
    color: var(--ink2);
  }
  .cap {
    color: var(--ink);
  }
  .span {
    color: var(--ink3);
  }
  .leg {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--ink3);
  }
  .sw {
    display: inline-block;
    width: 9px;
    height: 9px;
    border-radius: 2px;
  }
  .sw.call {
    background: var(--up);
  }
  .sw.put {
    background: var(--down);
  }
  .sw.spot {
    width: 2px;
    background: var(--pt);
  }
  .ln {
    display: inline-block;
    width: 14px;
    height: 0;
    border-top: 1.5px solid var(--ink);
  }
  .ln.put {
    border-top-style: dashed;
    border-top-color: var(--ink2);
  }

  /* 행사가별 미결제 — 가운데 기준선 위 = 콜, 아래 = 풋(같은 눈금), 등가격 열은 강조색 세로선. */
  .scale {
    font-size: var(--fs-12);
    color: var(--ink3);
    margin-bottom: 2px;
  }
  .bars {
    position: relative;
    display: grid;
    grid-template-columns: repeat(var(--n), minmax(0, 1fr));
    gap: 1px;
    min-width: 0;
    height: 168px;
    padding-bottom: 18px;
  }
  .col {
    position: relative;
    display: grid;
    grid-template-rows: 1fr 1px 1fr;
    min-width: 0;
  }
  .col:hover {
    background: var(--s1);
  }
  /* 코스피 200 종가 세로선(강조색 하나) — 막대 열 사이 자리. */
  .spot {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--pt);
    pointer-events: none;
  }
  .up,
  .dn {
    position: relative;
    display: flex;
    justify-content: center;
  }
  .up {
    align-items: flex-end;
  }
  .dn {
    align-items: flex-start;
  }
  .mid {
    background: var(--line2);
  }
  .bar {
    display: block;
    width: 70%;
    min-width: 3px;
  }
  .bar.call {
    background: var(--up);
    opacity: 0.75;
    border-radius: 2px 2px 0 0;
  }
  .bar.put {
    background: var(--down);
    opacity: 0.75;
    border-radius: 0 0 2px 2px;
  }
  .lb {
    position: absolute;
    left: 50%;
    bottom: -18px;
    transform: translateX(-50%);
    font-size: 12px;
    color: var(--ink3);
    white-space: nowrap;
  }
  .col.atm .lb {
    color: var(--ink);
  }

  /* IV 기간구조 — 0–100 상자에 선, 점 · 이름표는 같은 자리의 HTML(글자가 늘어나지 않게). */
  .plot {
    position: relative;
    height: 132px;
    margin-left: 44px;
    border-left: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }
  .plot svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
  }
  .plot path {
    fill: none;
    stroke-width: 1.5;
  }
  .plot path.call {
    stroke: var(--ink);
  }
  .plot path.put {
    stroke: var(--ink2);
    stroke-dasharray: 4 3;
  }
  .dot {
    position: absolute;
    width: 7px;
    height: 7px;
    margin: -3.5px 0 0 -3.5px;
    border-radius: 50%;
  }
  .dot.call {
    background: var(--ink);
  }
  .dot.put {
    background: var(--bg);
    border: 1.5px solid var(--ink2);
  }
  .yl {
    position: absolute;
    left: -44px;
    width: 40px;
    text-align: right;
    font-size: 12px;
    color: var(--ink3);
  }
  .yl.hi {
    top: -6px;
  }
  .yl.lo {
    bottom: -6px;
  }
  .xl {
    position: relative;
    height: 16px;
    margin: 4px 0 0 44px;
  }
  .xl span {
    position: absolute;
    transform: translateX(-50%);
    font-size: 12px;
    color: var(--ink3);
    white-space: nowrap;
  }
  .xl.ends span:first-child {
    transform: none;
  }
  .xl.ends span:last-child {
    transform: translateX(-100%);
  }

  .rows {
    overflow-x: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }
  tr {
    border-bottom: 1px solid var(--line);
  }
  th {
    text-align: left;
    font-weight: 400;
    padding: 6px var(--sp-8) 6px 0;
    white-space: nowrap;
  }
  thead th {
    color: var(--ink3);
    font-size: var(--fs-12);
  }
  td {
    padding: 6px var(--sp-4);
    white-space: nowrap;
  }
  .qty {
    color: var(--ink3);
  }
  td.dimc {
    color: var(--ink3);
    font-size: var(--fs-12);
  }
  .foot {
    margin: 4px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
  .thin {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
  .r {
    text-align: right;
  }
  .note {
    margin: var(--sp-4) 0 0;
  }

  .note.warn {
    color: var(--warn);
  }

  @media (max-width: 900px) {
    .charts {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  /* 브리핑 두 열(시안 BriefPC) — 왼쪽 막대 · 표, 오른쪽 IV 그림(위아래) · 해석. 사실 줄 · 출처는 전체 폭. 표 14 · 보조 12. */
  .k200.brief {
    display: grid;
    grid-template-columns: minmax(0, 1.5fr) minmax(0, 1fr);
    gap: 16px 32px;
    align-items: start;
    margin-top: 0;
  }
  .brief .facts,
  .brief .note {
    grid-column: 1 / -1;
  }
  .brief .facts {
    font-size: var(--fs-14);
    margin: 0;
  }
  .brief figure.oi {
    grid-column: 1;
    margin: 0;
  }
  .brief .charts {
    grid-column: 2;
    grid-template-columns: minmax(0, 1fr);
    margin: 0;
  }
  .brief .rows {
    grid-column: 1;
  }
  .brief .aside {
    grid-column: 2;
  }
  .brief table {
    font-size: var(--fs-14);
  }
  .brief .bars {
    height: 200px;
  }
  @media (max-width: 1100px) {
    .k200.brief {
      grid-template-columns: minmax(0, 1fr);
    }
    .brief figure.oi,
    .brief .charts,
    .brief .rows,
    .brief .aside {
      grid-column: 1;
      grid-row: auto;
    }
  }
  /* 파생 탭(시안 A) — 미결제 막대 전폭, 그 아래 왼쪽 IV 그림 둘 · 오른쪽 월물 표, 덧붙임(추이)은 맨 아래 전폭. 본문 15 · 표 14 · 보조 12. */
  .k200.deriv {
    display: grid;
    grid-template-columns: minmax(0, 5fr) minmax(0, 7fr);
    gap: 24px 32px;
    align-items: start;
    margin-top: 0;
  }
  .deriv figure.oi,
  .deriv .note,
  .deriv .aside {
    grid-column: 1 / -1;
  }
  .deriv figure.oi {
    margin: 0;
  }
  .deriv figcaption {
    font-size: var(--fs-14);
  }
  .deriv .bars {
    height: 260px;
  }
  .deriv .charts {
    grid-column: 1;
    grid-template-columns: minmax(0, 1fr);
    margin: 0;
  }
  .deriv .rows {
    grid-column: 2;
  }
  .deriv .prows {
    grid-column: 1 / -1;
  }
  @media (max-width: 1280px) {
    .k200.deriv {
      grid-template-columns: minmax(0, 1fr);
    }
    .deriv .charts {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    .deriv .charts,
    .deriv .rows {
      grid-column: 1;
    }
  }
  @media (max-width: 760px) {
    .deriv .charts {
      grid-template-columns: minmax(0, 1fr);
    }
    .deriv .bars {
      height: 200px;
    }
  }
  /* 폰 월물 행(표 대신 — 폰에서만 그려진다). 보조 글자 하한 13px. */
  @media (max-width: 760px) {
    .prows {
      min-width: 0;
      margin: 0 0 var(--sp-8);
    }
    .k,
    .note,
    .dim,
    .foot,
    .thin,
    figcaption,
    .scale,
    .lb,
    .yl,
    .xl span {
      font-size: var(--fs-aux);
    }
  }
</style>
