<script lang="ts">
  /**
   * 시스템 · 데이터 — plan/UI.md §5.6 · §20 `ui.data_health.v1`. 옛 `/api/progress` data_health(실측 36초) 대신 서버가 틱마다
   * 물질화한 모델을 WS invalidate 로 받는다(요청 때 조립 0). 문제 먼저 · 정상은 접힘.
   * 칸: lake D1(시장별 같은 깊이) · 일봉 적재 로그 · 수집기 · 시계(러너 서비스 자기 보고) · 매매 권한 울타리 · export 구획 건강 · 결정 축 완결성.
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
  import Section from '../auto/Section.svelte';

  $effect(() => demandTopics('system-data', ['systemData', 'runtimeSystem']));
  const topic = $derived(desk.systemData);
  const clocks = $derived(desk.runtimeSystem.env?.data.services.filter((s) => s.clock !== null) ?? null);

  const WORD = { KR: '국장', US: '미장' } as const;

  function problem(row: SectionRow): boolean {
    return row.health !== 'LIVE';
  }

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

  /** 축 한 줄의 칸: 결손(조치 대상) · 측정 못 함(판독 불가·미결합) · 러너 내부(lake 산출물 없음 — 결손 아님) · 정상. */
  function axisKind(a: CompletenessAxis): 'gap' | 'unmeasured' | 'internal' | 'ok' {
    if (a.status === 'ok') return 'ok';
    if (a.status === 'not_measured') return 'internal';
    if (a.status === 'gap' && a.reason !== null && ACTIONABLE_REASONS.has(a.reason)) return 'gap';
    return 'unmeasured';
  }

  function pct(v: number | null): string {
    return v === null ? '—' : `${(v * 100).toFixed(1)}%`;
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
    return iso ? `${kstStamp(iso, now.minute)} (${ago(iso, now.minute)})` : '—';
  }
</script>

