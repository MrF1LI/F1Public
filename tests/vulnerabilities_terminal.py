"""Source-backed vulnerability scans through a fake model, CLI/shell and real TUI."""
import json, os, subprocess, sys, tempfile, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent/'fixtures'))
from terminal import Terminal
binary=str(Path(sys.argv[1]).resolve())
class Handler(BaseHTTPRequestHandler):
    def log_message(self,*_):pass
    def do_POST(self):
        try:
            body=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            tools={t['function']['name'] for t in body['tools']}
            assert {'save_vulnerability','read_file','record_scan_coverage','run_poc_cell'}<=tools
            results=[json.loads(m['content']) for m in body['messages'] if m['role']=='tool']
            step=self.server.step;self.server.step+=1
            if step==0:name,args='read_file',dict(package=None,file='sources/Main.java',start_line=1,end_line=3)
            elif step in (1,2):
                source=results[0];name='save_vulnerability';args=dict(package=None,file='sources/Main.java',source_hash=source['source_hash'],quote=' String query = input;',name='Fixture medium issue' if step==1 else 'Fixture critical issue',severity='medium' if step==1 else 'critical',cvss_score=5.3 if step==1 else 9.8,cvss_vector='CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:L/I:N/A:N' if step==1 else 'CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H',description='## Impact\n\n**Synthetic fixture**; not a real vulnerability judgment.\n\n- Validate prerequisites.\n- Fix unsafe input handling.')
            elif step==3:
                assert all(result.get('saved') for result in results[1:]),results
                name,args='record_scan_coverage',dict(package=None,coverage='Reviewed Main.java only. Dependencies/native code and runtime behavior remain unreviewed.',missing_tools=[dict(name='Native disassembler',reason='Needed to inspect a JNI implementation')])
            elif step==4:name,args=None,None
            else:raise AssertionError(('unexpected turn',step))
            self.send_response(200);self.send_header('Content-Type','application/x-ndjson');self.send_header('Connection','close');self.end_headers()
            message=dict(role='assistant',content='' if name else 'Saved two fixture findings; review coverage is partial.')
            if name:message['tool_calls']=[dict(function=dict(name=name,arguments=args))]
            for event in [dict(message=message,done=False),dict(message=dict(role='assistant',content=''),done=True,done_reason='stop')]:self.wfile.write((json.dumps(event)+'\n').encode());self.wfile.flush()
        except Exception as error:
            self.server.errors.append(repr(error))
            try:self.send_error(500)
            except OSError:pass
server=ThreadingHTTPServer(('127.0.0.1',0),Handler);server.daemon_threads=True;server.step=0;server.errors=[]
threading.Thread(target=server.serve_forever,daemon=True).start()
try:
    with tempfile.TemporaryDirectory(prefix='f1-vulnerabilities-terminal-') as directory:
        home=Path(directory);project=home/'Project';base=project/'Android/com.test'
        (base/'Static').mkdir(parents=True);(base/'Decompiler/sources').mkdir(parents=True);(base/'Decompiler/resources').mkdir();(base/'file.apk').write_bytes(b'fixture')
        (base/'Decompiler/sources/Main.java').write_text('class Main {\n String query = input;\n}\n')
        (base/'Decompiler/resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><application/></manifest>')
        (project/'project.json').write_text(json.dumps(dict(version=2,name='Scan fixture',path=str(project),created_at='2026-12-08T00:00:00Z',modified_at='2026-12-08T00:00:00Z',apks=[dict(name='test.apk',file='Android/com.test/file.apk',size=7,package='com.test')])))
        (base/'Static/app_info.json').write_text(json.dumps(dict(appIcon=None,name='Fixture',package='com.test',launcher=None,version='1',minSDK='23',targetSDK='35')))
        (base/'Static/file_info.json').write_text(json.dumps(dict(name='test.apk',path=str(base/'file.apk'),size=7,MD5='a'*32,**{'SHA-1':'a'*40,'SHA-256':'a'*64})))
        env=dict(os.environ,HOME=directory,XDG_DATA_HOME=str(home/'data'),TERM='xterm-256color',TERM_PROGRAM='xterm')
        for key in ['F1_PROJECT','F1_PACKAGE','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']:env.pop(key,None)
        def cli(*args):
            result=subprocess.run([binary,'--project',str(project),*map(str,args)],env=env,cwd=home,capture_output=True,text=True,timeout=20)
            assert result.returncode==0,(args,result.stdout,result.stderr,server.errors)
            return result.stdout
        cli('ai','profile','add','Fixture','--provider','ollama','--model','fixture','--endpoint',f'http://127.0.0.1:{server.server_port}','--auth','none','--save-history','true')
        prepared=json.loads(cli('ai','scan','--dry-run','--json'));assert prepared['task']=='scan-vulnerabilities' and server.step==0
        output=cli('vuln','scan','--json');events=[json.loads(line) for line in output.splitlines()]
        answer=''.join(e.get('delta','') for e in events)
        assert 'Missing Tools / Functionality' in answer and 'Native disassembler' in answer and server.step==5 and not server.errors,(answer,server.errors)
        findings=json.loads(cli('vulnerability','list','--json'));assert [f['severity'] for f in findings]==['critical','medium']
        shell=json.loads(cli('shell','-c','vulnerability list --json'));assert shell==findings
        report=json.loads(cli('vuln','report','--json'));assert report['files_read']==1 and report['findings_saved']==2 and 'not exhaustive' in report['status']
        history=list((project/'AI/Conversations').glob('*.json'));assert len(history)==1 and 'Missing Tools / Functionality' in history[0].read_text()
        server.step=0
        terminal=Terminal([binary,'--project',str(project)],env,home)
        try:
            terminal.wait(lambda:b'Application Info' in terminal.output)
            terminal.key(b'\r');terminal.wait(lambda:b'Scan for' in terminal.output and b'vulnerabilities' in terminal.output)
            terminal.key(b'\x1b[B');terminal.key(b'\r')
            terminal.wait(lambda:server.step==5);terminal.drain(.5)
            assert not server.errors,server.errors
            terminal.key(b'\x1b[19~');terminal.key(b'6')
            terminal.wait(lambda:b'Fixture critical issue' in terminal.output)
            terminal.key(b'\r');terminal.wait(lambda:b'Main.java' in terminal.output)
            terminal.key(b'6');terminal.key(b'/');terminal.text('medium');terminal.key(b'\r')
            terminal.key(b'\t');terminal.key(b'1');terminal.key(b'6')
            terminal.key(b'q');terminal.finish()
        finally:terminal.close()
        assert len(json.loads((base/'Vulnerabilities/findings.json').read_text())['findings'])==2,'Scans must be duplicate-safe'
finally:server.shutdown();server.server_close()
print('Vulnerability CLI/shell/TUI: exact source evidence, CVSS, persisted severity order, Markdown coverage, Name action, source jump and terminal restoration passed.')
