"""Bridge lifecycle and Java bridge fixtures; no device or Frida dependency."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
ROOT=Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory(prefix='f1-dynamic-bridge-') as directory:
    root=Path(directory)
    shutil.copy(ROOT/'tests/fixtures/dynamic_frida.py',root/'frida.py')
    tools=root/'frida_tools';(tools/'bridges').mkdir(parents=True);(tools/'__init__.py').write_text('');(tools/'bridges/java.js').write_text('var bridge = {};')
    trace=root/'trace.jsonl'
    env=dict(os.environ,PYTHONPATH=directory,F1_DYNAMIC_TRACE=str(trace))
    def run(sources,spawn=False,fail=False):
        trace.write_text('')
        proc=subprocess.Popen([sys.executable,'-u',str(ROOT/'assets/dynamic_session.py')],env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        request=dict(device='fixture',package='com.test',spawn=spawn,scripts=[dict(name='script'+str(i),source=s) for i,s in enumerate(sources)])
        proc.stdin.write(json.dumps(request)+'\n');proc.stdin.flush(); events=[]
        try:
            for line in proc.stdout:
                event=json.loads(line);events.append(event)
                if event['kind']=='ready':
                    proc.stdin.write('{"cmd":"stop"}\n');proc.stdin.flush()
            proc.wait(timeout=8)
            assert (proc.returncode!=0)==fail,(events,proc.stderr.read())
        finally:
            if proc.poll() is None:proc.kill();proc.wait()
        return events,[json.loads(line) for line in trace.read_text().splitlines()]
    events,calls=run(['console.log("native")','Java.perform(function () {}); JS_ERROR'])
    assert len([c for c in calls if c['kind']=='load'])==2
    assert [c['name'] for c in calls if c['kind']=='unload']==['script1','script0']
    assert calls[-1]['kind']=='detach'
    assert any(e['kind']=='output' for e in events)
    assert any(e['kind']=='error' and 'JavaScript' in e['message'] for e in events)
    assert 'globalThis.Java = bridge' in next(c['source'] for c in calls if c['kind']=='load')
    events,calls=run(['THROW_LOAD'],spawn=True,fail=True)
    assert [c['kind'] for c in calls][-3:]==['unload','detach','resume'],calls
    assert calls[-1]['pid']==43
    events,calls=run(['console.log("native")'],spawn=True)
    assert [c['kind'] for c in calls].count('resume')==1
    assert any(e['kind']=='stopped' for e in events)
    (tools/'bridges/java.js').unlink()
    events,calls=run(['Java.perform(function () {});'],fail=True)
    assert calls==[] and 'frida-tools' in events[0]['message']
print('Dynamic bridge: output, errors, multiple scripts, Java bridge, unload/detach and spawn recovery passed')
