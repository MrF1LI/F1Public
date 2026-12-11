"""Frida bridge tests using a fake API, without attaching to real apps."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FAKE = '''import os,json
from types import SimpleNamespace

def log(value):
 with open(os.environ['F1_TEST_LOG'],'a') as f:f.write(value+'\\n')
def get_device(identifier,timeout):
 assert identifier=='fixture';return Device()
class Device:
 def enumerate_applications(self,identifiers,scope):
  assert identifiers==['com.example'];return [SimpleNamespace(identifier='com.example',pid=int(os.environ.get('F1_TEST_PID','1234')))]
 def attach(self,pid):
  assert pid==1234;log('attach');return Session()
class Session:
 def on(self,event,handler):pass
 def create_script(self,source,name):
  assert '__CONFIG__' not in source;assert '48 54 42 7b' in source;log('create');return Script()
 def detach(self):log('detach')
class Script:
 def on(self,event,handler):self.handler=handler
 def load(self):
  log('load')
  for event in [{'kind':'attached','pid':1234,'total':1024,'ranges':1},{'kind':'match','address':'0x1000','encoding':'UTF-8','protection':'rw-','source':'anonymous','context':'HTB{synthetic_fixture}'},{'kind':'complete','matches':1,'errors':0,'cancelled':False,'limited':False}]:self.handler({'type':'send','payload':event},None)
 def post(self,message):pass
 def unload(self):log('unload')
'''
with tempfile.TemporaryDirectory(prefix='f1-frida-bridge-') as temp:
    temp = Path(temp)
    (temp / 'frida.py').write_text(FAKE)
    log = temp / 'events.txt'
    env = dict(os.environ, PYTHONPATH=str(temp), F1_TEST_LOG=str(log))
    request = {'device': 'fixture', 'package': 'com.example', 'text': 'HTB{', 'encoding': 'both', 'agent': (ROOT / 'assets/memory_scan.js').read_text()}
    result = subprocess.run([sys.executable, str(ROOT / 'assets/memory_scan.py')], input=json.dumps(request)+'\n', text=True, capture_output=True, env=env, timeout=5)
    events = [json.loads(line) for line in result.stdout.splitlines()]
    assert result.returncode == 0, result.stderr
    assert any(event['kind'] == 'match' and event['context'] == 'HTB{synthetic_fixture}' for event in events)
    calls = log.read_text().splitlines()
    assert calls == ['attach', 'create', 'load', 'unload', 'detach'], calls
    env['F1_TEST_PID'] = '0'
    result = subprocess.run([sys.executable, str(ROOT / 'assets/memory_scan.py')], input=json.dumps(request)+'\n', text=True, capture_output=True, env=env, timeout=5)
    assert result.returncode != 0
    assert 'not running' in json.loads(result.stdout.splitlines()[-1])['message']
    assert log.read_text().splitlines() == calls
print('Memory bridge passed: target binding, event streaming, unload/detach cleanup, not-running error.')
