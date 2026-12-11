"""Exercise physical key capture/persistence using a PTY and a synthetic empty project."""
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
with tempfile.TemporaryDirectory(prefix='f1-shortcuts-') as directory:
    home = Path(directory)
    project = home / 'F1Projects/Fixture'
    project.mkdir(parents=True)
    (project / 'project.json').write_text(json.dumps(dict(version=2, name='Fixture', path=str(project), created_at='2026-12-08T00:00:00Z', modified_at='2026-12-08T00:00:00Z', apks=[])))
    env = dict(os.environ, HOME=directory, XDG_DATA_HOME=str(home/'data'), TERM='xterm-256color', TERM_PROGRAM='xterm')
    for name in ['F1_PROJECT', 'F1_PACKAGE', 'ANDROID_SERIAL', 'TMUX', 'LC_TERMINAL', 'WEZTERM_EXECUTABLE']:
        env.pop(name, None)
    for phase in [1, 2]:
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 38, 140, 0, 0))
        before = termios.tcgetattr(slave)
        process = subprocess.Popen([binary, '--project', str(project)], stdin=slave, stdout=slave, stderr=slave, env=env, cwd=home)
        output = bytearray()
        responded = False
        def drain(seconds=.15):
            global responded
            end = time.monotonic() + seconds
            while time.monotonic() < end:
                if select.select([master], [], [], .02)[0]:
                    chunk = os.read(master, 65536)
                    output.extend(chunk)
                    if not responded and b'\x1b[5n' in output:
                        os.write(master, b'\x1b[6;16;8t\x1b[0n'); responded = True
                    if b'\x1b[6n' in chunk:
                        os.write(master, b'\x1b[1;1R')
        def key(value, seconds=.15):
            os.write(master, value); drain(seconds)
        def wait(predicate):
            end = time.monotonic() + 8
            while not predicate():
                assert process.poll() is None, bytes(output[-1800:])
                assert time.monotonic() < end, bytes(output[-1800:])
                drain(.08)
        def settings_file():
            return next(home.rglob('shortcuts.json'), None)
        try:
            wait(lambda: b'Fixture' in output)
            if phase == 1:
                key(b'8'); key(b'\x1b[B'); key(b'\x1b[B'); key(b'\r'); key(b'e')
                assert b'Change shortcut' in output
                key(b'\x1b'); assert settings_file() is None
                key(b'e'); key(b'\x1bOQ'); key(b'\r')  # F2 conflicts with Logcat.
                assert settings_file() is None
                key(b'\x1b[24~'); key(b'\r')  # Capture F12; Enter saves.
                wait(lambda: settings_file() is not None)
                assert json.loads(settings_file().read_text())['bindings']['ai.toggle'] == ['F12']
            key(b'\x1b[24~')
            marker = f'shortcut-fixture-{phase}'.encode()
            key(b'\x1b[200~' + marker + b'\x1b[201~')
            wait(lambda: marker in output)
            key(b'\x1b[24~')
            if phase == 2:
                # Empty projects reopen on Static; enter Settings explicitly.
                key(b'8'); key(b'\x1b'); key(b'\x1b[H'); key(b'\x1b[B'); key(b'\x1b[B'); key(b'\r'); key(b'r')
                assert 'ai.toggle' not in json.loads(settings_file().read_text())['bindings']
                key(b'\x1b[19~')  # F8 works again after resetting.
                key(b'\x1b[200~restored-default-binding\x1b[201~')
                wait(lambda: b'restored-default-binding' in output)
                key(b'\x1b[19~')
            key(b'q')
            assert process.wait(timeout=5) == 0
            assert termios.tcgetattr(slave) == before, 'Terminal state was not restored'
        except Exception:
            print(bytes(output[-6000:]).decode(errors='replace'), file=sys.stderr)
            raise
        finally:
            if process.poll() is None:
                process.terminate(); process.wait(timeout=5)
            os.close(master); os.close(slave)
print('Shortcuts PTY: sidebar, capture/cancel, conflict rejection, immediate activation, restart persistence, reset and terminal restoration passed.')
