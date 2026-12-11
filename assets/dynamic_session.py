"""F1 dynamic session: one JSON request, streamed JSON events, cooperative stop."""
import json
import sys
import threading
import time
from pathlib import Path

_lock = threading.Lock()
def emit(kind, message, script='', data=None):
    # Keep the transport bounded even for scripts producing huge messages.
    with _lock:
        event = dict(kind=kind, message=str(message)[:16000], script=script)
        if data is not None:
            event['data'] = data
        encoded = json.dumps(event, ensure_ascii=True)
        if len(encoded.encode('utf-8')) > 240000:
            encoded = json.dumps(dict(kind='warn', message='Capture event exceeded transport limit; request skipped', script=script))
        print(encoded, flush=True)

def main():
    import frida
    request = json.loads(sys.stdin.readline())
    sources = request['scripts']
    bridge = ''
    if int(frida.__version__.split('.')[0]) >= 17 and any('Java' in s['source'] for s in sources):
        try:
            import frida_tools
            path = Path(frida_tools.__file__).parent / 'bridges' / 'java.js'
            bridge = path.read_text(encoding='utf-8') + '\nglobalThis.Java = bridge;\n'
        except (ImportError, OSError) as error:
            raise RuntimeError('Java scripts on Frida 17+ require frida-tools in the same Python environment; set F1_FRIDA_PYTHON.') from error
    stop = threading.Event()
    def control():
        try:
            for line in sys.stdin:
                if json.loads(line).get('cmd') == 'stop':
                    break
        finally:
            stop.set()
    threading.Thread(target=control, daemon=True).start()
    device = frida.get_device(request['device'], timeout=5)
    session = None
    scripts = []
    suspended = None
    closing = False
    def detached(reason, *args):
        if not closing:
            emit('warn', 'Session detached: ' + str(reason))
        stop.set()
    try:
        if stop.is_set():
            return 0
        if request['spawn']:
            emit('command', 'device.spawn(' + request['package'] + ')')
            suspended = device.spawn([request['package']])
            pid = suspended
        else:
            deadline = time.monotonic() + request.get('wait_seconds', 0)
            waiting = False
            while not stop.is_set():
                apps = device.enumerate_applications(identifiers=[request['package']], scope='minimal')
                app = next((a for a in apps if a.identifier == request['package'] and a.pid), None)
                if app is not None:
                    pid = app.pid
                    break
                if time.monotonic() >= deadline:
                    raise RuntimeError('Application is not running. Launch it first, or choose Spawn mode.')
                if not waiting:
                    emit('info', 'Waiting for application: ' + request['package'])
                    waiting = True
                stop.wait(0.25)
            if stop.is_set():
                return 0
        emit('command', 'device.attach(' + str(pid) + ')')
        session = device.attach(pid)
        session.on('detached', detached)
        for source in sources:
            if stop.is_set():
                break
            name = source['name']
            emit('command', 'session.create_script(' + name + '); script.load()')
            script = session.create_script(bridge + source['source'], name=name)
            scripts.append(script)
            def message(event, data, name=name):
                kind = event.get('type')
                if kind == 'send':
                    payload = event.get('payload')
                    if name == 'f1-api-capture.js' and isinstance(payload, dict) and payload.get('kind') == 'f1-http-request':
                        emit('http-request', 'Observed ' + str(payload.get('method', '')) + ' ' + str(payload.get('url', '')), name, payload)
                    else:
                        emit('output', json.dumps(payload, ensure_ascii=False), name)
                elif kind == 'error':
                    emit('error', event.get('stack', event.get('description', 'Script error')), name)
            script.on('message', message)
            script.set_log_handler(lambda level, text, name=name: emit(level, text, name))
            script.load()
        if suspended is not None:
            device.resume(suspended)
            suspended = None
        if not stop.is_set():
            emit('ready', 'Instrumentation active; stop to unload scripts and detach')
            stop.wait()
    finally:
        closing = True
        for script in reversed(scripts):
            try:
                script.unload()
            except Exception as error:
                emit('warn', 'Unload: ' + str(error))
        if session is not None:
            try:
                session.detach()
            except Exception as error:
                emit('warn', 'Detach: ' + str(error))
        if suspended is not None:
            # Never leave a spawned process suspended after setup failure/cancel.
            try:
                device.resume(suspended)
            except Exception as error:
                emit('warn', 'Resume: ' + str(error))
        emit('stopped', 'Scripts unloaded; session closed')
    return 0

if __name__ == '__main__':
    try:
        sys.exit(main())
    except Exception as error:
        emit('error', str(error))
        sys.exit(1)
