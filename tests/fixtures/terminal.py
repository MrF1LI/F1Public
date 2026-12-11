"""Small PTY harness for synthetic TUI workflows; restores and checks terminal state."""
import fcntl
import os
import pty
import select
import struct
import subprocess
import termios
import time

class Terminal:
    def __init__(self, args, env, cwd, rows=42, columns=170):
        self.master, self.slave = pty.openpty()
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack('HHHH', rows, columns, 0, 0))
        self.before = termios.tcgetattr(self.slave)
        self.process = subprocess.Popen(args, stdin=self.slave, stdout=self.slave, stderr=self.slave, env=env, cwd=cwd)
        self.output = bytearray()
        self.responded = False

    def drain(self, seconds=.15):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if select.select([self.master], [], [], .02)[0]:
                try:
                    chunk = os.read(self.master, 65536)
                except OSError:
                    break
                self.output.extend(chunk)
                if not self.responded and b'\x1b[5n' in self.output:
                    os.write(self.master, b'\x1b[6;16;8t\x1b[0n')
                    self.responded = True
                if b'\x1b[6n' in chunk:
                    os.write(self.master, b'\x1b[1;1R')

    def key(self, value):
        os.write(self.master, value)
        self.drain()

    def text(self, value):
        self.key(b'\x1b[200~' + value.encode() + b'\x1b[201~')

    def wait(self, predicate, seconds=15):
        end = time.monotonic() + seconds
        while not predicate():
            assert self.process.poll() is None and time.monotonic() < end, bytes(self.output[-5000:]).decode(errors='replace')
            self.drain(.08)

    def finish(self):
        end=time.monotonic()+8
        while self.process.poll() is None and time.monotonic()<end:self.drain(.1)
        assert self.process.poll() is not None,bytes(self.output[-5000:]).decode(errors="replace")
        self.drain()
        assert self.process.returncode == 0
        assert termios.tcgetattr(self.slave) == self.before, 'Terminal settings were not restored'

    def close(self):
        if self.process.poll() is None:
            self.process.terminate()
            self.process.wait(timeout=8)
        os.close(self.master)
        os.close(self.slave)
