<script lang="ts">
  /**
   * 시스템 › 상태판의 자료 세부(FIX-1025 E14 에서 옛 데이터 탭을 상태판 아래로 합침) — plan/UI.md §5.6 · §20 `ui.data_health.v1`.
   * 2026-10-26 정민님 폰 점검: 경로 · 파티션 · 세대 · 행 수 · 파일 이름 · 영어 원문 · 축 id · 값 없는 칸은 보이지 않는다. 요약 한 줄 →
   * 일봉 저장소 → 일봉 적재 작업 → 시세 수집기 · 매매 권한 → 화면 자료 상태(문제만, 정상은 접힘) → 판단 입력 채움(결손만, 전체는 접힘)
   * → 잡주 거르개 · 종목 마스터. 판정은 만들지 않는다 — 값 · 판정은 서버 그대로, 말만 옮긴다(`words.ts`).
   * 서버가 틱마다 물질화한 모델을 WS invalidate 로 받는다(요청 때 조립 0).
   * 폰(≤ 760px, 정민님 10-26): 상태판의 [자료 세부] 시트 안에 그대로 그린다 — 서버 사유 문장의 개발 이름(파일 · 기록 · 명령)은 말로(`systemWords`),
   * 글자 13px 이상 · 접기 단추 44px. 데스크 문장은 그대로.
   */
  import { reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { CompletenessAxis, SectionRow } from '../../data/stage6';
  import { ACCOUNT_MARKETS, packageReadinessOf } from '../../data/stage6';
  import { ago, kstHm, kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { faultText } from '../../shell/processCaution';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import { axisName, dayRuns, koreanOnly, md, systemWords } from './words';

  $effect(() => demandTopics('system-data', ['systemData']));
  const topic = $derived(desk.systemData);

  const WORD = { KR: '국장', US: '미장' } as const;
  const nf = new Intl.NumberFormat('ko-KR');

  function problem(row: SectionRow): boolean {
    return row.health !== 'LIVE';
  }

  /** 종목 마스터 일일 갱신(DAT-30) — 결과·종류·근거 코드의 화면 말. 판정은 작업의 결과와 관문뿐(화면은 만들지 않음). */
  const SM_RESULT: Record<string, string> = { DRY_RUN: '시험 실행(반영 안 함)', APPLIED: '반영', NO_CHANGE: '변경 없음', GATE_HOLD: '관문 보류', SKIPPED_UNJUDGEABLE: '판정 못 함' };
  const SM_EVENTS_TIP = '원장 사건 = 원장에 쓰인 사건 수 — 신규 상장 1건 = 상장 창 + 종류 표시 2개 · 상장 폐지 1건 = 1개 · 티커 변경·거래소 이동 1건 = 2개';
  const SM_KIND: Record<string, string> = { DELISTED: '상장 폐지', LISTED: '신규 상장', RENAMED: '티커 변경', VENUE_MOVED: '거래소 이동' };
  const SM_BASIS: Record<string, string> = {
    FILING: '공시',
    MASSIVE: '외부 상장 목록',
    CIK_PAIR: '공시 번호 짝',
    ABSENT2D: '이틀 연속 목록에 없음',
    DIRECTORY: '거래소 종목 목록',
    ROSTER: '상장 명단',
    UNBACKED: '근거 없음',
  };

  /** 생산자 `data_completeness` 의 조치 대상 사유(summary.actionable 과 같은 셋) — 결손 수는 이것만 센다. */
  const ACTIONABLE_REASONS = new Set(['absent_data', 'partial_fill', 'stale']);

  type AxisKind = 'gap' | 'unmeasured' | 'internal' | 'ok';
  /** 축 한 줄의 칸: 결손(조치 대상) · 측정 못 함(판독 불가·미결합) · 러너 내부(저장소 산출물 없음 — 결손 아님) · 정상. */
  function axisKind(a: CompletenessAxis): AxisKind {
    if (a.status === 'ok') return 'ok';
    if (a.status === 'not_measured') return 'internal';
    if (a.status === 'gap' && a.reason !== null && ACTIONABLE_REASONS.has(a.reason)) return 'gap';
    return 'unmeasured';
  }
  const KIND_ORDER: Record<AxisKind, number> = { gap: 0, unmeasured: 1, internal: 2, ok: 3 };

  function pct(v: number | null): string {
    return v === null ? '' : `${Math.round(v * 1000) / 10}%`;
  }

  /** 수집 표지 범위 — 전 종목 · 상장 목록(목록 해시는 보이지 않음). */
  function scopeText(scope: string): string {
    if (scope === 'ALL') return '전 종목';
    if (scope.startsWith('LISTED:')) return '상장 목록';
    return '일부 종목';
  }

  /** 한 세션의 수집 표지를 원천 × 범위로 묶는다 — 미장은 상장 목록을 여러 조각으로 받아 같은 원천이 수십 번 오므로 "상장 목록 N조각"으로 한 번만. */
  function groupSources(sources: readonly { source_id: string; scope: string }[]): { source_id: string; text: string }[] {
    const groups = new Map<string, { source_id: string; kind: string; n: number }>();
    for (const s of sources) {
      const kind = scopeText(s.scope);
      const key = `${s.source_id}|${kind}`;
      const g = groups.get(key) ?? { source_id: s.source_id, kind, n: 0 };
      g.n += 1;
      groups.set(key, g);
    }
    return [...groups.values()].map((g) => ({ source_id: g.source_id, text: g.n > 1 ? `${g.kind} ${g.n}조각` : g.kind }));
  }

  /** 일봉 적재 결과 요약 — 생산자 날짜별 결과(`results`)의 수만 센다(값을 만들지 않음). 모양이 다르면 null. */
  function ingestSummary(results: unknown): { days: number; skipped: number; loaded: number; failed: number; first: string | null; last: string | null } | null {
    if (!Array.isArray(results)) return null;
    const days = results.filter((r): r is Record<string, unknown> => typeof r === 'object' && r !== null && typeof (r as Record<string, unknown>).date === 'string');
    if (days.length === 0) return null;
    const dates = days.map((r) => r.date as string).sort();
    return {
      days: days.length,
      skipped: days.filter((r) => r.skipped === true).length,
      loaded: days.filter((r) => r.skipped !== true && r.exit === 0).length,
      failed: days.filter((r) => typeof r.exit === 'number' && r.exit !== 0).length,
      first: dates[0] ?? null,
      last: dates.at(-1) ?? null,
    };
  }

  /** 수집기의 다음 장 — 서버 `next_session`(시장 · 날짜 · 시작 ns). 모양이 다르면 null. */
  function nextSession(v: unknown): string | null {
    if (!v || typeof v !== 'object') return null;
    const o = v as Record<string, unknown>;
    const start = typeof o.start_ns === 'number' ? o.start_ns : null;
    const market = o.market === 'KR' || o.market === 'US' ? WORD[o.market] : null;
    if (start === null) return null;
    return `다음 장 ${market ? `${market} ` : ''}${kstHm(new Date(start / 1e6).toISOString(), now.minute)} 시작`;
  }

  function wireNum(wire: Record<string, unknown> | null, key: string): number {
    const v = wire?.[key];
    return typeof v === 'number' ? v : 0;
  }

  function stamp(iso: string | null): string {
    return iso ? `${kstStamp(iso, now.minute)} (${ago(iso, now.minute)})` : '';
  }
  const mdOf = (date: string | null | undefined) => (date ? md(date) : '');

  /** 폰에서만 서버 사유 문장의 개발 이름을 말로 옮긴다(데스크 · 빈 값은 받은 그대로 — 뒤의 `??` 대체 문구도 그대로 걸린다). */
  const phone = $derived(viewport.narrow);
  const w = (t: string | null | undefined): string | null => (phone && t ? systemWords(t).text || t : (t ?? null));

  let openSections = $state(false);
  let openCoverage = $state(false);
  let openAxes = $state(false);
</script>

<TopicBody state={topic} topic="systemData">
  {#snippet skeleton()}<SkLines lines={12} />{/snippet}
  {#snippet children(env)}
    {@const d = env.data}
    {@const lakeOk = ACCOUNT_MARKETS.filter((m) => d.lake.markets[m].status === 'OK')}
    {@const badSections = d.sections.rows?.filter((r) => problem(r)) ?? []}
    {@const goodSections = d.sections.rows?.filter((r) => !problem(r)) ?? []}
    {@const a = d.authority}
    {@const kr = d.completeness.markets.KR.report}
    {@const us = d.completeness.markets.US.report}
    {@const ids = [...new Set([...(kr?.axes ?? []), ...(us?.axes ?? [])].map((a) => a.id ?? ''))]}
    {@const rows = ids
      .map((id) => {
        const k = kr?.axes.find((a) => (a.id ?? '') === id) ?? null;
        const u = us?.axes.find((a) => (a.id ?? '') === id) ?? null;
        const worst = Math.min(k ? KIND_ORDER[axisKind(k)] : 9, u ? KIND_ORDER[axisKind(u)] : 9);
        return { id, name: axisName(id), stage: (k ?? u)?.stage ?? null, k, u, worst };
      })
      .sort((a, b) => a.worst - b.worst || a.name.localeCompare(b.name, 'ko'))}
    {@const gapRows = rows.filter((r) => r.worst === 0)}
    {@const shownRows = openAxes ? rows : gapRows}

    <p class="sum">
      <span class="dot {badSections.length || lakeOk.length < ACCOUNT_MARKETS.length ? 'warn' : 'ok'}" aria-hidden="true"></span>
      <span>일봉 {#each ACCOUNT_MARKETS as m, i (m)}{i ? ' · ' : ''}{WORD[m]} <b class="m">{d.lake.markets[m].status === 'OK' ? mdOf(d.lake.markets[m].latest_date) || '날짜 없음' : say('status', d.lake.markets[m].status, '상태 이상')}</b>{/each}</span>
      <span class="part">일봉 적재 {#each ACCOUNT_MARKETS as m, i (m)}{@const g = d.ingest.markets[m]}{i ? ' · ' : ''}{WORD[m]} <b class="m" class:wn={g.exit !== null && g.exit !== 0}>{g.exit === null ? (g.unfinished ? '진행 중' : '기록 없음') : g.exit === 0 ? `${mdOf(g.file_date)} 정상` : '실패'}</b>{/each}</span>
      <span class="part">판단 입력 결손 {#each ACCOUNT_MARKETS as m, i (m)}{@const r = d.completeness.markets[m].report}{i ? ' · ' : ''}{WORD[m]} <b class="m">{r ? r.axes.filter((a) => axisKind(a) === 'gap').length : '보고서 없음'}</b>{/each}</span>
      <span class="part">화면 자료 문제 <b class="m" class:wn={badSections.length > 0}>{badSections.length}</b></span>
    </p>

    <section class="sec" aria-label="일봉 저장소">
      <h2 class="sh">일봉 저장소</h2>
      <div class="tw">
        <table class="t m-stack">
          <thead><tr><th>시장</th><th>최근 거래일</th><th class="r">종목</th><th>저장 시각</th><th>검사</th></tr></thead>
          <tbody>
            {#each ACCOUNT_MARKETS as m (m)}
              {@const l = d.lake.markets[m]}
              {#if l.status === 'OK'}
                {@const bad = !!l.malformed_lineage || l.quarantined.length > 0}
                <tr>
                  <td>{WORD[m]}</td>
                  <td class="m" data-l="최근 거래일">{l.latest_date ?? ''}</td>
                  <td class="r m" data-l={l.latest_instruments !== null ? '종목' : undefined}>{l.latest_instruments !== null ? `${nf.format(l.latest_instruments)}종목` : ''}</td>
                  <td class="m" data-l="저장">{stamp(l.committed_at)}</td>
                  <td class:wn={bad} class:ok={!bad}>{bad ? `격리 ${l.quarantined.length} · 출처 기록 어긋남 ${l.malformed_lineage ?? 0}` : '이상 없음'}</td>
                </tr>
              {:else}
                <tr><td>{WORD[m]}</td><td colspan="4" class="wn wrap"><Term domain="status" code={l.status} /> — {w(reasonText(l.blank_reason, l.status))}</td></tr>
              {/if}
            {/each}
          </tbody>
        </table>
      </div>
      <button type="button" class="tog fold-btn" aria-expanded={openCoverage} onclick={() => (openCoverage = !openCoverage)}>{openCoverage ? '날짜별 수집 접기' : '날짜별 수집 보기'}</button>
      {#if openCoverage}
        <div class="tw">
          <table class="t m-stack">
            <thead><tr><th>날짜</th><th class="r">종목</th><th>받은 곳</th><th class="r">거래 없음</th><th class="r">빠짐</th></tr></thead>
            <tbody>
              {#each ACCOUNT_MARKETS as m (m)}
                {@const l = d.lake.markets[m]}
                {#if l.status === 'OK'}
                  {#each l.coverage as c (c.date)}
                    {@const day = l.dates.find((x) => x.date === c.date)}
                    <tr>
                      <td>{WORD[m]} {mdOf(c.date)}</td>
                      <td class="r m" data-l={day ? '종목' : undefined}>{day ? nf.format(day.instruments) : ''}</td>
                      <td class="wrap">{#each groupSources(c.sources) as g, i (g.source_id + g.text)}{i ? ', ' : ''}<Term domain="dataSource" code={g.source_id} /> <span class="mu">({g.text})</span>{/each}{#if !c.sources.length}<span class="mu">수집 기록 없음</span>{/if}</td>
                      <td class="r m" data-l="거래 없음">{c.no_trade}</td>
                      <td class="r m" data-l="빠짐" class:wn={c.missing > 0}>{c.missing}</td>
                    </tr>
                  {/each}
                  {#if !l.coverage.length}<tr><td>{WORD[m]}</td><td colspan="4" class="mu wrap">{w(l.coverage_blank_reason) ?? '수집 기록 없음'}</td></tr>{/if}
                {/if}
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </section>

    <section class="sec" aria-label="일봉 적재 작업">
      <h2 class="sh">일봉 적재 작업</h2>
      <div class="tw">
        <table class="t m-stack">
          <thead><tr><th>시장</th><th>결과</th><th>시작</th><th>끝</th><th>적재 범위</th></tr></thead>
          <tbody>
            {#each ACCOUNT_MARKETS as m (m)}
              {@const g = d.ingest.markets[m]}
              {@const sum = ingestSummary(g.results)}
              <tr>
                <td>{WORD[m]}</td>
                <td class:wn={(g.exit !== null && g.exit !== 0) || !!g.unfinished} class:ok={g.exit === 0}>{g.unfinished ? '끝난 기록 없음' : g.exit === null ? (w(g.blank_reason) ?? '실행 기록 없음') : g.exit === 0 ? '정상' : `실패(코드 ${g.exit})`}</td>
                <td class="m" data-l={g.started_at ? '시작' : undefined}>{g.started_at ? kstStamp(g.started_at, now.minute) : ''}</td>
                <td class="m" data-l={g.finished_at ? '끝' : undefined}>{g.finished_at ? kstStamp(g.finished_at, now.minute) : ''}</td>
                <td class="wrap">{#if sum}{mdOf(sum.first)}~{mdOf(sum.last)} {sum.days}일 — 새로 {sum.loaded} · 이미 있음 {sum.skipped}{#if sum.failed} · <span class="wn">실패 {sum.failed}</span>{/if}{/if}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>

    <div class="cols">
      <section class="sec" aria-label="시세 수집기">
        {#each d.collector.rows as c (c.state_dir)}
          {@const sup = c.supervisor as Record<string, unknown> | null}
          {@const wire = c.wire && typeof c.wire === 'object' ? (c.wire as Record<string, unknown>) : null}
          {@const next = c.collector_state === 'IDLE' ? nextSession(c.next_session) : null}
          <h2 class="sh"><span class="dot {sup?.running === true && sup?.health_stale !== true ? 'ok' : sup?.running === false ? 'warn' : ''}" aria-hidden="true"></span>시세 수집기</h2>
          <dl class="kv">
            <dt>상태</dt><dd><Term domain="collector" code={c.collector_state} empty="판정 없음" />{#if next} · {next}{/if}</dd>
            {#if (c.rows_committed ?? 0) > 0 || (c.quote_rows_committed ?? 0) > 0}<dt>이번 가동 저장</dt><dd class="m">봉 {nf.format(c.rows_committed ?? 0)} · 호가 {nf.format(c.quote_rows_committed ?? 0)}</dd>{/if}
            {#if wireNum(wire, 'reconnects') > 0 || wireNum(wire, 'refused') > 0}<dt>연결</dt><dd class="m">다시 연결 {wireNum(wire, 'reconnects')} · 거절 {wireNum(wire, 'refused')}</dd>{/if}
            {#if typeof sup?.restarts === 'number' && sup.restarts > 0}<dt>재시작</dt><dd class="m">{sup.restarts}회</dd>{/if}
            {#if c.fault}<dt>실패</dt><dd class="wn">{faultText(c.fault, typeof sup?.restarts === 'number' ? sup.restarts : null)}</dd>{/if}
            {#if koreanOnly(c.blank_reason)}<dt>사유</dt><dd class="mu">{w(koreanOnly(c.blank_reason))}</dd>{/if}
          </dl>
        {/each}
        {#if d.collector.rows.length === 0}<h2 class="sh">시세 수집기</h2>{/if}
        {#if d.collector.blank_reason}<p class="blank">{w(d.collector.blank_reason)}</p>{/if}
      </section>

      <section class="sec" aria-label="매매 권한">
        <h2 class="sh">매매 권한</h2>
        <dl class="kv">
          <dt>권한</dt><dd class:wn={a.fence !== 'RUST'}><Term domain="fence" code={a.fence} empty="판정 못 함" /></dd>
          {#each a.supervisors as s (s.state_dir)}
            {#if s.status === 'OK'}
              <dt>옛 매매 프로그램</dt>
              <dd>
                <span class:wn={s.legacy_daemon_detected !== false}>{s.legacy_daemon_detected ? '떠 있음' : s.legacy_daemon_detected === false ? '없음' : '확인 못 함'}</span>
                · 자동 시작 <span class:wn={s.legacy_autostart_detected !== false}>{s.legacy_autostart_detected ? '켜짐' : s.legacy_autostart_detected === false ? '없음' : '확인 못 함'}</span>{#if s.legacy_scan_incomplete !== false} · <span class="wn">검사 덜 끝남</span>{/if}
              </dd>
            {:else if koreanOnly(s.blank_reason)}
              <dt>옛 매매 프로그램</dt><dd class="mu">{w(koreanOnly(s.blank_reason))}</dd>
            {/if}
          {/each}
        </dl>
      </section>
    </div>

    <section class="sec" aria-label="화면 자료 상태">
      <h2 class="sh">화면 자료 상태 {#if d.sections.export_generated_at}<span class="mu">갱신 {stamp(d.sections.export_generated_at)}</span>{/if}</h2>
      {#if d.sections.rows === null}
        <p class="blank">{w(d.sections.blank_reason) ?? '화면 자료 상태를 받지 못함'}</p>
      {:else}
        <div class="fold">
          <span class="dot {badSections.length ? 'warn' : 'ok'}" aria-hidden="true"></span>
          <span>정상 <b class="m">{goodSections.length}</b>{#if badSections.length} · 문제 <b class="m wn">{badSections.length}</b>{/if}</span>
          {#if goodSections.length}<button type="button" class="tog" aria-expanded={openSections} onclick={() => (openSections = !openSections)}>{openSections ? '정상 접기' : '정상도 보기'}</button>{/if}
        </div>
        {#if badSections.length || openSections}
          <div class="tw">
            <table class="t m-stack">
              <tbody>
                {#each badSections as r (r.name)}
                  <tr>
                    <td><span class="dot warn" aria-hidden="true"></span> <Term domain="exportSection" code={r.name} /></td>
                    <td class="wn"><Term domain="status" code={r.health} /></td>
                    <td class="m">{r.as_of && r.health !== 'UNSUPPORTED' ? kstStamp(r.as_of, now.minute) : ''}</td>
                    <td class="i2 wrap">{w(koreanOnly(r.blank_reason)) ?? ''}</td>
                  </tr>
                {/each}
                {#if openSections}
                  {#each goodSections as r (r.name)}
                    <tr><td><span class="dot ok" aria-hidden="true"></span> <Term domain="exportSection" code={r.name} /></td><td class="ok">정상</td><td class="m">{r.as_of ? kstStamp(r.as_of, now.minute) : ''}</td><td></td></tr>
                  {/each}
                {/if}
              </tbody>
            </table>
          </div>
        {/if}
      {/if}
    </section>

    <section class="sec" aria-label="판단 입력 채움">
      <h2 class="sh">판단 입력 채움</h2>
      <p class="sub">
        {#each ACCOUNT_MARKETS as m, i (m)}
          {@const r = d.completeness.markets[m].report}
          {@const seen = [...(r?.window.sessions_observed ?? [])].sort()}
          {i ? ' · ' : ''}{WORD[m]} {r ? `${r.generated_at ? `${kstStamp(r.generated_at, now.minute)} 집계 · ` : ''}최근 ${seen.length}거래일${seen.length ? `(${md(seen[0])}~${md(seen[seen.length - 1])})` : ''}` : (w(koreanOnly(d.completeness.markets[m].blank_reason)) ?? '보고서 없음')}
        {/each}
      </p>
      {#if gapRows.length === 0 && !openAxes}<p class="blank">빠진 입력 없음</p>{/if}
      {#if shownRows.length}
        <div class="tw">
          <table class="t axes m-stack">
            <thead><tr><th>입력</th><th>단계</th><th>국장</th><th>미장</th></tr></thead>
            <tbody>
              {#each shownRows as row (row.id)}
                <tr class:okrow={row.worst === 3}>
                  <td>{row.name}</td>
                  <td class="mu" data-l="단계"><Term domain="pipelineStage" code={row.stage} /></td>
                  {#each [row.k, row.u] as ax, i (i)}
                    {#if ax}
                      {@const kind = axisKind(ax)}
                      <td class="wrap" data-l={i === 0 ? '국장' : '미장'} use:tip={ax.attempted !== null ? `${ax.filled ?? 0} / ${ax.attempted}` : null}>
                        {#if ax.fill_rate !== null && kind !== 'internal'}<span class="bar m-hide" aria-hidden="true"><i class={kind} style:width="{Math.round(ax.fill_rate * 100)}%"></i></span><span class="m">{pct(ax.fill_rate)}</span> {/if}<span class:wn={kind === 'gap'} class:mu={kind !== 'gap'}>{#if kind === 'ok'}정상{:else if kind === 'internal'}러너 안에서 측정{:else}<Term domain="completeness" code={ax.reason} />{/if}</span>
                      </td>
                    {:else}
                      <td></td>
                    {/if}
                  {/each}
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
      {#if rows.length > gapRows.length}
        <button type="button" class="tog fold-btn" aria-expanded={openAxes} onclick={() => (openAxes = !openAxes)}>{openAxes ? '빠진 입력만 보기' : `전체 입력 ${rows.length}개 보기`}</button>
      {/if}
      {#each ACCOUNT_MARKETS as m (m)}
        {@const r = d.completeness.markets[m].report}
        {@const pr = r ? packageReadinessOf(r.summary) : null}
        {#if pr && pr.status === 'ok' && pr.packages.length}
          <div class="pr">
            <p class="pr-h">{WORD[m]} 전략 준비{pr.session ? ` — ${md(pr.session)} 개장 전` : ''}</p>
            {#each pr.packages as [ref, c] (ref)}
              <p class="tn">
                {say('strategy', ref.split('@')[0], '전략')} 준비 <b>{c.lake_ready ?? 0}</b>/{c.total ?? 0}
                <span class="mu">· 진입 가능 {c.entry_eligible ?? 0} · 실시간 시세 대기 {c.awaiting_live_tape ?? 0} · 막힘 {c.blocked ?? 0}</span>
              </p>
              {#if c.not_ready_required.length}<p class="wn">필수 입력 준비 안 됨 — {c.not_ready_required.map((x) => say('capabilityCode', x)).join(', ')}</p>{/if}
              {#if c.degraded_optional.length}<p class="mu">선택 입력 덜 참 — {c.degraded_optional.map((x) => say('capabilityCode', x)).join(', ')}</p>{/if}
            {/each}
          </div>
        {/if}
      {/each}
    </section>

    <!-- 러너의 잡주 거르개 판정 건강(관측 JUNK_HEALTH, G2 M11) — 판정의 절반 넘게 규칙을 판정하지 못하면 경고. 서버 문장 그대로. -->
    <section class="sec" aria-label="잡주 거르개">
      <h2 class="sh">잡주 거르개</h2>
      {#if !d.junk_filter}
        <p class="blank">기록 없음</p>
      {:else}
        {@const jf = d.junk_filter}
        <dl class="kv">
          {#each ACCOUNT_MARKETS as m (m)}
            {@const h = jf.markets[m]}
            <dt>{WORD[m]}</dt>
            <dd>
              {#if h}
                <!-- 상태 코드 없는 기록(UNSTATED)은 정상이 아니다 — '상태 없음'(G2-T3 L8). -->
                <b class:wn={h.warning}>{h.state === 'UNSTATED' ? '상태 없음' : h.warning ? '주의' : '정상'}</b>
                <span class="tn" use:tip={h.causes.length ? h.causes.map((c) => `${c.words} ${c.count}`).join(' · ') : null}>{phone ? w(h.sentence) : h.sentence}</span>
              {:else}
                <span class="mu">{w(jf.blank_reasons[m]) ?? '기록 없음'}</span>
              {/if}
            </dd>
          {/each}
        </dl>
        {#if jf.source.status !== 'OK'}<p class="blank">{w(koreanOnly(jf.source.blank_reason)) ?? '러너 관측 기록을 읽지 못함'}</p>{/if}
      {/if}
    </section>

    <section class="sec" aria-label="미장 종목 목록 갱신">
      <h2 class="sh">미장 종목 목록 갱신</h2>
      {#if !d.symbol_master_daily}
        <p class="blank">기록 없음</p>
      {:else}
        {@const sm = d.symbol_master_daily}
        {@const r = sm.latest?.report ?? null}
        {#if r}
          {@const failed = r.gates.filter((g) => !g.ok)}
          {@const skipped = dayRuns([...r.skipped_days.map((s) => ({ date: s.date, value: s.cause })), ...(r.result === 'SKIPPED_UNJUDGEABLE' && r.cause ? [{ date: r.date, value: r.cause }] : [])])}
          <p class="sm-line">
            <span class="m">{md(r.date)}</span>
            <b class:wn={r.result === 'GATE_HOLD' || r.result === 'SKIPPED_UNJUDGEABLE'}>{SM_RESULT[r.result]}</b>
            {#if r.generation !== null}<span class="tn">목록 갱신됨</span>{/if}
            {#if r.items.length}<span class="tn">변경 {r.items.length}건{#if Object.keys(SM_KIND).some((k) => r.counts[k])} ({Object.entries(SM_KIND).filter(([k]) => r.counts[k]).map(([k, w]) => `${w} ${r.counts[k]}`).join(' · ')}){/if}{#if r.counts.events !== undefined} · <span use:tip={SM_EVENTS_TIP}>원장 사건 {r.counts.events}개</span>{/if}</span>{:else if r.result !== 'NO_CHANGE'}<span class="tn mu">변경 없음</span>{/if}
            {#if r.gates.length && !failed.length}<span class="mu">관문 {r.gates.length}개 모두 통과</span>{/if}
          </p>
          {#each failed as g (g.id)}<p class="wn">관문 {g.id} 걸림{#if koreanOnly(g.name)} — {koreanOnly(g.name)}{/if}{#if koreanOnly(g.detail)} · {koreanOnly(g.detail)}{/if}</p>{/each}
          {#each skipped as s (s.label)}<p class="wn tn">{s.label} 판정 못 함 — {say('symbolMasterCause', s.value, '사유 코드만 있음')}</p>{/each}
          {#if r.result !== 'SKIPPED_UNJUDGEABLE' && r.cause}<p class="wn">{say('symbolMasterCause', r.cause, '사유 코드만 있음')}{#if koreanOnly(r.cause_detail)} — {koreanOnly(r.cause_detail)}{/if}</p>{/if}
          {#if r.pending_absence.length || r.still_listed || r.disagreements || r.unresolved}
            <p class="mu tn">
              보류 중인 부재 {r.pending_absence.length}건{#if r.still_listed !== null} · 명단 밖 유지 {r.still_listed}종목{#if r.still_listed_delta} ({r.still_listed_delta > 0 ? '+' : ''}{r.still_listed_delta}){/if}{/if}{#if r.disagreements} · 출처 불일치 {r.disagreements}{/if}{#if r.unresolved} · 미해결 {r.unresolved}{/if}
            </p>
          {/if}
          {#if r.items.length || r.pending_absence.length}
            <details class="more">
              <summary>변경 {r.items.length}건{r.pending_absence.length ? ` · 보류 부재 ${r.pending_absence.length}건` : ''} 보기</summary>
              {#if r.items.length}
                <div class="tw">
                  <table class="t m-stack">
                    <thead><tr><th>종류</th><th>티커</th><th>효력일(미 동부)</th><th>근거</th></tr></thead>
                    <tbody>
                      {#each r.items as it, i (`${it.kind}:${it.ticker}:${i}`)}
                        <tr>
                          <td>{SM_KIND[it.kind] ?? '기타 변경'}</td>
                          <td class="m">{it.ticker}{#if it.new_ticker} → {it.new_ticker}{/if}{#if it.venue} <span class="mu">{it.venue}{#if it.new_venue} → {it.new_venue}{/if}</span>{/if}</td>
                          <td class="m" data-l={it.effective ? '효력일' : undefined}>{it.effective ?? ''}</td>
                          <td data-l="근거">{SM_BASIS[it.basis] ?? '기타 근거'}</td>
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                </div>
              {/if}
              {#if r.pending_absence.length}<p class="mu">보류 중인 부재 — <span class="m">{r.pending_absence.join(' · ')}</span></p>{/if}
            </details>
          {/if}
        {:else}
          <p class="blank">{w(koreanOnly(sm.latest?.blank_reason ?? sm.blank_reason)) ?? '보고서 없음'}</p>
        {/if}
        {#if sm.recent.length > 1}
          <p class="mu tn">최근 {sm.recent.length}일 — {dayRuns(sm.recent.map((x) => ({ date: x.date, value: `${SM_RESULT[x.result]}${x.events ? `(원장 사건 ${x.events}개)` : ''}` })))
              .reverse()
              .map((x) => `${x.label} ${x.value}`)
              .join(' · ')}</p>
        {/if}
      {/if}
    </section>
  {/snippet}
</TopicBody>

<style>
  p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .tn {
    font-variant-numeric: tabular-nums;
  }
  .sub {
    margin: -4px 0 8px;
    font-size: 12px;
    color: var(--ink3);
  }
  @media (max-width: 760px) {
    .sub {
      font-size: 13px;
    }
    .fold {
      font-size: 14px;
    }
    .more {
      font-size: 14px;
    }
    /* 펼침 표지(▶)를 지키려고 list-item 그대로 — 높이만 44px. */
    .more summary {
      min-height: 44px;
      padding: 12px 0;
      box-sizing: border-box;
      line-height: 20px;
    }
    .pr,
    .sm-line {
      font-size: 14px;
    }
  }
  .fold-btn {
    margin-top: 6px;
  }
  .fold {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    padding: 4px 0 8px;
    font-size: 13px;
  }
  .fold .tog {
    margin-left: auto;
  }
  .more {
    margin: 6px 0 0;
    font-size: 12px;
  }
  .more summary {
    cursor: pointer;
    color: var(--ink2);
  }
  .bar {
    display: inline-block;
    width: 48px;
    height: 4px;
    margin-right: 8px;
    vertical-align: 2px;
    background: var(--s3);
  }
  .bar i {
    display: block;
    height: 100%;
    background: var(--ink3);
  }
  .bar i.gap {
    background: var(--warn);
  }
  .bar i.ok {
    background: var(--ok);
  }
  .axes tr.okrow td {
    color: var(--ink3);
  }
  .pr {
    display: grid;
    gap: 2px;
    margin: 10px 0 0;
    font-size: 13px;
  }
  .pr-h {
    color: var(--ink2);
    font-weight: 500;
  }
  .sm-line {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    align-items: baseline;
    font-size: 13px;
  }
</style>
