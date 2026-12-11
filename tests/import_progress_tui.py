"""Real terminal input flow with fake device/Frida; restores terminal modes."""
import fcntl,json,os,pty,select,shutil,struct,subprocess,sys,tempfile,termios,time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1];binary=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-import-progress-') as directory:
    home=Path(directory);project=home/'F1Projects/Fixture';base=project/'Android/com.test'
    (base/'Static').mkdir(parents=True);(base/'Decompiler/resources').mkdir(parents=True);(base/'file.apk').write_bytes(b'fixture')
    (project/'project.json').write_text(json.dumps(dict(version=2,name='Fixture',path=str(project),created_at='2026-11-21T12:00:00Z',modified_at='2026-11-21T12:00:00Z',apks=[dict(name='test.apk',file='Android/com.test/file.apk',package='com.test',size=7)])))
    (base/'Static/app_info.json').write_text(json.dumps(dict(appIcon=None,name='Fixture',package='com.test',launcher='.Main',version='1',minSDK='23',targetSDK='35')))
    (base/'Static/file_info.json').write_text(json.dumps({'name':'test.apk','path':str(base/'file.apk'),'size':7,'MD5':'a'*32,'SHA-1':'a'*40,'SHA-256':'a'*64}))
    (base/'Decompiler/resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><uses-permission android:name="android.permission.CAMERA"/><application><activity android:name=".MainActivity" android:exported="true"><intent-filter><action android:name="android.intent.action.VIEW"/><category android:name="android.intent.category.DEFAULT"/></intent-filter></activity></application></manifest>')
    (base/'Decompiler/sources/com/test').mkdir(parents=True)
    (base/'Decompiler/sources/com/test/MainActivity.java').write_text('package com.test;\nclass MainActivity {}\n')
    tools=home/'tools';tools.mkdir();shutil.copy(ROOT/'tests/fixtures/dynamic_frida.py',tools/'frida.py')
    bridge=tools/'frida_tools/bridges';bridge.mkdir(parents=True);(bridge.parent/'__init__.py').write_text('');(bridge/'java.js').write_text('var bridge={};')
    adb=tools/'adb';shutil.copy(ROOT/'tests/fixtures/dynamic_adb.py',adb);adb.chmod(0o755);(tools/'device.json').write_text('{"settings":{},"reverse":{}}')
    for helper in ['pbcopy','wl-copy']:
        path=tools/helper;path.write_text('#!'+sys.executable+"\nimport sys\nfrom pathlib import Path\nPath(__file__).with_name('clipboard').write_text(sys.stdin.read())\n");path.chmod(0o755)
    env=dict(os.environ,HOME=directory,XDG_DATA_HOME=str(home/'data'),TERM='xterm-256color',TERM_PROGRAM='xterm',F1_ADB=str(adb),F1_FRIDA_PYTHON=sys.executable,F1_FRIDA_DEVICE='fixture',F1_DYNAMIC_TRACE=str(home/'trace'),PYTHONPATH=str(tools))
    env['PATH']=str(tools)+os.pathsep+env.get('PATH','')
    for name in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']:env.pop(name,None)
    master,slave=pty.openpty();fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack('HHHH',35,120,0,0));before=termios.tcgetattr(slave)
    apk=home/'fixture.apk';apk.write_bytes(b'PK\x03\x04fixture')
    aapt=tools/'aapt2';aapt.write_text('#!'+sys.executable+"\nprint(\"package: name='com.progress' versionCode='1' versionName='1'\\napplication: label='Progress'\")\n");aapt.chmod(0o755);env['F1_AAPT2']=str(aapt)
    jadx=tools/'jadx';jadx.write_text('#!'+sys.executable+'\n'+r'''
import sys,time
from pathlib import Path
out=Path(sys.argv[sys.argv.index('-d')+1]);print('progress: 10%',flush=True);time.sleep(1);print('progress: 60%',flush=True);time.sleep(1)
(out/'resources').mkdir(parents=True,exist_ok=True)
(out/'resources/AndroidManifest.xml').write_text('<manifest package="com.progress"><application/></manifest>')
''');jadx.chmod(0o755);env['F1_JADX']=str(jadx)
    proc=subprocess.Popen([binary],stdin=slave,stdout=slave,stderr=slave,env=env);output=bytearray();responded=False
    def drain(seconds=.2):
        global responded
        deadline=time.monotonic()+seconds
        while time.monotonic()<deadline:
            if select.select([master],[],[],.03)[0]:
                chunk=os.read(master,65536);output.extend(chunk)
                if not responded and b'\x1b[5n' in output:os.write(master,b'\x1b[6;16;8t\x1b[0n');responded=True
                if b'\x1b[6n' in chunk:os.write(master,b'\x1b[1;1R')
    def key(value,seconds=.2):os.write(master,value);drain(seconds)
    def paste(text):key(b'\x1b[200~'+text.encode()+b'\x1b[201~')
    def wait(predicate,seconds=8):
        deadline=time.monotonic()+seconds
        while not predicate():
            assert proc.poll() is None,'F1 exited unexpectedly'
            assert time.monotonic()<deadline,'Timed out waiting for terminal/worker state'
            drain(.08)
    def trace():
        try:return [json.loads(line) for line in (home/'trace').read_text().splitlines()]
        except (FileNotFoundError,json.JSONDecodeError):return []
    def device():
        try:return json.loads((tools/'device.json').read_text())
        except json.JSONDecodeError:return {}
    try:
        wait(lambda:b'F2 logcat' in output);key(b'p');key(b'\r');key(b'n');paste('Progress');key(b'\t');key(b'\t');key(b'\r');key(b'g');paste('/fixture.apk');key(b'\r');key(b'\x13',.4)
        wait(lambda:b'Import progress' in output)
        wait(lambda:(home/'F1Projects/Progress/project.json').exists())
        assert b'%' in output and b'JADX' in output
        drain(.5);key(b'\x03');assert proc.wait(timeout=5)==0;assert termios.tcgetattr(slave)==before
    finally:
        if proc.poll() is None:proc.terminate();proc.wait(timeout=5)
        os.close(master);os.close(slave)
print('Import progress: stage bar, JADX progress updates, project publication and terminal restoration passed')
