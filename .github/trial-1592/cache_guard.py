"""Check eviction order immediately before the trial cache is reserved."""
import json
import os
import sys
import urllib.request

repo = os.environ['GITHUB_REPOSITORY']
token = os.environ['GH_TOKEN']
size = int(sys.argv[1])

def get(path):
    request = urllib.request.Request('https://api.github.com/repos/' + repo + path,
        headers={'Authorization': 'Bearer ' + token, 'Accept': 'application/vnd.github+json',
                 'X-GitHub-Api-Version': '2022-11-28'})
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.load(response)

# Verified repository limit before starting this seed. The workflow token cannot
# read the storage-limit endpoint; the live cache list is checked below.
limit = 10_000_000_000
caches = []
for page in range(1, 101):
    batch = get(f'/actions/caches?per_page=100&page={page}')['actions_caches']
    caches.extend(batch)
    if len(batch) < 100:
        break
else:
    sys.exit('Cache list too long to verify')
print(json.dumps({'archive_bytes': size, 'limit_bytes': limit, 'caches': caches}, indent=2), flush=True)
main = [c for c in caches if c['ref'] == 'refs/heads/main']
protected = set()
for prefix in ('jbotci-test-target-', 'jbotci-cargo-home-'):
    matches = [c for c in main if c['key'].startswith(prefix)]
    if not matches:
        sys.exit('Cannot find main cache: ' + prefix)
    protected.add(max(matches, key=lambda c: c['created_at'])['id'])
if any(c['key'].startswith('jbotci-1592-off-') for c in caches):
    sys.exit('A trial target cache already exists')
total = sum(c['size_in_bytes'] for c in caches) + size
for cache in sorted(caches, key=lambda c: c['last_accessed_at']):
    if total <= limit:
        break
    if cache['id'] in protected:
        sys.exit('Save could evict a protected cache')
    total -= cache['size_in_bytes']
if total > limit:
    sys.exit('Insufficient cache capacity')
