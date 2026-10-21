<script lang="ts">
  /**
   * 시스템 · 데이터 — plan/UI.md §5.6 · §20 `ui.data_health.v1` · TERDIEN 시안 SysData(10-19). 옛 `/api/progress` data_health(실측 36초) 대신 서버가 틱마다
   * 물질화한 모델을 WS invalidate 로 받는다(요청 때 조립 0). 요약 한 줄 → lake(시장별 표) → 일 적재 작업(시장별 표) → 수집기 · 시계 · 매매 권한
   * → 내보내기 구획 건강(문제만, 정상은 접힘) → 판단 축 완전성(국장·미장 나란히) → 잡주 거르개 · 종목 마스터.
   * 판정은 만들지 않는다 — D1 신선도는 러너 몫(서버가 null + 사유), 완결성 낡음 판정은 달력이 필요해 서버가 null + 사유.
   */
  import { NO_REASON, reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { CompletenessAxis, SectionRow } from '../../data/stage6';
  import { ACCOUNT_MARKETS, packageReadinessOf } from '../../data/stage6';
  import { ago, kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import ValueView from '../brief/ValueView.svelte';

  $effect(() => demandTopics('system-data', ['systemData', 'runtimeSystem']));
  const topic = $derived(desk.systemData);
  const clocks = $derived(desk.runtimeSystem.env?.data.services.filter((s) => s.clock !== null) ?? null);

  const WORD = { KR: '국장', US: '미장' } as const;

  function problem(row: SectionRow): boolean {
    return row.health !== 'LIVE';
  }

  /**
   * 퇴역한 생산자의 동결 구획(10-03 퇴역 구 Python 내보내기 — 서버 `RETIRED_PRODUCER`)은 지금 관측이 아니라 화면에서 뺀다(FIX-1021 B6 —
   * 정민님 10-21 "생산자 퇴역은 왜 이렇게 많아"). 서버가 구획을 지우기 전 응답이어도 줄 · 건수에 넣지 않는다.
   */
  const live = (row: SectionRow) => row.health !== 'RETIRED_PRODUCER';

  /** 종목 마스터 일일 갱신(DAT-30) — 결과·종류·근거 코드의 화면 말. 판정은 작업의 결과와 관문뿐(화면은 만들지 않음). */
  const SM_RESULT: Record<string, string> = { DRY_RUN: '시험 실행(반영 안 함)', APPLIED: '반영', NO_CHANGE: '변경 없음', GATE_HOLD: '관문 보류', SKIPPED_UNJUDGEABLE: '판정 불가 — 건너뜀' };
  const SM_EVENTS_TIP = '원장 사건 = 원장에 쓰인 사건 수 — 신규 상장 1건 = 상장 창 + 종류 표시 2개 · 상장 폐지 1건 = 1개 · 티커 변경·거래소 이동 1건 = 2개';
  const SM_KIND: Record<string, string> = { DELISTED: '상장 폐지', LISTED: '신규 상장', RENAMED: '티커 변경', VENUE_MOVED: '거래소 이동' };
  const SM_BASIS: Record<string, string> = {
    FILING: '공시',
    MASSIVE: 'Massive 목록',
    CIK_PAIR: 'CIK 짝',
    ABSENT2D: '이틀 연속 목록 부재',
    DIRECTORY: '거래소 종목 목록',
    ROSTER: '상장 명단',
    UNBACKED: '근거 없음',
  };

  /** 생산자 `data_completeness` 의 조치 대상 사유(summary.actionable 과 같은 셋) — 결손 수는 이것만 센다. */
  const ACTIONABLE_REASONS = new Set(['absent_data', 'partial_fill', 'stale']);

  type AxisKind = 'gap' | 'unmeasured' | 'internal' | 'ok';
  /** 축 한 줄의 칸: 결손(조치 대상) · 측정 못 함(판독 불가·미결합) · 러너 내부(lake 산출물 없음 — 결손 아님) · 정상. */
  function axisKind(a: CompletenessAxis): AxisKind {
    if (a.status === 'ok') return 'ok';
    if (a.status === 'not_measured') return 'internal';
    if (a.status === 'gap' && a.reason !== null && ACTIONABLE_REASONS.has(a.reason)) return 'gap';
    return 'unmeasured';
  }
  const KIND_ORDER: Record<AxisKind, number> = { gap: 0, unmeasured: 1, internal: 2, ok: 3 };

  function pct(v: number | null): string {
    return v === null ? '' : `${(v * 100).toFixed(1)}%`;
  }

  /** 수집 표지 범위 — 전 종목 · 상장 목록(목록 해시는 툴팁). */
  function scopeText(scope: string): { text: string; tip: string | null } {
    if (scope === 'ALL') return { text: '전 종목', tip: null };
    if (scope.startsWith('LISTED:')) return { text: '상장 목록', tip: `목록 ${scope.slice('LISTED:'.length)}` };
    return { text: scope, tip: null };
  }

  /**
   * 한 세션의 수집 표지를 원천 × 범위 종류로 묶는다 — 미장은 상장 목록을 여러 조각으로 받아 같은 원천이 목록 해시만 다른
   * 표지로 수십 번 오므로, "상장 목록 N개"로 한 번만 쓰고 해시는 툴팁에 둔다(값을 만들지 않음, 원천·범위는 표지 그대로).
   */
  function groupSources(sources: readonly { source_id: string; scope: string }[]): { source_id: string; text: string; tip: string | null }[] {
    const groups = new Map<string, { source_id: string; kind: string; tips: string[] }>();
    for (const s of sources) {
      const sc = scopeText(s.scope);
      const key = `${s.source_id}|${sc.text}`;
      const g = groups.get(key) ?? { source_id: s.source_id, kind: sc.text, tips: [] };
      if (sc.tip) g.tips.push(sc.tip);
      groups.set(key, g);
    }
    return [...groups.values()].map((g) => ({
      source_id: g.source_id,
      text: g.tips.length > 1 ? `${g.kind} ${g.tips.length}개` : g.kind,
      tip: g.tips.length ? g.tips.join(' · ') : null,
    }));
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

  function stamp(iso: string | null): string {
    return iso ? `${kstStamp(iso, now.minute)} (${ago(iso, now.minute)})` : '';
  }
  const md = (date: string | null | undefined) => (date ? date.slice(5).replace('-', '.') : '');

  let openSections = $state(false);
  let openCoverage = $state(false);
</script>

<TopicBody state={topic} topic="systemData">
  {#snippet skeleton()}<SkLines lines={12} />{/snippet}
  {#snippet children(env)}
    {@const d = env.data}
    {@const lakeOk = ACCOUNT_MARKETS.filter((m) => d.lake.markets[m].status === 'OK')}
    {@const badSections = d.sections.rows?.filter((r) => live(r) && problem(r)) ?? []}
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
        return { id, stage: (k ?? u)?.stage ?? null, k, u, worst };
      })
      .sort((a, b) => a.worst - b.worst || a.id.localeCompare(b.id))}

    <ContractGap field="D1 신선도 판정" reason={d.lake.freshness_blank_reason ?? '러너 몫'} />
    <ContractGap field="시스템 › 데이터 › 수집기 구독 수 · 초당 틱 · 지연 분위 · M1 봉 마감" reason="ui.data_health.v1 collector = 수명·커밋 행·wire 재연결 수(시장별 구독·틱·지연 칸 없음)" />
    <ContractGap field="시스템 › 데이터 › 일 적재 예약 작업 목록(예약·다음 실행·소요)" reason="ui.data_health.v1 ingest = 시장별 일봉 적재 로그만(예약 작업 표 없음)" />
    <ContractGap field="시스템 › 데이터 › lake 구획 크기 · 파티션 수" reason="ui.data_health.v1 lake = 시장별 D1 파티션 하나(구획별 크기·파티션 수 없음)" />
    {#each d.gaps as g (g.field)}<ContractGap field={g.field === 'rust_logs' ? 'Rust 서비스 로그' : g.field === 'lake_freshness' ? 'D1 신선도' : g.field} reason={g.reason} />{/each}

    <p class="sum">
      <span class="dot {badSections.length || lakeOk.length < ACCOUNT_MARKETS.length ? 'warn' : 'ok'}" aria-hidden="true"></span>
      <span>D1 {#each ACCOUNT_MARKETS as m, i (m)}{i ? ' · ' : ''}{WORD[m]} <b class="m">{d.lake.markets[m].status === 'OK' ? md(d.lake.markets[m].latest_date) || '날짜 없음' : say('status', d.lake.markets[m].status, d.lake.markets[m].status)}</b>{/each}</span>
      <span class="part">일 적재 {#each ACCOUNT_MARKETS as m, i (m)}{@const g = d.ingest.markets[m]}{i ? ' · ' : ''}{WORD[m]} <b class="m" class:wn={g.exit !== null && g.exit !== 0}>{g.exit === null ? (g.unfinished ? '진행 중' : '기록 없음') : g.exit === 0 ? `${md(g.file_date)} 정상` : `종료 ${g.exit}`}</b>{/each}</span>
      <span class="part">판단 축 {#each ACCOUNT_MARKETS as m, i (m)}{@const r = d.completeness.markets[m].report}{i ? ' · ' : ''}{WORD[m]} <b class="m">{r ? `${r.axes.filter((a) => axisKind(a) === 'ok').length}/${r.axes.length}` : '리포트 없음'}</b>{/each}</span>
      <span class="part">구획 문제 <b class="m" class:wn={badSections.length > 0}>{badSections.length}</b></span>
    </p>

    <section class="sec" aria-label="lake">
      <h2 class="sh">lake D1 <span class="mu m">{d.lake.root}</span></h2>
      <div class="tw">
        <table class="t">
          <thead><tr><th>시장</th><th>파티션</th><th>최신 세션</th><th class="r">행</th><th class="r">종목</th><th class="r">세대</th><th>스키마</th><th>커밋</th><th class="r">전체 행</th><th>검증</th></tr></thead>
          <tbody>
            {#each ACCOUNT_MARKETS as m (m)}
              {@const l = d.lake.markets[m]}
              {#if l.status === 'OK'}
                <tr>
                  <td>{WORD[m]}</td>
                  <td class="m">{l.partition ?? ''}</td>
                  <td class="m">{l.latest_date ?? ''}</td>
                  <td class="r m">{l.latest_rows ?? ''}</td>
                  <td class="r m">{l.latest_instruments ?? ''}</td>
                  <td class="r m">{l.generation ?? ''}</td>
                  <td class="m mu">{l.schema_version ?? ''}</td>
                  <td class="m">{stamp(l.committed_at)}</td>
                  <td class="r m">{l.rows ?? ''}</td>
                  <td class:wn={!!l.malformed_lineage || l.quarantined.length > 0} class="m">격리 {l.quarantined.length} · 계보 불일치 {l.malformed_lineage ?? '?'}</td>
                </tr>
                {#each l.quarantined as q (q)}<tr class="sub"><td></td><td colspan="9" class="m wn wrap">{q}</td></tr>{/each}
              {:else}
                <tr><td>{WORD[m]}</td><td colspan="9" class="wn wrap"><Term domain="status" code={l.status} /> — {reasonText(l.blank_reason, l.status)}</td></tr>
              {/if}
            {/each}
          </tbody>
        </table>
      </div>
      <button type="button" class="tog fold-btn" aria-expanded={openCoverage} onclick={() => (openCoverage = !openCoverage)}>{openCoverage ? '세션별 수집 표지 접기' : '세션별 수집 표지 펼치기'}</button>
      {#if openCoverage}
        <div class="tw">
          <table class="t">
            <thead><tr><th>시장</th><th>세션</th><th class="r">행</th><th class="r">종목</th><th>수집 표지</th><th class="r">거래 없음</th><th class="r">결손</th></tr></thead>
            <tbody>
              {#each ACCOUNT_MARKETS as m (m)}
                {@const l = d.lake.markets[m]}
                {#if l.status === 'OK'}
                  {#each l.coverage as c (c.date)}
                    {@const day = l.dates.find((x) => x.date === c.date)}
                    <tr>
                      <td>{WORD[m]}</td>
                      <td class="m">{c.date}</td>
                      <td class="r m">{day?.rows ?? ''}</td>
                      <td class="r m">{day?.instruments ?? ''}</td>
                      <td class="wrap">{#each groupSources(c.sources) as g, i (g.source_id + g.text)}{i ? ', ' : ''}<Term domain="dataSource" code={g.source_id} /> <span class="mu" use:tip={g.tip}>({g.text})</span>{/each}{#if !c.sources.length}<span class="mu">수집 표지 없음</span>{/if}</td>
                      <td class="r m">{c.no_trade}</td>
                      <td class="r m" class:wn={c.missing > 0}>{c.missing}</td>
                    </tr>
                  {/each}
                  {#if !l.coverage.length}<tr><td>{WORD[m]}</td><td colspan="6" class="mu wrap">{l.coverage_blank_reason ?? '수집 표지 없음'}</td></tr>{/if}
                {/if}
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </section>

    <section class="sec" aria-label="일 적재 작업">
      <h2 class="sh">일봉 적재 작업 <span class="mu m">{d.ingest.dir}</span></h2>
      <div class="tw">
        <table class="t">
          <thead><tr><th>시장</th><th>로그</th><th>시작</th><th>끝</th><th>결과</th><th>적재 범위</th><th class="r">로그 수</th></tr></thead>
          <tbody>
            {#each ACCOUNT_MARKETS as m (m)}
              {@const g = d.ingest.markets[m]}
              {@const sum = ingestSummary(g.results)}
              <tr>
                <td>{WORD[m]}</td>
                <td class="m">{g.latest_file ?? ''}</td>
                <td class="m">{g.started_at ? kstStamp(g.started_at, now.minute) : ''}</td>
                <td class="m">{g.finished_at ? kstStamp(g.finished_at, now.minute) : ''}</td>
                <td class="m" class:wn={(g.exit !== null && g.exit !== 0) || !!g.unfinished}>{g.unfinished ? '시작 뒤 끝남 줄 없음' : g.exit === null ? '' : g.exit === 0 ? '정상(0)' : `종료 코드 ${g.exit}`}</td>
                <td class="wrap" use:tip={g.last_line}>{#if sum}{md(sum.first)} ~ {md(sum.last)} · {sum.days}일 — 새로 {sum.loaded} · 이미 있음 {sum.skipped}{#if sum.failed} · <span class="wn">실패 {sum.failed}</span>{/if}{:else if g.last_line}<span class="m mu">{g.last_line}</span>{/if}</td>
                <td class="r m">{g.files.length}</td>
              </tr>
              {#if g.blank_reason}<tr class="sub"><td></td><td colspan="6" class="mu wrap">{g.blank_reason}</td></tr>{/if}
            {/each}
          </tbody>
        </table>
      </div>
      {#each ACCOUNT_MARKETS as m (m)}
        {@const g = d.ingest.markets[m]}
        {#if g.results !== null || g.files.length > 1}
          <details class="more">
            <summary>{WORD[m]} 날짜별 결과 · 최근 로그 {g.files.length}개</summary>
            {#if g.results !== null}<ValueView value={g.results} />{/if}
            <ul class="files">{#each g.files as f (f.file)}<li class="m">{f.file} · {f.bytes ?? '?'}B · {f.modified_at ? kstStamp(f.modified_at, now.minute) : ''}</li>{/each}</ul>
          </details>
        {/if}
      {/each}
    </section>

    <div class="cols">
      <section class="sec" aria-label="수집기">
        {#each d.collector.rows as c (c.state_dir)}
          {@const sup = c.supervisor as Record<string, unknown> | null}
          {@const wire = c.wire && typeof c.wire === 'object' ? (c.wire as Record<string, unknown>) : null}
          <h2 class="sh"><span class="dot {sup?.running === true && sup?.health_stale !== true ? 'ok' : sup?.running === false ? 'warn' : ''}" aria-hidden="true"></span>수집기 <span class="mu m">stock-stream{typeof sup?.pid === 'number' ? ` ${sup.pid}` : ''}</span></h2>
          <dl class="kv">
            <dt>상태</dt><dd><Term domain="collector" code={c.collector_state} empty="판정 없음" /> · 수명 <Term domain="lifecycle" code={c.lifecycle_state} /> · 문서 <span class="m">{c.status}</span></dd>
            <dt>커밋 행</dt><dd class="m">봉 {c.rows_committed ?? '?'} · 호가 {c.quote_rows_committed ?? '?'}</dd>
            {#if wire}<dt>연결</dt><dd class="m">재연결 {String(wire.reconnects ?? '?')} · 거부 {String(wire.refused ?? '?')} · 대기 {String(wire.pending ?? '?')} · 보유 {String(wire.held ?? '?')}</dd>{/if}
            {#if typeof sup?.restarts === 'number'}<dt>재기동</dt><dd class="m">{sup.restarts}</dd>{/if}
            {#if c.fault}<dt>결함</dt><dd class="wn">{c.fault}</dd>{/if}
            {#if c.blank_reason}<dt>사유</dt><dd class="mu">{c.blank_reason}</dd>{/if}
          </dl>
          <details class="more">
            <summary>세션 · 요구 · 연결(생산자 원문)</summary>
            <ValueView value={{ markets: c.markets, session: c.session, next_session: c.next_session, calendar_unknown: c.calendar_unknown, demand: c.demand, hot: c.hot, wire: c.wire, supervisor: c.supervisor }} />
          </details>
        {/each}
        {#if d.collector.rows.length === 0}<h2 class="sh">수집기</h2>{/if}
        {#if d.collector.blank_reason}<p class="blank">{d.collector.blank_reason}</p>{/if}
      </section>

      <section class="sec" aria-label="시계">
        <h2 class="sh"><span class="dot {clocks?.some((s) => s.clock?.healthy === false) ? 'warn' : clocks?.length ? 'ok' : ''}" aria-hidden="true"></span>시계 <span class="mu">러너 서비스 자기 보고</span></h2>
        {#if clocks === null}
          <p class="blank">러너 원천을 아직 받지 못함</p>
        {:else if clocks.length === 0}
          <p class="blank">시계를 보고한 서비스 없음 — 러너 서비스가 떠 있지 않거나 스냅샷 전</p>
        {:else}
          <dl class="kv">
            {#each clocks as s (s.state_dir + s.file)}
              <dt><Term domain="service" code={s.service ?? s.file} /></dt>
              <dd><span class:wn={s.clock?.healthy === false}><Term domain="clock" code={s.clock?.status ?? null} empty="상태 없음" /></span>{#if s.clock?.offset_ns !== null && s.clock?.offset_ns !== undefined} <span class="m">· 차 {(Number(s.clock.offset_ns) / 1e6).toFixed(1)}ms</span>{/if}{#if s.clock?.skew_budget_ns !== null && s.clock?.skew_budget_ns !== undefined} <span class="m">/ 허용 {(Number(s.clock.skew_budget_ns) / 1e6).toFixed(0)}ms</span>{/if}{#if s.clock?.sync_fault} <span class="wn">· {s.clock.sync_fault}</span>{/if}</dd>
            {/each}
          </dl>
        {/if}
      </section>

      <section class="sec" aria-label="매매 권한">
        <h2 class="sh">매매 권한 <span class="mu">legacy 울타리</span></h2>
        <dl class="kv">
          <dt>울타리</dt><dd><Term domain="fence" code={a.fence} empty={a.fence_blank_reason ? '판정 값 없음' : `판정 값 없음 — ${NO_REASON}`} />{#if a.fence_blank_reason} <span class="mu">· {a.fence_blank_reason}</span>{/if}</dd>
          <dt>권한 폴더</dt><dd class="m mu">{a.root}</dd>
          <dt>Rust 표지</dt><dd>{a.rust_marker.present === false ? '없음' : a.rust_marker.present ? '있음' : `값 없음${a.rust_marker.blank_reason ? '' : ` — ${NO_REASON}`}`}{#if a.rust_marker.valid === false}<span class="wn"> · 형식 불일치</span>{/if}{#if a.rust_marker.state_directory} · <span class="m">{a.rust_marker.state_directory}</span>{/if}{#if a.rust_marker.blank_reason}<span class="mu"> · {a.rust_marker.blank_reason}</span>{/if}</dd>
          {#each a.sqlite_artifacts as x (x.name)}<dt class="m">{x.name}</dt><dd>{x.present === false ? '없음' : x.present ? '있음' : `값 없음 — ${NO_REASON}`}</dd>{/each}
          <dt>legacy 기록</dt>
          <dd>{a.legacy_manifest.present === false ? '없음' : a.legacy_manifest.present ? '있음' : `값 없음${a.legacy_manifest.blank_reason ? '' : ` — ${NO_REASON}`}`}{#if a.legacy_manifest.present} · 모드 {a.legacy_manifest.mode ?? '?'} · 원하는 상태 {a.legacy_manifest.desired_state ?? '?'} · PID <span class="m">{a.legacy_manifest.pid ?? '?'}</span> · 세대 {a.legacy_manifest.generation ?? '?'} · 갱신 {stamp(a.legacy_manifest.updated_at)}{/if}{#if a.legacy_manifest.blank_reason}<span class="mu"> · {a.legacy_manifest.blank_reason}</span>{/if}</dd>
          {#each a.supervisors as s (s.state_dir)}
            <dt>legacy 검사</dt>
            <dd>문서 <span class="m">{s.status}</span>{#if s.status === 'OK'} · 데몬 <span class:wn={s.legacy_daemon_detected !== false}>{s.legacy_daemon_detected ? '감지' : s.legacy_daemon_detected === false ? '없음' : '값 없음'}</span> · 자동 시작 <span class:wn={s.legacy_autostart_detected !== false}>{s.legacy_autostart_detected ? '감지' : s.legacy_autostart_detected === false ? '없음' : '값 없음'}</span> · 검사 <span class:wn={s.legacy_scan_incomplete !== false}>{s.legacy_scan_incomplete === false ? '완결' : '불완전'}</span> · 봉인 <span class="m">{s.attestation ?? '?'}</span>{/if}{#if s.blank_reason}<span class="mu"> · {s.blank_reason}</span>{/if}</dd>
          {/each}
          {#if a.supervisors_blank_reason}<dt>legacy 검사</dt><dd class="mu">{a.supervisors_blank_reason}</dd>{/if}
        </dl>
      </section>
    </div>

    <section class="sec" aria-label="내보내기 구획 건강">
      <h2 class="sh">내보내기 구획 건강 <span class="mu">{#if d.sections.export_generated_at}export {stamp(d.sections.export_generated_at)}{/if}</span></h2>
      {#if d.sections.rows === null}
        <p class="blank">{d.sections.blank_reason ?? '구획 건강을 받지 못함'}</p>
      {:else}
        <div class="fold">
          <span class="dot ok" aria-hidden="true"></span>
          <span>정상 <b class="m">{goodSections.length}</b> 구획</span>
          <span class="mu">{#each Object.entries(d.sections.counts ?? {}).filter(([k]) => k !== 'RETIRED_PRODUCER') as [k, n], i (k)}{i ? ' · ' : ''}<Term domain="status" code={k} /> {n}{/each}</span>
          {#if goodSections.length}<button type="button" class="tog" aria-expanded={openSections} onclick={() => (openSections = !openSections)}>{openSections ? '접기' : '펼치기'}</button>{/if}
        </div>
        {#if badSections.length || openSections}
          <div class="tw">
            <table class="t">
              <tbody>
                {#each badSections as r (r.name)}
                  <tr>
                    <td><span class="dot warn" aria-hidden="true"></span> <Term domain="exportSection" code={r.name} /></td>
                    <td class="m">{r.as_of ? kstStamp(r.as_of, now.minute) : (r.as_of_blank_reason ?? '')}</td>
                    <td class="m wn"><Term domain="status" code={r.health} />{#if r.error_code} · <Term domain="status" code={r.error_code} />{/if}</td>
                    <td class="i2 wrap">{r.blank_reason ?? ''}</td>
                  </tr>
                {/each}
                {#if openSections}
                  {#each goodSections as r (r.name)}
                    <tr><td><span class="dot ok" aria-hidden="true"></span> <Term domain="exportSection" code={r.name} /></td><td class="m">{r.as_of ? kstStamp(r.as_of, now.minute) : ''}</td><td class="m ok">정상</td><td></td></tr>
                  {/each}
                {/if}
              </tbody>
            </table>
          </div>
        {/if}
      {/if}
    </section>

    <section class="sec" aria-label="판단 축 완전성">
      <h2 class="sh">판단 축 완전성 <span class="mu">{#each ACCOUNT_MARKETS as m, i (m)}{@const r = d.completeness.markets[m].report}{i ? ' · ' : ''}{WORD[m]} {r ? `산출 ${stamp(r.generated_at)} · 관측 세션 ${r.window.sessions_observed.join(', ') || '0'}` : (d.completeness.markets[m].blank_reason ?? '리포트 없음')}{/each}</span></h2>
      {#each ACCOUNT_MARKETS as m (m)}
        {@const r = d.completeness.markets[m].report}
        {#each r?.axes_without_producer ?? [] as ax (ax)}<ContractGap field="{WORD[m]} 판단 축 {ax}" reason="생산자 없는 축(data_completeness 리포트)" />{/each}
        {#if r?.errors}<p class="blank wn">{WORD[m]} 리포트 오류 {r.errors}</p>{/if}
        {#if d.completeness.markets[m].status_blank_reason}<ContractGap field="리포트 낡음 판정" reason={d.completeness.markets[m].status_blank_reason ?? ''} />{/if}
      {/each}
      {#if rows.length}
        <div class="tw">
          <table class="t axes">
            <thead><tr><th>단계</th><th>축</th><th>국장</th><th>국장 사유</th><th>미장</th><th>미장 사유</th></tr></thead>
            <tbody>
              {#each rows as row (row.id)}
                <tr class:okrow={row.worst === 3}>
                  <td><Term domain="pipelineStage" code={row.stage} /></td>
                  <td class="m">{row.id}</td>
                  {#each [row.k, row.u] as a, i (i)}
                    {#if a}
                      {@const kind = axisKind(a)}
                      <td class="m" use:tip={a.attempted !== null ? `${a.filled ?? '?'} / ${a.attempted}${a.last_seen_at ? ` · 마지막 ${a.last_seen_at}` : ''}` : a.last_seen_at}>
                        <span class="bar" aria-hidden="true"><i class={kind} style:width="{Math.round((a.fill_rate ?? 0) * 100)}%"></i></span>{pct(a.fill_rate)}
                      </td>
                      <td class="wrap" class:wn={kind === 'gap'} class:mu={kind !== 'gap'}>{#if kind === 'ok'}정상{:else if kind === 'internal'}러너 안에서 측정{:else}<Term domain="completeness" code={a.reason} />{/if}</td>
                    {:else}
                      <td></td><td class="mu">이 시장 리포트에 없음</td>
                    {/if}
                  {/each}
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
      {#each ACCOUNT_MARKETS as m (m)}
        {@const r = d.completeness.markets[m].report}
        {@const pr = r ? packageReadinessOf(r.summary) : null}
        {#if pr}
          <div class="pr">
            <p class="pr-h">{WORD[m]} 패키지 준비도{pr.session ? ` — ${pr.session} 개장 전 판정` : ''}{#if pr.probe_at}<span class="mu"> · 탐침 {stamp(pr.probe_at)}</span>{/if}</p>
            {#if pr.status !== 'ok'}
              <p class="mu">{pr.status === 'not_measured' ? '측정 안 함' : (pr.status ?? '상태 값 없음')} — {reasonText(pr.reason)}</p>
            {:else}
              {#each pr.packages as [ref, c] (ref)}
                <p class="tn">
                  <span class="m">{ref}</span> 판독 준비 <b>{c.lake_ready ?? '?'}</b>/{c.total ?? '?'}
                  <span class="mu">· 진입 가능 {c.entry_eligible ?? '?'} · 테이프 대기 {c.awaiting_live_tape ?? '?'} · 차단 {c.blocked ?? '?'} · 측정 못 함(탐침 미추종) {c.unknown ?? '?'}</span>
                </p>
                {#if c.not_ready_required.length}<p class="wn">필수 입력 미준비 — <span class="m">{c.not_ready_required.join(', ')}</span></p>{/if}
                {#if c.degraded_optional.length}<p class="mu">선택 입력 저하 — <span class="m">{c.degraded_optional.join(', ')}</span></p>{/if}
              {/each}
            {/if}
          </div>
        {/if}
        {#if r?.summary}<details class="more"><summary>{WORD[m]} 요약(생산자 원문)</summary><ValueView value={r.summary} /></details>{/if}
      {/each}
    </section>

    <!-- 러너의 잡주 거르개 판정 건강(관측 JUNK_HEALTH, G2 M11) — 판정의 절반 넘게 규칙을 판정하지 못하면 경고. 서버 문장 그대로. -->
    <section class="sec" aria-label="잡주 거르개 판정 건강">
      <h2 class="sh">잡주 거르개 판정 건강</h2>
      {#if !d.junk_filter}
        <ContractGap field="잡주 거르개 판정 건강" reason="이 서버 판본이 러너의 거르개 판정 건강을 싣지 않음" />
        <p class="blank">이 서버 판본에 없음</p>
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
                <span class="tn" use:tip={h.causes.length ? h.causes.map((c) => `${c.words} ${c.count}`).join(' · ') : null}>{h.sentence}</span>
              {:else}
                <span class="mu">{jf.blank_reasons[m] ?? '기록 없음'}</span>
              {/if}
            </dd>
          {/each}
        </dl>
        {#if jf.source.status !== 'OK'}<p class="blank">{jf.source.blank_reason ?? '러너 관측 기록을 읽지 못함'}</p>{/if}
      {/if}
    </section>

    <section class="sec" aria-label="종목 마스터 일일 갱신">
      <h2 class="sh">종목 마스터 일일 갱신 <span class="mu">미장{#if d.symbol_master_daily} · {d.symbol_master_daily.dir}{/if}</span></h2>
      {#if !d.symbol_master_daily}
        <ContractGap field="종목 마스터 일일 갱신" reason="이 서버 판본이 보고서를 싣지 않음" />
        <p class="blank">이 서버 판본에 없음</p>
      {:else}
        {@const sm = d.symbol_master_daily}
        {@const r = sm.latest?.report ?? null}
        {#if r}
          {@const failed = r.gates.filter((g) => !g.ok)}
          <p class="sm-line">
            <span class="m">{r.date}</span>
            <b class:wn={r.result === 'GATE_HOLD' || r.result === 'SKIPPED_UNJUDGEABLE'}>{SM_RESULT[r.result]}</b>
            <span class="tn">{r.generation !== null ? `세대 ${r.generation_before ?? '?'} → ${r.generation}` : '세대 그대로'}</span>
            <span class="tn">변경 {r.items.length}건{#if Object.keys(SM_KIND).some((k) => r.counts[k])} ({Object.entries(SM_KIND).filter(([k]) => r.counts[k]).map(([k, w]) => `${w} ${r.counts[k]}`).join(' · ')}){/if}{#if r.counts.events !== undefined} · <span use:tip={SM_EVENTS_TIP}>원장 사건 {r.counts.events}개</span>{/if}</span>
            {#if r.gates.length && !failed.length}<span class="mu">관문 {r.gates.length}개 모두 통과</span>{/if}
          </p>
          {#each failed as g (g.id)}<p class="wn">관문 {g.id} {g.name} — {g.detail ?? '세부 없음'}</p>{/each}
          {#if r.cause}<p class="wn">{say('symbolMasterCause', r.cause, r.cause)}{#if r.cause_detail} — {r.cause_detail}{/if}</p>{/if}
          {#each r.skipped_days as s (s.date)}<p class="wn tn">{s.date} 건너뜀 — {say('symbolMasterCause', s.cause, s.cause)}{#if s.detail} · {s.detail}{/if}</p>{/each}
          <p class="mu tn">
            보류 중인 부재 {r.pending_absence.length}건 · 명단 밖 유지 {r.still_listed ?? '?'}종목{#if r.still_listed_delta !== null} ({r.still_listed_delta > 0 ? '+' : ''}{r.still_listed_delta}){/if}{#if r.disagreements} · 출처 불일치 {r.disagreements}{/if}{#if r.unresolved} · 미해결 {r.unresolved}{/if}
          </p>
          {#if r.items.length || r.pending_absence.length}
            <details class="more">
              <summary>변경 {r.items.length}건{r.pending_absence.length ? ` · 보류 부재 ${r.pending_absence.length}건` : ''} 펼치기</summary>
              {#if r.items.length}
                <div class="tw">
                  <table class="t">
                    <thead><tr><th>종류</th><th>티커</th><th>종목 id</th><th>효력일(미 동부)</th><th>근거</th></tr></thead>
                    <tbody>
                      {#each r.items as it, i (`${it.kind}:${it.ticker}:${i}`)}
                        <tr>
                          <td>{SM_KIND[it.kind] ?? it.kind}</td>
                          <td class="m">{it.ticker}{#if it.new_ticker} → {it.new_ticker}{/if}{#if it.venue} <span class="mu">{it.venue}{#if it.new_venue} → {it.new_venue}{/if}</span>{/if}</td>
                          <td class="m">{it.instrument ?? ''}</td>
                          <td class="m">{it.effective ?? ''}</td>
                          <td use:tip={it.evidence}>{SM_BASIS[it.basis] ?? it.basis}</td>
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
          <p class="blank">{sm.latest?.blank_reason ?? sm.blank_reason ?? '보고서 없음'}</p>
        {/if}
        {#if sm.recent.length > 1}
          <p class="mu tn">최근 {sm.recent.length}일 — {sm.recent.map((x) => `${x.date.slice(5)} ${SM_RESULT[x.result]}${x.events ? ` 원장 사건 ${x.events}개` : ''}`).join(' · ')}</p>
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
  .t tr.sub td {
    border-top: 0;
    padding-top: 0;
    font-size: 12px;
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
  .files {
    margin: 4px 0 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 2px;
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
