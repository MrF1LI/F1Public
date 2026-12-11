"""PoC task context through CLI and shell; no model, credentials or device required."""
import json,os,subprocess,sys,tempfile
from pathlib import Path
binary=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-ai-poc-context-') as directory:
    home=Path(directory);project=home/'Project';base=project/'Android/com.fixture';root=base/'Decompiler'
    (root/'sources').mkdir(parents=True);(base/'file.apk').write_bytes(b'fixture')
    file=root/'sources/Main.java';file.write_text('class Main {\n void first() {}\n void last() {}\n}\n')
    (project/'project.json').write_text(json.dumps(dict(version=2,name='AI PoC',path=str(project),created_at='2026-11-25T00:00:00Z',modified_at='2026-11-25T00:00:00Z',apks=[dict(name='app.apk',file='Android/com.fixture/file.apk',package='com.fixture',size=7)])))
    env=dict(os.environ,HOME=str(home),XDG_DATA_HOME=str(home/'data'))
    for key in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL']:env.pop(key,None)
    command=[binary,'--project',str(project),'--package','com.fixture']
    def run(*args,ok=True):
        result=subprocess.run([*command,*args],env=env,capture_output=True,text=True,timeout=10)
        assert (result.returncode==0)==ok,(args,result.stdout,result.stderr)
        return json.loads(result.stdout) if ok else result
    context=run('ai','poc','sources/Main.java','--dry-run','--json')
    assert 'first()' in context['selection']['code'] and 'last()' in context['selection']['code']
    assert 'Write and save' in context['prompt']
    assert context['task'] == 'write-poc'
    assert 'configured execution policy' in context['prompt']
    assert run('poc','list','--json')['notebooks']==[]
    note=run('annotation','add','--file','sources/Main.java','--category','potential-issue','--start-line','2','--end-line','2','--description','Check preconditions','--json')
    context=run('ai','poc','sources/Main.java','--annotation',str(note['id']),'--dry-run','--json')
    assert 'Check preconditions' in context['prompt'] and 'last()' not in context['selection']['code']
    book=run('poc','create','Existing','--json')
    context=run('ai','poc','sources/Main.java','--notebook','Existing','--prompt','Add verification','--dry-run','--json')
    assert 'target_notebook' in context['prompt'] and 'Add verification' in context['prompt']
    assert run('poc','show','Existing','--json')['notebook']['cells']==[]
    run('ai','poc','sources/Main.java','--annotation',str(note['id']),'--start-line','2','--dry-run','--json',ok=False)
    result=subprocess.run([*command,'shell','-c','ai poc sources/Main.java --dry-run --json'],env=env,capture_output=True,text=True,timeout=10)
    assert result.returncode==0 and 'first()' in json.loads(result.stdout)['selection']['code'],(result.stdout,result.stderr)
    file.write_text('class Changed {}\n')
    run('ai','poc','sources/Main.java','--annotation',str(note['id']),'--dry-run','--json',ok=False)
print('AI PoC CLI/shell passed: full-file, annotation, existing notebook, source guards and no changes during preparation.')
