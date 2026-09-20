from __future__ import annotations
import json,re
from pathlib import Path
import requests
ROOT=Path(__file__).resolve().parents[2]; ENV=ROOT/'env'/'trade.env'; URL='https://mcp.bigdata.com'
def key():
    v=re.findall(r'^BIGDATA_API_KEY=(.+)$',ENV.read_text(encoding='utf-8',errors='ignore'),re.M)
    if len(v)!=1: raise RuntimeError(f'expected 1 key, found {len(v)}')
    return v[0].strip()
def parse(r):
    if 'application/json' in r.headers.get('content-type',''): return r.json()
    xs=[]
    for x in r.text.splitlines():
        if x.startswith('data:'):
            try: xs.append(json.loads(x[5:].strip()))
            except: pass
    return xs[-1] if xs else {}
def main():
    s=requests.Session(); h={'x-api-key':key(),'Accept':'application/json, text/event-stream','Content-Type':'application/json'}
    init=s.post(URL,headers=h,json={'jsonrpc':'2.0','id':1,'method':'initialize','params':{'protocolVersion':'2025-03-26','capabilities':{},'clientInfo':{'name':'stockbot-tools','version':'0.1'}}},timeout=30)
    sid=init.headers.get('mcp-session-id'); h.update({'mcp-session-id':sid} if sid else {})
    s.post(URL,headers=h,json={'jsonrpc':'2.0','method':'notifications/initialized','params':{}},timeout=30)
    r=s.post(URL,headers=h,json={'jsonrpc':'2.0','id':2,'method':'tools/list','params':{}},timeout=30); p=parse(r)
    tools=((p.get('result') or {}).get('tools') or []); print('HTTP',r.status_code,'TOOL_COUNT',len(tools))
    for i,t in enumerate(tools,1):
        name=t.get('name',''); desc=(t.get('description') or '').replace('\n',' ')[:140]
        schema=t.get('inputSchema') or {}; props=list((schema.get('properties') or {}).keys())
        mark=' << BULK CANDIDATE' if any(x in name.lower() for x in ['portfolio','bulk','batch']) else ''
        print(f'{i:02d}. {name}{mark}'); print('    args:',props); print('    ',desc)
    out=ROOT/'research'/'mcp_research_poc'/'output'/'local_mcp_test'/'tools.json'; out.parent.mkdir(parents=True,exist_ok=True)
    out.write_text(json.dumps(tools,ensure_ascii=False,indent=2),encoding='utf-8'); print('saved',out)
    bulk=[t.get('name') for t in tools if any(x in (t.get('name') or '').lower() for x in ['portfolio','bulk','batch'])]
    print('BULK_CANDIDATES',bulk); print('RESULT','PASS' if tools else 'FAIL')
if __name__=='__main__': main()
