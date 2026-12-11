"""F1 Frida bridge. JSON request on stdin, JSON events on stdout. No dump files."""
import json
import sys
import threading
import time

_lock = threading.Lock()
def emit(event):
    with _lock:
        print(json.dumps(event, ensure_ascii=True), flush=True)

def main():
    try:
        import frida
    except ImportError:
        emit({'kind': 'error', 'message': 'Python Frida module missing. Install frida for this interpreter or set F1_FRIDA_PYTHON.'})
        return 1
    request = json.loads(sys.stdin.readline())
    text = request['text']
    if not text or len(text.encode('utf-8')) > 256:
        raise ValueError('Enter a literal string of 1–256 UTF-8 bytes')
    patterns = []
    for encoding, codec in [('UTF-8', 'utf-8'), ('UTF-16LE', 'utf-16le')]:
        if request['encoding'] in ('both', encoding):
            value = text.encode(codec)
            patterns.append({'encoding': encoding, 'pattern': value.hex(' '), 'length': len(value)})
    configuration = {'patterns': patterns, 'chunkSize': 1024 * 1024, 'maxMatches': 1000}
    device = frida.get_device(request['device'], timeout=5)
    apps = device.enumerate_applications(identifiers=[request['package']], scope='minimal')
    target = next((app for app in apps if app.identifier == request['package'] and app.pid), None)
    if target is None:
        raise RuntimeError('Selected application is not running. Launch it on Android, then scan again.')
    session = None
    script = None
    done = threading.Event()
    cancelled = threading.Event()
    terminal = threading.Event()
    def message(event, data):
        if event.get('type') == 'send':
            payload = event['payload']
            emit(payload)
            if payload.get('kind') in ('complete', 'error'):
                terminal.set()
                done.set()
        elif event.get('type') == 'error':
            emit({'kind': 'error', 'message': event.get('stack', event.get('description', 'Frida script error'))})
            terminal.set()
            done.set()
    def control():
        for line in sys.stdin:
            if json.loads(line).get('cmd') == 'cancel':
                cancelled.set()
                try:
                    script.post({'type': 'cancel'})
                except Exception:
                    pass
                return
        cancelled.set()
        try:
            script.post({'type': 'cancel'})
        except Exception:
            pass
    try:
        session = device.attach(target.pid)
        session.on('detached', lambda reason, *args: (emit({'kind': 'error', 'message': 'Frida detached: ' + str(reason)}) if not terminal.is_set() else None, done.set()))
        source = request['agent'].replace('__CONFIG__', json.dumps(configuration))
        script = session.create_script(source, name='f1-memory-scanner')
        script.on('message', message)
        script.load()
        threading.Thread(target=control, daemon=True).start()
        deadline = time.monotonic() + 120
        cancel_deadline = None
        while not done.wait(0.1):
            if cancelled.is_set():
                cancel_deadline = cancel_deadline or time.monotonic() + 3
                if time.monotonic() > cancel_deadline:
                    emit({'kind': 'complete', 'cancelled': True})
                    break
            if time.monotonic() > deadline:
                emit({'kind': 'error', 'message': 'Memory scan timed out after 120 seconds; partial results retained'})
                break
    finally:
        terminal.set()
        if script is not None:
            try:
                script.unload()
            except Exception:
                pass
        if session is not None:
            try:
                session.detach()
            except Exception:
                pass
    return 0

if __name__ == '__main__':
    try:
        sys.exit(main())
    except Exception as error:
        emit({'kind': 'error', 'message': str(error) + ' · Check the selected USB device, running app, and matching frida-server/Gadget.'})
        sys.exit(1)
