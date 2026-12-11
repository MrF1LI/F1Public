#!/usr/bin/env python3
"""Private temp-dir state; never forwards commands to ADB."""
import json
import shlex
import sys
from pathlib import Path
path=Path(__file__).with_name('device.json')
state=json.loads(path.read_text())
args=sys.argv[1:]
if args==['devices']:
    print('List of devices attached\nfixture\tdevice')
    sys.exit(0)
assert args[:2]==['-s','fixture'],args
args=args[2:]
state.setdefault('calls',[]).append(args)
try:
    if args[:2]==['reverse','--list']:
        for left,right in state.get('reverse',{}).items():print('fixture',left,right)
    elif args[:2]==['reverse','--remove']:
        state.setdefault('reverse',{}).pop(args[2],None)
    elif args[:2]==['reverse','--no-rebind']:
        assert args[2] not in state.setdefault('reverse',{}),args
        state['reverse'][args[2]]=args[3]
    elif args[:3]==['shell','settings','get']:
        print(state['settings'].get(args[4],'null'))
    elif args[:3]==['shell','settings','put']:
        key=args[4]; value=shlex.split(args[5])[0] if args[5] else ''
        if state.get('fail')==key:
            state.pop('fail')
            print('fixture: permission denied',file=sys.stderr)
            sys.exit(1)
        state['settings'][key]=value
        if key=='http_proxy' and value:
            host,port=value.split(':')
            state['settings'].update(global_http_proxy_host=host,global_http_proxy_port=port)
    elif args[:3]==['shell','settings','delete']:
        state['settings'].pop(args[4],None)
    elif args[:2]==['shell','am']:
        state['last_intent']=args
        print('Starting: fixture intent')
    else:raise AssertionError(args)
finally:
    path.write_text(json.dumps(state))