<TopicBody state={topic} topic="systemData">
  {#snippet skeleton()}<SkLines lines={12} />{/snippet}
  {#snippet children(env)}
    {@const d = env.data}
    <div class="page">
      <Section id="sys-lake" title="일봉(D1) 레이크 — 시장별" meta={{ tone: 'muted', text: d.lake.root }}>
        <div class="two">
          {#each ACCOUNT_MARKETS as m (m)}
            {@const l = d.lake.markets[m]}
            <div class="col">
              <h3>{WORD[m]} <span class="mono dim">{l.partition ?? '파티션 없음'}</span></h3>
              {#if l.status === 'OK'}
                <p>최신 세션 <b class="tnum">{l.latest_date ?? '—'}</b> · {l.latest_rows ?? '—'}행 · {l.latest_instruments ?? '—'}종목</p>
                <p class="dim">세대 {l.generation} · {l.schema_version} · 커밋 {stamp(l.committed_at)} · 전체 {l.rows}행</p>
                <ul class="rows">
                  {#each l.dates as x (x.date)}<li class="tnum">{x.date} · {x.rows}행 · {x.instruments}종목</li>{/each}
                </ul>
                <h4>수집 표지(세션별)</h4>
                {#if l.coverage.length}
                  <ul class="rows">
                    {#each l.coverage as c (c.date)}
                      <li>
                        <span class="tnum">{c.date}</span> · {#each groupSources(c.sources) as g, i (g.source_id + g.text)}{i ? ', ' : ''}<Term domain="dataSource" code={g.source_id} /> <span class="dim" use:tip={g.tip}>({g.text})</span>{/each}{#if !c.sources.length}수집 표지 없음{/if}
                        · 거래 없음 {c.no_trade} · <span class:warn={c.missing > 0}>결손 {c.missing}</span>
                      </li>
                    {/each}
                  </ul>
                {:else}
                  <p class="blank">{l.coverage_blank_reason ?? '수집 표지 없음'}</p>
                {/if}
                {#if l.malformed_lineage}<p class="warn">형식이 맞지 않는 계보 항목 {l.malformed_lineage}건</p>{/if}
                {#each l.quarantined as q (q)}<p class="warn mono">{q}</p>{/each}
              {:else}
                <p class="blank"><Term domain="status" code={l.status} /> — {reasonText(l.blank_reason, l.status)}</p>
              {/if}
            </div>
          {/each}
        </div>
        <ContractGap field="D1 신선도 판정" reason={d.lake.freshness_blank_reason ?? '러너 몫'} compact />
      </Section>

      <Section id="sys-ingest" title="일봉 적재 작업" meta={{ tone: 'muted', text: d.ingest.dir }}>
        <div class="two">
          {#each ACCOUNT_MARKETS as m (m)}
            {@const g = d.ingest.markets[m]}
            <div class="col">
              <h3>{WORD[m]} {#if g.latest_file}<span class="mono dim">{g.latest_file}</span>{/if}</h3>
              {#if g.latest_file}
                <p>
                  시작 {stamp(g.started_at)} · 끝 {stamp(g.finished_at)}
                  {#if g.exit !== null} · <span class:warn={g.exit !== 0}>종료 코드 {g.exit}</span>{/if}
                  {#if g.unfinished}<span class="warn"> · 시작 뒤 끝남 줄 없음</span>{/if}
                </p>
                {@const sum = ingestSummary(g.results)}
                {#if sum}
                  <p use:tip={g.last_line}>
                    {sum.first?.slice(5).replace('-', '.')} ~ {sum.last?.slice(5).replace('-', '.')} · {sum.days}일 — 새로 적재 {sum.loaded} · 이미 있음 {sum.skipped}{#if sum.failed} · <span class="warn">실패 {sum.failed}</span>{/if}
                  </p>
                {:else if g.last_line}
                  <p class="mono line" use:tip={g.last_line_at ? `마지막 줄 ${kstStamp(g.last_line_at, now.ms)}` : null}>{g.last_line}</p>
                {/if}
                {#if g.results !== null}<details><summary>날짜별 결과</summary><ValueView value={g.results} /></details>{/if}
              {/if}
              {#if g.blank_reason}<p class="blank">{g.blank_reason}</p>{/if}
              {#if g.files.length > 1}
                <details>
                  <summary>최근 로그 {g.files.length}개</summary>
                  <ul class="rows">{#each g.files as f (f.file)}<li class="mono">{f.file} · {f.bytes ?? '—'}B · {f.modified_at ? kstStamp(f.modified_at, now.minute) : '—'}</li>{/each}</ul>
                </details>
              {/if}
            </div>
          {/each}
        </div>
      </Section>

      <Section id="sys-collector" title="시세 수집기(stock-stream)">
        {#if d.collector.blank_reason}<p class="blank">{d.collector.blank_reason}</p>{/if}
        <ul class="rows">
          {#each d.collector.rows as c (c.state_dir)}
            <li>
              <span><Term domain="collector" code={c.collector_state} empty="판정 없음" /> · 수명 <Term domain="lifecycle" code={c.lifecycle_state} /> · 문서 <span class="mono">{c.status}</span> · 커밋 봉 {c.rows_committed ?? '—'} · 호가 {c.quote_rows_committed ?? '—'}{#if c.fault} · <span class="warn">결함 {c.fault}</span>{/if}</span>
              <span class="mono dim">{c.state_dir}</span>
              {#if c.blank_reason}<span class="blank">{c.blank_reason}</span>{/if}
              <details>
                <summary>세션 · 요구 · 연결(생산자 원문)</summary>
                <ValueView value={{ markets: c.markets, session: c.session, next_session: c.next_session, calendar_unknown: c.calendar_unknown, demand: c.demand, hot: c.hot, wire: c.wire, supervisor: c.supervisor }} />
              </details>
            </li>
          {/each}
        </ul>
      </Section>

      <Section id="sys-clock" title="시계 — 러너 서비스 자기 보고">
        {#if clocks === null}
          <p class="blank">러너 원천을 아직 받지 못함</p>
        {:else if clocks.length === 0}
          <p class="blank">시계를 보고한 서비스 없음 — 러너 서비스가 떠 있지 않거나 스냅샷 전</p>
        {:else}
          <ul class="rows">
            {#each clocks as s (s.state_dir + s.file)}
              <li>
                <span><Term domain="service" code={s.service ?? s.file} /> · <Term domain="clock" code={s.clock?.status ?? null} empty="상태 없음" />{#if s.clock?.offset_ns !== null && s.clock?.offset_ns !== undefined} · 차이 {(Number(s.clock.offset_ns) / 1e6).toFixed(1)}ms{/if}{#if s.clock?.skew_budget_ns !== null && s.clock?.skew_budget_ns !== undefined} / 허용 {(Number(s.clock.skew_budget_ns) / 1e6).toFixed(0)}ms{/if}</span>
                {#if s.clock?.sync_fault}<span class="warn">{s.clock.sync_fault}</span>{/if}
              </li>
            {/each}
          </ul>
        {/if}
      </Section>

      <Section id="sys-authority" title="매매 권한 — legacy 울타리">
        {@const a = d.authority}
        <p><Term domain="fence" code={a.fence} empty={a.fence_blank_reason ? '울타리 판정 값 없음' : `울타리 판정 값 없음 — ${NO_REASON}`} /> <span class="dim">(판정 = 권한 폴더 {a.root} 의 Rust 표지 · DB 파일 존재)</span></p>
        {#if a.fence_blank_reason}<p class="dim">{a.fence_blank_reason}</p>{/if}
        <ul class="rows">
          <li>Rust 권한 표지 · {a.rust_marker.present === false ? '없음' : a.rust_marker.present ? '있음' : `값 없음${a.rust_marker.blank_reason ? '' : ` — ${NO_REASON}`}`}{#if a.rust_marker.valid === false}<span class="warn"> · 형식 불일치</span>{/if}{#if a.rust_marker.state_directory} · 상태 폴더 <span class="mono">{a.rust_marker.state_directory}</span>{/if}{#if a.rust_marker.blank_reason}<span class="blank"> · {a.rust_marker.blank_reason}</span>{/if}</li>
          {#each a.sqlite_artifacts as x (x.name)}<li><span class="mono">{x.name}</span> · {x.present === false ? '없음' : x.present ? '있음' : `값 없음 — ${NO_REASON}`}</li>{/each}
          <li>
            legacy 러너 권한 기록 · {a.legacy_manifest.present === false ? '없음' : a.legacy_manifest.present ? '있음' : `값 없음${a.legacy_manifest.blank_reason ? '' : ` — ${NO_REASON}`}`}
            {#if a.legacy_manifest.present} · 모드 {a.legacy_manifest.mode ?? '—'} · 원하는 상태 {a.legacy_manifest.desired_state ?? '—'} · PID <span class="mono">{a.legacy_manifest.pid ?? '—'}</span> · 세대 {a.legacy_manifest.generation ?? '—'} · 갱신 {stamp(a.legacy_manifest.updated_at)}{/if}
            {#if a.legacy_manifest.blank_reason}<span class="blank"> · {a.legacy_manifest.blank_reason}</span>{/if}
          </li>
        </ul>
        <h4>감독기 legacy 검사</h4>
        {#if a.supervisors_blank_reason}<p class="blank">{a.supervisors_blank_reason}</p>{/if}
        <ul class="rows">
          {#each a.supervisors as s (s.state_dir)}
            <li>
              <span>
                문서 <span class="mono">{s.status}</span>
                {#if s.status === 'OK'} · legacy 데몬 <span class:warn={s.legacy_daemon_detected !== false}>{s.legacy_daemon_detected ? '감지' : s.legacy_daemon_detected === false ? '없음' : `값 없음${s.blank_reason ? '' : ` — ${NO_REASON}`}`}</span>
                  · 자동 시작 <span class:warn={s.legacy_autostart_detected !== false}>{s.legacy_autostart_detected ? '감지' : s.legacy_autostart_detected === false ? '없음' : `값 없음${s.blank_reason ? '' : ` — ${NO_REASON}`}`}</span>
                  · 검사 <span class:warn={s.legacy_scan_incomplete !== false}>{s.legacy_scan_incomplete === false ? '완결' : '불완전'}</span>
                  · 봉인 <span class="mono">{s.attestation ?? '—'}</span>{/if}
              </span>
              <span class="mono dim">{s.state_dir}</span>
              {#if s.blank_reason}<span class="blank">{s.blank_reason}</span>{/if}
            </li>
          {/each}
        </ul>
      </Section>

      <Section id="sys-sections" title="표면 export 구획 건강" meta={d.sections.export_generated_at ? { tone: 'muted', text: `export ${stamp(d.sections.export_generated_at)}` } : null}>
        {#if d.sections.rows === null}
          <p class="blank">{d.sections.blank_reason ?? '구획 건강을 받지 못함'}</p>
        {:else}
          {@const bad = d.sections.rows.filter(problem)}
          {@const good = d.sections.rows.filter((r) => !problem(r))}
          <p class="dim">
            {#each Object.entries(d.sections.counts ?? {}) as [k, n], i (k)}{i ? ' · ' : ''}<Term domain="status" code={k} /> {n}{/each}
          </p>
          {#if bad.length === 0}<p class="blank">문제 구획 없음</p>{/if}
          <ul class="rows">
            {#each bad as r (r.name)}
              <li>
                <span><Term domain="exportSection" code={r.name} /> · <span class="warn"><Term domain="status" code={r.health} /></span>{#if r.error_code} · <Term domain="status" code={r.error_code} />{/if} · 기준 {r.as_of ? stamp(r.as_of) : (r.as_of_blank_reason ?? '—')}</span>
                {#if r.blank_reason}<span class="blank">{r.blank_reason}</span>{/if}
              </li>
            {/each}
          </ul>
          {#if good.length}
            <details>
              <summary>정상 구획 {good.length}개 펼치기</summary>
              <ul class="rows">{#each good as r (r.name)}<li><Term domain="exportSection" code={r.name} /> · 기준 {r.as_of ? stamp(r.as_of) : '—'}</li>{/each}</ul>
            </details>
          {/if}
        {/if}
      </Section>

      <Section id="sys-completeness" title="결정 축 완결성 — 시장별" meta={{ tone: 'muted', text: [...new Set(ACCOUNT_MARKETS.map((m) => d.completeness.markets[m].dir ?? d.completeness.dir))].join(' · ') }}>
        <div class="two">
          {#each ACCOUNT_MARKETS as m (m)}
            {@const c = d.completeness.markets[m]}
            <div class="col">
              <h3>{WORD[m]} {#if c.file}<span class="mono dim">{c.file}</span>{/if}</h3>
              {#if c.report}
                {@const r = c.report}
                {@const bad = r.axes.filter((a) => axisKind(a) === 'gap')}
                {@const unmeasured = r.axes.filter((a) => axisKind(a) === 'unmeasured')}
                {@const internal = r.axes.filter((a) => axisKind(a) === 'internal')}
                {@const good = r.axes.filter((a) => axisKind(a) === 'ok')}
                <p class="dim">산출 {stamp(r.generated_at)} · 관측 세션 {r.window.sessions_observed.join(', ') || '—'} · 달력 최신 {r.window.calendar_latest_session ?? '—'}</p>
                <p>축 {r.axes.length} · 정상 {good.length} · <span class:warn={bad.length > 0}>결손 {bad.length}</span>{#if unmeasured.length} · 측정 못 함 {unmeasured.length}{/if}{#if internal.length} · 러너 안에서 측정 {internal.length}{/if}{#if r.errors} · <span class="warn">오류 {r.errors}</span>{/if}</p>
                {#if r.axes_without_producer.length}<p class="warn">생산자 없는 축 — <span class="mono">{r.axes_without_producer.join(', ')}</span></p>{/if}
                {@const pr = packageReadinessOf(r.summary)}
                {#if pr}
                  <div class="pr">
                    <p class="pr-h">패키지 준비도{pr.session ? ` — ${pr.session} 개장 전 판정` : ''}{#if pr.probe_at}<span class="dim"> · 탐침 {stamp(pr.probe_at)}</span>{/if}</p>
                    {#if pr.status !== 'ok'}
                      <p class="dim">{pr.status === 'not_measured' ? '측정 안 함' : (pr.status ?? '상태 값 없음')} — {reasonText(pr.reason)}</p>
                    {:else}
                      {#each pr.packages as [ref, c] (ref)}
                        <p class="tnum">
                          <span class="mono">{ref}</span> 판독 준비 <b>{c.lake_ready ?? '—'}</b>/{c.total ?? '—'}
                          <span class="dim">· 진입 가능 {c.entry_eligible ?? '—'} · 테이프 대기 {c.awaiting_live_tape ?? '—'} · 차단 {c.blocked ?? '—'} · 측정 못 함(탐침 미추종) {c.unknown ?? '—'}</span>
                        </p>
                        {#if c.not_ready_required.length}<p class="warn">필수 입력 미준비 — <span class="mono">{c.not_ready_required.join(', ')}</span></p>{/if}
                        {#if c.degraded_optional.length}<p class="dim">선택 입력 저하 — <span class="mono">{c.degraded_optional.join(', ')}</span></p>{/if}
                      {/each}
                      <p class="dim">판독 준비 = 진입 가능 + 세션 테이프만 대기 — 세션 테이프가 필수인 패키지는 개장 전 진입 가능이 늘 0</p>
                    {/if}
                  </div>
                {/if}
                {#if bad.length}
                  <div class="tbl-wrap">
                    <table class="tbl">
                      <thead><tr><th>단계</th><th>축</th><th>사유</th><th class="num">채움</th><th>마지막</th></tr></thead>
                      <tbody>
                        {#each bad as a, i (a.id ?? i)}
                          <tr>
                            <td><Term domain="pipelineStage" code={a.stage} /></td>
                            <td class="mono">{a.id}</td>
                            <td><Term domain="completeness" code={a.reason} /></td>
                            <td class="num tnum" use:tip={a.attempted !== null ? `${a.filled ?? '—'} / ${a.attempted}` : null}>{pct(a.fill_rate)}</td>
                            <td class="tnum">{a.last_seen_at ?? '—'}</td>
                          </tr>
                        {/each}
                      </tbody>
                    </table>
                  </div>
                {/if}
                {#if unmeasured.length}
                  <details><summary>측정 못 한 축 {unmeasured.length}개 — 판독 불가·배포 미결합</summary><ul class="rows">{#each unmeasured as a, i (a.id ?? i)}<li><Term domain="pipelineStage" code={a.stage} /> · <span class="mono">{a.id}</span> · <Term domain="completeness" code={a.reason} /></li>{/each}</ul></details>
                {/if}
                {#if internal.length}
                  <details><summary>러너 안에서 측정하는 축 {internal.length}개 — lake 산출물 없음, 결손 아님</summary><ul class="rows">{#each internal as a, i (a.id ?? i)}<li><Term domain="pipelineStage" code={a.stage} /> · <span class="mono">{a.id}</span> · <Term domain="completeness" code={a.reason} /></li>{/each}</ul></details>
                {/if}
                {#if good.length}
                  <details><summary>정상 축 {good.length}개 펼치기</summary><ul class="rows">{#each good as a, i (a.id ?? i)}<li class="mono">{a.id} · {pct(a.fill_rate)}</li>{/each}</ul></details>
                {/if}
                {#if r.summary}<details><summary>요약(생산자 원문)</summary><ValueView value={r.summary} /></details>{/if}
                {#if c.status_blank_reason}<ContractGap field="리포트 낡음 판정" reason={c.status_blank_reason} compact />{/if}
              {:else}
                <p class="blank">{c.blank_reason ?? '리포트 없음'}</p>
              {/if}
            </div>
          {/each}
        </div>
      </Section>

      <!-- 러너의 잡주 거르개 판정 건강(관측 JUNK_HEALTH, G2 M11) — 판정의 절반 넘게 규칙을 판정하지 못하면 경고. 서버 문장 그대로. -->
      <Section id="sys-junk-filter" title="잡주 거르개 판정 건강" meta={d.junk_filter && (d.junk_filter.markets.KR?.warning || d.junk_filter.markets.US?.warning) ? { tone: 'warn', text: '주의' } : null}>
        {#if !d.junk_filter}
          <ContractGap field="잡주 거르개 판정 건강" reason="이 서버 판본이 러너의 거르개 판정 건강을 싣지 않음" compact />
        {:else}
          {@const jf = d.junk_filter}
          {#each ACCOUNT_MARKETS as m (m)}
            {@const h = jf.markets[m]}
            <p class="sm-line">
              <span>{WORD[m]}</span>
              {#if h}
                <!-- 상태 코드 없는 기록(UNSTATED)은 정상이 아니다 — '상태 없음'(G2-T3 L8). -->
                <b class:warn={h.warning}>{h.state === 'UNSTATED' ? '상태 없음' : h.warning ? '주의' : '정상'}</b>
                <span class="tnum" use:tip={h.causes.length ? h.causes.map((c) => `${c.words} ${c.count}`).join(' · ') : null}>{h.sentence}</span>
              {:else}
                <span class="blank">{jf.blank_reasons[m] ?? '기록 없음'}</span>
              {/if}
            </p>
          {/each}
          {#if jf.source.status !== 'OK'}<p class="blank">{jf.source.blank_reason ?? '러너 관측 기록을 읽지 못함'}</p>{/if}
        {/if}
      </Section>

      <Section id="sys-symbol-master" title="종목 마스터 일일 갱신 — 미장" meta={d.symbol_master_daily ? { tone: 'muted', text: d.symbol_master_daily.dir } : null}>
        {#if !d.symbol_master_daily}
          <ContractGap field="종목 마스터 일일 갱신" reason="이 서버 판본이 보고서를 싣지 않음(다음 릴리스)" compact />
        {:else}
          {@const sm = d.symbol_master_daily}
          {@const r = sm.latest?.report ?? null}
          {#if r}
            {@const failed = r.gates.filter((g) => !g.ok)}
            <p class="sm-line">
              <span class="tnum">{r.date}</span>
              <b class:warn={r.result === 'GATE_HOLD' || r.result === 'SKIPPED_UNJUDGEABLE'}>{SM_RESULT[r.result]}</b>
              <span class="tnum">{r.generation !== null ? `세대 ${r.generation_before ?? '—'} → ${r.generation}` : '세대 그대로'}</span>
              <span class="tnum">변경 {r.items.length}건{#if Object.keys(SM_KIND).some((k) => r.counts[k])} ({Object.entries(SM_KIND).filter(([k]) => r.counts[k]).map(([k, w]) => `${w} ${r.counts[k]}`).join(' · ')}){/if}{#if r.counts.events !== undefined} · <span use:tip={SM_EVENTS_TIP}>원장 사건 {r.counts.events}개</span>{/if}</span>
            </p>
            {#if failed.length}
              <ul class="rows">{#each failed as g (g.id)}<li class="warn">관문 {g.id} {g.name} — {g.detail ?? '세부 없음'}</li>{/each}</ul>
            {/if}
            {#if r.cause}<p class="warn">{say('symbolMasterCause', r.cause, r.cause)}{#if r.cause_detail} — {r.cause_detail}{/if}</p>{/if}
            {#if r.skipped_days.length}
              <ul class="rows">{#each r.skipped_days as s (s.date)}<li class="warn tnum">{s.date} 건너뜀 — {say('symbolMasterCause', s.cause, s.cause)}{#if s.detail} · {s.detail}{/if}</li>{/each}</ul>
            {/if}
            <p class="dim tnum">
              보류 중인 부재 {r.pending_absence.length}건 · 명단 밖 유지 {r.still_listed ?? '—'}종목{#if r.still_listed_delta !== null} ({r.still_listed_delta > 0 ? '+' : ''}{r.still_listed_delta}){/if}{#if r.disagreements} · 출처 불일치 {r.disagreements}{/if}{#if r.unresolved} · 미해결 {r.unresolved}{/if}
            </p>
            {#if r.items.length || r.pending_absence.length}
              <details>
                <summary>변경 {r.items.length}건{r.pending_absence.length ? ` · 보류 부재 ${r.pending_absence.length}건` : ''} 펼치기</summary>
                {#if r.items.length}
                  <div class="tbl-wrap">
                    <table class="tbl">
                      <thead><tr><th>종류</th><th>티커</th><th>종목 id</th><th>효력일(미 동부)</th><th>근거</th></tr></thead>
                      <tbody>
                        {#each r.items as it, i (`${it.kind}:${it.ticker}:${i}`)}
                          <tr>
                            <td>{SM_KIND[it.kind] ?? it.kind}</td>
                            <td class="mono">{it.ticker}{#if it.new_ticker} → {it.new_ticker}{/if}{#if it.venue} <span class="dim">{it.venue}{#if it.new_venue} → {it.new_venue}{/if}</span>{/if}</td>
                            <td class="mono">{it.instrument ?? '—'}</td>
                            <td class="tnum">{it.effective ?? '—'}</td>
                            <td use:tip={it.evidence}>{SM_BASIS[it.basis] ?? it.basis}</td>
                          </tr>
                        {/each}
                      </tbody>
                    </table>
                  </div>
                {/if}
                {#if r.pending_absence.length}<p class="dim">보류 중인 부재 — <span class="mono">{r.pending_absence.join(' · ')}</span></p>{/if}
              </details>
            {/if}
            {#if r.gates.length && !failed.length}<p class="dim">관문 {r.gates.length}개 모두 통과</p>{/if}
          {:else}
            <p class="blank">{sm.latest?.blank_reason ?? sm.blank_reason ?? '보고서 없음'}</p>
          {/if}
          {#if sm.recent.length > 1}
            <p class="dim tnum">최근 {sm.recent.length}일 — {sm.recent.map((x) => `${x.date.slice(5)} ${SM_RESULT[x.result]}${x.events ? ` 원장 사건 ${x.events}개` : ''}`).join(' · ')}</p>
          {/if}
        {/if}
      </Section>

      <div class="gaps">
        {#each d.gaps as g (g.field)}<ContractGap field={g.field === 'rust_logs' ? 'Rust 서비스 로그' : g.field === 'lake_freshness' ? 'D1 신선도' : g.field} reason={g.reason} compact />{/each}
      </div>
    </div>
  {/snippet}
</TopicBody>

<style>
  .pr {
    display: grid;
    gap: 2px;
    margin: 6px 0;
    font-size: var(--fs-13);
  }

  .pr p {
    margin: 0;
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
    font-size: var(--fs-14);
  }

  .page {
    display: grid;
    gap: var(--sp-32);
    min-width: 0;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .two {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(320px, 1fr));
    gap: 20px 32px;
  }

  .col {
    display: grid;
    align-content: start;
    gap: 6px;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  h3 {
    margin: 0;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  h4 {
    margin: 10px 0 2px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .rows {
    display: grid;
    gap: 6px;
    padding: 0;
    margin: 4px 0;
    list-style: none;
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  /* 한 행 = 글줄(인라인 조각이 한 줄로 흐른다 — 격자로 두면 " · " 조각마다 줄이 갈라진다). 사유·경로는 아래 줄(.blank · .mono.dim). */
  .rows li {
    display: block;
  }

  .rows li > .blank,
  .rows li > .mono.dim {
    display: block;
  }

  .dim,
  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .warn {
    color: var(--ink);
  }

  .line {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .tbl th {
    padding: 0 8px 6px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }

  .tbl td {
    padding: 6px 8px 6px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
  }

  .tbl .num {
    text-align: right;
  }

  details summary {
    cursor: pointer;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .gaps {
    display: grid;
    gap: 2px;
  }
</style>
