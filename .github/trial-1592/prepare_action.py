"""Prepare a pinned cache action with a check after archive creation."""
import hashlib
from pathlib import Path
import urllib.request

url = 'https://raw.githubusercontent.com/actions/cache/caa296126883cff596d87d8935842f9db880ef25/dist/save-only/index.js'
raw = urllib.request.urlopen(url, timeout=60).read()
assert hashlib.sha256(raw).hexdigest() == '7fb63f90f06ce6a10f39d40a113f99791bffdedad5394cdad5b4dfaa644559cb'
text = raw.decode()
needle = '            core.debug(`File Size: ${archiveFileSize}`);'
assert text.count(needle) == 2
check = "\n            try { require('child_process').execFileSync('python3', [process.env.GITHUB_WORKSPACE + '/.github/trial-1592/cache_guard.py', String(archiveFileSize)], {stdio: 'inherit'}); } catch (error) { console.error('Trial cache guard refused the save:', error.message); process.exit(1); }"
text = text.replace(needle, needle + check)
action = Path('.github/trial-1592/generated-action')
action.mkdir(exist_ok=True)
(action / 'index.js').write_text(text)
(action / 'action.yml').write_text('''name: Trial cache save
inputs:
  path:
    required: true
  key:
    required: true
  enableCrossOsArchive:
    default: 'false'
runs:
  using: node24
  main: index.js
''')
