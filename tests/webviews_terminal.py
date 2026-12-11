"""Offline WebView import/scanning and Static layout workflows using synthetic fixtures only."""
import json,os,subprocess,sys,tempfile,time
from pathlib import Path
sys.path.insert(0,str(Path(__file__).parent/'fixtures'))
from terminal import Terminal
binary=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-webviews-terminal-') as directory:
    home=Path(directory)
    code='package com.test;\nimport android.webkit.WebView;\nclass Main {\n WebView browser;\n void setup(){ browser=new WebView(context); }\n String example="WebView is just text";\n}\n'
    aapt=home/'aapt2';aapt.write_text("#!/bin/sh\nprintf \"package: name='com.test' versionName='1.0'\\napplication-label:'WebView fixture'\\nsdkVersion:'23'\\ntargetSdkVersion:'35'\\n\"\n");aapt.chmod(0o755)
    jadx=home/'jadx';jadx.write_text('''#!/usr/bin/env python3
import sys
from pathlib import Path
root=Path(sys.argv[sys.argv.index('-d')+1]);(root/'sources/com/test').mkdir(parents=True,exist_ok=True);(root/'resources/res/layout').mkdir(parents=True,exist_ok=True)
(root/'sources/com/test/Main.java').write_text(CODE)
(root/'resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.test"><uses-permission android:name="android.permission.INTERNET"/><application><activity android:name=".Main" android:exported="true"/></application></manifest>')
(root/'resources/res/layout/main.xml').write_text('<WebView xmlns:android="http://schemas.android.com/apk/res/android" android:id="@+id/browser"/>')
'''.replace('CODE',repr(code)));jadx.chmod(0o755)
    env=dict(os.environ,HOME=directory,XDG_DATA_HOME=str(home/'data'),F1_AAPT2=str(aapt),F1_JADX=str(jadx),TERM='xterm-256color',TERM_PROGRAM='xterm')
    for key in ['F1_PROJECT','F1_PACKAGE','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']:env.pop(key,None)
    def cli(*args):
        result=subprocess.run([binary,*map(str,args)],env=env,cwd=home,capture_output=True,text=True,timeout=30)
        assert result.returncode==0,(args,result.stdout,result.stderr)
        return result.stdout
    created=json.loads(cli('project','create','--name','WebViews','--path',home/'projects','--apk',Path(__file__).parent/'fixtures/app.apk','--json'))
    project=Path(created['path']);base=project/'Android/com.test';saved=base/'Static/webviews.json'
    report=json.loads(cli('--project',project,'show','webviews','--json'))
    assert report['complete'] and len(report['entries'])==3 and report['scanned_files']==3,report
    assert json.loads(cli('--project',project,'shell','-c','show webviews --json'))==report
    source=base/'Decompiler/sources/com/test/Main.java';source.write_text('class Main { String text="WebView"; }')
    rescanned=json.loads(cli('--project',project,'analyze','webviews','--json'));assert len(rescanned['entries'])==1 and rescanned['entries'][0]['kind']=='XML layout'
    source.write_text(code);cli('--project',project,'analyze','webviews','--json')
    terminal=Terminal([binary,'--project',str(project)],env,home,rows=46,columns=170)
    try:
        terminal.wait(lambda:b'Detected WebViews' in terminal.output)
        for _ in range(5):terminal.key(b'\t')
        terminal.key(b'/');terminal.text('com.test.Main');terminal.key(b'\r');terminal.key(b'\r')
        terminal.wait(lambda:(base/'Decompiler/editor-state.json').exists() and json.loads((base/'Decompiler/editor-state.json').read_text()).get('active')=='sources/com/test/Main.java')
        terminal.key(b'1');before=saved.stat().st_mtime_ns;terminal.key(b'r');terminal.wait(lambda:saved.stat().st_mtime_ns!=before)
        terminal.key(b'q');terminal.finish()
    finally:terminal.close()
    assert json.loads((base/'Decompiler/editor-state.json').read_text())['active']=='sources/com/test/Main.java'
    assert not (project/'AI').exists(),'Parsing must not invoke AI or create AI sessions'
print('WebView CLI/shell/TUI: automatic import detection, saved inventory, rescan replacement, module search, source jump, focus restoration and no AI passed.')
