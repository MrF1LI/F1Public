"""Dynamic CLI/shell operations against temporary projects and fake ADB/Frida."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
import tempfile
ROOT=Path(__file__).resolve().parents[1]
BINARY=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-dynamic-cli-') as directory:
    home=Path(directory);project=home/'F1Projects/Test';base=project/'Android/com.test';base.mkdir(parents=True);(base/'file.apk').write_bytes(b'fixture')
    (project/'project.json').write_text(json.dumps(dict(version=2,name='Test',path=str(project),created_at='2026-11-21T12:00:00Z',modified_at='2026-11-21T12:00:00Z',apks=[dict(name='test.apk',file='Android/com.test/file.apk',package='com.test',size=7)])))
    tools=home/'tools';tools.mkdir();adb=tools/'adb';shutil.copy(ROOT/'tests/fixtures/dynamic_adb.py',adb);adb.chmod(0o755)
    device=tools/'device.json';device.write_text(json.dumps(dict(settings={},reverse={})))
    shutil.copy(ROOT/'tests/fixtures/dynamic_frida.py',tools/'frida.py')
    bridges=tools/'frida_tools/bridges';bridges.mkdir(parents=True);(bridges.parent/'__init__.py').write_text('');(bridges/'java.js').write_text('var bridge={};')
    env=dict(os.environ,HOME=directory,XDG_DATA_HOME=str(home/'data'),F1_ADB=str(adb),F1_FRIDA_PYTHON=sys.executable,F1_FRIDA_DEVICE='fixture',F1_DYNAMIC_TRACE=str(home/'trace'),PYTHONPATH=str(tools),NO_COLOR='1')
    for name in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL']:env.pop(name,None)
    def run(*args,ok=True,parse=True):
        p=subprocess.run([BINARY,'--project',str(project),'--json',*args],env=env,cwd=home,capture_output=True,text=True,timeout=15)
        assert (p.returncode==0)==ok,(args,p.returncode,p.stdout,p.stderr)
        return json.loads(p.stdout) if parse and p.stdout else p
    assert run('dynamic','tabs','list')[0]['name']=='Global'
    run('dynamic','tabs','new','Session two');run('dynamic','tabs','new','Session three');run('dynamic','tabs','close','Session two')
    assert next(t for t in run('dynamic','tabs','list') if t['active'])['name']=='Session three'
    run('dynamic','tabs','use','Global');run('dynamic','tabs','close','Global',ok=False,parse=False)
    run('dynamic','builtin','enable','root','frida','debug');run('dynamic','builtin','disable','debug')
    assert run('dynamic','show')['builtins']==['root','frida']
    source=home/'hooks.js';source.write_text("Java.perform(function () { console.log('λ'); });")
    run('dynamic','scripts','add','hooks.js','--file',str(source));assert run('dynamic','scripts','show','hooks.js')['source']==source.read_text()
    run('dynamic','scripts','disable','hooks.js');run('dynamic','scripts','enable','hooks.js');run('dynamic','mode','spawn')
    p=run('dynamic','run','--duration','1',parse=False);events=[json.loads(s) for s in p.stdout.splitlines()]
    assert any(e['kind']=='ready' for e in events) and any(e['kind']=='output' for e in events)
    calls=[json.loads(s) for s in (home/'trace').read_text().splitlines()]
    assert any(c['kind']=='spawn' for c in calls) and calls[-1]['kind']=='detach'
    state=run('dynamic','proxy','start','--host','localhost','--port','8081');assert state['reverse_owned']
    assert json.loads(device.read_text())['settings']['http_proxy']=='127.0.0.1:8081'
    assert run('dynamic','proxy','status')['port']==8081
    run('dynamic','proxy','stop');assert json.loads(device.read_text())['settings']=={}
    run('dynamic','proxy','start','--host','https://bad',ok=False,parse=False)
    (base/'Decompiler/resources').mkdir(parents=True,exist_ok=True)
    (base/'Decompiler/resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><uses-permission android:name="android.permission.CAMERA"/><application><activity android:name=".MainActivity" android:exported="true"/></application></manifest>')
    (base/'Static').mkdir(exist_ok=True)
    (base/'Static/app_info.json').write_text(json.dumps(dict(appIcon=None,name='Test',package='com.test',launcher='.MainActivity',version='1',minSDK='23',targetSDK='35')))
    (base/'Static/file_info.json').write_text(json.dumps({'name':'test.apk','path':str(base/'file.apk'),'size':7,'MD5':'a'*32,'SHA-1':'a'*40,'SHA-256':'a'*64}))
    (base/'Static/components.json').write_text(json.dumps([dict(type='activity',name='com.test.MainActivity',isExported='Yes',exportedSource='explicit',intentFilters=[],attributes={},notes=[])]))
    (base/'Static/permissions.json').write_text('[]')
    run('dynamic','component','com.test.MainActivity')
    assert run('dynamic','show')['name']=='MainActivity'
    assert run('dynamic','methods')[0]['name']=='onCreate'
    run('dynamic','hook','onCreate')
    assert '.overload("android.os.Bundle")' in run('dynamic','scripts','show','custom.js')['source']
    run('dynamic','intent','--action','android.intent.action.VIEW','--extras','{"key":"value"}','--send')
    assert json.loads(device.read_text())['last_intent'][:3]==['shell','am','start']
    assert run('dynamic','show')['target']['intent']['action']=='android.intent.action.VIEW'
    for args,language in [(('component','com.test.MainActivity'),'xml'),(('permission','android.permission.CAMERA'),'xml'),(('code','resources/AndroidManifest.xml'),'xml'),(('script','custom.js'),'javascript')]:
        result=run('report',*args);path=Path(result['path']);assert path.parent==(project/'Report/Data').resolve();assert '```'+language in path.read_text()
    selected=run('dynamic','show')['id']
    before=len((home/'trace').read_text().splitlines())
    run('dynamic','run','--tab-id','0','--duration','1',parse=False)
    assert run('dynamic','show')['id']==selected,'Running a named tab changed the active tab'
    copied_run=[json.loads(line) for line in (home/'trace').read_text().splitlines()[before:]]
    assert any(c['kind']=='load' and c['name']=='hooks.js' for c in copied_run),copied_run
    run('dynamic','tabs','use','Global')
    # A stalled Python startup must not make a large request or Stop block forever.
    blocked=tools/'blocked-python'
    blocked.write_text('#!'+sys.executable+"\nimport os,time\nfrom pathlib import Path\nPath(__file__).with_name('blocked-pid').write_text(str(os.getpid()))\ntime.sleep(60)\n")
    blocked.chmod(0o755);source.write_text('/*'+'x'*200000+'*/')
    run('dynamic','scripts','set','hooks.js','--file',str(source))
    previous_python=env['F1_FRIDA_PYTHON'];env['F1_FRIDA_PYTHON']=str(blocked)
    started=time.monotonic();run('dynamic','run','--duration','1',parse=False)
    assert time.monotonic()-started<10,'Stop blocked on bridge stdin'
    env['F1_FRIDA_PYTHON']=previous_python
    try:os.kill(int((tools/'blocked-pid').read_text()),0)
    except ProcessLookupError:pass
    else:raise AssertionError('Stalled bridge process survived shutdown')
    # Shared command grammar and APIs also work in a noninteractive shell session.
    p=subprocess.run([BINARY,'--project',str(project),'shell'],input='dynamic tabs list\ndynamic scripts list\nexit\n',env=env,cwd=home,capture_output=True,text=True,timeout=10)
    assert p.returncode==0 and 'Global' in p.stdout and 'hooks.js' in p.stdout,(p.stdout,p.stderr)
print('Dynamic workflows: tabs, scripts, built-ins, run/output, proxy restoration and shell passed')
