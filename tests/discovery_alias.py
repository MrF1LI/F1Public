"""Regression fixtures only. Never reads a user's APK, project or application data."""
import json,os,subprocess,sys,tempfile
from pathlib import Path
binary=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-discovery-alias-') as folder:
    home=Path(folder);project=home/'Project';base=project/'Android/com.test';sources=base/'Decompiler/sources';resources=base/'Decompiler/resources';sources.mkdir(parents=True);resources.mkdir();(base/'Static').mkdir()
    (project/'project.json').write_text(json.dumps(dict(version=2,name='Synthetic regression',path=str(project),created_at='2026-11-30T00:00:00Z',modified_at='2026-11-30T00:00:00Z',apks=[dict(name='fixture.apk',file='Android/com.test/file.apk',package='com.test',size=0)])))
    (base/'Static/app_info.json').write_text(json.dumps(dict(appIcon=None,name='Fixture',package='com.test',launcher=None,version='1',minSDK='23',targetSDK='35')))
    (base/'Static/file_info.json').write_text(json.dumps({'name':'fixture.apk','path':str(base/'file.apk'),'size':0,'MD5':'','SHA-1':'','SHA-256':''}))
    (resources/'AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><activity android:name=".Main" android:exported="false"/><activity-alias android:name=".LauncherAlias" android:targetActivity=".Main" android:exported="true"><intent-filter><action android:name="android.intent.action.MAIN"/><category android:name="android.intent.category.LAUNCHER"/></intent-filter></activity-alias></application></manifest>')
    (sources/'Service.java').write_text('package com.test;\ninterface Service {\n @POST("v1/clients/test/example") Object post();\n @GET("v2/api/test") Object get();\n}\n')
    (sources/'Constants.java').write_text('class Constants { String address="https://literal.example.test/v1/status"; }')
    env=dict(os.environ,HOME=str(home),XDG_DATA_HOME=str(home/'data'))
    for key in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL']:env.pop(key,None)
    command=[binary,'--project',str(project),'--package','com.test','--json']
    def run(*args):
        result=subprocess.run([*command,*args],cwd=home,env=env,capture_output=True,text=True,timeout=15)
        assert result.returncode==0,(args,result.stdout,result.stderr)
        return json.loads(result.stdout)
    inventory=run('api','scan');routes={(e['method'],e['path']) for e in inventory['endpoints']}
    assert ('POST','v1/clients/test/example') in routes and ('GET','v2/api/test') in routes
    assert any(e['kind']=='url-literal' and e['method']=='UNKNOWN' for e in inventory['endpoints'])
    assert run('show','app')['launcher']=='com.test.LauncherAlias'
    components=run('show','components','--type','activity-alias');assert len(components)==1 and components[0]['attributes']['targetActivity']=='com.test.Main'
    assert json.loads((base/'Static/app_info.json').read_text())['launcher']=='com.test.LauncherAlias'
    assert not (project/'AI').exists()
print('Synthetic CLI regression passed: import-free Retrofit annotations, URL candidates, activity-alias type/target, and persisted launcher fallback; no real app data accessed.')
