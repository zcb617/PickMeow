"""Pass the desktop's per-video limit to the bundled X downloader."""

import importlib.util
import json
import sys
from pathlib import Path


def main(module):
    content_length = None
    check_headers = module.check_headers

    def checked_headers(response, limit):
        nonlocal content_length
        try:
            return check_headers(response, limit)
        except module.MediaError as exc:
            if str(exc) == 'size':
                # A conflicting length is not proof of an oversized video.
                lengths = response.headers.get_all('Content-Length', [])
                if len(lengths) != 1 or 'Transfer-Encoding' in response.headers:
                    raise module.MediaError('incomplete') from None
                length = int(lengths[0])
                if limit < length <= (1 << 64) - 1:
                    content_length = length
            raise

    # This module instance is private to this single-download subprocess.
    module.check_headers = checked_headers
    try:
        request = json.load(sys.stdin)
        limit = request['max_bytes']
        if type(limit) is not int or limit <= 0:
            raise module.MediaError('size')
        if Path(request['directory']) != Path.cwd():
            raise module.MediaError('http')
        result = module.download(request['url'], limit)
    except module.MediaError as exc:
        report = {'error': str(exc)}
        if str(exc) == 'size' and content_length is not None:
            report['content_length'] = content_length
        print(json.dumps(report))
        return 1
    except Exception:
        print(json.dumps({'error': 'http'}))
        return 1
    print(json.dumps(result))
    return 0


spec = importlib.util.spec_from_file_location('x_workspace_download', sys.argv[1])
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
sys.exit(main(module))
