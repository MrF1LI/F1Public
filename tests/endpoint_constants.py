"""Constant-density regression using temporary synthetic code only; optional comparison to old f1."""
import json,os,subprocess,sys,tempfile
from pathlib import Path
binary=str(Path(sys.argv[1]).resolve());old=str(Path(sys.argv[2]).resolve()) if len(sys.argv)>2 else None
with tempfile.TemporaryDirectory(prefix='f1-endpoint-constants-') as directory:
    home=Path(directory);project=home/'Project';base=project/'Android/com.test';sources=base/'Decompiler/sources';sources.mkdir(parents=True)
    (project/'project.json').write_text(json.dumps(dict(version=2,name='Synthetic density',path=str(project),created_at='2026-11-30T00:00:00Z',modified_at='2026-11-30T00:00:00Z',apks=[dict(name='fixture.apk',file='Android/com.test/file.apk',package='com.test',size=0)])))
    noise=sources/'noise';noise.mkdir()
    # 150,000 unrelated assignments, each with five concatenated literals: old token index >128 MiB.
    chunk='unused-padding-0123456789abcdefghijklmnopqrstuvwxyz-ABCDEFGHIJK'
    fields=''.join(f' public static final String UNUSED_{i} = '+ ' + '.join([json.dumps(chunk)]*5)+';\n' for i in range(1000))
    for i in range(150):(noise/f'Noise{i}.java').write_text(f'package noise;\nclass Noise{i} {{\n'+fields+'}\n')
    (sources/'Api.java').write_text('package com.test;\nimport retrofit2.http.*;\ninterface Api {\n @GET("v1/direct") Object direct();\n @POST(Paths.ROUTE) Object send();\n @GET(Missing.ROUTE) Object unknown();\n}\n')
    (sources/'Paths.java').write_text('package com.test;\nclass Paths { static final String ROUTE = "v1/" + "send"; }\n')
    (sources/'Module.java').write_text('package com.test;\nimport retrofit2.Retrofit;\nclass Module { Object api() { return new Retrofit.Builder().baseUrl(Config.BASE).build().create(Api.class); } }\n')
    (sources/'Config.java').write_text('package com.test;\nclass Config { static final String HOST="https://fixture.test/"; static final String BASE=HOST+"api/"; }\n')
    env=dict(os.environ,HOME=str(home),XDG_DATA_HOME=str(home/'data'))
    for key in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL']:env.pop(key,None)
    args=['--project',str(project),'--package','com.test','api','scan','--json']
    if old:
        before=subprocess.run([old,*args],env=env,cwd=home,capture_output=True,text=True,timeout=180)
        assert before.returncode!=0 and 'API string-constant index exceeds 128 MiB' in before.stderr,(before.stdout[-2000:],before.stderr)
        assert not (base/'API/endpoints.json').exists()
        print('Reproduced the exact 128 MiB failure with the previous executable on synthetic data.')
    result=subprocess.run([binary,*args],env=env,cwd=home,capture_output=True,text=True,timeout=180)
    assert result.returncode==0,(result.stdout[-2000:],result.stderr)
    data=json.loads(result.stdout);assert data['files_scanned']==154
    routes={(e['method'],e['path']):e for e in data['endpoints']}
    assert routes[('GET','v1/direct')]['urls']==['https://fixture.test/api/v1/direct']
    assert routes[('POST','v1/send')]['urls']==['https://fixture.test/api/v1/send']
    assert ('GET','<unresolved: Missing.ROUTE>') in routes and data['enrichment_incomplete']
    assert (base/'API/endpoints.json').is_file() and not (project/'AI').exists()
print('Constant-density regression passed: 150,000 unrelated assignments, direct paths, requested cross-file constants, preserved unresolved findings, saved inventory; no real application data accessed.')
