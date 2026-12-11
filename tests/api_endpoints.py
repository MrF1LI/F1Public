"""Offline inventory through CLI and shell. No AI, network requests, or device required."""
import json, os, subprocess, sys, tempfile
from pathlib import Path
binary=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-endpoints-') as tmp:
    home=Path(tmp);project=home/'Project';base=project/'Android/com.test';sources=base/'Decompiler/sources/com/test';sources.mkdir(parents=True)
    (base/'file.apk').write_bytes(b'fixture')
    (project/'project.json').write_text(json.dumps(dict(version=2,name='API fixture',path=str(project),created_at='2026-11-30T00:00:00Z',modified_at='2026-11-30T00:00:00Z',apks=[dict(name='app.apk',package='com.test',file='Android/com.test/file.apk',size=7)])))
    (sources/'Api.java').write_text('package com.test;\nimport retrofit2.http.*;\ninterface Api {\n @POST("v1/clients/test/example") Call test();\n @GET("/v2/api/test") Call test2();\n}\n')
    (sources/'Module.java').write_text('package com.test;\nimport retrofit2.Retrofit;\nclass Module { Object api() { return new Retrofit.Builder().baseUrl("https://api.test/mobile/").build().create(Api.class); } }')
    env=dict(os.environ,HOME=str(home),XDG_DATA_HOME=str(home/'data'))
    for key in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL']:env.pop(key,None)
    command=[binary,'--project',str(project),'--package','com.test','--json']
    def run(*args):
        result=subprocess.run([*command,*args],cwd=home,env=env,capture_output=True,text=True,timeout=15)
        assert result.returncode==0,(args,result.stdout,result.stderr)
        return json.loads(result.stdout)
    assert run('api','list')['endpoints']==[]
    assert not (base/'API').exists(), 'Listing must not create inventory files'
    found=run('api','scan');assert len(found['endpoints'])==2
    assert found['endpoints'][0]['urls']==['https://api.test/mobile/v1/clients/test/example']
    assert found['endpoints'][1]['urls']==['https://api.test/v2/api/test']
    exported=run('api','request',found['endpoints'][0]['id'],'--format','burp')
    assert exported=='POST /mobile/v1/clients/test/example HTTP/1.1\r\nHost: api.test\r\n\r\n',repr(exported)
    exported=run('api','request',found['endpoints'][1]['id'],'--format','curl')
    import shlex
    assert shlex.split(exported)==['curl','--globoff','--request','GET','--url','https://api.test/v2/api/test']
    found=run('api','add','--method','GET','--path','/manual','--notes','User finding');assert len(found['endpoints'])==3
    manual=found['endpoints'][-1];assert manual['origin']=='manual'
    assert run('api','show',found['endpoints'][0]['id'])['evidence']['quote'].startswith('@POST')
    assert len(run('api','scan')['endpoints'])==3
    session=subprocess.run([*command,'shell','-c','api list --json'],cwd=home,env=env,capture_output=True,text=True,timeout=15)
    assert session.returncode==0 and len(json.loads(session.stdout)['endpoints'])==3,(session.stdout,session.stderr)
    session=subprocess.run([*command,'shell','-c',f"api request {found['endpoints'][0]['id']} --format curl --json"],cwd=home,env=env,capture_output=True,text=True,timeout=15)
    assert session.returncode==0 and shlex.split(json.loads(session.stdout))[:4]==['curl','--globoff','--request','POST'],(session.stdout,session.stderr)
    run('api','remove',manual['id']);assert len(run('api','list')['endpoints'])==2
    first=found['endpoints'][0]
    edited=run('api','edit',first['id'],'--path','v1/test.?parameter=value','--base-url','https://api.test/verified/')
    edited_first=next(e for e in edited['endpoints'] if e['id']==first['id'])
    assert edited_first['urls']==['https://api.test/verified/v1/test.?parameter=value']
    rescanned=run('api','scan')
    assert next(e for e in rescanned['endpoints'] if e['id']==first['id'])['path']=='v1/test.?parameter=value'
    second=next(e for e in rescanned['endpoints'] if e['id']!=first['id'])
    run('api','remove',second['id']);assert len(run('api','scan')['endpoints'])==1
    exported=run('api','export');assert exported['exported']==1 and exported['skipped']==0
    har=json.loads(Path(exported['path']).read_text())
    assert har['log']['entries'][0]['request']['url']=='https://api.test/verified/v1/test.?parameter=value'
    assert har['log']['entries'][0]['response']['status']==0
    assert not (project/'AI').exists(), 'Deterministic discovery must not invoke AI'
print('API inventory CLI/shell passed: Retrofit, base bindings, source snippets, edits surviving rescans, reviewed removals, Burp HAR export and no AI/network/device access.')
