"""Emulate Kitty's negotiated text/key reporting through a real terminal.

Checks native Shift/Caps text, editors/fields, symbol-navigation mode boundaries,
modified Enter, and keyboard-stack/terminal restoration. No device or AI is used.
"""
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import struct
import subprocess
import sys
import tempfile
import termios
import time

binary = str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-keyboard-text-') as directory:
    home = Path(directory).resolve()
    project = home / 'Project'
    base = project / 'Android/com.test'
    (base / 'Static').mkdir(parents=True)
    (base / 'Decompiler/sources').mkdir(parents=True)
    (base / 'Decompiler/resources').mkdir()
    (base / 'file.apk').write_bytes(b'fixture')
    (base / 'Decompiler/sources/Main.java').write_text('class Main { String SC = "text"; }\n')
    (base / 'Decompiler/resources/AndroidManifest.xml').write_text('<manifest package="com.test"><application/></manifest>')
    (project / 'project.json').write_text(json.dumps(dict(version=2, name='Keyboard fixture', path=str(project), created_at='2026-11-25T00:00:00Z', modified_at='2026-11-25T00:00:00Z', apks=[dict(name='fixture.apk', file='Android/com.test/file.apk', package='com.test', size=7)])))
    (base / 'Static/app_info.json').write_text(json.dumps(dict(appIcon=None, name='Fixture', package='com.test', launcher='', version='1', minSDK='23', targetSDK='35')))
    (base / 'Static/file_info.json').write_text(json.dumps({'name':'fixture.apk','path':str(base/'file.apk'),'size':7,'MD5':'a'*32,'SHA-1':'b'*40,'SHA-256':'c'*64}))
    env = dict(os.environ, HOME=str(home), XDG_DATA_HOME=str(home/'data'), TERM='xterm-256color', TERM_PROGRAM='xterm')
    for name in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']:
        env.pop(name, None)
    command = [binary, '--project', str(project)]
    subprocess.run([*command, 'decompile', 'open', 'sources/Main.java'], env=env, check=True, capture_output=True)
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 38, 140, 0, 0))
    before = termios.tcgetattr(slave)
    process = subprocess.Popen(command, stdin=slave, stdout=slave, stderr=slave, env=env)
    output = bytearray()
    stack = [0]
    scanned = 0
    responded = False

    def drain(seconds=.15):
        global responded, scanned
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if select.select([master], [], [], .02)[0]:
                chunk = os.read(master, 65536)
                output.extend(chunk)
                # Scan the accumulated stream so split escape sequences work too.
                for match in re.finditer(rb'\x1b\[([>=<])(\d+)u', output[scanned:]):
                    op, value = match.group(1), int(match.group(2))
                    if op == b'>': stack.append(value)
                    elif op == b'=': stack[-1] = value
                    else:
                        for _ in range(min(value, len(stack)-1)): stack.pop()
                boundary = output.rfind(b'u', scanned)
                if boundary >= scanned: scanned = boundary + 1
                if not responded and b'\x1b[5n' in output:
                    os.write(master, b'\x1b[6;16;8t\x1b[0n'); responded = True
                if b'\x1b[6n' in chunk: os.write(master, b'\x1b[1;1R')

    def key(value, seconds=.15):
        os.write(master, value); drain(seconds)

    def press(letter, shift=False, caps=False):
        """A terminal sends native text unless F1 asks for every key as CSI-u."""
        text = letter.upper() if shift != caps else letter.lower()
        if stack[-1] & 8:
            alternate = ':' + str(ord(letter.upper())) if shift and stack[-1] & 4 else ''
            key(f'\x1b[{ord(letter.lower())}{alternate};{1 + int(shift) + 64 * int(caps)}u'.encode())
        else:
            key(text.encode())

    def wait(predicate, seconds=8):
        deadline = time.monotonic() + seconds
        while not predicate():
            assert process.poll() is None, 'F1 exited unexpectedly'
            assert time.monotonic() < deadline, bytes(output[-2000:])
            drain(.08)

    def native_text():
        assert stack[-1] == 3, f'Text input is in raw-key mode: {stack}'

    try:
        wait(lambda: b'F2 logcat' in output)
        native_text()
        key(b'2'); key(b'\t')
        wait(lambda: stack[-1] == 15)
        key(b'/'); native_text()
        press('s', shift=True); press('c', caps=True)
        key(b'\x1b'); wait(lambda: stack[-1] == 15)
        key(b'\r'); native_text() # Current-file dropdown must leave raw-key mode.
        key(b'\x1b'); wait(lambda: stack[-1] == 15)
        key(b'7'); key(b'n'); native_text()
        press('s', shift=True)
        key(b'hift')
        for letter in 'caps': press(letter, caps=True)
        key(b'\r')
        notebook = project / 'PoC/notebooks.json'
        assert json.loads(notebook.read_text())['notebooks'][0]['name'] == 'ShiftCAPS'
        key(b'a'); key(b'\x1b[B'*2); key(b'\r'); native_text()
        press('s', shift=True); press('s', caps=True); press('s', shift=True, caps=True)
        key('[]{}!_éλ'.encode()); key(b'\x1b')
        assert json.loads(notebook.read_text())['notebooks'][0]['cells'][0]['input']['source'] == 'SSs[]{}!_éλ'
        # Suggestions accept code without executing it; typed pairs close once.
        key(b'a'); key(b'\x1b[B'*3); key(b'\r') # Frida
        key(b'Java.pe'); wait(lambda: b'Suggestions' in output); key(b'\r')
        key(b'('); key(b'\x7f') # Delete an empty generated pair together.
        key(b'('); key(b"'"); key('λ'.encode()); key(b"')"); key(b'\x1b')
        assert json.loads(notebook.read_text())['notebooks'][0]['cells'][-1]['input']['source'] == "Java.perform('λ')"
        key(b'a'); key(b'\x1b[B'*4); key(b'\r') # ADB
        key(b'adb shell am st'); key(b'\r'); key(b'\x1b')
        assert json.loads(notebook.read_text())['notebooks'][0]['cells'][-1]['input']['source'] == 'adb shell am start'
        key(b'a'); key(b'\x1b[B'*2); key(b'\r') # Python
        key(b'pri'); key(b'\r'); key(b'('); key(b'"'); key('λ'.encode()); key(b'"')
        key(b')'); key(b'\x1b')
        assert json.loads(notebook.read_text())['notebooks'][0]['cells'][-1]['input']['source'] == 'print("λ")'
        key(b'3'); key(b'\t'*2); key(b'\x0e'); native_text()
        press('s', shift=True); press('c', caps=True); key(b'ript'); key(b'\r')
        workspace = base / 'Dynamic/workspace.json'
        saved = json.loads(workspace.read_text())
        assert saved['tabs'][0]['scripts'][-1]['name'] == 'SCript.js'
        key(b'e'); native_text()
        press('s', shift=True); press('s', caps=True); press('s', shift=True, caps=True)
        key('[]{}!_éλ'.encode()); key(b'\x1b'); key(b'\x13')
        assert json.loads(workspace.read_text())['tabs'][0]['scripts'][-1]['source'].startswith('SSs[]{}!_éλ')
        key(b'\x1b[13;2u'); wait(lambda: b'Copy command' in output); key(b'\x1b')
        key(b'q'); assert process.wait(timeout=5) == 0
        drain(.1)
        assert stack == [0], f'Keyboard mode stack was not restored: {stack}'
        assert termios.tcgetattr(slave) == before
        print('Editor assistance and keyboard TUI passed: Shift, Caps Lock, Shift+Caps, symbols, Unicode, fields, editors, navigation mode changes, Shift+Enter and terminal restoration.')
    finally:
        if process.poll() is None: process.terminate(); process.wait(timeout=5)
        os.close(master); os.close(slave)
