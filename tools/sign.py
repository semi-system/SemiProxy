"""Signs a program for Windows, if there is something to sign with: SIGNING_CERTIFICATE (a .p12 in base64) and SIGNING_PASSWORD.

Usage: sign.py FILE...
"""

import base64
import os
import subprocess
import sys
import tempfile
from pathlib import Path


def sign(*files):
    certificate, password = os.environ.get("SIGNING_CERTIFICATE"), os.environ.get("SIGNING_PASSWORD")
    if not certificate or not password:
        return
    with tempfile.TemporaryDirectory() as folder:
        key = Path(folder) / "certificate.p12"
        key.write_bytes(base64.b64decode(certificate))
        command = ["signtool", "sign", "/q", "/f", key, "/p", password, "/fd", "sha256", "/d", "SemiProxy",
                   "/du", "https://github.com/semi-system/SemiProxy"]
        for file in files:
            # Without the time the signature ends with the certificate, which is better than no release.
            timed = [*command, "/tr", "http://timestamp.digicert.com", "/td", "sha256", file]
            if subprocess.run(timed, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode != 0:
                # Not with `check`, which would write the command and with it the password into the log.
                if subprocess.run([*command, file]).returncode != 0:
                    sys.exit(f"{file} cannot be signed")
                print(f"{file} is signed without the time")
            else:
                print(f"{file} is signed")


if __name__ == "__main__":
    sign(*sys.argv[1:])
