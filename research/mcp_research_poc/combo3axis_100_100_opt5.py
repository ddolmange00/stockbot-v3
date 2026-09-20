import sys,time,runpy,concurrent.futures as cf
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'research'/'mcp_research_poc'))
import alpaca_bigdata_combo100 as cb
import alpaca_options5_probe as op

def market_corp():
 rec=cb.records100(); syms=[x[0] for x in rec]; ids=[x[1] for x in rec]
 with cf.ThreadPoolExecutor(max_workers=2) as ex:
  fa=ex.submit(cb.alpaca,syms); fb=ex.submit(cb.bigdata,ids)
  return fa.result(),fb.result()
def options5():
 t=time.perf_counter()
 with cf.ThreadPoolExecutor(max_workers=5) as ex: rows=list(ex.map(op.chain,op.SYMS))
 return rows,time.perf_counter()-t
def main():
 t=time.perf_counter()
 with cf.ThreadPoolExecutor(max_workers=2) as ex:
  f1=ex.submit(market_corp); f2=ex.submit(options5); (a,b)=f1.result(); rows,osec=f2.result()
 total=time.perf_counter()-t
 print('MARKET_100',a); print('CORPORATE_100',b)
 print('OPTIONS_5',{'seconds':round(osec,3),'contracts':sum(x['contracts'] for x in rows),'http_ok':sum(x['http']==200 for x in rows),'symbols':len(rows)})
 print('TOTAL_WALL_SECONDS',round(total,3))
 ok=a['found']==100 and b['found']==100 and all(x['http']==200 and x['contracts']>0 for x in rows)
 print('RESULT','PASS' if ok else 'FAIL')
if __name__=='__main__':main()
