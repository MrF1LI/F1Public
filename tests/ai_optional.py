"""Non-AI application parity with all network AI backends omitted.

Run against a binary built with:
  cargo build --no-default-features --features cli,shell,tui
No provider, credentials, APK tools or real Android device is used.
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
with tempfile.TemporaryDirectory(prefix='f1-ai-optional-') as directory:
    home = Path(directory)
    project = home / 'Project'
    app = project / 'Android/com.fixture'
    (app / 'Decompiler/sources').mkdir(parents=True)
    (app / 'Static').mkdir()
    (app / 'file.apk').write_bytes(b'fixture')
    (app / 'Decompiler/sources/Main.java').write_text('class Main {\n void example() {}\n}\n')
    (app / 'Static/app_info.json').write_text(json.dumps(dict(appIcon=None, name='Fixture', package='com.fixture', launcher='.Main', version='1', minSDK='23', targetSDK='35')))
    (app / 'Static/file_info.json').write_text(json.dumps({'name': 'fixture.apk', 'path': str(app / 'file.apk'), 'size': 7, 'MD5': 'a'*32, 'SHA-1': 'b'*40, 'SHA-256': 'c'*64}))
    (project / 'project.json').write_text(json.dumps(dict(version=2, name='Without AI', path=str(project), created_at='2026-11-27T00:00:00Z', modified_at='2026-11-27T00:00:00Z', apks=[dict(name='fixture.apk', file='Android/com.fixture/file.apk', package='com.fixture', size=7)])))
    adb = home / 'adb'
    adb.write_text('#!' + sys.executable + '\nimport sys\nif sys.argv[1:] == ["devices"]: print("List of devices attached\\n")\n')
    adb.chmod(0o755)
    env = dict(os.environ, HOME=str(home), XDG_DATA_HOME=str(home / 'data'), F1_ADB=str(adb), TERM='xterm-256color', TERM_PROGRAM='xterm', NO_COLOR='1')
    for key in ['F1_PROJECT', 'F1_PACKAGE', 'ANDROID_SERIAL', 'F1_AI_API_KEY', 'OPENAI_API_KEY', 'ANTHROPIC_API_KEY', 'TMUX', 'LC_TERMINAL', 'WEZTERM_EXECUTABLE']:
        env.pop(key, None)
    command = [binary, '--project', str(project), '--package', 'com.fixture']

    def cli(*args, parse=True, success=True):
        result = subprocess.run([*command, *args], env=env, cwd=home, capture_output=True, text=True, timeout=10)
        assert (result.returncode == 0) == success, (args, result.stdout, result.stderr)
        return json.loads(result.stdout) if parse and success else result

    status = cli('ai', 'status', '--json')
    assert not status['analysis_available'] and status['backends'] == [], status
    cli('project', 'register', str(project), '--json')
    assert cli('project', 'show', '--json')['name'] == 'Without AI'
    assert cli('show', 'app', '--json')['package'] == 'com.fixture'
    source = cli('decompile', 'view', 'sources/Main.java', parse=False)
    assert 'void example()' in source.stdout
    note = cli('annotation', 'add', '--file', 'sources/Main.java', '--category', 'interesting', '--start-line', '2', '--end-line', '2', '--description', 'Manually added without AI', '--json')
    assert note['description'] == 'Manually added without AI'
    cli('poc', 'create', 'Manual reproduction', '--json')
    cli('poc', 'cell', 'source', 'sources/Main.java', '--line', '2', '--end-line', '2', '--json')
    assert len(cli('poc', 'show', '--json')['notebook']['cells']) == 1
    report = cli('report', 'code', 'sources/Main.java', '--start-line', '2', '--end-line', '2', '--json')
    assert 'example' in Path(report['path']).read_text()
    cli('ai', 'profile', 'add', 'Disabled backend', '--provider', 'ollama', '--model', 'fixture', '--auth', 'none', '--json')
    result = cli('ai', 'ask', 'Explain this project', parse=False, success=False)
    assert 'not included in this build' in result.stderr, result.stderr
    shell = cli('shell', '-c', 'show app', '-c', 'poc list', parse=False)
    assert 'com.fixture' in shell.stdout and 'Manual reproduction' in shell.stdout

    # The unchanged TUI still opens, displays project content, navigates and restores the terminal.
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 38, 140, 0, 0))
    before = termios.tcgetattr(slave)
    proc = subprocess.Popen(command, stdin=slave, stdout=slave, stderr=slave, env=env, cwd=home)
    output = bytearray()
    responded = False

    def drain(seconds=.1):
        global responded
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if select.select([master], [], [], .02)[0]:
                chunk = os.read(master, 65536)
                output.extend(chunk)
                if not responded and b'\x1b[5n' in output:
                    os.write(master, b'\x1b[6;16;8t\x1b[0n')
                    responded = True
                if b'\x1b[6n' in chunk:
                    os.write(master, b'\x1b[1;1R')

    def wait(predicate):
        end = time.monotonic() + 10
        while not predicate():
            assert proc.poll() is None, ('TUI exited', bytes(output[-1600:]))
            assert time.monotonic() < end, bytes(output[-1600:])
            drain()

    try:
        wait(lambda: b'Application Info' in output)
        os.write(master, b'2')
        wait(lambda: b'Decompiled files' in output)
        os.write(master, b'6')
        wait(lambda: b'Manual reproduction' in output)
        os.write(master, b'q')
        end = time.monotonic() + 10
        while proc.poll() is None and time.monotonic() < end:
            drain()
        proc.wait(timeout=1)
        assert proc.returncode == 0
        assert termios.tcgetattr(slave) == before
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=3)
        os.close(master)
        os.close(slave)
print('AI-free CLI/shell/TUI passed: metadata, source, annotations, reports, PoCs, navigation and clean unavailable-backend errors.')
