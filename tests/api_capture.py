"""Capture end-to-end through a fake Frida device; never reads user applications or opens a network socket."""
import base64,json,os,shutil,subprocess,sys,tempfile
from pathlib import Path
binary=str(Path(sys.argv[1]).resolve());root=Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory(prefix='f1-api-capture-') as temp:
    home=Path(temp);project=home/'Project';base=project/'Android/com.test';sources=base/'Decompiler/sources';sources.mkdir(parents=True)
    (base/'file.apk').write_bytes(b'fixture')
    (project/'project.json').write_text(json.dumps(dict(version=2,name='Capture fixture',path=str(project),created_at='2026-12-01T00:00:00Z',modified_at='2026-12-01T00:00:00Z',apks=[dict(name='file.apk',package='com.test',file='Android/com.test/file.apk',size=7)])))
    (sources/'Api.java').write_text('interface Api {\n @a("v1/orders.") Call orders();\n @GET("v1/users/{id}") Call users();\n}\n')
    shutil.copy(root/'tests/fixtures/dynamic_frida.py',home/'frida.py')
    tools=home/'frida_tools';(tools/'bridges').mkdir(parents=True);(tools/'__init__.py').write_text('');(tools/'bridges/java.js').write_text('var bridge={};')
    body='{"secret":"fixture-body", "padding":"'+'x'*24000+'"}'
    def flow(method,url,body=''):
        return dict(method=method,url=url,headers=[['Authorization','Bearer fixture-token'],['Content-Type','application/json']],body_base64=base64.b64encode(body.encode()).decode(),body_complete=True,source='Fake Frida HTTP client')
    observed=[flow('POST','https://api.test/mobile/v1/orders.?parameter=value',body),flow('GET','https://api.test/mobile/v1/users/42'),flow('PATCH','https://api.test/device/new','{"enabled":true}')]
    fixture=home/'observations.json';fixture.write_text(json.dumps(observed));trace=home/'trace.jsonl'
    env=dict(os.environ,HOME=str(home),XDG_DATA_HOME=str(home/'data'),PYTHONPATH=str(home),F1_FRIDA_PYTHON=sys.executable,F1_FRIDA_DEVICE='fixture',F1_DYNAMIC_TRACE=str(trace),F1_CAPTURE_FIXTURE=str(fixture))
    for key in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL']:env.pop(key,None)
    command=[binary,'--project',str(project),'--package','com.test','--json']
    def run(*args):
        result=subprocess.run([*command,*args],cwd=home,env=env,capture_output=True,text=True,timeout=20)
        assert result.returncode==0,(args,result.stdout[-4000:],result.stderr)
        return json.loads(result.stdout)
    initial=run('api','scan');assert len(initial['endpoints'])==2
    proc=subprocess.run([*command,'api','capture','--duration','1'],cwd=home,env=env,capture_output=True,text=True,timeout=20)
    assert proc.returncode==0,(proc.stdout,proc.stderr)
    events=[json.loads(line) for line in proc.stdout.splitlines()];assert any(e['report']['received']==3 for e in events)
    data=run('api','list');assert len(data['endpoints'])==3,data
    orders=next(e for e in data['endpoints'] if e['path']=='v1/orders.')
    assert orders['method']=='POST' and orders['base_urls']==['https://api.test/mobile/']
    users=next(e for e in data['endpoints'] if e['path']=='v1/users/{id}')
    assert users['base_urls']==['https://api.test/mobile/']
    raw=run('api','request',orders['id'],'--format','burp')
    assert raw.startswith('POST /mobile/v1/orders.?parameter=value HTTP/1.1\r\n')
    assert 'Authorization: Bearer fixture-token' in raw and raw.endswith(body)
    assert 'fixture-token' not in (base/'API/endpoints.json').read_text()
    assert len(list((base/'API/Requests').glob('*.json')))==3
    rescanned=run('api','scan');assert len(rescanned['endpoints'])==3
    assert run('api','request',orders['id'],'--format','burp').endswith(body)
    exported=run('api','export');har=json.loads(Path(exported['path']).read_text())
    entry=next(e for e in har['log']['entries'] if e['request']['method']=='POST')
    assert entry['request']['postData']['text']==body and entry['_f1Template'] is False
    # Proxy HAR import follows the same matching/persistence API and keeps HTTP/2 authority/cookies.
    imported=home/'proxy.har';imported.write_text(json.dumps({'log':{'entries':[{'request':{'method':'DELETE','url':'https://api.test/proxy/only','headers':[{'name':':authority','value':'api.test'}],'cookies':[{'name':'session','value':'fixture'}],'bodySize':0}}]}}))
    result=run('api','import-har',str(imported));assert result['added']==1
    proxy=next(e for e in run('api','list')['endpoints'] if e['method']=='DELETE')
    assert 'Cookie: session=fixture' in run('api','request',proxy['id'],'--format','burp')
    calls=[json.loads(line) for line in trace.read_text().splitlines()]
    assert any(c['kind']=='unload' for c in calls) and any(c['kind']=='detach' for c in calls)
    assert not (project/'AI').exists()
print('API capture passed: mock Frida lifecycle, full typed bodies >16 KiB, method/base matching, new endpoints, persisted replay, rescans, captured HAR export and proxy HAR import; no real app/device/network access.')
