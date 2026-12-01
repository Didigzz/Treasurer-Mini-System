"""Run with Python 3 and the path to a built desktop treasurer executable."""

import hashlib
import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Event, Thread
from time import monotonic, sleep


LIMIT = 150 * 1024 * 1024
CHUNK = bytes(range(256)) * 256
SLOW_CHUNKS = 12
APK = "fixture.apk"


def wait_for(predicate, app, timeout=45):
    deadline = monotonic() + timeout
    while not predicate():
        if app.poll() is not None:
            raise RuntimeError(f"treasurer exited with {app.returncode}")
        if monotonic() >= deadline:
            raise TimeoutError(f"condition not reached within {timeout}s")
        sleep(0.05)


def verify(executable, oversized):
    limit_reached, send_extra, extra_sent, done = (Event() for _ in range(4))
    digest = hashlib.sha256(CHUNK * SLOW_CHUNKS).hexdigest()
    started = None

    class Fixture(BaseHTTPRequestHandler):
        def do_GET(self):
            nonlocal started
            if self.path == "/feed":
                base = f"http://127.0.0.1:{self.server.server_port}/"
                body = json.dumps({
                    "tag_name": "v99.0.0+99999",
                    "assets": [{"name": name, "browser_download_url": base + name,
                                "size": 1 if oversized else len(CHUNK) * SLOW_CHUNKS}
                               for name in (APK, APK + ".sha256")],
                }).encode()
            elif self.path == "/" + APK + ".sha256":
                body = f"{digest}  {APK}\n".encode()
            elif self.path == "/" + APK:
                # Close-delimited body: the client must count the actual bytes.
                self.send_response(200)
                self.end_headers()
                started = monotonic()
                if oversized:
                    for _ in range(LIMIT // len(CHUNK)):
                        self.wfile.write(CHUNK)
                    limit_reached.set()
                    if send_extra.wait(45) and not done.is_set():
                        self.wfile.write(b"!")
                        extra_sent.set()
                        done.wait(45)  # Keep EOF from triggering checksum cleanup.
                else:
                    for i in range(SLOW_CHUNKS):
                        if i and done.wait(2):
                            return
                        self.wfile.write(CHUNK)
                return
            else:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with TemporaryDirectory(prefix="treasurer-updater-") as scratch, \
            ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        thread = Thread(target=server.serve_forever)
        thread.start()
        env = dict(os.environ, APPDATA=scratch, XDG_DATA_HOME=scratch,
                   TREASURER_UPDATE_FEED=f"http://127.0.0.1:{server.server_port}/feed")
        updates = Path(scratch, "com.boardinghouse.treasurer", "updates")
        target = updates / ("99999-" + APK)
        part = target.with_suffix(".apk.part")
        try:
            with subprocess.Popen([executable], cwd=scratch, env=env) as app:
                try:
                    if oversized:
                        wait_for(lambda: limit_reached.is_set() and part.exists()
                                 and part.stat().st_size == LIMIT, app)
                        send_extra.set()
                        wait_for(lambda: extra_sent.is_set() and not part.exists(), app, 10)
                        assert not target.exists()
                        print(f"PASS {scratch}: advertised 1 byte, wrote {LIMIT} bytes, "
                              "one extra byte removed the partial before EOF; no final APK")
                    else:
                        wait_for(target.exists, app)
                        elapsed = monotonic() - started
                        data = target.read_bytes()
                        actual = hashlib.sha256(data).hexdigest()
                        assert elapsed > 20 and len(data) == len(CHUNK) * SLOW_CHUNKS
                        assert actual == digest and not part.exists()
                        print(f"PASS {target}: {len(data)} bytes in {elapsed:.3f}s; "
                              f"sidecar={digest} file={actual}; no .part")
                finally:
                    done.set()
                    send_extra.set()
                    app.terminate()
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    exe = Path(sys.argv[1]).resolve(strict=True)
    verify(exe, oversized=False)
    verify(exe, oversized=True)
