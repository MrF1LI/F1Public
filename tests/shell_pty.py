"""Interactive shell contract through a real PTY. All projects and ADB are fixtures."""
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time

binary=str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-shell-') as directory:
    home=Path(directory)
    env=dict(os.environ,HOME=directory,XDG_DATA_HOME=str(home/'data'),TERM='xterm-256color',TERM_PROGRAM='xterm',NO_COLOR='1')
    for key in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']:
        env.pop(key,None)
    projects={}
    for name,packages in [('First Project',['com.one','com.two']),('Second',['com.three'])]:
        project=home/'F1Projects'/name
        projects[name]=project
        apks=[]
        for package in packages:
            base=project/'Android'/package
            (base/'Static').mkdir(parents=True)
            (base/'Decompiler/sources').mkdir(parents=True)
            (base/'Decompiler/resources').mkdir(parents=True)
            (base/'file.apk').write_bytes(b'PK fixture')
            (base/'Static/app_info.json').write_text(json.dumps({'appIcon':None,'name':name,'package':package,'launcher':'.Main','version':'1','minSDK':'23','targetSDK':'35'}))
            (base/'Static/file_info.json').write_text(json.dumps({'name':'fixture.apk','path':str(base/'file.apk'),'size':10,'MD5':'a'*32,'SHA-1':'a'*40,'SHA-256':'a'*64}))
            (base/'Decompiler/sources/Main.java').write_text('class Main {\n String token = "HTB{fixture}";\n}\n')
            (base/'Decompiler/resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="'+package+'"><uses-permission android:name="android.permission.CAMERA"/><application><activity android:name=".Main" android:exported="true"/><service android:name=".Worker" android:exported="false"/></application></manifest>')
            apks.append({'name':'fixture.apk','file':'Android/'+package+'/file.apk','package':package,'size':10})
        (project/'project.json').write_text(json.dumps({'version':2,'name':name,'path':str(project),'created_at':'2026-11-20T12:00:00Z','modified_at':'2026-11-20T12:00:00Z','apks':apks}))
    adb=home/'adb'
    adb.write_text('#!'+sys.executable+'''\nimport sys,time,os\nfrom pathlib import Path\na=sys.argv[1:]\nif a==['devices']:print('List of devices attached\\nfixture\\tdevice');sys.exit(0)\nassert a[:2]==['-s','fixture'],a\nif a[2]=='logcat':\n Path(__file__).with_name('logcat-pid').write_text(str(os.getpid()))\n while True:print('11-20 12:00:00.000 42 43 I Fixture: live',flush=True);time.sleep(.1)\nelif a[2:4]==['shell','ps']:print('42 com.two')\nelse:sys.exit(1)\n''')
    adb.chmod(0o755);env['F1_ADB']=str(adb)
    (home/'My Files').mkdir()
    (home/'note.txt').write_text('hello')
    (home/'.secret').write_text('hidden')
    (home/'runnable').write_text('fixture');(home/'runnable').chmod(0o755)
    (home/'note-link').symlink_to('note.txt')
    sgr=re.compile(rb'\x1b\[[0-9;]*m')
    root_help=subprocess.run([binary,'--help'],env=env,capture_output=True,text=True,check=True).stdout
    has_tui='\n  tui ' in root_help
    master,slave=pty.openpty()
    fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack('HHHH',35,120,0,0))
    def terminal_settings():
        state=termios.tcgetattr(slave)
        # macOS sets this transient kernel queue flag when switching canonical mode.
        # Compare every user-controlled setting, including echo, signals and control keys.
        state[3] &= ~getattr(termios,'PENDIN',0)
        return state
    before=terminal_settings()
    output=bytearray()
    def drain(seconds=.25):
        deadline=time.monotonic()+seconds
        while time.monotonic()<deadline:
            if select.select([master],[],[],.04)[0]:
                try:chunk=os.read(master,65536)
                except OSError:break
                output.extend(chunk)
                if b'\x1b[6n' in chunk:os.write(master,b'\x1b[1;1R')
                if b'\x1b[5n' in chunk:os.write(master,b'\x1b[6;16;8t\x1b[0n')
    def key(value,seconds=.25):
        mark=len(output);os.write(master,value);drain(seconds);return bytes(output[mark:])
    def cmd(line,seconds=.3):return key(line.encode()+b'\r',seconds)
    process=subprocess.Popen([binary,'shell'],env=env,cwd=home,stdin=slave,stdout=slave,stderr=slave)
    try:
        drain(.5);assert b'f1>' in output
        assert b'i||||{+l>_]{1))(())1{]_>l+{||||i' in output
        assert b'Usage:' in cmd('?')
        assert str(home.resolve()).encode() in cmd('pwd')
        listing=cmd('ls');assert b'My Files/' in listing and b'note.txt' in listing and b'.secret' not in listing
        listing=cmd('ls -alh');assert b'.secret' in listing and b'note-link -> note.txt' in listing and b'-rw' in listing
        assert b'Usage: ls' in cmd('help ls')
        assert b'Usage: cd' in cmd('cd?')
        key(b'cd My\t\r');assert str((home/'My Files').resolve()).encode() in cmd('pwd')
        assert str(home.resolve()).encode() in cmd('cd -')
        assert b'Cannot access' in cmd('cd Missing')
        assert str(home.resolve()).encode() in cmd('pwd')
        cleared=cmd('clear');assert b'\x1b[2J' in cleared and b'\x1b[1;1H' in cleared
        assert not sgr.search(output), 'NO_COLOR emitted SGR colors'

        assert b'First Project>' in key(b'proj\t open Fir\t\r')
        cmd('cd \"My Files\"');assert b'com.one' in cmd('apk list');cmd('cd ..')
        assert b'com.two' in cmd('apk use com.two')
        assert b'com.two' in cmd('show app --field package')
        assert b'com.three' in cmd('--project Second show app --field package')
        assert b'com.two' in cmd('context')
        assert b'First Project>' in cmd('project open Missing')
        literal=cmd("search '?'");assert b'results' in literal and b'Usage:' not in literal
        cmd('annotation add --file sources/Main.java --category vulnerability --start-line 2 --description "Hardcoded token"')
        marks=list((projects['First Project']/'Android/com.two/Decompiler/Annotations').glob('*.json'))
        assert len(marks)==1 and json.loads(marks[0].read_text())['annotations'][0]['description']=='Hardcoded token'
        invalid=cmd('apk list --unknown');assert b'error:' in invalid and b'error: error:' not in invalid
        assert b'Already in the command shell' in cmd('shell')
        # The line editor cancels input without executing the destructive-looking draft.
        key(b'project remove "First Project"\x03');assert projects['First Project'].exists()
        assert b'First Project>' in cmd('context')
        # A running command uses the process cancellation token, then the shell remains usable.
        cmd('logcat',.7);assert (home/'logcat-pid').exists()
        process.send_signal(signal.SIGINT);drain(.6)
        assert b'First Project>' in cmd('context')
        logpid=int((home/'logcat-pid').read_text())
        try:os.kill(logpid,0);raise AssertionError('Logcat child survived cancellation')
        except ProcessLookupError:pass
        if has_tui:
            cmd('tui',1);key(b'q',.6)
            assert b'First Project>' in cmd('context')
        assert b'Renamed>' in cmd('project rename "First Project" --name Renamed')
        assert b'Second>' in cmd('project open Second')
        assert b'com.three' in cmd('show app --field package')
        assert b'f1>' in cmd('back')
        assert b'No project open' in cmd('apk list')
        key(b'\x04');assert process.wait(timeout=3)==0
        assert terminal_settings()==before,(before,terminal_settings())
        histories=list(home.rglob('shell-history'));assert not histories,'History persisted without opt-in'
        # Opt-in history survives restart, ignores leading spaces, and uses private permissions.
        process=subprocess.Popen([binary,'shell','--history'],env=env,cwd=home,stdin=slave,stdout=slave,stderr=slave)
        drain(.4);cmd('context');cmd(' project list');cmd('exit');assert process.wait(timeout=3)==0
        histories=list(home.rglob('shell-history'));assert len(histories)==1
        saved=histories[0].read_text();assert 'context' in saved and ' project list' not in saved
        assert histories[0].stat().st_mode & 0o077 == 0
        assert terminal_settings()==before,(before,terminal_settings())
        # Color uses F1's accent and preserves correct line-editor cursor handling.
        color_env=dict(env);color_env.pop('NO_COLOR',None)
        output.clear()
        process=subprocess.Popen([binary,'shell'],env=color_env,cwd=home,stdin=slave,stdout=slave,stderr=slave)
        drain(.4);assert b'\x1b[1;38;2;87;218;209m' in output
        assert b'\x1b[38;2;255;0;0m' in output
        assert b'\x1b[48;' not in output, 'Banner must preserve terminal background'
        listing=cmd('ls');assert b'\x1b[38;2;87;218;209mMy Files/' in listing and b'\x1b[32mrunnable' in listing and b'\x1b[35mnote-link' in listing
        assert sgr.search(cmd('context'))
        assert b'\x1b[38;2;112;224;157mOpened Renamed' in cmd('project open Renamed')
        assert b'\x1b[38;2;191;148;255m'+b'a'*32 in cmd('show file')
        assert b'\x1b[38;2;110;184;255mactivity' in cmd('show components')
        assert b'\x1b[38;2;255;112;112mdangerous' in cmd('show permissions')
        assert b'\x1b[38;2;255;100;115mvulnerability' in cmd('annotation list --file sources/Main.java')
        assert b'\x1b[38;2;255;100;115m"vulnerability"' in cmd('search -- "-annotations"')

        assert b'error:' in cmd('cd Missing')
        cmd('exit');assert process.wait(timeout=3)==0
        assert terminal_settings()==before
        output.clear()
        process=subprocess.Popen([binary,'shell','--no-color'],env=color_env,cwd=home,stdin=slave,stdout=slave,stderr=slave)
        drain(.4);cmd('ls');cmd('context');cmd('exit');assert process.wait(timeout=3)==0
        assert not sgr.search(output),'--no-color emitted SGR colors'
        assert terminal_settings()==before
        output.clear()
        process=subprocess.Popen([binary,'shell','--quiet'],env=color_env,cwd=home,stdin=slave,stdout=slave,stderr=slave)
        drain(.4);assert b'f1>' in output
        assert b'i||||{+l>_]' not in output and b'F1 command shell' not in output
        cmd('exit');assert process.wait(timeout=3)==0
        assert terminal_settings()==before
        capability=subprocess.run([binary,'doctor'],cwd=home,env=color_env,capture_output=True)
        assert capability.returncode==0 or b'One-shot CLI is disabled' in capability.stderr
        if capability.returncode==0:
            # One-shot terminal commands use the same formatter, with automatic color policy.
            def terminal_command(*args,variables=None):
                output.clear()
                result=subprocess.run([binary,'-p','Renamed','-a','com.two',*args],env=variables or color_env,cwd=home,stdin=subprocess.DEVNULL,stdout=slave,stderr=slave,timeout=10)
                drain(.1)
                return result.returncode,bytes(output)
            samples=[(('project','list'),b'\x1b[1mRenamed'),
                     (('show','app'),b'\x1b[38;2;110;184;255mcom.two'),
                     (('show','file','--field','sha256'),b'\x1b[38;2;191;148;255m'+b'a'*64),
                     (('show','components'),b'\x1b[38;2;191;148;255mservice'),
                     (('show','permissions'),b'\x1b[38;2;255;112;112mdangerous'),
                     (('annotation','list','--file','sources/Main.java'),b'\x1b[38;2;255;100;115mvulnerability'),
                     (('search','--','-annotations'),b'\x1b[38;2;255;100;115m"vulnerability"'),
                     (('doctor',),b'\x1b[38;2;112;224;157mtrue')]
            for args,expected in samples:
                status,data=terminal_command(*args);assert status==0 and expected in data,(args,status,data)
            status,data=terminal_command('--no-color','show','permissions');assert status==0 and not sgr.search(data)
            status,data=terminal_command('show','permissions',variables=env);assert status==0 and not sgr.search(data)
            status,data=terminal_command('--json','show','permissions');assert status==0 and not sgr.search(data) and json.loads(data)[0]['status']=='dangerous'
            status,data=terminal_command('project','show','Missing');assert status==1 and b'\x1b[31merror:' in data
            # Redirection stays plain even when TERM advertises color support.
            piped=subprocess.run([binary,'-p','Renamed','show','components'],cwd=home,env=color_env,capture_output=True,check=True)
            assert not sgr.search(piped.stdout+piped.stderr)
        print('Interactive shell passed: prompts/context, command completion, shared operations/annotations, quoting/help, Ctrl+C and child cleanup, optional TUI return, EOF/history, host navigation/listings and shared shell/CLI output colors.')
    except Exception:
        print(bytes(output[-6000:]).decode(errors='replace'),file=sys.stderr)
        raise
    finally:
        if process.poll() is None:process.kill();process.wait()
        os.close(master);os.close(slave)
