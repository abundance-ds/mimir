"""One-time check on an empty macOS Actions runner."""
import json
import os
from pathlib import Path
import subprocess as sp
import time

app = '/Applications/Mimir.app'
root = Path(os.environ['RUNNER_TEMP']) / 'MimirReleaseQA'
root.mkdir()
doc = root / 'release-check.md'
doc.write_text('First launch fixture.\n')
settings = Path.home() / '.mimir' / 'settings.json'
assert not settings.exists()
settings.parent.mkdir(parents=True, exist_ok=True)
settings.write_text(json.dumps({'editor': {'identitySetupComplete': True, 'mimirWorkspaceFolder': str(root)}}))
cli = str(Path.cwd() / 'bin/mimir.mjs')
marker = 'Mimir 0.5.2 release save check'
term_marker = root / 'terminal-result.txt'

def run(*args, **kw):
    return sp.run(args, text=True, capture_output=True, timeout=18, **kw)

def wait(operation, description, seconds=38):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if operation():
            print('PASS', description, flush=True)
            return
        time.sleep(1)
    raise RuntimeError(description)

def call(tool, args):
    p = run('node', cli, 'call', tool, json.dumps(args), cwd=root)
    if p.returncode:
        return None
    return json.loads(p.stdout)

def keys(script):
    result = run('osascript', '-e', 'tell application "System Events"\n' + script + '\nend tell')
    if result.returncode:
        raise RuntimeError(result.stderr.strip())

def open_app():
    run('open', '-a', app, check=True)
    wait(lambda: call('mimir_state', {}) is not None, 'Workbench answers after launch')

open_app()
run('open', '-a', app, str(doc), check=True)
wait(lambda: str(doc) in json.dumps(call('mimir_state', {'include_content': True})), 'Finder opens the test document in the workbench')
receipt = call('today_append', {'text': marker})
assert marker in json.dumps(receipt), receipt
wait(lambda: marker in json.dumps(call('mimir_state', {'include_content': True})), 'App saves and reads the daily note')

meeting = call('meetings_prepare', {'title': 'Smoke meeting', 'workspace_path': str(root)})
assert meeting and meeting.get('id') and meeting.get('title') == 'Smoke meeting', meeting
agenda = '## Agenda\nTest the installed Scribe workbench.'
saved = call('meetings_update', {'meeting_id': meeting['id'], 'notes': agenda,
                                 'expected_notes_revision': meeting['notesRevision']})
assert saved, 'Scribe could not save the test agenda'
wait(lambda: (call('meetings_get', {'meeting_id': meeting['id']}) or {}).get('notes') == agenda,
     'Scribe prepares a meeting and saves the agenda')

# Try the editor and terminal through their normal keyboard shortcuts.
ui_errors = []
try:
    keys('key code 19 using command down\ndelay 0.3\nkeystroke "Release editor save"\nkeystroke "s" using command down')
    wait(lambda: 'Release editor save' in doc.read_text(), 'Editor saves the test document on disk', 8)
except (RuntimeError, sp.TimeoutExpired) as e:
    ui_errors.append(str(e))
try:
    keys('keystroke "p" using command down\ndelay 0.5\nkeystroke "0" using command down\ndelay 2')
    command = 'echo terminal-verified > ' + str(term_marker)
    sp.run(['pbcopy'], input=command, text=True, check=True)
    keys('keystroke "v" using command down\ndelay 0.3\nkey code 36')
    wait(lambda: term_marker.exists() and term_marker.read_text().strip() == 'terminal-verified', 'Terminal Activity executes a shell command', 8)
except (RuntimeError, sp.TimeoutExpired) as e:
    ui_errors.append(str(e))
run('osascript', '-e', 'tell application id "com.abundanceds.mimir" to quit', check=True)
wait(lambda: run('pgrep', '-f', '^/Applications/Mimir.app/Contents/MacOS/').returncode == 1, 'App quits')
open_app()
wait(lambda: marker in json.dumps(call('mimir_state', {'include_content': True})), 'Saved note survives quit and relaunch')
wait(lambda: (call('meetings_get', {'meeting_id': meeting['id']}) or {}).get('notes') == agenda,
     'Scribe reloads the meeting agenda after relaunch')
for error in ui_errors:
    print('UI check incomplete:', error, flush=True)
if ui_errors:
    raise SystemExit(1)
