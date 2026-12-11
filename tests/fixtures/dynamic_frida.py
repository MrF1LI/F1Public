"""Small Frida API fixture. No access to a real Android device."""
import json
import os
from pathlib import Path
from types import SimpleNamespace
__version__='17.0.0'
def record(kind, **details):
    with Path(os.environ['F1_DYNAMIC_TRACE']).open('a') as out:
        out.write(json.dumps(dict(kind=kind, **details))+'\n')
class Script:
    def __init__(self, name, source):self.name=name; self.source=source; self.callbacks={}; self.logger=None
    def on(self, event, callback):self.callbacks[event]=callback
    def set_log_handler(self, handler):self.logger=handler
    def load(self):
        record('load',name=self.name,source=self.source)
        if 'THROW_LOAD' in self.source:raise RuntimeError('fixture script load failed')
        if 'f1_methods_done' in self.source:
            self.callbacks['message']({'type':'send','payload':{'f1_method':{'name':'onCreate','arguments':['android.os.Bundle'],'returns':'void'}}},None)
            self.callbacks['message']({'type':'send','payload':{'f1_methods_done':True}},None)
        if self.name=='f1-api-capture.js' and os.environ.get('F1_CAPTURE_FIXTURE'):
            for flow in json.loads(Path(os.environ['F1_CAPTURE_FIXTURE']).read_text()):
                self.callbacks['message']({'type':'send','payload':dict(kind='f1-http-request',**flow)},None)
        self.logger('info','console from '+self.name)
        self.callbacks['message']({'type':'send','payload':{'fixture':self.name}},None)
        if 'JS_ERROR' in self.source:self.callbacks['message']({'type':'error','stack':'fixture JavaScript exception'},None)
    def unload(self):record('unload',name=self.name)
class Session:
    def on(self, event, callback):pass
    def create_script(self, source, name):return Script(name,source)
    def detach(self):record('detach')
class Device:
    def enumerate_applications(self, identifiers, scope):return [SimpleNamespace(identifier=identifiers[0],pid=42)]
    def spawn(self, args):record('spawn',args=args);return 43
    def attach(self, pid):record('attach',pid=pid);return Session()
    def resume(self, pid):record('resume',pid=pid)
def get_device(identifier, timeout):
    assert identifier=='fixture',identifier
    record('get_device',identifier=identifier)
    return Device()
