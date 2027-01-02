import json,os,shutil,subprocess,tempfile,time
from pathlib import Path
root=Path(os.environ['JBOTCI_MCP_REAL_DATA']); source=root/'model/index';bin=os.environ['JBOTCI_MCP_TEST_CLI']; model=root/'model/models';results=[]
for corpus,tool,query,other,otherquery in [('vlacku-en','vlacku','movement','cukta','relative clause'),('cukta-cll','cukta','relative clause','vlacku','movement')]:
 for kind in ('stale','items-missing'):
  with tempfile.TemporaryDirectory(prefix='r5-',dir=root) as td:
   index=Path(td)/'index';shutil.copytree(source,index,copy_function=os.link)
   catpath=index/'v1/catalog.json';cat=json.loads(catpath.read_text()); rec=cat['models'][0];manifest=index/'v1'/rec['manifest_url']; pack=manifest.parent; m=json.loads(manifest.read_text());c=next(x for x in m['corpora'] if x['corpus_id']==corpus)
   if kind=='stale':
    old=c['fingerprint'][:12]; c['fingerprint']='0'*64; oldid=m['pack_id']; parts=oldid.split('-');parts[-2 if corpus=='vlacku-en' else -1]='0'*12;newid='-'.join(parts);newpack=pack.parent/newid;pack.rename(newpack);pack=newpack;manifest=pack/'manifest.json';m['pack_id']=newid;rec['latest_pack_id']=newid;rec['manifest_url']=rec['manifest_url'].replace(oldid,newid)
    for path,data in [(manifest,m),(catpath,cat)]:
     temp=path.with_suffix('.replacement');temp.write_text(json.dumps(data));os.replace(temp,path)
   else: (pack/c['items_url']).unlink()
   env=os.environ.copy();env.update(JBOTCI_EMBEDDING_INDEX_DIR=str(index),JBOTCI_EMBEDDING_MODEL_DIR=str(model));p=subprocess.Popen([bin,'mcp'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,env=env)
   def call(o):
    p.stdin.write(json.dumps(o)+'\n');p.stdin.flush();return json.loads(p.stdout.readline())
   call({'jsonrpc':'2.0','id':0,'method':'initialize'});p.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');p.stdin.flush()
   a=call({'jsonrpc':'2.0','id':1,'method':'tools/call','params':{'name':tool,'arguments':{'mode':'meaning','query':query}}});b=call({'jsonrpc':'2.0','id':2,'method':'tools/call','params':{'name':other,'arguments':{'mode':'meaning','query':otherquery}}})
   p.stdin.close();p.stdin=None;_,stderr=p.communicate(timeout=120);raw=subprocess.run([bin,'--color=never',tool,query],env=env,capture_output=True,text=True,timeout=120)
   text=a['result']['content'][0]['text']; sibling=b['result'];assert a['result'].get('isError') and 'jbotci setup --embedding' in text,(corpus,kind,a);assert str(index) not in text and 'fingerprint' not in text,(corpus,kind,text);assert not sibling.get('isError',False),(corpus,kind,b);assert not stderr
   results.append({'corpus':corpus,'damage':kind,'mcp':text,'sibling':other,'sibling_ok':True,'cli_stderr':raw.stderr,'cli_exit':raw.returncode});print(corpus,kind,'PASS sibling',other,flush=True)
(root/'r5-real-files.json').write_text(json.dumps(results,indent=2,ensure_ascii=False)+'\n')
