"""Local HTTP integration fixtures; never uses a real provider, key, or device."""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
sys.path.insert(0,str(Path(__file__).parent/'fixtures'))
from ai_provider import Server
binary=str(Path(sys.argv[1]).resolve())
server=Server();threading.Thread(target=server.serve_forever,daemon=True).start()
with tempfile.TemporaryDirectory(prefix='f1-ai-analysis-') as directory:
    home=Path(directory);project=home/'F1Projects/Fixture';base=project/'Android/com.test'
    (base/'Static').mkdir(parents=True);(base/'Decompiler/sources/com/test').mkdir(parents=True);(base/'Decompiler/resources').mkdir()
    (base/'file.apk').write_bytes(b'fixture')
    (project/'project.json').write_text(json.dumps(dict(version=2,name='Fixture',path=str(project),created_at='2026-11-21T12:00:00Z',modified_at='2026-11-21T12:00:00Z',apks=[dict(name='test.apk',file='Android/com.test/file.apk',size=7,package='com.test')])))
    (base/'Static/app_info.json').write_text(json.dumps(dict(appIcon=None,name='Fixture',package='com.test',launcher='.Main',version='1',minSDK='23',targetSDK='35')))
    (base/'Static/file_info.json').write_text(json.dumps({'name':'test.apk','path':str(base/'file.apk'),'size':7,'MD5':'a'*32,'SHA-1':'a'*40,'SHA-256':'a'*64}))
    (base/'Decompiler/sources/com/test/Main.java').write_text('class Main {\n String token = "evidence";\n}\n')
    (base/'Decompiler/resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application><activity android:name=".Main" android:exported="true"/></application></manifest>')
    env=dict(os.environ,HOME=directory,XDG_DATA_HOME=str(home/'data'),TERM='xterm-256color',TERM_PROGRAM='xterm',NO_COLOR='1',F1_FIXTURE_AI_KEY='fixture-header-secret')
    for key in ['F1_PROJECT','F1_PACKAGE','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']:env.pop(key,None)
    def run(*args,code=0):
        result=subprocess.run([binary,*map(str,args)],env=env,cwd=home,capture_output=True,text=True,timeout=15)
        assert result.returncode==code,(args,result.returncode,result.stdout,result.stderr,server.errors)
        assert env['F1_FIXTURE_AI_KEY'] not in result.stdout+result.stderr
        return result
    def events(*args,code=0):
        result=run('--json',*args,code=code)
        return [json.loads(line) for line in result.stdout.splitlines()]
    def snapshot():return {str(p.relative_to(project)):hashlib.sha256(p.read_bytes()).hexdigest() for p in project.rglob('*') if p.is_file()}
    initial=snapshot()
    for kind,provider in [('openai','openai'),('anthropic','anthropic'),('compatible','openai-compatible'),('ollama','ollama')]:
        run('ai','profile','add',kind,'--provider',provider,'--model','tools','--endpoint',f'http://127.0.0.1:{server.server_port}/{kind}','--env-var','F1_FIXTURE_AI_KEY')
        output=events('--project',str(project),'ai','ask','Review this application','--profile',kind)
        assert sum(e.get('type')=='tool' and e.get('status')=='complete' for e in output)==7,(kind,output,server.errors)
        answer=''.join(e.get('delta','') for e in output)
        assert 'café 🔎' in answer and 'private-fixture' not in answer
        assert snapshot()==initial,(kind,set(snapshot())-set(initial))
        assert not server.errors,server.errors
    # Exact selection ranges and context-only models share the same runtime.
    run('ai','profile','set','openai','--model','no-tools')
    output=events('--project',str(project),'ai','analyze','sources/com/test/Main.java','--start-line','2','--end-line','2','--profile','openai','--no-tools')
    body=server.calls[-1][1];selected=json.loads(body['input'][-1]['content'])['selection']
    assert selected['code']==' String token = "evidence";' and selected['start']['line']==1
    assert 'tools' not in body
    for model in ['scope','unknown']:
        run('ai','profile','set','openai','--model',model)
        output=events('--project',str(project),'ai','ask','Check boundaries','--profile','openai')
        assert any(e.get('type')=='tool' and e.get('status')=='error' for e in output),output
        assert snapshot()==initial
    for model in ['http-error','redirect','truncated']:
        run('ai','profile','set','openai','--model',model)
        output=events('--project',str(project),'ai','ask','Check errors','--profile','openai',code=1)
        assert output[-1]['type']=='error',output
    # Bounded tool budgets and wall-clock timeouts fail clearly.
    run('ai','profile','set','openai','--model','tools','--max-tool-calls','1')
    output=events('--project',str(project),'ai','ask','Inspect','--profile','openai',code=1)
    assert 'limit' in output[-1]['message']
    run('ai','profile','set','openai','--model','stall','--max-tool-calls','24','--timeout-seconds','1')
    start=time.monotonic();output=events('--project',str(project),'ai','ask','Timeout','--profile','openai',code=1)
    assert time.monotonic()-start<3 and 'timeout' in output[-1]['message']
    run('ai','profile','set','openai','--model','slow','--timeout-seconds','120')
    proc=subprocess.Popen([binary,'--json','--project',str(project),'ai','ask','Cancel me','--profile','openai'],env=env,cwd=home,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    received=[]
    while True:
        line=proc.stdout.readline();assert line,(proc.poll(),server.errors);event=json.loads(line);received.append(event)
        if event['type']=='text':break
    assert proc.poll() is None,'Answer was buffered instead of streamed'
    start=time.monotonic();proc.send_signal(signal.SIGINT);out,err=proc.communicate(timeout=3)
    assert proc.returncode==130 and time.monotonic()-start<2,(proc.returncode,out,err)
    # A command-shell request and a multi-turn AI chat use the same API and preserve context.
    run('ai','profile','set','openai','--model','no-tools');run('ai','profile','use','openai')
    run('shell','-c',f'project open "{project}"','-c','ai ask "Inspect" --no-tools')
    result=subprocess.run([binary,'--project',str(project),'ai','chat','--no-tools'],input='First\nSecond\n/exit\n',env=env,cwd=home,capture_output=True,text=True,timeout=10)
    assert result.returncode==0,(result.stdout,result.stderr)
    assert len(server.calls[-1][1]['input'])>=3
    # Optional history is separate from reports and annotations; it never contains credentials.
    run('ai','profile','set','openai','--save-history','true')
    run('--project',str(project),'ai','ask','Save this conversation','--no-tools')
    history=list((project/'AI/Conversations').glob('*.json'));assert len(history)==1
    assert 'fixture-header-secret' not in history[0].read_text()
    run('ai','profile','set','openai','--save-history','false','--model','tools')
    run('ai','profile','set','compatible','--model','no-tools')

    master,slave=pty.openpty();fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack('HHHH',35,120,0,0));before=termios.tcgetattr(slave)
    proc=subprocess.Popen([binary,'--project',str(project)],stdin=slave,stdout=slave,stderr=slave,env=env,cwd=home)
    output=bytearray();responded=False
    def drain(seconds=.2):
        global responded
        deadline=time.monotonic()+seconds
        while time.monotonic()<deadline:
            if select.select([master],[],[],.03)[0]:
                try:chunk=os.read(master,65536)
                except OSError:break
                output.extend(chunk)
                if not responded and b'\x1b[5n' in output:os.write(master,b'\x1b[6;16;8t\x1b[0n');responded=True
    def key(value,seconds=.15):os.write(master,value);drain(seconds)
    def wait(predicate):
        for _ in range(80):
            if predicate():return
            drain(.1)
        raise AssertionError((bytes(output[-4000:]),server.errors))
    try:
        drain(1.8);key(b'\x1b[19~');assert b'AI' in output
        key(b'\x1b[200~Explain permissions\x1b[201~');key(b'\r');wait(lambda:b'Answer complete' in output)
        assert b'caf\xc3\xa9' in output
        key(b'\x1b[19~');key(b'2');key(b'\t');key(b'\x01');key(b'\r');key(b'\x1b[A');key(b'\r');key(b'\r')
        wait(lambda:len(server.calls)>0 and any(json.loads(m.get('content','{}')).get('selection') for m in server.calls[-1][1].get('input',[]) if m.get('role')=='user' and isinstance(m.get('content'),str)))
        # Slash commands are local, and configured model choice reaches the shared runtime.
        key(b'\x1b[19~')  # hide the panel opened by selection analysis
        key(b'\x1b[19~')  # return focus to its prompt
        key(b'\x15');key(b'\x1b[200~/help\x1b[201~');count=len(server.calls);key(b'\r')
        assert len(server.calls)==count
        key(b'\x15');key(b'\x1b[200~/models\x1b[201~');key(b'\r')
        assert b'Configured models' in output
        key(b'\x15');key(b'\x1b[200~/model compatible\x1b[201~');key(b'\r')
        key(b'\x15');key(b'\x1b[200~/tools\x1b[201~');key(b'\r')
        count=len(server.calls)
        key(b"\x1b[200~/analyze sources/com/test/Main.java -- Explain method's input\x1b[201~");key(b'\r')
        wait(lambda:len(server.calls)>count);drain(1)
        path,body,_=server.calls[-1]
        assert path.startswith('/compatible/') and body['model']=='no-tools',(path,body)
        assert 'Explain method' in json.dumps(body) and 'selection' in json.dumps(body)
        key(b'\x1b[19~');key(b'q',.3);assert proc.wait(timeout=5)==0
        assert termios.tcgetattr(slave)==before
    finally:
        if proc.poll() is None:proc.terminate();proc.wait(timeout=8)
        os.close(master);os.close(slave)
    assert not server.errors,server.errors
server.shutdown()
print('AI analysis: four streaming adapters, all read tools, scope/unknown-tool rejection, no hidden writes, selected code, cancellation/timeouts, CLI/shell/chat/TUI, and optional history passed')
