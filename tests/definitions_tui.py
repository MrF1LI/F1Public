"""Real JADX declaration jumps through Kitty Ctrl events and the portable fallback.

Usage: python3 tests/definitions_tui.py /path/to/f1
Requires a local JDK and JADX. All APKs, source, settings and sessions are temporary.
"""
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
def java_tool(name):
    for base in [os.environ.get('JAVA_HOME', ''), '/opt/homebrew/opt/openjdk']:
        path = Path(base) / 'bin' / name
        if path.is_file():
            return str(path)
    return name

with tempfile.TemporaryDirectory(prefix='f1-definitions-tui-') as directory:
    home = Path(directory).resolve()
    project = home / 'F1Projects/Fixture'
    base = project / 'Android/fixture'
    root = base / 'Decompiler'
    (root / 'resources').mkdir(parents=True)
    (base / 'Static').mkdir()
    src = home / 'src/fixture'
    src.mkdir(parents=True)
    (src / 'Main.java').write_text('package fixture; public class Main { public String read() { return Helper.fixedIV; } }')
    (src / 'Helper.java').write_text('package fixture; public class Helper { public static String fixedIV = "fixture"; }')
    classes = home / 'classes'
    classes.mkdir()
    subprocess.run([java_tool('javac'), '-g', '-d', str(classes), *map(str, src.glob('*.java'))], check=True)
    apk = base / 'file.apk'
    subprocess.run([java_tool('jar'), 'cf', str(apk), '-C', str(classes), '.'], check=True)
    (project / 'project.json').write_text(json.dumps(dict(version=2, name='Fixture', path=str(project), created_at='2026-11-25T00:00:00Z', modified_at='2026-11-25T00:00:00Z', apks=[dict(name='fixture.apk', file='Android/fixture/file.apk', size=apk.stat().st_size, package='fixture')])))
    (base / 'Static/app_info.json').write_text(json.dumps(dict(appIcon=None, name='Fixture', package='fixture', launcher='', version='1', minSDK='23', targetSDK='35')))
    (base / 'Static/file_info.json').write_text(json.dumps({'name':'fixture.apk','path':str(apk),'size':apk.stat().st_size,'MD5':'a'*32,'SHA-1':'b'*40,'SHA-256':'c'*64}))
    (root / 'resources/AndroidManifest.xml').write_text('<manifest package="fixture"><application/></manifest>')
    # Process-local home isolates the normal application's settings and project registry.
    env = dict(os.environ, HOME=str(home), XDG_DATA_HOME=str(home / 'data'), TERM='xterm-256color', TERM_PROGRAM='xterm')
    for name in ['F1_PROJECT', 'F1_PACKAGE', 'ANDROID_SERIAL', 'TMUX', 'LC_TERMINAL', 'WEZTERM_EXECUTABLE']:
        env.pop(name, None)
    command = [binary, '--project', str(project)]
    subprocess.run([*command, 'decompile', 'run'], env=env, check=True, capture_output=True)
    main = root / 'sources/fixture/Main.java'
    original = main.read_text()
    lines = original.splitlines()
    line = next(i for i, value in enumerate(lines) if 'Helper.fixedIV' in value)
    column = lines[line].index('fixedIV')
    subprocess.run([*command, 'decompile', 'open', 'sources/fixture/Main.java', '--line', str(line + 1), '--column', str(column + 1)], env=env, check=True, capture_output=True)
    state = root / 'editor-state.json'
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 35, 140, 0, 0))
    before = termios.tcgetattr(slave)
    process = subprocess.Popen(command, stdin=slave, stdout=slave, stderr=slave, env=env)
    output = bytearray()
    responded = False
    def drain(seconds=.15):
        global responded
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if select.select([master], [], [], .03)[0]:
                chunk = os.read(master, 65536)
                output.extend(chunk)
                if not responded and b'\x1b[5n' in output:
                    os.write(master, b'\x1b[6;16;8t\x1b[0n')
                    responded = True
                if b'\x1b[6n' in chunk:
                    os.write(master, b'\x1b[1;1R')
    def key(value, seconds=.15):
        os.write(master, value)
        drain(seconds)
    def wait(predicate, seconds=20):
        deadline = time.monotonic() + seconds
        while not predicate():
            assert process.poll() is None, 'F1 exited unexpectedly'
            assert time.monotonic() < deadline, bytes(output[-4000:])
            drain(.08)
    def active():
        return json.loads(state.read_text())['active']
    try:
        wait(lambda: b'F2 logcat' in output)
        assert b'\x1b[>3u' in output, 'Keyboard enhancement mode was not enabled'
        key(b'2'); key(b'\t')
        wait(lambda: b'\x1b[=15u' in output)
        # Kitty reports Control on its own. Enter can arrive before the lookup finishes.
        key(b'\x1b[57442;5:1u'); key(b'\x1b[13u'); key(b'\x1b[57442;1:3u')
        wait(lambda: active() == 'sources/fixture/Helper.java')
        saved = json.loads(state.read_text())
        destination = next(item for item in saved['buffers'] if item['file'].endswith('Helper.java'))
        target = (root / destination['file']).read_text().splitlines()[destination['cursor']['line']]
        assert target[destination['cursor']['column']:].startswith('fixedIV'), target
        key(b'\x1b[1;3D')
        wait(lambda: active() == 'sources/fixture/Main.java')
        # Legacy terminals use Ctrl+G as a latch; normal Enter still opens the file menu.
        key(b'\x07'); key(b'\r')
        wait(lambda: active() == 'sources/fixture/Helper.java')
        key(b'\r'); wait(lambda: b'Open in Vim' in output)
        key(b'\x1b'); key(b'\x1b[1;3D')
        wait(lambda: active() == 'sources/fixture/Main.java')
        key(b'\x1b[D' * 8)
        # Quit while a fresh class lookup is in flight; the owned JVM must stop.
        key(b'\x1b[13;5u', 0); key(b'q', 0)
        assert process.wait(timeout=5) == 0
        drain(.1)
        assert b'\x1b[<1u' in output, 'Keyboard enhancement mode was not restored'
        assert termios.tcgetattr(slave) == before
        assert not list(root.glob('.f1-jadx-*')), 'A lookup worker survived shutdown'
        assert main.read_text() == original
        print('Definition TUI passed: Ctrl-hold/Enter, exact field destination, back history, Ctrl+G fallback, preserved Enter menu, unchanged source and restored terminal modes.')
    finally:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
        os.close(master)
        os.close(slave)
