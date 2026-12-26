#!/bin/bash
# ./sign.sh 1.2.3 Imagecom.exe [key.pem]   adds the signature to the end of Imagecom.exe
# Installed copies only accept updates signed with .signing/windows-update.pem. Back it up; it is never committed.
set -euo pipefail
key=${3:-$(dirname "$0")/../.signing/windows-update.pem}
{ printf %s "$1"; cat "$2"; } | openssl dgst -sha256 -sign "$key" | python3 -c '
import sys
der = sys.stdin.buffer.read()
# SEQUENCE { INTEGER r, INTEGER s } → 32 bytes each
def number(i): return i + 2 + der[i + 1], int.from_bytes(der[i + 2 : i + 2 + der[i + 1]], "big").to_bytes(32, "big")
i, r = number(2)
sys.stdout.buffer.write(r + number(i)[1])' >> "$2"
