"""End-to-end CLI parity tests. All external tools/devices are local fixtures."""
import ast
import base64
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import zipfile

ROOT = Path(__file__).resolve().parents[1]
BINARY = str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-cli-') as directory:
    home = Path(directory)
    tools = home/'tools'
    tools.mkdir()
    calls = home/'adb-calls.jsonl'
    env = dict(os.environ, HOME=directory, XDG_DATA_HOME=str(home/'data'), NO_COLOR='1')
    for name in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL','F1_FRIDA_DEVICE']:
        env.pop(name,None)
    def executable(name, source):
        path=tools/name
        path.write_text('#!'+sys.executable+'\n'+source)
        path.chmod(0o755)
        return str(path)
    env['PATH']=str(tools)+os.pathsep+env.get('PATH','')
    executable('pbcopy','from pathlib import Path\nimport sys\nPath(__file__).parents[1].joinpath("clipboard").write_bytes(sys.stdin.buffer.read())\n')
    executable('wl-copy','from pathlib import Path\nimport sys\nPath(__file__).parents[1].joinpath("clipboard").write_bytes(sys.stdin.buffer.read())\n')
    env['F1_AAPT2']=executable('aapt2',r'''
import sys,zipfile
with zipfile.ZipFile(sys.argv[-1]) as archive:package=archive.read('package.txt').decode()
print("package: name='%s' versionCode='1' versionName='1.0'"%package)
print("sdkVersion:'23'\ntargetSdkVersion:'34'")
print("application: label='Fixture App' icon='res/drawable/icon.xml'")
print("launchable-activity: name='%s.MainActivity'"%package)
''')
    vector='<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="48dp" android:height="48dp" android:viewportWidth="48" android:viewportHeight="48"><path android:fillColor="#57dad1" android:pathData="M0,0h48v48h-48z"/></vector>'
    env['F1_JADX']=executable('jadx',r'''
from pathlib import Path
import sys,zipfile
out=Path(sys.argv[sys.argv.index('-d')+1]);apk=Path(sys.argv[-1])
with zipfile.ZipFile(apk) as archive:package=archive.read('package.txt').decode();icon=archive.read('res/drawable/icon.xml')
(out/'resources/res/drawable').mkdir(parents=True,exist_ok=True)
(out/'sources').mkdir(parents=True,exist_ok=True)
(out/'resources/res/drawable/icon.xml').write_bytes(icon)
(out/'resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="'+package+'"><uses-sdk android:minSdkVersion="23" android:targetSdkVersion="34"/><uses-permission android:name="android.permission.INTERNET"/><application android:label="Fixture App" android:icon="@drawable/icon"><activity android:name=".MainActivity" android:exported="true"><intent-filter><action android:name="android.intent.action.MAIN"/><category android:name="android.intent.category.LAUNCHER"/></intent-filter></activity><service android:name=".Worker" android:exported="false"/><service android:name=".PublicWorker" android:exported="true"/><receiver android:name=".Receiver" android:exported="true"/><provider android:name=".Provider" android:exported="true" android:authorities="'+package+'.provider;'+package+'.other"/></application></manifest>')
(out/'sources/Main.java').write_text('class Main {\n String token = "HTB{fixture}";\n void run() {}\n}\n')
(out/'sources/Helper.java').write_text('class Helper {}\n')
''')
    env['F1_ADB']=executable('adb',r'''
import os,sys,shlex,json,time
from pathlib import Path
home=Path(__file__).parents[1];args=sys.argv[1:]
with (home/'adb-calls.jsonl').open('a') as out:out.write(json.dumps(args)+'\n')
if args in (['devices'],['devices','-l']):print('List of devices attached\nfixture\tdevice');sys.exit(0)
assert args[:2]==['-s','fixture'],args
if args[2]=='logcat':
 def emit():
  for level,msg in [('D','debug'),('I','hello'),('E','error')]:print('11-20 22:00:00.123 1234 1235 '+level+' FixtureTag: '+msg,flush=True)
 emit()
 if '-d' not in args:
  while True:time.sleep(.05);emit()
 sys.exit(0)
if args[2:]==['shell','ps','-A','-o','PID,NAME']:print('PID NAME\n1234 com.one');sys.exit(0)
if 'install-create' in args:print('Success: created install session [321]');sys.exit(0)
if 'install-write' in args:(home/'received.apk').write_bytes(sys.stdin.buffer.read());print('Success: streamed');sys.exit(0)
if 'install-commit' in args:print('Success');sys.exit(0)
if 'install-abandon' in args:print('Success');sys.exit(0)
if 'am' in args or args[2:4]==['shell','content']:
 if (home/'launch-error').exists():print('[ERROR] fixture permission denied');sys.exit(0)
 print('Starting: fixture' if 'am' in args else 'Result: vnd.fixture');sys.exit(0)
assert args[2:4]==['shell','-T'],args
command=args[4]
if 'id -u' in command:print('10001' if command.startswith('run-as ') else '2000');sys.exit(0)
parts=shlex.split(command)
if parts[0]=='run-as':parts=parts[2:]
assert parts[:2]==['sh','-c'],parts
script=parts[2].replace('/data/data/com.one',str(home/'app-data'))
os.execv('/bin/sh',['sh','-c',script])
''')
    data=home/'app-data';(data/'shared_prefs').mkdir(parents=True);(data/'shared_prefs/config.xml').write_text('<map><string name="flag">HTB{device_fixture}</string></map>')
    # Reuse the bridge fixture API, never a real Frida target.
    tree=ast.parse((ROOT/'tests/memory_bridge_test.py').read_text())
    fake=next(ast.literal_eval(n.value) for n in tree.body if isinstance(n,ast.Assign) and any(isinstance(t,ast.Name) and t.id=='FAKE' for t in n.targets))
    (tools/'frida.py').write_text(fake.replace('com.example','com.one'))
    env.update(F1_FRIDA_PYTHON=sys.executable,F1_FRIDA_DEVICE='fixture',PYTHONPATH=str(tools),F1_TEST_LOG=str(home/'frida-calls'))
    apks=[]
    for package in ['com.one','com.two']:
        path=home/(package+' fixture.apk')
        with zipfile.ZipFile(path,'w') as archive:
            archive.writestr('AndroidManifest.xml','fixture')
            archive.writestr('package.txt',package)
            archive.writestr('res/drawable/icon.xml',vector)
        apks.append(path)
    def run(*args,code=0,json_output=True,cwd=None):
        argv=[BINARY,*(['--json'] if json_output else []),*map(str,args)]
        result=subprocess.run(argv,cwd=cwd or home,env=env,capture_output=True,text=True,timeout=20)
        assert result.returncode==code,(argv,result.returncode,result.stdout,result.stderr)
        if code==0 and json_output:
            try:return json.loads(result.stdout)
            except Exception:raise AssertionError((argv,result.stdout,result.stderr))
        return result
    assert 'project' in run('--help',json_output=False).stdout
    assert run('project','create','--name','FirstProject','--apk',apks[0])['name']=='FirstProject'
    project=home/'F1Projects/FirstProject'
    assert (project/'project.json').exists()
    assert run('project','list')[0]['path']==str(project.resolve())
    assert run('show','app','--field','package')=='com.one'
    assert run('show','app',cwd=project/'Android')['package']=='com.one'
    assert run('show','file')['size']==apks[0].stat().st_size
    copied=run('show','file','--field','sha256','--copy',json_output=False);assert copied.stdout==''
    assert (home/'clipboard').read_text()==run('show','file')['SHA-256']
    assert len(run('show','components','--type','activity','--exported'))==1
    assert run('show','component','.MainActivity')['intentFilters'][0]['actions']==['android.intent.action.MAIN']
    assert run('show','permission','android.permission.INTERNET')['status']=='normal'
    run('show','app','--field','bad-field',code=1)
    icon=home/'icon.png';run('show','icon','--output',icon);assert icon.read_bytes().startswith(b'\x89PNG')
    assert run('analyze','static')[0]['completed']
    assert run('decompile','run')[0]['completed']
    assert run('analyze','all')[0]['completed']
    assert any(e['path']=='sources/Main.java' for e in run('decompile','files'))
    view=run('decompile','view','sources/Main.java');assert 'HTB{fixture}' in '\n'.join(view['code'])
    run('decompile','view','../../project.json',code=1)
    empty=project/'Android/com.one/Decompiler/sources/Empty.java';empty.write_text('')
    assert run('decompile','view','sources/Empty.java')['code']==[]
    run('decompile','view','sources/Empty.java','--line','1',code=1)
    assert 'HTB{fixture}' in run('decompile','view','sources/Main.java','--number',json_output=False).stdout
    run('decompile','open','sources/Main.java','--line','2','--column','3')
    run('decompile','open','sources/Helper.java')
    assert len(run('decompile','tabs','list')['buffers'])==2
    assert run('decompile','tabs','use','sources/Main.java')['active']=='sources/Main.java'
    assert len(run('decompile','close','./sources/Helper.java')['buffers'])==1
    annotation=run('annotation','add','--file','sources/Main.java','--category','vulnerability','--start-line','2','--end-line','2','--description','Token is hardcoded')
    identity=annotation['id'];assert annotation['description']=='Token is hardcoded'
    assert run('annotation','show','--file','sources/Main.java',identity)['category']=='vulnerability'
    run('annotation','edit','--file','sources/Main.java',identity,'--description','Updated token note')
    assert run('annotation','list')['annotations'][0]['description']=='Updated token note'
    assert run('search','--','-annotations')['results'][0]['annotation_id']==identity
    assert run('search','--','-highlights token')['results'][0]['category']=='vulnerability'
    run('annotation','remove','--file','sources/Main.java',identity)
    assert run('annotation','list','--file','sources/Main.java')==[]
    assert run('annotation','undo','--file','sources/Main.java')[0]['description']=='Updated token note'
    assert len(run('search','HTB{fixture}')['results'])==1
    assert len(run('search','Main.java','--names')['results'])==1
    assert 'Installed' in run('apk','install')['message'];assert (home/'received.apk').read_bytes()==apks[0].read_bytes()
    assert 'Launched' in run('apk','launch')['message']
    run('apk','launch','--activity','.Main;id',code=1)
    for name,verb in [('MainActivity','start'),('PublicWorker','startservice'),('Receiver','broadcast')]:
        assert 'Launched' in run('apk','launch','--component','.'+name)['message']
        last=json.loads(calls.read_text().splitlines()[-1])
        assert last==['-s','fixture','shell','am',verb,'-n',"'com.one/com.one."+name+"'"],last
    assert 'Contacted provider' in run('apk','launch','--component','.Provider')['message']
    assert json.loads(calls.read_text().splitlines()[-1])==['-s','fixture','shell','content','gettype','--uri',"'content://com.one.provider'"]
    before=calls.read_text()
    run('apk','launch','--component','.Worker',code=1)
    run('apk','launch','--component','.Missing',code=1)
    run('apk','launch','--component','.Main;id',code=1)
    run('apk','launch','--component','.Receiver','--activity','.MainActivity',code=2)
    assert calls.read_text()==before,'Rejected components invoked ADB'
    (home/'launch-error').touch()
    failed=run('apk','launch','--component','.Receiver',code=1)
    assert 'fixture permission denied' in failed.stderr
    (home/'launch-error').unlink()

    assert run('apk','virustotal')['url'].startswith('https://www.virustotal.com/gui/file/')
    assert run('device','list')[0]['serial']=='fixture'
    assert run('--device','fixture','device','check')['access']=='run-as'
    assert run('device','ls')[0]['name']=='shared_prefs'
    assert 'HTB{device_fixture}' in run('device','cat','shared_prefs/config.xml')['code'][0]
    assert len(run('device','search','HTB{device_fixture}')['results'])==1
    run('device','cat','../outside',code=1)
    memory=run('memory','scan','--text','HTB{',json_output=False)
    assert 'synthetic_fixture' in memory.stdout
    memory=run('memory','scan','--text','HTB{','--json',json_output=False)
    events=[json.loads(line) for line in memory.stdout.splitlines()]
    assert any(e['kind']=='complete' for e in events)
    assert (home/'frida-calls').read_text().splitlines().count('detach')==2
    logs=run('logcat','--dump','--level','error','--filter','package:mine tag:FixtureTag',json_output=False)
    assert 'error' in logs.stdout and 'debug' not in logs.stdout
    logs=run('logcat','--count','2','--json',json_output=False)
    assert len([json.loads(line) for line in logs.stdout.splitlines()])==2
    # Interrupt a live stream and check the conventional exit status.
    stream=subprocess.Popen([BINARY,'logcat','--json'],cwd=home,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    assert json.loads(stream.stdout.readline())['tag']=='FixtureTag'
    stream.send_signal(signal.SIGINT);stdout,stderr=stream.communicate(timeout=5);assert stream.returncode==130,(stream.returncode,stderr)
    assert run('apk','add','--apk',apks[1])['apks'][1]['package']=='com.two'
    assert run('--package','com.two','show','app')['package']=='com.two'
    assert run('apk','use','com.two')['package']=='com.two'
    assert run('show','app')['package']=='com.two'
    if '\n  shell ' in run('--help',json_output=False).stdout:
        # The shell dispatches the same commands/API, with no line editor on redirected input.
        def session(*commands, code=0, variables=None):
            result=subprocess.run([BINARY,'--json','shell',*[arg for command in commands for arg in ['-c',command]]],cwd=home,env=variables or env,capture_output=True,text=True,timeout=20)
            assert result.returncode==code,(commands,result.returncode,result.stdout,result.stderr)
            values=[];text=result.stdout;decoder=json.JSONDecoder()
            while text.strip():
                value,end=decoder.raw_decode(text.lstrip());values.append(value);text=text.lstrip()[end:]
            return values,result
        values,_=session('project open FirstProject','show app','decompile tabs list','annotation list','--package com.one device ls','logcat --dump --count 1','context')
        assert values[1]['package']=='com.two' and values[-1]['project']=='FirstProject'
        values,_=session('project open FirstProject; apk use com.one; show app')
        assert values[-1]['package']=='com.one'
        values,_=session('project open FirstProject; apk use com.one; apk launch --component .Receiver')
        assert 'Launched com.one.Receiver' in values[-1]['message']
        session('project open Missing; project remove FirstProject',code=1)
        assert run('project','list')[0]['name']=='FirstProject'
        session('apk list --unknown',code=2)
        session("search 'unterminated",code=2)
        session('show app',code=1) # an unscoped shell never silently binds the last project
        (home/'My Files').mkdir()
        values,plain=session('pwd','ls','cd "My Files"','pwd','cd -','clear')
        assert values[0]==str(home.resolve()) and any(e['name']=='My Files' for e in values[1][0]['entries'])
        assert values[2]==str((home/'My Files').resolve()) and values[-1]==str(home.resolve())
        assert '\x1b' not in plain.stdout
        session('cd Missing',code=1)
        values,_=session('project open FirstProject','back','context')
        assert values[-1]['project'] is None
        inherited=dict(env,F1_PROJECT='FirstProject',F1_PACKAGE='com.one')
        values,_=session('apk use com.two','show app',variables=inherited)
        assert values[-1]['package']=='com.two'
        entered=subprocess.run([BINARY,'project','open','FirstProject','--json'],input='show app\nexit\n',cwd=home,env=env,capture_output=True,text=True,timeout=10)
        assert entered.returncode==0 and json.loads(entered.stdout)['package']=='com.two',(entered.stdout,entered.stderr)

    assert run('project','rename','FirstProject','--name','Renamed')['name']=='Renamed'
    run('project','remove','Renamed');assert project.exists() and run('project','list')==[]
    run('project','register',project);assert run('project','list')[0]['name']=='Renamed'
    assert run('project','use','Renamed')['name']=='Renamed'
    other=run('project','create','--name','Empty','--path',home/'custom')
    assert Path(other['path']).resolve()==(home/'custom/Empty').resolve()
    run('project','remove','Empty','--delete-files',code=1)
    run('project','remove','Empty','--delete-files','--yes');assert not Path(other['path']).exists()
    run('project','create','--name','Bad','--apk',home/'absent.apk',code=1);assert not (home/'F1Projects/Bad').exists()
    assert run('completions','zsh',json_output=False).stdout.startswith('#compdef')
    assert any(t['name']=='adb' and t['available'] for t in run('doctor'))
    run('unknown-command',code=2)
    assert all(args[:2]==['-s','fixture'] or args in (['devices'],['devices','-l']) for args in map(json.loads,calls.read_text().splitlines()))
    print('CLI workflows passed: projects/import/static/decompile/source/tabs/annotations/persistent undo/search/actions/ADB/install/Frida/Logcat/signals/JSON/help/completions; all tools/devices were fixtures.')
