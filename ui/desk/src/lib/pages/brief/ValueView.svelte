<script lang="ts">
  /**
   * 생산자 값 구조 렌더러(재귀) — 형태는 value.ts(shapeOf · formatScalar)가 정하고 여기는 그리기만 한다. 값은 바꾸지 않는다.
   * - 객체 = 키/값 행(키 = 생산자 키 원문 · 작은 고정폭 · 흐린 색 — 이름표 사전 `labels` 가 있으면 이름표, 원 키는 툴팁).
   *   중첩 객체는 들여쓰기 묶음, 깊이 COLLAPSE_DEPTH 부터는 "{n개 키}" · "[n개]" 펼침 단추(button · aria-expanded)로 접는다.
   * - 객체 배열 = 표(열 = 키 합집합, 처음 나온 순서). 칸 안의 중첩값은 "[n]" · "{n}" 단추 → 그 행 아래 전폭으로 펼친다.
   *   표가 넓으면 표 틀 안에서만 가로로 밀린다(페이지 가로 넘침 0).
   * - 스칼라 배열 = " · " 로 잇는다 · 그 밖의 배열 = 항목 목록.
   * - 스칼라 = 숫자 자릿수 구분·소수 최대 4자리(반올림했으면 원값 툴팁) · 문자열 원문(줄바꿈 허용) · null "—"(원문 null 툴팁) ·
   *   예 / 아니오(참·거짓) · 사전에 있는 코드는 화면 말. 키별 숫자 서식 `formats`(예: coverage → 백분율)는 원값을 툴팁에 둔다.
   * - SB-52 빈 사유: 칸 `k` 의 사유 `k_blank_reason` 은 따로 행·열이 아니라 그 칸에 붙는다 — 객체 행은 "—" 옆에 사유 문장,
   *   표 칸은 "—" 의 툴팁(value.ts reasonOf · cellReason).
   */
  import { tip } from '../../shell/tooltip.svelte';
  import ValueView from './ValueView.svelte';
  import { cellLabel, cellReason, containerLabel, formatScalar, isRecord, isScalar, reasonOf, shapeOf, silentEntry, type ScalarValue } from './value';

  /** 이 깊이부터 컨테이너(객체 · 객체가 든 배열)는 접힌 채로 시작한다 — 사실 값 = 깊이 0, 깊이 1·2 = 들여쓰기 묶음. */
  const COLLAPSE_DEPTH = 3;

  let {
    value,
    depth = 0,
    labels = null,
    formats = null,
  }: {
    value: unknown;
    depth?: number;
    /** 키 → 화면 이름표(원 키는 툴팁). 사전에 없는 키는 원문 키 그대로. */
    labels?: Readonly<Record<string, string>> | null;
    /** 키 → 숫자 서식(보이는 글자만 — 원값은 툴팁). */
    formats?: Readonly<Record<string, (v: number) => string>> | null;
  } = $props();

  const shape = $derived(shapeOf(value));
  /** 펼친 칸 — 객체 행은 키, 표 칸은 "행:열". */
  let open = $state.raw<ReadonlySet<string>>(new Set());
  /** 폰에서 행 묶음으로 흘린 표는 처음 PHONE_ROWS 행만 — 나머지는 [나머지 n행 보기](데스크톱 표는 늘 전부). */
  const PHONE_ROWS = 12;
  let allRows = $state(false);

  function toggle(key: string) {
    const next = new Set(open);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    open = next;
  }

  const keyText = (k: string) => labels?.[k] ?? k;
  const keyTip = (k: string) => (labels?.[k] ? k : null);
  /** 접을 컨테이너 — 비어 있지 않은 객체 · 객체(또는 섞인 값)가 든 배열. 스칼라 배열은 접지 않는다(한 줄로 이어 보임). */
  function foldable(v: unknown): boolean {
    if (isRecord(v)) return Object.keys(v).length > 0;
    return Array.isArray(v) && v.length > 0 && !v.every(isScalar);
  }
  const emptyText = (_v: unknown) => '없음';
  const isEmpty = (v: unknown) => (Array.isArray(v) ? v.length === 0 : isRecord(v) && Object.keys(v).length === 0);
</script>

