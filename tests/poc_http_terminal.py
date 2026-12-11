"""End-to-end HTTP notebooks and AI consent with a local fake model/target only."""
import fcntl,json,os,pty,select,struct,subprocess,sys,tempfile,termios,threading,time
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from pathlib import Path
binary=str(Path(sys.argv[1]).resolve())
class Server(ThreadingHTTPServer):
    daemon_threads=True
    def __init__(self):super().__init__(('127.0.0.1',0),Handler);self.hits=0;self.step=0;self.errors=[]
class Handler(BaseHTTPRequestHandler):
    def log_message(self,*_):pass
    def do_GET(self):
        assert self.path=='/probe?value=baseline',self.path
        self.server.hits+=1
        body=b'{"observed":"poc-http-response"}'
        self.send_response(200);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)
    def do_POST(self):
        try:
            body=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            results=[json.loads(m['content']) for m in body['messages'] if m['role']=='tool'];last=results[-1] if results else {}
            step=self.server.step;self.server.step+=1
            if step==0:name,args='list_pocs',{}
            elif step==1:name,args='read_poc',dict(notebook_id=1,offset=0,limit=20)
            elif step==2:name,args='run_poc_cell',dict(notebook_id=1,cell_id=1,cell_hash=last['cell_hashes'][0]['cell_hash'])
            elif step==3:
                if last.get('executed'):assert last['result']['status']=='succeeded' and 'poc-http-response' in json.dumps(last),last
                else:assert last['declined'] is True,last
                name,args=None,None
            else:raise AssertionError(('unexpected turn',step))
            self.send_response(200);self.send_header('Content-Type','application/x-ndjson');self.send_header('Connection','close');self.end_headers()
            message=dict(role='assistant',content='' if name else 'HTTP check finished; reported observed output only.')
            if name:message['tool_calls']=[dict(function=dict(name=name,arguments=args))]
            for event in [dict(message=message,done=False),dict(message=dict(role='assistant',content=''),done=True,done_reason='stop')]:self.wfile.write((json.dumps(event)+'\n').encode());self.wfile.flush()
        except Exception as error:
            self.server.errors.append(repr(error))
            try:self.send_error(500)
            except OSError:pass
server=Server();threading.Thread(target=server.serve_forever,daemon=True).start()
try:
    with tempfile.TemporaryDirectory(prefix='f1-http-poc-terminal-') as directory:
        home=Path(directory);project=home/'F1Projects/Fixture';project.mkdir(parents=True)
        (project/'project.json').write_text(json.dumps(dict(version=2,name='HTTP fixture',path=str(project),created_at='2026-12-08T00:00:00Z',modified_at='2026-12-08T00:00:00Z',apks=[])))
        env=dict(os.environ,HOME=directory,XDG_DATA_HOME=str(home/'data'),TERM='xterm-256color',TERM_PROGRAM='xterm')
        for key in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']:env.pop(key,None)
        def cli(*args):
            result=subprocess.run([binary,'--project',str(project),*args],env=env,cwd=home,capture_output=True,text=True,timeout=20)
            assert result.returncode==0,(args,result.stdout,result.stderr,server.errors)
            return result.stdout
        cli('poc','create','HTTP checks','--json')
        request=home/'request.http';request.write_text(f'GET http://127.0.0.1:{server.server_port}/probe?value=baseline HTTP/1.1\nAccept: application/json\n\n')
        cli('poc','cell','add','--type','http','--title','Baseline','--file',str(request),'--json')
        assert server.hits==0
        records=[json.loads(line) for line in cli('poc','run','--cell','1','--json').splitlines()]
        assert records[-1]['result']['status']=='succeeded' and server.hits==1
        cli('shell','-c','poc run --cell 1');assert server.hits==2
        cli('ai','profile','add','Fixture','--provider','ollama','--model','fixture','--endpoint',f'http://127.0.0.1:{server.server_port}','--auth','none','--save-history','true')
        declined=cli('ai','run-poc','1','--json')
        assert any(json.loads(line).get('type')=='question' for line in declined.splitlines()) and server.hits==2 and server.step==4 and not server.errors, (declined,server.hits,server.step,server.errors)
        server.step=0
        cli('ai','profile','set','Fixture','--execution-mode','auto')
        approved=cli('ai','run-poc','1','--json')
        assert 'Auto approved' in approved and server.hits==3 and not server.errors
        cli('ai','profile','set','Fixture','--execution-mode','ask');server.step=0
        previous_history=set((project/'AI/Conversations').glob('*.json'))
        master,slave=pty.openpty();fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack('HHHH',40,160,0,0));before=termios.tcgetattr(slave)
        process=subprocess.Popen([binary,'--project',str(project)],stdin=slave,stdout=slave,stderr=slave,env=env,cwd=home)
        output=bytearray();responded=False
        def drain(seconds=.15):
            global responded
            end=time.monotonic()+seconds
            while time.monotonic()<end:
                if select.select([master],[],[],.02)[0]:
                    chunk=os.read(master,65536);output.extend(chunk)
                    if not responded and b'\x1b[5n' in output:os.write(master,b'\x1b[6;16;8t\x1b[0n');responded=True
                    if b'\x1b[6n' in chunk:os.write(master,b'\x1b[1;1R')
        def key(value):os.write(master,value);drain()
        def wait(predicate):
            end=time.monotonic()+12
            while not predicate():
                assert process.poll() is None and time.monotonic()<end,(server.errors,bytes(output[-3000:]))
                drain(.08)
        try:
            wait(lambda:b'HTTP fixture' in output)
            key(b'7');key(b'\x1b[15~');wait(lambda:server.hits==4)
            key(b'\t')
            for _ in range(4):key(b'\x1b[B')
            wait(lambda:b'poc-http-response' in output)
            key(b'\x1b[19~');key(b'\x1b[200~/mode auto\x1b[201~');key(b'\r')
            assert server.step==0
            key(b'\x1b[200~/run-poc 1\x1b[201~');key(b'\r')
            wait(lambda:server.hits==5 and server.step==4)
            wait(lambda:any(p not in previous_history and json.loads(p.read_text()).get('execution_mode')=='auto' and json.loads(p.read_text()).get('failure') is None for p in (project/'AI/Conversations').glob('*.json')))
            assert b'AI confirmation' not in output and not server.errors
            key(b'\x1b[200~/exit\x1b[201~');key(b'\r');key(b'q')
            assert process.wait(timeout=5)==0 and termios.tcgetattr(slave)==before
        finally:
            if process.poll() is None:process.terminate();process.wait(timeout=5)
            os.close(master);os.close(slave)
        assert json.loads(cli('ai','profile','show','Fixture','--json'))['execution']=='ask'
        print('HTTP CLI/shell/TUI and AI: save without sending, response output, Ask declines without network, profile Auto and panel Auto execute, mode history, and terminal restoration passed.')
finally:server.shutdown();server.server_close()
