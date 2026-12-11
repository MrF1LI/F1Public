"""Deterministic local provider implementing all four streaming wire formats."""
import json
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CALLS = [
    ('list_apks', {}),
    ('get_static_info', dict(package='com.test', section='components', name=None)),
    ('list_files', dict(package='com.test', filter='Main', offset=0, limit=20)),
    ('read_file', dict(package='com.test', file='sources/com/test/Main.java', start_line=1, end_line=3)),
    ('search_project', dict(package='com.test', query='token', filenames=False)),
    ('list_annotations', dict(package='com.test', file='sources/com/test/Main.java')),
    ('read_dynamic', dict(package='com.test', tab_id=None, script=None)),
]
class Server(ThreadingHTTPServer):
    daemon_threads = True
    def __init__(self):
        super().__init__(('127.0.0.1', 0), Handler)
        self.calls = []
        self.errors = []

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_POST(self):
        try: self.respond()
        except (BrokenPipeError, ConnectionResetError): pass
        except Exception as error:
            self.server.errors.append(repr(error))
            try: self.send_error(500)
            except (BrokenPipeError, ConnectionResetError): pass
    def respond(self):
        body = json.loads(self.rfile.read(int(self.headers['content-length'])))
        self.server.calls.append((self.path, body, dict(self.headers)))
        kind = self.path.split('/')[1]
        model = body['model']
        if model == 'http-error':
            self.send_response(401); self.end_headers()
            self.wfile.write(b'{"error":{"message":"fixture-header-secret"}}')
            return
        if model == 'redirect':
            self.send_response(307); self.send_header('Location', '/unexpected'); self.end_headers(); return
        if model == 'stall': time.sleep(10)
        assert 'fixture-header-secret' not in json.dumps(body)
        names = []
        if 'tools' in body:
            names = [t.get('name') or t.get('function', {}).get('name') for t in body['tools']]
            assert len(names) == len(set(names))
            assert {'list_apks', 'get_static_info', 'list_files', 'read_file', 'search_project', 'list_annotations'}.issubset(names), names
        messages = body.get('input', body.get('messages', []))
        results = [m for m in messages if m.get('type') == 'function_call_output' or m.get('role') == 'tool' or (m.get('role') == 'user' and isinstance(m.get('content'), list) and any(b.get('type') == 'tool_result' for b in m['content']))]
        second = bool(results)
        if second:
            serialized = json.dumps(results)
            if model in ['scope', 'unknown']:
                assert 'error' in serialized
            else:
                assert 'token' in serialized and 'Main' in serialized
            if kind == 'openai':
                assert body['store'] is False and 'reasoning.encrypted_content' in body['include']
                assert any(m.get('type') == 'reasoning' and m.get('encrypted_content') == 'opaque-fixture' for m in messages)
            if kind == 'anthropic':
                assert any(m.get('role') == 'assistant' and any(c.get('signature') == 'signed-fixture' for c in m.get('content', [])) for m in messages if isinstance(m.get('content'), list))
            if kind in ['compatible', 'ollama']:
                assert any(m.get('reasoning_content', m.get('thinking')) == 'private-fixture' for m in messages)
        calls = [call for call in CALLS if call[0] in names]
        if model == 'scope': calls = [('read_file', dict(package='com.test', file='../../outside', start_line=1, end_line=2))]
        if model == 'unknown': calls = [('save_report', dict(code='should not be written'))]
        tool_turn = not second and 'tools' in body and model not in ['slow', 'truncated', 'no-tools']
        self.send_response(200)
        self.send_header('Content-Type', 'application/x-ndjson' if kind == 'ollama' else 'text/event-stream')
        self.send_header('Connection', 'close')
        self.end_headers()
        def event(value):
            raw = json.dumps(value, ensure_ascii=False)
            encoded = (raw+'\n' if kind == 'ollama' else 'data: '+raw+'\r\n\r\n').encode()
            # Deliberately split UTF-8 and SSE/JSON boundaries across writes.
            for pos in range(0, len(encoded), 11):
                self.wfile.write(encoded[pos:pos+11])
            self.wfile.flush()
        if tool_turn:
            if kind == 'openai':
                output = [dict(type='reasoning', id='reason-1', summary=[], encrypted_content='opaque-fixture')]
                for i, (name, args) in enumerate(calls):
                    output.append(dict(type='function_call', call_id=f'call-{i}', name=name, arguments=json.dumps(args)))
                for item in output: event(dict(type='response.output_item.done', item=item))
                event(dict(type='response.completed', response=dict(output=output, usage=dict(input_tokens=50, output_tokens=20))))
            elif kind == 'anthropic':
                event(dict(type='message_start', message=dict(usage=dict(input_tokens=50))))
                event(dict(type='content_block_start', index=0, content_block=dict(type='thinking', thinking='private-fixture', signature='signed-fixture')))
                event(dict(type='content_block_stop', index=0))
                for i, (name, args) in enumerate(calls, 1):
                    event(dict(type='content_block_start', index=i, content_block=dict(type='tool_use', id=f'call-{i}', name=name, input={})))
                    value = json.dumps(args)
                    event(dict(type='content_block_delta', index=i, delta=dict(type='input_json_delta', partial_json=value[:len(value)//2])))
                    event(dict(type='content_block_delta', index=i, delta=dict(type='input_json_delta', partial_json=value[len(value)//2:])))
                    event(dict(type='content_block_stop', index=i))
                event(dict(type='message_delta', delta=dict(stop_reason='tool_use'), usage=dict(output_tokens=20)))
                event(dict(type='message_stop'))
            elif kind == 'compatible':
                for i, (name, args) in enumerate(calls):
                    value = json.dumps(args)
                    event(dict(choices=[dict(delta=dict(reasoning_content='private-fixture' if i == 0 else '', tool_calls=[dict(index=i, id=f'call-{i}', function=dict(name=name, arguments=value[:len(value)//2]))]), finish_reason=None)]))
                    event({'choices': [{'delta': {'tool_calls': [{'index': i, 'function': {'arguments': value[len(value)//2:]}}]}, 'finish_reason': None}]})
                event(dict(choices=[dict(delta={}, finish_reason='tool_calls')]))
                self.wfile.write(b'data: [DONE]\r\n\r\n'); self.wfile.flush()
            elif kind == 'ollama':
                event(dict(message=dict(role='assistant', content='', thinking='private-fixture', tool_calls=[dict(function=dict(name=name, arguments=args)) for name, args in calls]), done=False))
                event(dict(message=dict(role='assistant', content=''), done=True, done_reason='stop'))
            else: raise AssertionError(kind)
            return
        answer = 'Result café 🔎: sources/com/test/Main.java:2 contains token; this is static evidence.'
        if kind == 'anthropic':
            event(dict(type='message_start', message=dict(usage=dict(input_tokens=70))))
            event(dict(type='content_block_start', index=0, content_block=dict(type='text', text='')))
        for i, text in enumerate(['Result café 🔎: ', answer[len('Result café 🔎: '):]]):
            if kind == 'openai': event(dict(type='response.output_text.delta', delta=text))
            elif kind == 'anthropic': event(dict(type='content_block_delta', index=0, delta=dict(type='text_delta', text=text)))
            elif kind == 'compatible': event(dict(choices=[dict(delta=dict(content=text), finish_reason=None)]))
            else: event(dict(message=dict(role='assistant', content=text), done=False))
            if i == 0 and model == 'slow': time.sleep(10)
        if model == 'truncated': return
        if kind == 'openai': event(dict(type='response.completed', response=dict(output=[dict(type='message', role='assistant', content=[dict(type='output_text', text=answer)])], usage=dict(input_tokens=70, output_tokens=25))))
        elif kind == 'anthropic':
            event(dict(type='content_block_stop', index=0)); event(dict(type='message_delta', delta=dict(stop_reason='end_turn'), usage=dict(output_tokens=25))); event(dict(type='message_stop'))
        elif kind == 'compatible':
            event(dict(choices=[dict(delta={}, finish_reason='stop')], usage=dict(prompt_tokens=70, completion_tokens=25)))
            self.wfile.write(b'data: [DONE]\r\n\r\n'); self.wfile.flush()
        else: event(dict(message=dict(role='assistant', content=''), done=True, done_reason='stop', prompt_eval_count=70, eval_count=25))
