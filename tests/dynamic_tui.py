"""Real terminal input flow with fake device/Frida; restores terminal modes."""
import fcntl,json,os,pty,select,shlex,shutil,struct,subprocess,sys,tempfile,termios,time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1];binary=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-dynamic-tui-') as directory:
    home=Path(directory);project=home/'F1Projects/Fixture';base=project/'Android/com.test'
    (base/'Static').mkdir(parents=True);(base/'Decompiler/resources').mkdir(parents=True);(base/'file.apk').write_bytes(b'fixture')
    (project/'project.json').write_text(json.dumps(dict(version=2,name='Fixture',path=str(project),created_at='2026-11-21T12:00:00Z',modified_at='2026-11-21T12:00:00Z',apks=[dict(name='test.apk',file='Android/com.test/file.apk',package='com.test',size=7)])))
    (base/'Static/app_info.json').write_text(json.dumps(dict(appIcon=None,name='Fixture',package='com.test',launcher='.Main',version='1',minSDK='23',targetSDK='35')))
    (base/'Static/file_info.json').write_text(json.dumps({'name':'test.apk','path':str(base/'file.apk'),'size':7,'MD5':'a'*32,'SHA-1':'a'*40,'SHA-256':'a'*64}))
    (base/'Decompiler/resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><uses-permission android:name="android.permission.CAMERA"/><application><activity android:name=".MainActivity" android:exported="true"><intent-filter><action android:name="android.intent.action.VIEW"/><category android:name="android.intent.category.DEFAULT"/><data android:scheme="fixture" android:host="open"/></intent-filter></activity></application></manifest>')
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
        wait(lambda:b'F2 logcat' in output);key(b'3',.5);wait(lambda:b'Global' in output)
        # CodeShare opens from Traffic without falling through to Decompiler search.
        key(b'?');wait(lambda:b'CodeShare search' in output)
        paste('root bypass');key(b'\x1b');key(b'\t'*2) # Editor -> Output -> Traffic
        key(b'\t');key(b' ');key(b'\t');key(b'e');paste("// qpm123/? λ\n")
        key(b'\x1a');key(b'\x19');key(b'\x1b');wait(lambda:(base/'Dynamic/workspace.json').exists() and json.loads((base/'Dynamic/workspace.json').read_text())['tabs'][0]['scripts'][0]['source'].startswith('// qpm123/? λ\n')) # autosave
        state=json.loads((base/'Dynamic/workspace.json').read_text());assert state['tabs'][0]['scripts'][0]['source'].startswith('// qpm123/? λ\n')
        key(b'\x0e');paste('second.js');key(b'\r');key(b'e');paste("console.log('custom');\n");key(b'\x1b');key(b'\x13')
        # Shift+Enter opens command actions without starting scripts or modifying source.
        source_before=json.loads((base/'Dynamic/workspace.json').read_text())['tabs'][0]['scripts'][1]['source']
        key(b'\x1b[13;2u');key(b'\x1b[B');key(b'\r')
        wait(lambda:(tools/'clipboard').exists() and '--tab-id' in (tools/'clipboard').read_text())
        command=shlex.split((tools/'clipboard').read_text());assert command[-2:]==['--tab-id','0']
        assert not [c for c in trace() if c['kind']=='load']
        assert json.loads((base/'Dynamic/workspace.json').read_text())['tabs'][0]['scripts'][1]['source']==source_before
        key(b'\x1b[13;2u');key(b'\x1b[A');key(b'\r') # Add command to a new PoC
        key(b'\r');paste('Dynamic commands');key(b'\r')
        notebook=project/'PoC/notebooks.json';saved_poc=json.loads(notebook.read_text())['notebooks'][0]
        assert saved_poc['cells'][0]['input']['kind']=='bash' and '--duration 30' in saved_poc['cells'][0]['input']['source']
        # Add to PoC kept Dynamic active and preserved editor focus.
        key(b'\x1b[15~');wait(lambda:len([c for c in trace() if c['kind']=='load'])==2);drain(.3)
        key(b'\x1b[17~',.5);calls=[json.loads(line) for line in (home/'trace').read_text().splitlines()];assert calls[-1]['kind']=='detach'
        key(b'\t');key(b'\r');key(b'\r');wait(lambda:(tools/'clipboard').exists())
        assert 'console from' in (tools/'clipboard').read_text()
        key(b'\r');key(b'\x1b[B');key(b'\r') # Output > Clear
        key(b'\x1b[Z');key(b'e');key(b'\x1b[F');paste('\n')
        key(b'J');key(b'\r');key(b'.');key(b'p');key(b'e');key(b'\r');paste('(function () {});\n');key(b'\x1b');key(b'\x13')
        assert 'Java.perform(function () {});' in json.loads((base/'Dynamic/workspace.json').read_text())['tabs'][0]['scripts'][1]['source']
        key(b'\x01');key(b'\r');key(b'\x1b[B'*2);key(b'\r') # Dynamic selection > report
        wait(lambda:(project/'Report/Data').exists() and any('```javascript' in path.read_text() for path in (project/'Report/Data').glob('*.md')))
        # Nested Highlight menu, typed description, persisted mark and contextual removal.
        original_script=json.loads((base/'Dynamic/workspace.json').read_text())['tabs'][0]['scripts'][1]['source']
        key(b'\x01');key(b'\r');key(b'\x1b[C');key(b'\x1b[B'*3);key(b'\r')
        key(b'CTF function review');key(b'\r')
        marks=list((base/'Dynamic/Annotations').glob('*.json'))
        saved_marks=json.loads(marks[0].read_text())['annotations']
        assert len(saved_marks)==1 and saved_marks[0]['description']=='CTF function review',saved_marks
        assert saved_marks[0]['category']=='vulnerability'
        assert json.loads((base/'Dynamic/workspace.json').read_text())['tabs'][0]['scripts'][1]['source']==original_script
        key(b'g');key(b'v');key(b'\r');key(b'\x1b[B');key(b'\r')
        assert not json.loads(marks[0].read_text())['annotations']
        key(b'\x1b')
        key(b'n');assert proc.poll() is None # Manual tab creation is disabled
        key(b'\t');key(b'\t');key(b's');wait(lambda:device().get('settings',{}).get('http_proxy')=='127.0.0.1:8080');drain(.3)
        key(b'd');wait(lambda:device().get('settings')=={});drain(.3)
        key(b'1');key(b'\t');key(b'\t');key(b'\r');key(b'\r',.5)
        wait(lambda:b'MainActivity' in output)
        key(b'E',.5);key(b'\t');key(b'\r');key(b'\r')
        saved=json.loads((base/'Dynamic/workspace.json').read_text());component=saved['tabs'][saved['active']]
        assert component['name']=='MainActivity' and component['target']['component']['isExported']=='Yes'
        assert component['target']['intent']['uri']=='fixture://open', component['target']['intent']
        assert '.overload("android.os.Bundle")' in component['scripts'][0]['source']
        key(b'\x1b');key(b'\x1b[Z');key(b'\x1b[Z');key(b'\x1b[B'*5) # Intent send button
        before_calls=len(device().get('calls',[]))
        key(b'\x1b[13;2u');key(b'\x1b[B');key(b'\r')
        wait(lambda:'shell am start' in (tools/'clipboard').read_text())
        copied=shlex.split((tools/'clipboard').read_text())
        assert copied[1:4]==['shell','am','start'] and "'com.test/com.test.MainActivity'" in copied,copied
        assert copied[copied.index('-d')+1]=="'fixture://open'",copied
        assert len(device().get('calls',[]))==before_calls,'Copying an intent sent it'
        key(b'\x1b[13;2u');key(b'\x1b[A');key(b'\r');key(b'\r')
        saved_poc=json.loads(notebook.read_text())['notebooks'][0]
        assert saved_poc['cells'][-1]['input']['kind']=='adb' and 'android.intent.action.VIEW' in saved_poc['cells'][-1]['input']['source']
        assert len(device().get('calls',[]))==before_calls,'Adding an intent to PoC sent it'
        key(b'\r') # Still on the intent button; plain Enter sends it.
        wait(lambda:device().get('last_intent',[])[:3]==['shell','am','start']);drain(.5)
        key(b'\x1b[Z') # Component details
        key(b'\r');key(b'\r') # Dynamic details > Show in decompiler
        session=json.loads((base/'Decompiler/editor-state.json').read_text())
        assert session['active']=='sources/com/test/MainActivity.java',session
        key(b'\x01');key(b'a');key(b'\x1b[B'*2);key(b'\r') # Decompiler selection > report (before AI and Add to PoC)
        wait(lambda:any('```java\n' in path.read_text() for path in (project/'Report/Data').glob('*.md')))
        key(b'3');key(b'\r');key(b'\x1b[B');key(b'\r')
        wait(lambda:(tools/'clipboard').read_text()=='com.test.MainActivity');drain(.3)
        key(b'\r');key(b'\x1b[B');key(b'\x1b[B');key(b'\r')
        wait(lambda:(tools/'clipboard').read_text()=='com.test');drain(.3)
        key(b'1');key(b'\t');key(b'\t');key(b'\r');key(b'\x1b[B');key(b'\r') # Static > Show
        assert json.loads((base/'Decompiler/editor-state.json').read_text())['active']=='sources/com/test/MainActivity.java'
        key(b'1');key(b'\t');key(b'\t');key(b'\r');key(b'\x1b[B');key(b'\x1b[B');key(b'\r')
        wait(lambda:(tools/'clipboard').read_text()=='com.test.MainActivity');drain(.3)
        key(b'\r');key(b'\x1b[B');key(b'\x1b[B');key(b'\x1b[B');key(b'\r')
        wait(lambda:any('<activity' in path.read_text() for path in (project/'Report/Data').glob('*.md')))
        key(b'\r');key(b'\x1b[B'*4);key(b'\r') # Static exported component > Launch
        wait(lambda:device().get('last_intent')==['shell','am','start','-n',"'com.test/com.test.MainActivity'"])
        key(b'\t');key(b'\t');key(b'\r');key(b'\x1b[B');key(b'\r')
        wait(lambda:any('<uses-permission' in path.read_text() for path in (project/'Report/Data').glob('*.md')))
        key(b'3');key(b'x');wait(lambda:b'Close Dynamic tab' in output)
        assert len(json.loads((base/'Dynamic/workspace.json').read_text())['tabs'])==2
        key(b'\r') # Cancel is selected by default
        assert len(json.loads((base/'Dynamic/workspace.json').read_text())['tabs'])==2
        key(b'x');key(b'\x1b')
        key(b'x');key(b'\x1b[C');key(b'\r')
        wait(lambda:len(json.loads((base/'Dynamic/workspace.json').read_text())['tabs'])==1)
        key(b'!')
        # F5 can run from Traffic too; exit must detach without another F6.
        key(b'\x1b[15~',.8);key(b'q',.5);assert proc.wait(timeout=8)==0
        assert termios.tcgetattr(slave)==before
        assert [json.loads(s) for s in (home/'trace').read_text().splitlines()][-1]['kind']=='detach'
        state=json.loads((base/'Dynamic/workspace.json').read_text());assert len(state['tabs'])==1 and len(state['tabs'][0]['scripts'])==2
    finally:
        if proc.poll() is None:proc.terminate();proc.wait(timeout=8)
        os.close(master);os.close(slave)
print('Dynamic TUI: pane focus, literal/Unicode editing, undo/redo, scripts, Frida output/stop/exit, proxy and terminal restoration passed')
