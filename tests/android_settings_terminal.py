"""Synthetic ADB/Frida/certificate integration; never connects to a real device."""
import json, os, subprocess, sys, tempfile, time, shlex
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent/'fixtures'))
from terminal import Terminal
binary = str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-android-settings-') as directory:
    home = Path(directory)
    mock = home/'adb'; state=home/'device.json'; log=home/'adb.jsonl'
    state.write_text(json.dumps(dict(version=None,running=False,root=True)))
    mock.write_text('''#!/usr/bin/env python3
import json,os,sys,shlex
from pathlib import Path
home=Path(os.environ['F1_ANDROID_FIXTURE']);statefile=home/'device.json';state=json.loads(statefile.read_text());args=sys.argv[1:]
with (home/'adb.jsonl').open('a') as f:f.write(json.dumps(args)+'\\n')
if args[:1]==['devices']:
 print('List of devices attached\\nalpha device product:test model:Test_A transport_id:1\\nbeta device product:test model:Test_B transport_id:2\\nlocked unauthorized\\noffline offline');sys.exit()
assert args[0]=='-s' and args[1] in ('alpha','beta'),args
args=args[2:]
if args[0]=='push':
 dst=home/'remote'/args[2].lstrip('/');dst.parent.mkdir(parents=True,exist_ok=True);dst.write_bytes(Path(args[1]).read_bytes());print('1 file pushed');sys.exit()
assert args[0]=='shell',args
script=args[1]
if script.startswith('su -c '):
 if not state['root']:print('su: permission denied',file=sys.stderr);sys.exit(1)
 script=shlex.split(script)[2]
if script=='id -u': print('0' if state['root'] and args[1].startswith('su ') else '2000')
elif script.startswith('getprop ro.product.manufacturer;'): print('Fixture\\nTest device\\n14\\n34\\narm64-v8a\\n10')
elif script=='getprop ro.product.cpu.abi':print('arm64-v8a')
elif script=='getprop ro.build.version.sdk':print('34')
elif script=='am get-current-user':print('10')
elif script=='pidof frida-server || true': print('4567' if state['running'] else '')
elif script.startswith('if [ -x /data/local/tmp/frida-server'):print(state['version'] or '')
elif script.startswith('mktemp -d '):print('/data/local/tmp/f1-device.fixture')
elif script.startswith('chmod 755 '):pass
elif script.endswith('/frida-server --version') or script.endswith("/frida-server' --version"):print('17.5.1')
elif 'mv ' in script and '/data/local/tmp/frida-server' in script:state['version']='17.5.1'
elif 'nohup /data/local/tmp/frida-server' in script:state['running']=True;print('Started Frida server PID 4567 (device loopback only)')
elif "PID belongs to another executable" in script:state['running']=False;print('F1 Frida server stopped')
elif script.startswith('sh '):
 scriptpath=shlex.split(script)[1];text=(home/'remote'/scriptpath.lstrip('/')).read_text()
 assert 'trust=/apex/com.android.conscrypt/cacerts' in text and 'nsenter -t' in text and 'cmp -s' in text and '@STAGE@' not in text
 print('F1_CERT|/apex/com.android.conscrypt/cacerts/12345678.0|'+str(state.get('partial',0)))
elif script.startswith(('rm -rf ','mkdir -p ')):pass
elif script.startswith('am start --user 10 -a android.settings.SECURITY_SETTINGS'): print('Starting: Intent')
else: print('Unhandled fixture command: '+script,file=sys.stderr);sys.exit(1)
statefile.write_text(json.dumps(state))
'''); mock.chmod(0o755)
    frida=home/'frida';frida.write_text('#!/bin/sh\nprintf "17.5.1\\n"\n');frida.chmod(0o755)
    env=dict(os.environ,HOME=directory,XDG_DATA_HOME=str(home/'data'),F1_ADB=str(mock),F1_FRIDA=str(frida),F1_ANDROID_FIXTURE=directory,TERM='xterm-256color',TERM_PROGRAM='xterm')
    for name in ['F1_PROJECT','F1_PACKAGE','ANDROID_SERIAL','TMUX','LC_TERMINAL','WEZTERM_EXECUTABLE']:env.pop(name,None)
    def cli(*args,fail=False,extra=None):
        result=subprocess.run([binary,*map(str,args)],cwd=home,env=dict(env,**(extra or {})),capture_output=True,text=True,timeout=180 if "--download" in sys.argv else 30)
        if fail:assert result.returncode!=0,(args,result.stdout);return result
        assert result.returncode==0,(args,result.stdout,result.stderr)
        return result.stdout
    devices=json.loads(cli('device','list','--json'));assert [d['state'] for d in devices]==['device','device','unauthorized','offline']
    cli('device','info',fail=True)
    cli('device','use','locked',fail=True);cli('device','use','beta')
    prefs=next(home.rglob('android-device.json'));assert json.loads(prefs.read_text())['selected']=='beta'
    info=json.loads(cli('device','info','--json'));assert info['serial']=='beta' and info['user']==10 and info['root']=='Su'
    assert json.loads(cli('--device','alpha','device','info','--json'))['serial']=='alpha'
    assert json.loads(cli('device','info','--json',extra={'ANDROID_SERIAL':'alpha'}))['serial']=='alpha'
    assert 'beta' in cli('shell','-c','device info --json')
    status=json.loads(cli('device','frida','status','--json'));assert status['host_version']=='17.5.1' and status['server_version'] is None
    elf=bytearray(64);elf[:4]=b'\x7fELF';elf[4]=2;elf[5]=1;elf[18]=183
    server=home/'server';server.write_bytes(elf)
    bad=home/'bad-server';bad.write_bytes(b'invalid ELF')
    cli('device','frida','install','--server',bad,fail=True)
    cli('device','frida','install','--server',server)
    assert json.loads(cli('device','frida','status','--json'))['server_version']=='17.5.1'
    cli('device','frida','start');assert json.loads(state.read_text())['running']
    cli('device','frida','install','--server',server,fail=True)
    cli('device','frida','stop');assert not json.loads(state.read_text())['running']
    ca=home/'ca.pem';key=home/'private.key'
    subprocess.run(['openssl','req','-x509','-newkey','rsa:2048','-nodes','-days','1','-subj','/CN=F1 Fixture CA','-addext','basicConstraints=critical,CA:TRUE','-keyout',str(key),'-out',str(ca)],check=True,capture_output=True)
    original=ca.read_bytes();details=json.loads(cli('device','certificate','inspect',ca,'--json'));assert len(details['subject_hash'])==8 and len(details['sha256'])==64
    der=home/'ca.der';subprocess.run(['openssl','x509','-in',str(ca),'-outform','DER','-out',str(der)],check=True)
    assert json.loads(cli('device','certificate','inspect',der,'--json'))['sha256']==details['sha256']
    bundle=home/'bundle.pem';bundle.write_bytes(original*2);cli('device','certificate','inspect',bundle,fail=True)
    private=home/'private.pem';private.write_bytes(key.read_bytes());cli('device','certificate','inspect',private,fail=True)
    result=json.loads(cli('device','certificate','install',der,'--store','user','--json'))
    assert result['manual_confirmation'] and not result['installed'] and '/storage/emulated/10/Download/' in result['device_path']
    result=json.loads(cli('device','certificate','install',ca,'--store','system','--json'));assert result['installed'] and not result['manual_confirmation']
    partial=json.loads(state.read_text());partial['partial']=2;state.write_text(json.dumps(partial))
    result=json.loads(cli('device','certificate','install',ca,'--store','system','--json'));assert not result['installed'] and 'partial' in result['message']
    partial['partial']=0;state.write_text(json.dumps(partial))
    assert ca.read_bytes()==original and not (home/(details['subject_hash']+'.0')).exists()
    saved=json.loads(state.read_text());saved['root']=False;state.write_text(json.dumps(saved))
    cli('device','certificate','install',ca,'--store','system',fail=True)
    if '--download' in sys.argv:
        cli('device','frida','install') # official HTTPS release, mock device only
    terminal=Terminal([binary],env,home,rows=42,columns=150)
    try:
        terminal.wait(lambda:b'Projects' in terminal.output)
        terminal.key(b's');terminal.key(b'\x1b[B');terminal.key(b'\x1b[B');terminal.key(b'\x1b[B')
        terminal.wait(lambda:b'SSL certificates' in terminal.output and b'17.5.1' in terminal.output)
        terminal.key(b'\r') # enter Android content
        terminal.key(b'\t');terminal.key(b'\t') # certificate module
        terminal.key(b'\r');terminal.wait(lambda:b'Choose CA certificate' in terminal.output)
        terminal.key(b'g');terminal.key(b'\x15');terminal.text(str(ca));terminal.key(b'\r')
        terminal.wait(lambda:b'Certificate ready' in terminal.output)
        terminal.key(b'\x1b[B');terminal.key(b'\r');terminal.wait(lambda:b'Install CA certificate?' in terminal.output)
        terminal.key(b'\x1b') # cancel must not install
        terminal.key(b'q');terminal.finish()
    finally:terminal.close()
    cli('device','use','--clear');assert json.loads(prefs.read_text())['selected'] is None
    assert not any('uninstall' in row for row in log.read_text().splitlines())
print('Android device CLI/shell/TUI: selection, precedence, versions, ELF validation, Frida lifecycle, CA conversion/user confirmation/root checks, and file-picker cancellation passed (mock ADB only).')
