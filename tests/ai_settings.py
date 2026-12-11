"""AI configuration across the CLI, shell, and terminal UI; no provider requests."""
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
with tempfile.TemporaryDirectory(prefix='f1-ai-settings-') as directory:
    home = Path(directory)
    env = dict(os.environ, HOME=directory, XDG_DATA_HOME=str(home/'data'), TERM='xterm-256color', TERM_PROGRAM='xterm', NO_COLOR='1')
    for name in ['F1_PROJECT', 'F1_PACKAGE', 'TMUX', 'LC_TERMINAL', 'WEZTERM_EXECUTABLE']:
        env.pop(name, None)
    env['F1_FIXTURE_AI_KEY'] = 'fixture-key-never-displayed'

    def run(*args, code=0):
        result = subprocess.run([binary, '--json', *args], env=env, cwd=home, capture_output=True, text=True, timeout=10)
        assert result.returncode == code, (args, result.returncode, result.stdout, result.stderr)
        assert env['F1_FIXTURE_AI_KEY'] not in result.stdout + result.stderr
        return json.loads(result.stdout) if code == 0 else result

    status = run('ai', 'status')
    settings_path = Path(status['path'])
    assert not settings_path.exists() and status['analysis_available'] is True
    run('ai', 'profile', 'add', 'Local Qwen', '--provider', 'ollama', '--model', 'qwen3:8b')
    run('ai', 'profile', 'add', 'Cloud', '--provider', 'openai', '--model', 'configured-model', '--env-var', 'F1_FIXTURE_AI_KEY')
    assert run('ai', 'credential', 'status', 'Cloud')['status'] == 'available'
    assert run('ai', 'credential', 'status', 'Local Qwen')['status'] == 'not-required'
    run('ai', 'profile', 'use', 'Cloud')
    assert run('ai', 'status')['active'] == 'Cloud'
    run('ai', 'profile', 'set', 'Cloud', '--output-tokens', '2048', '--save-history', 'true')
    assert run('ai', 'profile', 'show', 'Cloud')['output_tokens'] == 2048
    run('ai', 'profile', 'set', 'Cloud', '--name', 'Renamed')
    assert run('ai', 'status')['active'] == 'Renamed'
    run('ai', 'profile', 'set', 'Renamed', '--name', 'Cloud')
    before = settings_path.read_bytes()
    for args in [
        ['ai', 'profile', 'set', 'Cloud', '--endpoint', 'https://secret:password@example.com'],
        ['ai', 'profile', 'set', 'Cloud', '--output-tokens', '999999'],
        ['ai', 'profile', 'set', 'Cloud', '--env-var', 'actual-key-value'],
        ['ai', 'profile', 'add', 'Cloud', '--provider', 'ollama', '--model', 'test'],
    ]:
        run(*args, code=1)
        assert settings_path.read_bytes() == before
    result = subprocess.run([binary, 'shell', '-c', 'ai profile use "Local Qwen"', '-c', 'ai status'], env=env, cwd=home, capture_output=True, text=True, timeout=10)
    assert result.returncode == 0, result.stderr
    assert run('ai', 'status')['active'] == 'Local Qwen'

    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 35, 120, 0, 0))
    before_termios = termios.tcgetattr(slave)
    proc = subprocess.Popen([binary], stdin=slave, stdout=slave, stderr=slave, env=env, cwd=home)
    output = bytearray()
    responded = False

    def drain(seconds=.2):
        global responded
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if select.select([master], [], [], .03)[0]:
                try:
                    chunk = os.read(master, 65536)
                except OSError:
                    break
                output.extend(chunk)
                if not responded and b'\x1b[5n' in output:
                    os.write(master, b'\x1b[6;16;8t\x1b[0n')
                    responded = True

    def key(value, seconds=.15):
        os.write(master, value)
        drain(seconds)

    try:
        drain(1.8)
        key(b's', .4)
        assert b'AI profiles' in output and b'Local Qwen' in output
        key(b'n')
        key(b'\x1b[200~Terminal profile\x1b[201~')
        key(b'\r')
        key(b'\t')
        key(b'\r')  # provider -> Anthropic
        key(b'\r')  # provider -> Ollama
        key(b'\t')
        key(b'\r')  # edit model
        key(b'\x1b[200~qwen3:local\x1b[201~')
        key(b'\x13', .4)
        profiles = json.loads(settings_path.read_text())['profiles']
        profile = next(p for p in profiles if p['name'] == 'Terminal profile')
        assert profile['provider'] == 'ollama' and profile['model'] == 'qwen3:local'
        key(b'u', .3)
        assert run('ai', 'status')['active'] == 'Terminal profile'
        key(b'q', .3)
        assert proc.wait(timeout=8) == 0
        assert termios.tcgetattr(slave) == before_termios
        assert env['F1_FIXTURE_AI_KEY'].encode() not in output
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=8)
        os.close(master)
        os.close(slave)

    run('ai', 'profile', 'remove', 'Terminal profile')
    assert run('ai', 'status')['active'] == 'Local Qwen'
    assert env['F1_FIXTURE_AI_KEY'] not in settings_path.read_text()
print('AI settings: CLI/shell/TUI profiles, defaults, validation, credential redaction, and terminal restoration passed')
