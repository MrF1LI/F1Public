"""Run against a built f1 with synthetic project/ADB; never touches a real device."""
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
    payload = bytes(range(256)) * 4096
    apk = base / 'file.apk'
    apk.write_bytes(payload)
    (project / 'project.json').write_text(json.dumps({
        'version': 2, 'name': 'Fixture', 'path': str(project),
        'created_at': '2026-11-20T12:00:00Z', 'modified_at': '2026-11-20T12:00:00Z',
        'apks': [{'name': 'fixture.apk', 'file': 'Android/com.example/file.apk', 'size': len(payload), 'package': 'com.example'}]}))
    (base / 'Static/app_info.json').write_text(json.dumps({'appIcon': None, 'name': 'Fixture', 'package': 'com.example', 'launcher': '.Main', 'version': '1', 'minSDK': '23', 'targetSDK': '35'}))
    (base / 'Static/file_info.json').write_text(json.dumps({'name': 'fixture.apk', 'path': str(apk), 'size': len(payload), 'MD5': 'a'*32, 'SHA-1': 'a'*40, 'SHA-256': 'a'*64}))
    (base / 'Decompiler/resources/AndroidManifest.xml').write_text('<manifest package="com.example"><application/></manifest>')
    received = home / 'received.apk'
    calls = home / 'calls'
    adb = home / 'adb'
    adb.write_text('#!' + sys.executable + '\n' + r'''
import json,os,sys,time
from pathlib import Path
home=Path(__file__).parent
args=sys.argv[1:]
with (home/'calls').open('a') as out:out.write(json.dumps(args)+'\n')
if args==['devices']:print('List of devices attached\nfixture\tdevice');sys.exit(0)
assert args[:2]==['-s','fixture'],args
if args[2]=='logcat':
    with (home/'log-pids').open('a') as out:out.write(str(os.getpid())+'\n')
    try:
        while True:
            print('11-20 20:40:00.123 1234 1235 D MockTag: fixture debug',flush=True)
            print('11-20 20:40:00.124 1234 1235 E MockTag: fixture error',flush=True)
            time.sleep(.1)
    except BrokenPipeError:pass
elif args[2:]==['shell','ps','-A','-o','PID,NAME']:print('PID NAME\n1234 com.example')
elif 'install-create' in args:print('Success: created install session [321]')
elif 'install-write' in args:
    with (home/'received.apk').open('wb') as output:
        while True:
            chunk=sys.stdin.buffer.read(16384)
            if not chunk:break
            output.write(chunk);time.sleep(.01)
    print('Success: streamed')
elif 'install-commit' in args:time.sleep(.4);print('Success')
elif 'install-abandon' in args:print('Success')
elif 'id -u' in ' '.join(args):print('10001' if 'run-as' in ' '.join(args) else '2000')
''')
    adb.chmod(0o755)
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 35, 120, 0, 0))
    before = termios.tcgetattr(slave)
    env = dict(os.environ, HOME=directory, XDG_DATA_HOME=str(home/'data'), TERM='xterm-256color', TERM_PROGRAM='xterm', F1_ADB=str(adb))
    for name in ['ANDROID_SERIAL', 'TMUX', 'LC_TERMINAL', 'WEZTERM_EXECUTABLE']:
        env.pop(name, None)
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
    try:
        drain(1)
        key(b'\t');key(b'\r');key(b'\x1b[B');key(b'\r', 2)
        assert received.read_bytes() == payload, 'APK stream differs from source'
        # Ratatui updates changed cells only, so full labels can be split across escape sequences.
        assert b'MiB' in output and b'Finalizing' in output
        key(b'\x1bOQ', 1)
        assert b'Logcat' in output and b'MockTag' in output
        key(b'/');key(b'\x1b[200~package:mine tag:MockTag msg:error\x1b[201~\r')
        key(b'l');key(b'\x1b[B');key(b'\r');key(b'p');assert b'PAUSED' in output
        key(b'p');key(b'c');key(b'f');key(b'\x1bOR')
        for page in [b'2', b'3', b'4']:
            key(page)
            assert process.poll() is None
        # Leaving a project closes both auxiliary panels and reaps its stream.
        key(b'\x1b[19~');key(b'\x1b');key(b'p');key(b'\r', .8)
        def stopped(pid):
            try: os.kill(int(pid), 0)
            except ProcessLookupError: return True
            return False
        assert all(stopped(pid) for pid in (home/'log-pids').read_text().splitlines()), 'Old project stream survived All projects'
        before_calls = len(calls.read_text().splitlines())
        key(b'\x1bOQ');key(b'\x1b[19~')  # F2/F8 cannot open panels on All projects.
        assert len(calls.read_text().splitlines()) == before_calls
        key(b'\r', .8)  # Reopen the fixture project.
        key(b'\x1bOQ', .8)
        assert len((home/'log-pids').read_text().splitlines()) >= 2, 'Logcat did not restart for reopened project'
        key(b'\x1bOQ');key(b'q')
        assert process.wait(timeout=3) == 0
        assert termios.tcgetattr(slave) == before, 'Terminal modes were not restored'
        for pid in (home/'log-pids').read_text().splitlines():
            try:
                os.kill(int(pid), 0)
            except ProcessLookupError:
                continue
            raise AssertionError('Logcat child still running after F1 exit: '+pid)
        recorded = [json.loads(line) for line in calls.read_text().splitlines()]
        assert any('install-commit' in args for args in recorded)
        assert all('-c' not in args for args in recorded if 'logcat' in args)
        print('TUI passed: Name > Install, exact binary transfer, progress/finalizing, Logcat streaming/filter/level/pause/clear/follow, page navigation, project-scoped panels/stream cleanup, reopen and terminal restore. Only mock ADB was used.')
    except Exception:
        print(bytes(output[-6000:]).decode(errors='replace'),file=sys.stderr)
        if calls.exists():print(calls.read_text(),file=sys.stderr)
        raise
    finally:
        if process.poll() is None:
            process.terminate();process.wait(timeout=3)
        os.close(master);os.close(slave)
