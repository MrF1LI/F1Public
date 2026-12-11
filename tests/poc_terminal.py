"""PoC notebooks across CLI, shell and real terminal input, using mock ADB/Frida."""
import fcntl,json,os,pty,select,shutil,signal,struct,subprocess,sys,tempfile,termios,time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
BINARY=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-poc-') as directory:
    home=Path(directory).resolve();project=home/'Project';base=project/'Android/com.test'
    (base/'Static').mkdir(parents=True);(base/'Decompiler/resources').mkdir(parents=True);(base/'Decompiler/sources').mkdir();(base/'file.apk').write_bytes(b'fixture')
    (project/'project.json').write_text(json.dumps(dict(version=2,name='PoC fixture',path=str(project),created_at='2026-11-25T00:00:00Z',modified_at='2026-11-25T00:00:00Z',apks=[dict(name='fixture.apk',file='Android/com.test/file.apk',package='com.test',size=7)])))
    (base/'Static/app_info.json').write_text(json.dumps(dict(appIcon=None,name='Fixture',package='com.test',launcher='.Main',version='1',minSDK='23',targetSDK='35')))
    (base/'Static/file_info.json').write_text(json.dumps({'name':'fixture.apk','path':str(base/'file.apk'),'size':7,'MD5':'a'*32,'SHA-1':'b'*40,'SHA-256':'c'*64}))
    (base/'Decompiler/resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><activity android:name=".Main" android:exported="true"/></application></manifest>')
    (base/'Decompiler/sources/Main.java').write_text('class Main {\n void KLOW() {}\n}\n')
    tools=home/'tools';tools.mkdir();shutil.copy(ROOT/'tests/fixtures/dynamic_frida.py',tools/'frida.py')
    bridge=tools/'frida_tools/bridges';bridge.mkdir(parents=True);(bridge.parent/'__init__.py').write_text('');(bridge/'java.js').write_text('var bridge={};')
    adb=tools/'adb';shutil.copy(ROOT/'tests/fixtures/dynamic_adb.py',adb);adb.chmod(0o755);(tools/'device.json').write_text('{"settings":{},"reverse":{}}')
    env=dict(os.environ,HOME=str(home),XDG_DATA_HOME=str(home/'data'),F1_ADB=str(adb),F1_PYTHON=sys.executable,F1_FRIDA_PYTHON=sys.executable,F1_FRIDA_DEVICE='fixture',F1_DYNAMIC_TRACE=str(home/'trace'),PYTHONPATH=str(tools),TERM='xterm-256color',TERM_PROGRAM='xterm')
    for key in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']:env.pop(key,None)
    for helper in ['pbcopy','wl-copy']:
        path=tools/helper
        path.write_text('#!'+sys.executable+"\nimport sys\nfrom pathlib import Path\nPath(__file__).with_name('clipboard').write_text(sys.stdin.read())\n")
        path.chmod(0o755)
    env['PATH']=str(tools)+os.pathsep+env.get('PATH','')
    command=[BINARY,'--project',str(project)]
    def cli(*args,code=0,parse=True):
        result=subprocess.run([*command,*args],env=env,cwd=home,capture_output=True,text=True,timeout=15)
        assert result.returncode==code,(args,result.returncode,result.stdout,result.stderr)
        return json.loads(result.stdout) if parse else result
    b=cli('poc','create','CTF reproduction','--json');assert b['notebook']['id']==1
    cli('poc','cell','manifest','.Main','--json')
    cli('poc','cell','source','sources/Main.java','--line','2','--end-line','2','--json')
    cli('poc','cell','add','--type','python','--title','Prepare state','--source',"from pathlib import Path\nPath('state.txt').write_text('HTB{fixture}')\nprint('prepared')",'--json')
    cli('poc','cell','add','--type','frida','--title','Call KLOW','--source',"Java.perform(function () { console.log('fixture'); });",'--timeout','1','--spawn','--json')
    cli('poc','cell','add','--type','adb','--title','Launch','--source','adb shell am start -n com.test/.Main','--json')
    prepared=cli('ai','run-poc','1','--prompt','Find the flag from actual outputs','--dry-run','--json')
    assert prepared['task']=='run-poc' and 'Find the flag from actual outputs' in prepared['prompt']
    assert not list((project/'PoC/Output').rglob('*.json')), 'Task preparation executed a cell'
    result=cli('poc','run','--all','--json',parse=False)
    events=[json.loads(line) for line in result.stdout.splitlines()]
    assert len([e for e in events if 'result' in e])==5
    assert [e['result']['status'] for e in events if 'result' in e]==['skipped','skipped','succeeded','succeeded','succeeded']
    assert (project/'PoC/work/1/state.txt').read_text()=='HTB{fixture}'
    trace=[json.loads(line) for line in (home/'trace').read_text().splitlines()]
    assert any(e['kind']=='load' and "console.log('fixture')" in e['source'] for e in trace)
    assert trace[-1]['kind']=='detach'
    assert json.loads((tools/'device.json').read_text())['last_intent']==['shell','am','start','-n','com.test/.Main']
    export=Path(cli('poc','export','--json')['path']);assert '<activity' in export.read_text() and 'void KLOW()' in export.read_text() and 'prepared' in export.read_text()
    session=subprocess.run([*command,'shell','-c','poc list','-c','poc show'],env=env,cwd=home,capture_output=True,text=True,timeout=10)
    assert session.returncode==0 and 'CTF reproduction' in session.stdout,(session.stdout,session.stderr)
    cli('poc','cell','add','--type','bash','--title','Exit failure','--source','exit 7','--json')
    cli('poc','run','--cell','6','--json',code=1,parse=False)
    # Real terminal notebook editing, output, cancellation, tab persistence and Settings routing.
    master,slave=pty.openpty();fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack('HHHH',38,140,0,0));before=termios.tcgetattr(slave)
    proc=subprocess.Popen(command,stdin=slave,stdout=slave,stderr=slave,env=env,cwd=home);output=bytearray();responded=False
    def drain(seconds=.15):
        global responded
        deadline=time.monotonic()+seconds
        while time.monotonic()<deadline:
            if select.select([master],[],[],.03)[0]:
                chunk=os.read(master,65536);output.extend(chunk)
                if not responded and b'\x1b[5n' in output:os.write(master,b'\x1b[6;16;8t\x1b[0n');responded=True
                if b'\x1b[6n' in chunk:os.write(master,b'\x1b[1;1R')
    def key(value,seconds=.15):os.write(master,value);drain(seconds)
    def paste(text):key(b'\x1b[200~'+text.encode()+b'\x1b[201~')
    def wait(predicate,seconds=10):
        deadline=time.monotonic()+seconds
        while not predicate():
            assert proc.poll() is None,'F1 exited unexpectedly'
            assert time.monotonic()<deadline,bytes(output[-1600:])
            drain(.08)
    def books():return json.loads((project/'PoC/notebooks.json').read_text())
    def records(book):return [json.loads(p.read_text()) for p in (project/f'PoC/Output/{book}').glob('*.json')]
    try:
        wait(lambda:b'F2 logcat' in output);key(b'7');wait(lambda:b'CTF reproduction' in output)
        key(b'\x1b[19~');paste('/run-poc -- Find the flag');key(b'\r')
        assert b'PoCs to run' in output, bytes(output[-3000:])
        key(b'\x15');paste('/exit');key(b'\r')
        assert proc.poll() is None, '/exit quit the application'
        key(b'n');paste('Second vulnerability');key(b'\r');assert books()['active']==2
        key(b'a');key(b'\x1b[B'*2);key(b'\r');paste("print('qpm123/? λ')\n");key(b'\x1b')
        assert books()['notebooks'][1]['cells'][0]['input']['source']=="print('qpm123/? λ')\n"
        key(b'\x1b[15~');wait(lambda:any(r['status']=='succeeded' for r in records(2)))
        assert any('qpm123/? λ' in e['message'] for r in records(2) for e in r['output'])
        # Output focus opens only Copy value and copies raw text, preserving the cell.
        before_copy=books()
        key(b'\t');key(b'\r');wait(lambda:b'Copy value' in output)
        key(b'\r');wait(lambda:(tools/'clipboard').exists())
        assert (tools/'clipboard').read_text()=='qpm123/? λ\n'
        assert books()==before_copy
        key(b'\t')
        # Cell controls preserve stable identities/order and require confirmation to delete.
        first_id=books()['notebooks'][1]['cells'][0]['id']
        key(b'a');key(b'\r');paste('Temporary explanation');key(b'\x1b')
        extra_id=books()['notebooks'][1]['cells'][1]['id']
        key(b'K');assert [c['id'] for c in books()['notebooks'][1]['cells']]==[extra_id,first_id]
        key(b'j');assert [c['id'] for c in books()['notebooks'][1]['cells']]==[first_id,extra_id]
        key(b'\x1b[107;2u');assert [c['id'] for c in books()['notebooks'][1]['cells']]==[extra_id,first_id]
        key(b'\x1b[106;2u');assert [c['id'] for c in books()['notebooks'][1]['cells']]==[first_id,extra_id]
        key(b'd');key(b'\r');assert len(books()['notebooks'][1]['cells'])==2
        key(b'\x1b[3~');key(b'\x1b[C');key(b'\r')
        assert [c['id'] for c in books()['notebooks'][1]['cells']]==[first_id]
        key(b'E');wait(lambda:(project/'PoC/Exports/poc-2.md').exists())
        key(b'x');key(b'\r');assert len(books()['notebooks'])==2
        key(b'!');assert books()['active']==1
        key(b'@');assert books()['active']==2
        key(b'a');key(b'\x1b[B'*5);key(b'\r');paste('sleep 30\n');key(b'\x1b');key(b'\x1b[15~');drain(.3);key(b'\x1b[17~')
        wait(lambda:any(r['status']=='cancelled' for r in records(2)))
        key(b'8');wait(lambda:b'AI profiles' in output);key(b'7');key(b'q')
        assert proc.wait(timeout=5)==0;assert termios.tcgetattr(slave)==before
        output.clear();responded=False;proc=subprocess.Popen(command,stdin=slave,stdout=slave,stderr=slave,env=env,cwd=home)
        wait(lambda:b'Second vulnerability' in output);assert books()['active']==2
        key(b'q');assert proc.wait(timeout=5)==0;assert termios.tcgetattr(slave)==before
        assert not list((project/'PoC/work/2').glob('.f1-cell-*'))
    finally:
        if proc.poll() is None:proc.terminate();proc.wait(timeout=5)
        os.close(master);os.close(slave)
print('PoC CLI/shell/TUI passed: manifest/source evidence, Python, mock Frida/ADB, ordered runs, saved output, Markdown export, names/tabs, cancellation, restart, Settings and terminal restoration.')
