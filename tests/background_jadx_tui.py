"""Real terminal input flow with fake device/Frida; restores terminal modes."""
import fcntl,json,os,pty,select,shutil,struct,subprocess,sys,tempfile,termios,time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1];binary=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-background-tui-') as directory:
    home=Path(directory);project=home/'F1Projects/Fixture';base=project/'Android/com.test'
    (base/'Static').mkdir(parents=True);(base/'Decompiler/resources').mkdir(parents=True);(base/'file.apk').write_bytes(b'fixture')
    (project/'project.json').write_text(json.dumps(dict(version=2,name='Fixture',path=str(project),created_at='2026-11-21T12:00:00Z',modified_at='2026-11-21T12:00:00Z',apks=[dict(name='test.apk',file='Android/com.test/file.apk',package='com.test',size=7)])))
    (base/'Static/app_info.json').write_text(json.dumps(dict(appIcon=None,name='Fixture',package='com.test',launcher='.Main',version='1',minSDK='23',targetSDK='35')))
    (base/'Static/file_info.json').write_text(json.dumps({'name':'test.apk','path':str(base/'file.apk'),'size':7,'MD5':'a'*32,'SHA-1':'a'*40,'SHA-256':'a'*64}))
    (base/'Decompiler/resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><activity android:name=".MainActivity" android:exported="true"><intent-filter><action android:name="android.intent.action.VIEW"/><category android:name="android.intent.category.DEFAULT"/></intent-filter></activity></application></manifest>')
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
    jadx=tools/'jadx'
    jadx.write_text('#!'+sys.executable+'\n'+r'''
import json,os,signal,subprocess,sys,time
from pathlib import Path
home=Path(__file__).parents[1];out=Path(sys.argv[sys.argv.index('-d')+1])
if not (home/'finish').exists():
 signal.signal(signal.SIGTERM,signal.SIG_IGN)
 child=subprocess.Popen([sys.executable,'-c','import signal,time;signal.signal(signal.SIGTERM,signal.SIG_IGN);time.sleep(90)'])
 with (home/'jadx-pids').open('a') as f:f.write(json.dumps([os.getpid(),child.pid])+'\n')
 while True:time.sleep(.05)
else:
 time.sleep(1)
 (out/'sources/com/test/Finished.java').write_text('class Finished {}')
''')
    jadx.chmod(0o755);env['F1_JADX']=str(jadx)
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
        wait(lambda:b'F2 logcat' in output)
        key(b'2');key(b'R');wait(lambda:(home/'jadx-pids').exists())
        key(b'1');key(b'\t');key(b'\r');key(b'\r')
        wait(lambda:(tools/'clipboard').exists() and (tools/'clipboard').read_text()=='test.apk')
        key(b'2');key(b'r');assert len((home/'jadx-pids').read_text().splitlines())==1
        key(b'q');assert proc.wait(timeout=5)==0
        assert termios.tcgetattr(slave)==before
        for pid in json.loads((home/'jadx-pids').read_text().splitlines()[0]):
            result=subprocess.run(['ps','-o','stat=','-p',str(pid)],capture_output=True,text=True)
            assert not result.stdout.strip() or result.stdout.strip().startswith('Z'),(pid,result.stdout)
        assert 'cancelled' in (base/'Decompiler/status.txt').read_text()
        # Run a second job to completion while viewing Static. It must not force
        # the application back to Decompiler or replace the active project.
        (home/'finish').touch();output.clear();responded=False
        proc=subprocess.Popen([binary],stdin=slave,stdout=slave,stderr=slave,env=env)
        wait(lambda:b'F2 logcat' in output);key(b'2');key(b'r');key(b'1')  # File Info focus is restored from the first session.
        wait(lambda:(base/'Decompiler/status.txt').read_text().strip()=='complete');drain(.5)
        (tools/'clipboard').unlink();key(b'\r');key(b'\r')
        wait(lambda:(tools/'clipboard').exists() and (tools/'clipboard').read_text()=='test.apk')
        key(b'q');assert proc.wait(timeout=5)==0
        assert termios.tcgetattr(slave)==before
    finally:
        if proc.poll() is None:proc.terminate();proc.wait(timeout=5)
        os.close(master);os.close(slave)
print('Background JADX: navigation/actions during work, duplicate prevention, wrapper/JVM cleanup, completion without page change and terminal restoration passed')
