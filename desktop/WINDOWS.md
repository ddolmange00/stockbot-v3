# STOCK DESK for Windows

## 설치와 실행

PowerShell에서 저장소 루트 기준으로 한 번 실행한다.

```powershell
powershell -ExecutionPolicy Bypass -File .\Setup-Windows.ps1
```

설치 스크립트는 Windows 가상환경과 의존성을 준비하고, 아이콘이 포함된
`desktop\dist\STOCK-DESK.exe`를 빌드한 뒤 바탕화면과 시작 메뉴에 바로가기를 만든다.
소스 변경 뒤 EXE만 다시 만들 때는 다음 명령을 쓴다.

```powershell
.\desktop\Build-StockDesk.ps1 -Clean
```

## 동작 경계

- EXE는 네이티브 WebView2 창을 열고 로컬 `http://127.0.0.1:9101/desk`를 표시한다.
- 앱 기동 시 대시보드와 분석 워커만 보장한다. 자동매매 러너는 기동하지 않는다.
- 자동매매는 Desk 화면에서 대표님이 ON을 누른 경우에만 공식 `scripts/restart_bot.py` 런처가 맡는다.
- EXE에 `env/`, API 키, 계좌 정보, 사용자 데이터는 포함하지 않는다. 저장소의 `.venv`와 소스가
  실제 백엔드를 실행하므로 저장소를 옮겼다면 `STOCKBOT_ROOT`에 새 절대경로를 지정한다.

## 로컬 LLM

요약·해석 기본 모델의 SSOT는 `trade/observe/market_context/interpretation_brief.py`이며 현재
`qwen2.5:14b`다. Ollama 서비스와 모델은 EXE에 중복 내장하지 않고 Windows에 설치된 로컬 Ollama를
그대로 사용한다. 모델 상태는 `ollama list`로 확인한다.

## 문제 확인

```powershell
.\.venv\Scripts\python.exe scripts\ops\stock_desk.py --ensure
Invoke-WebRequest http://127.0.0.1:9101/desk -UseBasicParsing
```

셸 기동 오류는 창 안에 표시되고, 백엔드 로그는 `data\observe\stock_desk_server.log`와
`data\observe\stock_analysis_worker.log`에서 확인한다.
