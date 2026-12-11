"""SQLite/WAL device preview through mock ADB, CLI, shell and a real terminal."""
import hashlib,json,os,sqlite3,subprocess,sys,tempfile
from pathlib import Path
sys.path.insert(0,str(Path(__file__).parent/'fixtures'))
from terminal import Terminal
binary=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-sqlite-terminal-') as directory:
    home=Path(directory);project=home/'Project';base=project/'Android/com.test';remote=home/'device';(remote/'databases').mkdir(parents=True)
    (base/'Static').mkdir(parents=True);(base/'Decompiler').mkdir();(base/'file.apk').write_bytes(b'fixture')
    (project/'project.json').write_text(json.dumps(dict(version=2,name='SQLite fixture',path=str(project),created_at='2026-12-08T00:00:00Z',modified_at='2026-12-08T00:00:00Z',apks=[dict(name='test.apk',file='Android/com.test/file.apk',size=7,package='com.test')])))
    (base/'Static/app_info.json').write_text(json.dumps(dict(appIcon=None,name='Fixture',package='com.test',launcher=None,version='1',minSDK='23',targetSDK='35')))
    (base/'Static/file_info.json').write_text(json.dumps(dict(name='test.apk',path=str(base/'file.apk'),size=7,MD5='a'*32,**{'SHA-1':'a'*40,'SHA-256':'a'*64})))
    connection=sqlite3.connect(remote/'databases/data.sqlite3');connection.execute('pragma journal_mode=WAL');connection.execute('pragma wal_autocheckpoint=0')
    connection.execute('create table prefs (id integer, value text, blob_value blob, absent text)')
    connection.executemany('insert into prefs values (?,?,?,?)',[(i,f'fixture-row-{i}',b'\x00\xff',None) for i in range(1,56)])
    connection.execute('create table settings (value text)');connection.execute("insert into settings values ('second-table-value')");connection.commit()
    assert (remote/'databases/data.sqlite3-wal').stat().st_size>0
    adb=home/'adb';adb.write_text('''#!/usr/bin/env python3
import sys,os,shlex
if sys.argv[1:]==['devices']:
 print('List of devices attached\\nfixture\\tdevice');sys.exit(0)
assert sys.argv[1:5]==['-s','fixture','shell','-T']
command=sys.argv[5]
if 'id -u' in command: print('10001' if command.startswith('run-as ') else '2000');sys.exit(0)
parts=shlex.split(command)
if parts[0]=='run-as':command=shlex.join(parts[2:])
if parts[0]=='su':command=parts[2]
command=command.replace('/data/data/com.test',REMOTE)
os.execv('/bin/sh',['sh','-c',command])
'''.replace('REMOTE',repr(str(remote))));adb.chmod(0o755)
    env=dict(os.environ,HOME=directory,XDG_DATA_HOME=str(home/'data'),F1_ADB=str(adb),TERM='xterm-256color',TERM_PROGRAM='xterm')
    for key in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']:env.pop(key,None)
    def snapshot():return {p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in (remote/'databases').iterdir()}
    original=snapshot()
    def cli(*args):
        result=subprocess.run([binary,'--project',str(project),*args],env=env,cwd=home,capture_output=True,text=True,timeout=20)
        assert result.returncode==0,(args,result.stdout,result.stderr)
        return result.stdout
    page=json.loads(cli('device','sqlite','databases/data.sqlite3','--json'))
    assert page['table']=='prefs' and len(page['rows'])==50 and page['has_more']
    assert page['rows'][0]==['1','fixture-row-1','0x00FF',None]
    last=json.loads(cli('device','sqlite','databases/data.sqlite3','--table','prefs','--offset','50','--json'))
    assert len(last['rows'])==5 and last['rows'][0][1]=='fixture-row-51' and not last['has_more']
    preview=json.loads(cli('device','cat','databases/data.sqlite3','--json'))
    assert not preview['binary'] and preview['sqlite']['table']=='prefs'
    shell=json.loads(cli('shell','-c','device sqlite databases/data.sqlite3 --table settings --json'))
    assert shell['rows']==[['second-table-value']]
    terminal=Terminal([binary,'--project',str(project)],env,home)
    try:
        terminal.wait(lambda:b'Application Info' in terminal.output)
        terminal.key(b'4');terminal.wait(lambda:b'databases' in terminal.output)
        terminal.key(b'\r');terminal.wait(lambda:b'data.sqlite3' in terminal.output);terminal.key(b'\x1b[B');terminal.key(b'\r')
        terminal.wait(lambda:b'fixture-row-1' in terminal.output)
        terminal.key(b'\t');terminal.key(b']')
        terminal.wait(lambda:b'second-table-value' in terminal.output)
        terminal.key(b'[');terminal.drain(.4);terminal.key(b'\x1b[6~')
        terminal.wait(lambda:'51–55'.encode() in terminal.output)
        terminal.key(b'q');terminal.finish()
    finally:terminal.close()
    assert snapshot()==original,'Preview must not modify the remote database, WAL or shared memory'
    connection.close()
print('SQLite CLI/shell/TUI: WAL snapshot, typed values, table navigation, paging, unchanged remote data and terminal restoration passed.')