{#snippet scalar(v: ScalarValue, key: string | null, why: string | null = null, inline = false)}
  {@const fmt = key !== null && typeof v === 'number' ? (formats?.[key] ?? null) : null}
  {#if v === null && why !== null}
    <span class="sv null" use:tip={inline ? null : why}>—</span>{#if inline}<span class="why">{why}</span>{/if}
  {:else if fmt !== null && typeof v === 'number'}
    <span class="sv number" use:tip={String(v)}>{fmt(v)}</span>
  {:else}
    {@const s = formatScalar(v)}
    <span class="sv {s.kind}" class:long={s.long} use:tip={s.exact}>{s.text}</span>
  {/if}
{/snippet}

{#snippet child(v: unknown, openKey: string, key: string | null)}
  {#if isScalar(v)}
    {@render scalar(v, key)}
  {:else if depth + 1 >= COLLAPSE_DEPTH && foldable(v)}
    <button type="button" class="fold" aria-expanded={open.has(openKey)} onclick={() => toggle(openKey)}>{containerLabel(v)}</button>
    {#if open.has(openKey)}<div class="inner"><ValueView value={v} depth={depth + 1} {labels} {formats} /></div>{/if}
  {:else}
    <ValueView value={v} depth={depth + 1} {labels} {formats} />
  {/if}
{/snippet}

{#if shape.kind === 'scalar'}
  {@render scalar(shape.value, null)}
{:else if shape.kind === 'list'}
  <span class="list">
    {#each shape.items as item, i (i)}{#if i > 0}<span class="sep" aria-hidden="true"> · </span>{/if}{@render scalar(item, null)}{/each}
  </span>
{:else if shape.kind === 'empty-array' || shape.kind === 'empty-object'}
  <span class="dim">없음</span>
{:else if shape.kind === 'object'}
  {@const rec = value as Readonly<Record<string, unknown>>}
  {@const keys = new Set(shape.entries.map(([k]) => k))}
  <dl class="obj" class:nested={depth > 0}>
    {#each shape.entries.filter(([k, v]) => !silentEntry(k, v) && reasonOf(k, keys) === null) as [k, v] (k)}
      <div class="row">
        <dt class="key" class:named={keyTip(k) !== null} use:tip={keyTip(k)}>{keyText(k)}</dt>
        <dd class="val">{#if v === null}{@render scalar(null, k, cellReason(rec, k), true)}{:else}{@render child(v, k, k)}{/if}</dd>
      </div>
    {/each}
  </dl>
{:else if shape.kind === 'table'}
  {@const cols = shape.columns}
  <div class="tw">
    <table class="vt" class:all={allRows}>
      <thead>
        <tr>{#each cols as c (c)}<th scope="col" class:named={keyTip(c) !== null} use:tip={keyTip(c)}>{keyText(c)}</th>{/each}</tr>
      </thead>
      <tbody>
        {#each shape.rows as row, i (i)}
          <tr class="vr" class:extra={i >= PHONE_ROWS}>
            {#each cols as c (c)}
              {@const has = Object.hasOwn(row, c)}
              {@const v = has ? row[c] : null}
              <!-- 이 행에 없는 키(열은 키 합집합)는 빈 칸. -->
              <td class:num={typeof v === 'number'} class:miss={!has || v === null} data-label={keyText(c)}>
                {#if has}
                  {#if isScalar(v)}
                    {@render scalar(v, c, v === null ? cellReason(row, c) : null)}
                  {:else if isEmpty(v)}
                    <span class="dim">{emptyText(v)}</span>
                  {:else}
                    <button type="button" class="fold" aria-expanded={open.has(`${i}:${c}`)} onclick={() => toggle(`${i}:${c}`)}>{cellLabel(v)}</button>
                  {/if}
                {/if}
              </td>
            {/each}
          </tr>
          {#each cols.filter((c) => open.has(`${i}:${c}`)) as c (c)}
            <tr class="vn" class:extra={i >= PHONE_ROWS}>
              <td colspan={cols.length}>
                <p class="nk">{i + 1}행 · {keyText(c)}</p>
                <ValueView value={row[c]} depth={depth + 1} {labels} {formats} />
              </td>
            </tr>
          {/each}
        {/each}
      </tbody>
    </table>
    {#if shape.rows.length > PHONE_ROWS}
      <button type="button" class="more-rows" aria-expanded={allRows} onclick={() => (allRows = !allRows)}>
        {allRows ? '처음 ' + PHONE_ROWS + '행만 보기' : `나머지 ${shape.rows.length - PHONE_ROWS}행 보기`}
      </button>
    {/if}
  </div>
{:else}
  <ol class="mixed">
    {#each shape.items as item, i (i)}<li>{@render child(item, `#${i}`, null)}</li>{/each}
  </ol>
{/if}

<style>
  .obj {
    display: grid;
    grid-template-columns: fit-content(40%) minmax(0, 1fr);
    column-gap: 10px;
    row-gap: 2px;
    margin: 0;
    min-width: 0;
  }

  .obj .row {
    display: contents;
  }

  .obj.nested {
    padding-left: 10px;
    border-left: 1px solid var(--line2);
  }

  .key {
    font: 400 var(--fs-12) / 1.6 var(--f-mono);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  /* 이름표 사전으로 바꾼 키(원 키는 툴팁) — 한글 이름표라 고정폭이 아닌 본문 글꼴. */
  .key.named,
  .vt th.named {
    font-family: var(--f-sans);
  }

  .val {
    margin: 0;
    min-width: 0;
    font-size: var(--fs-13);
    line-height: 1.5;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .sv.string {
    white-space: pre-wrap;
  }

  .sv.number,
  .sv.bool {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }

  .sv.null,
  .dim,
  .sep,
  .why {
    color: var(--ink3);
  }

  /* SB-52: 빈 칸 옆의 사유 문장 — 값보다 작게, 줄바꿈 허용. */
  .why {
    margin-left: 6px;
    font-size: var(--fs-12);
    white-space: pre-wrap;
  }

  .fold {
    padding: 0 6px;
    font: 400 var(--fs-12) / 1.5 var(--f-mono);
    color: var(--ink2);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
  }

  .fold[aria-expanded='true'] {
    color: var(--ink);
    border-color: var(--line2);
    font-weight: 600;
  }

  .inner {
    margin-top: 4px;
  }

  /* 넓은 표는 이 틀 안에서만 가로로 민다(페이지 넘침 0). 칸 글자는 한 줄 — 표를 틀 폭에 맞춰 짜부라뜨리지 않는다. */
  .tw {
    max-width: 100%;
    overflow-x: auto;
    overflow-wrap: normal;
  }

  .vt {
    border-collapse: collapse;
    font-size: var(--fs-12);
  }

  .vt td .sv.string {
    white-space: nowrap;
  }

  .vt th {
    padding: 4px 8px;
    font: 500 var(--fs-12) / 1.4 var(--f-mono);
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
    border-bottom: 1px solid var(--line2);
  }

  .vt td {
    padding: 3px 8px;
    vertical-align: top;
    white-space: nowrap;
    border-bottom: 1px solid var(--line);
    color: var(--ink);
  }

  .vt td.num {
    text-align: right;
  }

  /* 긴 문자열 칸은 폭을 묶고 줄바꿈한다(표가 끝없이 넓어지지 않게). */
  .vt td .sv.long {
    display: inline-block;
    min-width: 14em;
    max-width: 28em;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .vt .vn > td {
    white-space: normal;
    padding: 6px 8px 8px;
    background: var(--s2);
  }

  .nk {
    margin-bottom: 4px;
    font: 400 var(--fs-12) / 1.4 var(--f-mono);
    color: var(--ink3);
  }

  .mixed {
    display: grid;
    gap: 4px;
    padding-left: 18px;
    list-style: decimal;
  }

  /* 행 수 제한 단추는 폰(행 묶음 흘림)에서만 — 데스크톱 표는 늘 전부 보인다. */
  .more-rows {
    display: none;
  }

  /*
   * 폰(2026-09-28 폰 점검 — 넓은 표가 틀 안에서 가로로 밀려 오른쪽 칸 글자가 잘림): 표를 행마다 한 묶음으로 다시 흘린다. 한 행 =
   * "열 이름 값"이 줄바꿈되며 이어지고(열 이름 = data-label), 이 행에 없는 키 · 값이 null 인 칸(표에서 "—")은 숨긴다.
   * 펼친 중첩값 행은 그대로 전폭.
   */
  @media (max-width: 760px) {
    .tw {
      overflow-x: visible;
    }

    .vt,
    .vt tbody {
      display: block;
    }

    .vt thead {
      display: none;
    }

    .vt tr.vr {
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      column-gap: 12px;
      row-gap: 2px;
      padding: 5px 0;
      border-bottom: 1px solid var(--line);
    }

    .vt tr.vr > td {
      display: block;
      padding: 0;
      border: 0;
      white-space: normal;
      text-align: left;
    }

    .vt tr.vr > td::before {
      content: attr(data-label) ' ';
      font: 400 var(--fs-12) / 1.4 var(--f-mono);
      color: var(--ink3);
    }

    .vt tr.vr > td.miss {
      display: none;
    }

    .vt td .sv.string {
      white-space: normal;
    }

    .vt td .sv.long {
      min-width: 0;
      max-width: 100%;
    }

    .vt .vn {
      display: block;
    }

    .vt .vn > td {
      display: block;
    }

    /* 긴 표는 처음 PHONE_ROWS 행만(행 묶음은 표보다 몇 배 길다 — 공매도 거래 100여 행이 한 화면을 수십 번 넘김). */
    .vt:not(.all) tr.extra {
      display: none;
    }

    .more-rows {
      display: inline-block;
      margin-top: 6px;
      font-size: var(--fs-13);
      color: var(--ink2);
      text-decoration: underline;
      text-underline-offset: 3px;
    }
  }
</style>
