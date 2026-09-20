from __future__ import annotations
import json, re, sys
from pathlib import Path
import requests

ROOT = Path(__file__).resolve().parents[2]
ENV = ROOT / 'env' / 'trade.env'
URL = 'https://mcp.bigdata.com'

def load_key() -> str:
    text = ENV.read_text(encoding='utf-8', errors='ignore')
    vals = re.findall(r'^BIGDATA_API_KEY=(.+)$', text, re.M)
    if len(vals) != 1:
        raise RuntimeError(f'expected exactly 1 BIGDATA_API_KEY, found {len(vals)}')
    key = vals[0].strip()
    if not key:
        raise RuntimeError('BIGDATA_API_KEY is empty')
    return key

def parse_payload(resp: requests.Response):
    ct = resp.headers.get('content-type','')
    if 'application/json' in ct:
        return resp.json()
    events = []
    for line in resp.text.splitlines():
        if line.startswith('data:'):
            try: events.append(json.loads(line[5:].strip()))
            except Exception: pass
    return events[-1] if events else {'raw_prefix': resp.text[:500]}
def main() -> int:
    key = load_key()
    s = requests.Session()
    h = {'x-api-key': key, 'Accept':'application/json, text/event-stream', 'Content-Type':'application/json'}
    init = {'jsonrpc':'2.0','id':1,'method':'initialize','params':{
        'protocolVersion':'2025-03-26','capabilities':{},
        'clientInfo':{'name':'stockbot-v3-poc','version':'0.1'}}}
    r = s.post(URL, headers=h, json=init, timeout=30)
    print('initialize_http', r.status_code)
    if r.status_code >= 400:
        print('initialize_failed', r.text[:300]); return 2
    session_id = r.headers.get('mcp-session-id')
    if session_id: h['mcp-session-id'] = session_id
    init_payload = parse_payload(r)
    print('initialize_ok', bool(init_payload))
    note = {'jsonrpc':'2.0','method':'notifications/initialized','params':{}}
    nr = s.post(URL, headers=h, json=note, timeout=30)
    print('initialized_notification_http', nr.status_code)
    req = {'jsonrpc':'2.0','id':2,'method':'tools/list','params':{}}
    tr = s.post(URL, headers=h, json=req, timeout=30)
    print('tools_list_http', tr.status_code)
    payload = parse_payload(tr)
    tools = (payload.get('result') or {}).get('tools') or [] if isinstance(payload, dict) else []
    names = [t.get('name') for t in tools if isinstance(t, dict)]
    print('tool_count', len(names))
    print('has_find_securities', 'find_securities' in names)

if __name__ == '__main__':
    sys.exit(main())
