"""AI skill lifecycle through CLI/shell using local manifests; no provider or device needed."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

binary = str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix='f1-ai-skills-') as directory:
    home = Path(directory)
    env = dict(os.environ, HOME=str(home), XDG_DATA_HOME=str(home / 'data'))
    for key in ['F1_PROJECT', 'F1_PACKAGE', 'ANDROID_SERIAL']:
        env.pop(key, None)

    def cli(*args, ok=True):
        result = subprocess.run([binary, *args], cwd=home, env=env,
                                capture_output=True, text=True, timeout=15)
        assert (result.returncode == 0) == ok, (args, result.stdout, result.stderr)
        return json.loads(result.stdout) if ok else result

    entries = cli('ai', 'skill', 'list', '--json')
    assert {s['id'] for s in entries} == {'analysis', 'dynamic', 'poc', 'deobfuscation', 'endpoints', 'endpoint-review', 'poc-run', 'vulnerability-scan'}
    assert all(s['enabled'] and s['built_in'] for s in entries)
    manifest = cli('ai', 'skill', 'show', 'analysis', '--json')
    assert manifest['version'] == 1 and manifest['id'] == 'analysis'
    assert 'instructions' in manifest and 'enabled' not in manifest

    custom = dict(version=1, id='ctf-helper', name='CTF helper',
                  description='Inspect CTF dependencies',
                  instructions='Read manifest and relevant source before conclusions.',
                  tools=['read_file', 'search_project'])
    source = home / 'ctf-helper.json'
    source.write_text(json.dumps(custom))
    installed = cli('ai', 'skill', 'install', str(source), '--json')
    assert installed['id'] == 'ctf-helper' and not installed['built_in']
    cli('ai', 'skill', 'install', str(source), '--json', ok=False)
    custom['instructions'] = 'Read referenced classes before drawing conclusions.'
    source.write_text(json.dumps(custom))
    cli('ai', 'skill', 'install', str(source), '--replace', '--json')
    assert cli('ai', 'skill', 'show', 'ctf-helper', '--json')['instructions'] == custom['instructions']
    assert not cli('ai', 'skill', 'disable', 'ctf-helper', '--json')['enabled']
    assert cli('ai', 'skill', 'enable', 'ctf-helper', '--json')['enabled']

    session = subprocess.run([binary, 'shell', '-c', 'ai skill list --json',
                              '-c', 'ai skill show ctf-helper --json'],
                             cwd=home, env=env, capture_output=True, text=True, timeout=15)
    assert session.returncode == 0 and 'ctf-helper' in session.stdout and custom['instructions'] in session.stdout, (session.stdout, session.stderr)
    cli('ai', 'skill', 'remove', 'analysis', '--json', ok=False)
    assert not cli('ai', 'skill', 'disable', 'poc', '--json')['enabled']
    assert cli('ai', 'skill', 'enable', 'poc', '--json')['enabled']

    unknown = dict(custom, id='bad-tool', tools=['shell_execute_everything'])
    source.write_text(json.dumps(unknown))
    cli('ai', 'skill', 'install', str(source), '--json', ok=False)
    cli('ai', 'skill', 'remove', 'ctf-helper', '--json')
    assert all(s['id'] != 'ctf-helper' for s in cli('ai', 'skill', 'list', '--json'))
    assert not any(home.rglob('project.json')), 'Skill management must not create project files'

    # Explicit selection is validated before credentials or any provider connection.
    source.write_text(json.dumps(custom))
    cli('ai', 'skill', 'install', str(source), '--json')
    cli('ai', 'skill', 'disable', 'ctf-helper', '--json')
    project = home / 'Project'
    project.mkdir()
    (project / 'project.json').write_text(json.dumps(dict(
        version=2, name='Skill selection', path=str(project),
        created_at='2026-11-27T00:00:00Z', modified_at='2026-11-27T00:00:00Z', apks=[])))
    cli('ai', 'profile', 'add', 'fixture', '--provider', 'openai-compatible',
        '--model', 'fixture', '--endpoint', 'http://127.0.0.1:9', '--auth', 'none', '--json')
    disabled = cli('--project', str(project), 'ai', 'ask', 'Inspect this project',
                   '--profile', 'fixture', '--skill', 'ctf-helper', ok=False)
    assert 'disabled' in disabled.stderr and 'ctf-helper' in disabled.stderr
    missing = cli('--project', str(project), 'ai', 'ask', 'Inspect this project',
                  '--profile', 'fixture', '--skill', 'not-installed', ok=False)
    assert 'not installed' in missing.stderr and 'not-installed' in missing.stderr
print('AI skill CLI/shell passed: bundled manifests, install/update, enable/disable, removal and validation.')
