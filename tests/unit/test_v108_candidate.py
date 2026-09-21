from fastapi.testclient import TestClient
from stockbot.surface.dashboard.app import create_app

def test_v108_candidate_is_parallel_and_desk_is_untouched(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "ledger"
    state_dir.mkdir()
    log_dir.mkdir()
    client = TestClient(create_app(state_dir=state_dir, log_dir=log_dir))
    v108 = client.get("/v108")
    assert v108.status_code == 200
    assert 'data-v108="1"' in v108.text
    assert "V108 LIVE WIRING" in v108.text
    desk = client.get("/desk")
    assert desk.status_code == 200
    assert 'data-v108="1"' not in desk.text
    assert "V108 LIVE WIRING" not in desk.text


def test_v108_runtime_is_read_only_and_preview_blocks_post():
    from pathlib import Path

    root = Path(__file__).resolve().parents[2]
    runtime = (root / "ui-prototypes" / "v108_runtime.js").read_text(encoding="utf-8")
    proxy = (root / "ui-prototypes" / "v108_preview_proxy.py").read_text(encoding="utf-8")

    assert "method:'POST'" not in runtime
    assert 'method:"POST"' not in runtime
    assert "def do_POST" in proxy
    assert "self.send_response(405)" in proxy
