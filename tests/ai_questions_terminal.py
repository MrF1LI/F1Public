"""Real TUI question/approval/repair flow against a deterministic local Ollama fixture."""
import fcntl, json, os, pty, re, select, struct, subprocess, sys, tempfile, termios, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

BINARY = str(Path(sys.argv[1]).resolve())
class Server(ThreadingHTTPServer):
    daemon_threads = True
    def __init__(self):
        super().__init__(('127.0.0.1', 0), Handler)
        self.step = 0
        self.errors = []
class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_POST(self):
        try:
            body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            results = [json.loads(m['content']) for m in body['messages'] if m['role'] == 'tool']
            last = results[-1] if results else {}
            step = self.server.step
            self.server.step += 1
            if step == 0: name, args = 'list_pocs', {}
            elif step in [1, 3, 5]: name, args = 'read_poc', dict(notebook_id=1, offset=0, limit=20)
            elif step in [2, 6]: name, args = 'run_poc_cell', dict(notebook_id=1, cell_id=1, cell_hash=last['cell_hashes'][0]['cell_hash'])
            elif step == 4:
                name, args = 'put_poc_cell', dict(notebook_id=1, revision=last['revision'], cell_id=1, after_cell_id=None,
                    cell=dict(title='Repaired step',kind='bash',source='printf REPAIRED_BY_AI',language='bash',timeout_seconds=60,spawn=False,wait_seconds=0))
            elif step == 7:
                assert last['result']['status'] == 'succeeded' and 'REPAIRED_BY_AI' in json.dumps(last), last
                name, args = 'ask_user', dict(question='What should I report?',options=['Only outputs','Include explanation'])
            elif step == 8:
                assert 'Include explanation' in json.dumps(last), last
                name, args = 'ask_user', dict(question='What extra detail should I include?',options=[])
            elif step == 9:
                assert 'Keep it concise' in json.dumps(last), last
                name, args = None, None
            else: raise AssertionError(('unexpected model turn',step))
            if step == 3:
                assert last['repair_allowed'] is True and last['result']['status'] == 'failed', last
            self.send_response(200)
            self.send_header('Content-Type','application/x-ndjson')
            self.send_header('Connection','close')
            self.end_headers()
            message = dict(role='assistant',content='' if name else '# Verified\n\n`REPAIRED_BY_AI` was observed.')
            if name: message['tool_calls'] = [dict(function=dict(name=name,arguments=args))]
            for event in [dict(message=message,done=False),dict(message=dict(role='assistant',content=''),done=True,done_reason='stop')]:
                self.wfile.write((json.dumps(event)+'\n').encode()); self.wfile.flush()
        except Exception as error:
            self.server.errors.append(repr(error))
            try: self.send_error(500)
            except OSError: pass
server = Server()
thread = threading.Thread(target=server.serve_forever,daemon=True); thread.start()
try:
    with tempfile.TemporaryDirectory(prefix='f1-ai-questions-') as directory:
        home = Path(directory); project = home/'Project'; project.mkdir()
        (project/'project.json').write_text(json.dumps(dict(version=2,name='Questions fixture',path=str(project),created_at='2026-12-07T00:00:00Z',modified_at='2026-12-07T00:00:00Z',apks=[])))
        env = dict(os.environ, HOME=str(home), XDG_DATA_HOME=str(home/'data'), TERM='xterm-256color',TERM_PROGRAM='xterm')
        for key in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']: env.pop(key,None)
        def cli(*args):
            result = subprocess.run([BINARY,'--project',str(project),*args],env=env,cwd=home,capture_output=True,text=True,timeout=15)
            assert result.returncode == 0,(args,result.stdout,result.stderr)
            return result
        cli('poc','create','Broken PoC')
        cli('poc','cell','add','--type','bash','--title','Broken step','--source','printf SETUP_FAILED; exit 7')
        cli('ai','profile','add','Fixture','--provider','ollama','--model','fixture','--endpoint',f'http://127.0.0.1:{server.server_port}')
        cli('ai','profile','set','Fixture','--save-history','true')
        master,slave = pty.openpty(); fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack('HHHH',38,140,0,0)); before = termios.tcgetattr(slave)
        process = subprocess.Popen([BINARY,'--project',str(project)],stdin=slave,stdout=slave,stderr=slave,env=env,cwd=home)
        output = bytearray(); responded = False
        def drain(seconds=.2):
            global responded
            deadline = time.monotonic()+seconds
            while time.monotonic()<deadline:
                if select.select([master],[],[],.03)[0]:
                    try: chunk = os.read(master,65536)
                    except OSError: break
                    output.extend(chunk)
                    if not responded and b'\x1b[5n' in output: os.write(master,b'\x1b[6;16;8t\x1b[0n'); responded=True
                    if b'\x1b[6n' in chunk: os.write(master,b'\x1b[1;1R')
        def key(value,seconds=.2): os.write(master,value); drain(seconds)
        def paste(value): key(b'\x1b[200~'+value.encode()+b'\x1b[201~')
        def wait(predicate):
            for _ in range(100):
                if predicate(): return
                if process.poll() is not None: break
                drain(.1)
            raise AssertionError((server.step,server.errors,re.sub(rb'\x1b\[[0-?]*[ -/]*[@-~]',b'',bytes(output))[-4000:]))
        def book(): return json.loads((project/'PoC/notebooks.json').read_text())['notebooks'][0]
        try:
            drain(1.5); key(b'\x1b[19~'); paste('/run-poc 1 -- Repair the failed step and verify its output'); key(b'\r')
            wait(lambda: server.step >= 3 and b'AI confirmation' in output)
            assert b'type yes to run' not in output
            assert book()['cells'][0]['input']['source'].endswith('exit 7')
            key(b'\x1b[D'); key(b'\r')  # No is default; left explicitly selects Yes.
            wait(lambda: len(list((project/'PoC/Output/1').glob('*.json'))) == 1)
            drain(.4)  # The immutable failed run is saved before the repair question is posted.
            assert book()['cells'][0]['input']['source'].endswith('exit 7'), 'Code changed before repair consent'
            key(b'\x1b[D'); key(b'\r')
            wait(lambda: server.step >= 7); drain(.4)
            assert book()['cells'][0]['input']['source'] == 'printf REPAIRED_BY_AI'
            records = list((project/'PoC/Output/1').glob('*.json'))
            assert len(records) == 1, 'Saving a repair silently executed it'
            key(b'\x1b[D'); key(b'\r')
            wait(lambda: server.step >= 8); drain(.4)
            key(b'\x1b[B'); key(b'\r')
            wait(lambda: server.step >= 9); drain(.4)
            paste('Keep it concise'); key(b'\r')
            wait(lambda: server.step == 10 and any('Verified' in p.read_text() for p in (project/'AI/Conversations').glob('*.json')))
            drain(.4)
            assert not server.errors,server.errors
            records = [json.loads(p.read_text()) for p in (project/'PoC/Output/1').glob('*.json')]
            assert sorted(r['status'] for r in records) == ['failed','succeeded']
            paste('/exit'); key(b'\r'); key(b'q')
            assert process.wait(timeout=5) == 0
            assert termios.tcgetattr(slave) == before
        finally:
            if process.poll() is None: process.terminate(); process.wait(timeout=5)
            os.close(master); os.close(slave)
finally:
    server.shutdown(); server.server_close()
print('AI TUI passed: Yes/No controls, scoped repair consent, saved fixes, fresh rerun approval, selectable questions, custom answers and clean exit.')
