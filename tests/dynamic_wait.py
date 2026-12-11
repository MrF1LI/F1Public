"""Exercise the actual Frida bridge with an isolated fake module; no device access."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

BRIDGE = Path(__file__).resolve().parents[1] / "assets/dynamic_session.py"
FRIDA = '''
import os
from types import SimpleNamespace
__version__ = '16.0.0'
def record(text):
    with open(os.environ['F1_MOCK_TRACE'], 'a') as out:
        out.write(text + '\\n')
class Script:
    def on(self, *args): pass
    def set_log_handler(self, *args): pass
    def load(self): record('loaded')
    def unload(self): record('unloaded')
class Session:
    def on(self, *args): pass
    def create_script(self, *args, **kwargs): return Script()
    def detach(self): record('detached')
class Device:
    polls = 0
    def enumerate_applications(self, **kwargs):
        self.polls += 1
        if os.environ['F1_MOCK_APPEAR'] == 'yes' and self.polls >= 3:
            return [SimpleNamespace(identifier='com.fixture', pid=123)]
        return []
    def attach(self, pid):
        record('attached ' + str(pid))
        return Session()
def get_device(*args, **kwargs): return Device()
'''


class WaitForApp(unittest.TestCase):
    def exercise(self, appear):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "frida.py").write_text(FRIDA)
            trace = root / "trace"
            env = dict(os.environ, PYTHONPATH=str(root), F1_MOCK_TRACE=str(trace),
                       F1_MOCK_APPEAR="yes" if appear else "no")
            with subprocess.Popen([sys.executable, str(BRIDGE)], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  text=True, env=env) as process:
                process.stdin.write(json.dumps(dict(device="fixture", package="com.fixture",
                    spawn=False, wait_seconds=2, scripts=[dict(name="test.js", source="console.log('test');")])) + "\n")
                process.stdin.flush()
                events = []
                while True:
                    line = process.stdout.readline()
                    self.assertTrue(line, "bridge closed before the expected event")
                    event = json.loads(line)
                    events.append(event)
                    if event["kind"] == ("ready" if appear else "info"):
                        break
                process.stdin.write('{"cmd":"stop"}\n')
                process.stdin.flush()
                stdout, stderr = process.communicate(timeout=5)
                events.extend(json.loads(line) for line in stdout.splitlines())
                self.assertEqual(process.returncode, 0, stderr)
                self.assertTrue(any(event["kind"] == "stopped" for event in events))
                if appear:
                    self.assertEqual(trace.read_text().splitlines(), ["attached 123", "loaded", "unloaded", "detached"])
                else:
                    self.assertFalse(trace.exists(), "cancelled wait attached to a process")

    def test_wait_then_attach_and_cleanup(self):
        self.exercise(True)

    def test_cancel_while_waiting_never_attaches(self):
        self.exercise(False)


if __name__ == "__main__":
    unittest.main()
