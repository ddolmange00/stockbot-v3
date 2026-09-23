/**
 * 브라우저 저장소 — 이 뷰어만의 편의 상태(마지막 화면·레일 접힘·테마·최근 항목·경보 확인)에만 쓴다.
 * 사생활 창·차단된 저장소에서는 접근이 예외를 던지므로 모든 읽기·쓰기를 감싸고, 실패하면 기본값으로 동작한다
 * (첫 실패 한 번은 콘솔에 남긴다).
 */

const PREFIX = 'ddolx.desk.';
let warned = false;

function unavailable(e: unknown): void {
  if (warned) return;
  warned = true;
  console.warn('[desk] 브라우저 저장소를 쓸 수 없음 — 편의 상태(마지막 화면·설정)를 기억하지 않습니다.', e);
}

export function readString(key: string): string | null {
  try {
    return localStorage.getItem(PREFIX + key);
  } catch (e) {
    unavailable(e);
    return null;
  }
}

export function writeString(key: string, value: string | null): void {
  try {
    if (value === null) localStorage.removeItem(PREFIX + key);
    else localStorage.setItem(PREFIX + key, value);
  } catch (e) {
    unavailable(e);
  }
}

export function readJson<T>(key: string, guard: (value: unknown) => value is T): T | null {
  const raw = readString(key);
  if (raw === null) return null;
  try {
    const value: unknown = JSON.parse(raw);
    return guard(value) ? value : null;
  } catch {
    // 깨진 저장값은 없는 것으로 본다(다음 쓰기에서 덮인다).
    return null;
  }
}

export function writeJson(key: string, value: unknown): void {
  writeString(key, JSON.stringify(value));
}
