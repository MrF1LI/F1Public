"""Persist source annotations through real terminal input and a full f1 restart."""
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import sys
import tempfile
import termios
import time

binary = str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-logcat-install-') as directory:
    home = Path(directory)
    project = home / 'F1Projects/Fixture'
    base = project / 'Android/com.example'
    (base / 'Static').mkdir(parents=True)
    (base / 'Decompiler/resources').mkdir(parents=True)
    payload = b"PK synthetic APK fixture"
    apk = base / 'file.apk'
    apk.write_bytes(payload)
    (project / 'project.json').write_text(json.dumps({
        'version': 2, 'name': 'Fixture', 'path': str(project),
        'created_at': '2026-11-20T12:00:00Z', 'modified_at': '2026-11-20T12:00:00Z',
        'apks': [{'name': 'fixture.apk', 'file': 'Android/com.example/file.apk', 'size': len(payload), 'package': 'com.example'}]}))
    (base / 'Static/app_info.json').write_text(json.dumps({'appIcon': None, 'name': 'Fixture', 'package': 'com.example', 'launcher': '.Main', 'version': '1', 'minSDK': '23', 'targetSDK': '35'}))
    (base / 'Static/file_info.json').write_text(json.dumps({'name': 'fixture.apk', 'path': str(apk), 'size': len(payload), 'MD5': 'a'*32, 'SHA-1': 'a'*40, 'SHA-256': 'a'*64}))
    (base / 'Decompiler/resources/AndroidManifest.xml').write_text('<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.example"><uses-permission android:name="android.permission.INTERNET"/><uses-permission android:name="android.permission.CAMERA"/><application><activity android:name=".Main" android:exported="true"/><service android:name=".Worker"/></application></manifest>')
    received = home / 'received.apk'
    calls = home / 'calls'
    adb = home / 'adb'
    adb.write_text('#!' + sys.executable + '\nfrom pathlib import Path\nimport sys\nPath(__file__).with_name("calls").write_text("unexpected ADB invocation")\nsys.exit(1)\n')
    adb.chmod(0o755)
    (base/'Decompiler/sources').mkdir()
    java=base/'Decompiler/sources/Main.java'
    java_source='public class Main {\n    void vulnerable() {\n        String token = "HTB{fixture}";\n    }\n}\n'
    java.write_text(java_source)
    (base/'Decompiler/sources/Helper.java').write_text('class Helper {\n    void helper() {}\n}\n')
    (base/'Decompiler/sources/preview.png').write_bytes((Path(__file__).resolve().parents[1]/'assets/redteam_logo.png').read_bytes())
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 35, 120, 0, 0))
    before = termios.tcgetattr(slave)
    env = dict(os.environ, HOME=directory, XDG_DATA_HOME=str(home/'data'), TERM='xterm-256color', TERM_PROGRAM='xterm', COLORTERM='truecolor', F1_ADB=str(adb))
    for name in ['ANDROID_SERIAL', 'TMUX', 'LC_TERMINAL', 'WEZTERM_EXECUTABLE', 'NO_COLOR']:
        env.pop(name, None)
    fake_vim=home/'vim'
    fake_vim.write_text('#!'+sys.executable+'\nimport json,sys\nfrom pathlib import Path\nPath(__file__).with_name("vim-args").write_text(json.dumps(sys.argv[1:]))\n')
    fake_vim.chmod(0o755);env['F1_VIM']=str(fake_vim)
    process = subprocess.Popen([binary], stdin=slave, stdout=slave, stderr=slave, env=env)
    output = bytearray()
    responded = False
    def drain(seconds=.3):
        global responded
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if select.select([master], [], [], .05)[0]:
                chunk = os.read(master, 65536)
                output.extend(chunk)
                if not responded and b'\x1b[5n' in output:
                    os.write(master, b'\x1b[6;16;8t\x1b[0n')
                    responded = True
                if b'\x1b[6n' in chunk:
                    os.write(master, b'\x1b[1;1R')
    def key(value, seconds=.3):
        os.write(master, value)
        drain(seconds)
    def query_file(name, pin=True):
        key(b'2');key(b'/');key(b'\x1b[200~'+name.encode()+b'\x1b[201~', .5);key(b'\t');key(b'\r')
        if pin:key(b'\r')
    def leader(c):key({'h':b'a','a':b'A','s':b'?'}.get(c,c.encode()))
    def ex(command):key(b'q')
    def documents():
        return [json.loads(path.read_text()) for path in (base/'Decompiler/Annotations').glob('*.json')]
    try:
        drain(1)
        # Filter tables without a submit key, then use the live results directly.
        key(b'1');key(b'\t');key(b'\t');key(b's');key(b'\x1b[B'*3);key(b'\r')
        key(b'f');key(b'\r');key(b'\x1b[B'*2);key(b'\r') # Type > service
        key(b'f');key(b'\x1b[B');key(b'\r');key(b'\x1b[B'*2);key(b'\r') # Exported > Yes: no matching service
        key(b'\r');assert process.poll() is None
        assert b'No matching components' in output
        key(b'f');key(b'\x1b[B'*2);key(b'\r') # Clear filters
        key(b'/');key(b'Worker');key(b'\t');key(b'\r')
        key(b'\t');key(b'\t');key(b's');key(b'\x1b[B'*3);key(b'\r')
        key(b'f');key(b'\r');key(b'\x1b[B');key(b'\r') # Status > dangerous
        key(b'/');key(b'CAMERA');key(b'\t');key(b'\r');key(b'\r');key(b'\x1b')
        query_file('Main.java',False)
        state=base/'Decompiler/editor-state.json'
        assert not state.exists() or not json.loads(state.read_text())['buffers']
        key(b'\r');key(b'V');key(b'j');key(b'j');leader('h');key(b'4')
        assert not documents(), 'Color selection saved before description confirmation'
        key(b'\x1b[200~Explains the token handler\x1b[201~\r')
        docs=documents();assert docs[0]['annotations'][0]['description']=='Explains the token handler'
        key(b'\t');query_file('Helper.java',False);assert len(json.loads(state.read_text())['buffers'])==1
        key(b'\r');assert len(json.loads(state.read_text())['buffers'])==2
        key(b'!');assert json.loads(state.read_text())['active']=='sources/Main.java'
        key(b'@');key(b'x');assert len(json.loads(state.read_text())['buffers'])==1
        assert (base/'Decompiler/sources/Helper.java').exists()
        key(b'\t');query_file('Helper.java');assert len(json.loads(state.read_text())['buffers'])==2
        key(b'@');key(b'j');ex('qa');assert process.wait(timeout=3)==0
        assert termios.tcgetattr(slave)==before
        saved=json.loads(state.read_text());assert len(saved['buffers'])==2 and saved['active']=='sources/Helper.java'
        output.clear();responded=False
        process=subprocess.Popen([binary],stdin=slave,stdout=slave,stderr=slave,env=env)
        drain(1);assert b'Helper.java' in output
        key(b'!');key(b'\t');leader('s');key(b'\x1b[200~-annotations\x1b[201~\r',.8)
        assert b'Explains the token handler' in output
        key(b'\r');assert b'48;2;70;24;34' in output
        key(b'\x1b')
        leader('s');key(b'\x1b[200~-highlights\x1b[201~\r',.8);key(b'\x1b')
        key(b'\t');key(b'\r');assert not (home/'vim-args').exists(), 'Enter bypassed the current-file menu'
        key(b'\r',.8);vim_args=json.loads((home/'vim-args').read_text());assert Path(vim_args[-1]).resolve()==java.resolve(),vim_args
        key(b'\r');key(b'\x1b[A');key(b'\x1b[C') # File menu > AI submenu
        assert b'Deobfuscate' in output
        key(b'\x1b[D');key(b'\x1b') # Back to root, then close
        key(b'\t');query_file('preview.png')
        assert json.loads(state.read_text())['active']=='sources/preview.png'
        assert b'345' in output and b'Image preview requires' in output
        key(b'!');assert json.loads(state.read_text())['active']=='sources/Main.java'
        ex('qa');assert process.wait(timeout=3)==0
        assert java.read_text()==java_source
        assert termios.tcgetattr(slave)==before
        assert not calls.exists(), 'Editor operations unexpectedly invoked ADB'
        print('Editor TUI passed: live table/file filtering without submit, bottom file navigation, selection previews without pinning, Enter opens, descriptions, Shift-number buffers, x closes the active file, restart restores files, colored annotation keyword searches, unchanged source and terminal restoration.')
    finally:
        if process.poll() is None:
            process.terminate();process.wait(timeout=3)
        os.close(master);os.close(slave)
