/**
 * 자료실 목록 한 줄의 제목 — 리포트 제목은 PDF 첫 줄에서 뽑혀 와 "Disclaimer" · "Prologue" · "• • • •" · "I N V E S T O R …" · "2026/8/18"
 * 처럼 뜻 없는 글이 많다(2026-10-26 정민님 폰 점검). 목록은 회사 이름을 앞에 세우고, PDF 제목은 뜻 있는 부분만(날짜 · 장식 · 상투 문구를
 * 뺀 글) 둘째 줄에 둔다. 값은 서버 그대로 — 글자를 지어내지 않고 빼기만 한다.
 */

/** 제목으로 쓸 수 없는 상투 문구(표지 · 면책 · 차례). */
const GENERIC = /^(disclaimer|prologue|contents?|table of contents|agenda|index|cover|목차|차례|면책 ?조항|유의 ?사항)$/i;

/** 날짜 꼴(2026.10.16 · 2026/8/18 · 2026-10-16 · 2026년 04월 24일 · 240912). */
const DATE = /(\d{4}\s*[./-]\s*\d{1,2}\s*[./-]\s*\d{1,2}\.?|\d{4}년\s*\d{1,2}월\s*\d{1,2}일)/g;

/** PDF 제목에서 뜻 있는 부분만 — 없으면 null. */
export function cleanTitle(title: string | null | undefined): string | null {
  if (!title) return null;
  let t = title.trim();
  // 글자 사이를 한 칸씩 띄운 표지 글("I N V E S T O R  R E L A T I O N S 2 0 1 9") → 붙여 쓴다(두 칸 = 낱말 사이).
  if (/^(\S ){3,}\S/.test(t)) t = t.split(/\s{2,}/).map((w) => w.replace(/ /g, '')).join(' ');
  t = t
    .replace(DATE, ' ')
    .replace(/[_ㅣ|]+/g, ' ')
    .replace(/(^|\s)I(\s|$)/g, ' ')
    .replace(/\s+/g, ' ')
    .replace(/^[\s·•.,:;\-–—]+|[\s·•.,:;\-–—]+$/g, '')
    .trim();
  if (!/[\p{L}]{2,}/u.test(t)) return null;
  if (GENERIC.test(t)) return null;
  return t;
}

/** 리포트 한 건의 목록 제목 · 둘째 줄. 회사 이름이 있으면 그것이 제목, 없으면 뜻 있는 PDF 제목, 그것도 없으면 종류 이름. */
export function reportHeadline(r: { name: string | null; symbol: string | null; title: string | null; broker: string | null; summary: { thesis: string } | null }, kindLabel: string): { title: string; line: string | null } {
  const clean = cleanTitle(r.title);
  const who = r.name ?? r.symbol;
  const title = who ?? clean ?? kindLabel;
  const sub = [who && clean && clean !== who ? clean : null, r.broker].filter((x): x is string => !!x).join(' · ');
  return { title, line: r.summary?.thesis ?? (sub || null) };
}

/**
 * 폰 날짜 머리(10-27 폰 문법 — 자료 261건이 한 행씩 구분 없이 이어지던 것): 자료 날짜(YYYY-MM-DD)로 묶은 머리. 오늘 = "오늘 · 10.28 화",
 * 올해 = "10.24 금", 다른 해 = "2025.10.24 금", 날짜 없음 = "날짜 없음". 요일은 그 날짜의 달력 요일(시각 계산 없음).
 */
export function dateHead(date: string | null, today: string): string {
  if (!date || !/^\d{4}-\d{2}-\d{2}$/.test(date)) return '날짜 없음';
  const [y, m, d] = date.split('-').map(Number);
  const wd = '일월화수목금토'[new Date(Date.UTC(y, m - 1, d)).getUTCDay()];
  const md = `${date.slice(5, 7)}.${date.slice(8, 10)}`;
  if (date === today) return `오늘 · ${md} ${wd}`;
  return date.slice(0, 4) === today.slice(0, 4) ? `${md} ${wd}` : `${date.slice(0, 4)}.${md} ${wd}`;
}
