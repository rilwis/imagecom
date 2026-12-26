#!/bin/bash
# ./sign.sh 1.2.3 Imagecom.exe [key.pem]   adds the signature to the end of Imagecom.exe
# and also writes Imagecom.exe.sig, which 1.1.3 and older need to update. Drop that file after a few releases.
# Installed copies only accept updates signed with .signing/windows-update.pem. Back it up; it is never committed.
set -euo pipefail
key=${3:-$(dirname "$0")/../.signing/windows-update.pem}
sign() {
  { printf %s "$1"; cat "$2"; } | openssl dgst -sha256 -sign "$key" | python3 -c '
import sys
der = sys.stdin.buffer.read()
# SEQUENCE { INTEGER r, INTEGER s } → 32 bytes each
def number(i): return i + 2 + der[i + 1], int.from_bytes(der[i + 2 : i + 2 + der[i + 1]], "big").to_bytes(32, "big")
i, r = number(2)
sys.stdout.buffer.write(r + number(i)[1])'
}
sign "$1" "$2" > "$2.sig"
cat "$2.sig" >> "$2"
sign "$1" "$2" > "$2.sig" # the old signature covers the whole file
