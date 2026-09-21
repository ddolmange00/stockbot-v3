from pathlib import Path

root = Path(r"C:\Users\ddolm\orca\stockbot-v3-gpt")
src = root / "stockbot/surface/dashboard/templates/desk.html"
out = root / "stockbot/surface/dashboard/templates/desk_v108_live.html"
css = (root / "ui-prototypes/v108_theme.css").read_text(encoding="utf-8")
css = css.replace('html[data-v108="1"]{', 'html[data-v108="1"][data-theme="light"],html[data-v108="1"]:not([data-theme]){', 1)
runtime = (root / "ui-prototypes/v108_runtime.js").read_text(encoding="utf-8")
txt = src.read_text(encoding="utf-8")

def rep(old, new):
    global txt
    if old not in txt:
        raise SystemExit(f"missing patch anchor: {old[:80]!r}")
    txt = txt.replace(old, new, 1)

rep('<html lang="ko">', '<html lang="ko" data-v108="1" data-theme="light">')
rep('<title>KAIVROS — 카이브로스 데스크</title>', '<title>KAIVROS V108 — Live Integration Candidate</title>')
rep('    <a class="theme-btn" href="/plan" title="계획·진행률(별도 페이지 · PLAN·STATUS·CHANGELOG 직독)">계획</a>\n    <button class="theme-btn" id="themeBtn" type="button">◐ 테마</button>',
    '    <a class="theme-btn" href="/plan" title="계획·진행률(별도 페이지 · PLAN·STATUS·CHANGELOG 직독)">계획</a>\n    <button class="theme-btn v108-live-btn" id="v108InspectorBtn" type="button">V108 LIVE</button>\n    <button class="theme-btn" id="themeBtn" type="button">◐ 테마</button>')
rep('  <div class="runtime-warning" id="runtimeWarning"></div>\n\n  <div class="body">',
    '  <div class="runtime-warning" id="runtimeWarning"></div>\n  <div class="v108-ribbon" id="v108Ribbon"><b>V108</b><span>실데스크 계약 로드 중…</span></div>\n\n  <div class="body">')
rep('<div class="note" style="padding:0 10px 6px" id="railNote">Ctrl+K 팔레트 (화면·종목 검색) · surface_snapshot 직독 · 조회 전용</div>',
    '<div class="note" style="padding:0 10px 6px" id="railNote">V108 후보 · Ctrl+K · 실데스크 API/원장 그대로 · /desk 미변경</div>')
drawer = '''<aside class="v108-inspector" id="v108Inspector" hidden aria-label="V108 실배선 진단">
  <div class="v108-inspector-head"><div><b>V108 LIVE WIRING</b><small>실제 FastAPI 계약 · 조회 전용 진단</small></div><button id="v108InspectorClose" type="button">×</button></div>
  <div class="v108-inspector-meta" id="v108InspectorMeta"></div><div class="v108-endpoints" id="v108Endpoints"></div>
  <div class="v108-boundary"><b>쓰기 경계</b><p>control / analyze / portfolio job / report upload은 이 진단에서 호출하지 않습니다. 기존 worker 단일-writer 규율을 유지합니다.</p></div>
</aside>\n\n'''
rep("<!-- 하단 탭바 '더보기' 시트", drawer + "<!-- 하단 탭바 '더보기' 시트")
rep('</head>', '<style id="v108-layer">\n' + css + '\n</style>\n</head>')
rep('</body>', '<script id="v108-runtime">\n' + runtime + '\n</script>\n</body>')
out.write_text(txt, encoding="utf-8")
print(out)
print(out.stat().st_size)