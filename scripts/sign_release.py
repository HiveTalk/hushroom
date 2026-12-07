#!/usr/bin/env python3
"""Pure-Python stdlib minisign (Ed25519 + BLAKE2b) signer and key generator for Hushroom releases.

Implements RFC 8032 Ed25519 over BLAKE2b-512 prehashed payloads (`ED` signature algorithm)
matching `minisign` >= 0.8 and `minisign-verify` with zero third-party dependencies.
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import os
from pathlib import Path
import secrets
import sys

# Curve25519 / Ed25519 constants (RFC 8032)
P = (1 << 255) - 19
L = (1 << 252) + 27742317777372353535851937790883648493
D = (-121665 * pow(121666, P - 2, P)) % P
I = pow(2, (P - 1) // 4, P)
BX = 15112221349535400772501151409588531511454012693041857206046113283949847762202
BY = (4 * pow(5, P - 2, P)) % P
B = (BX, BY, 1, (BX * BY) % P)


def _edwards_add(p1: tuple[int, int, int, int], p2: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    x1, y1, z1, t1 = p1
    x2, y2, z2, t2 = p2
    a = ((y1 - x1) * (y2 - x2)) % P
    b = ((y1 + x1) * (y2 + x2)) % P
    c = (t1 * 2 * D * t2) % P
    d = (2 * z1 * z2) % P
    e = (b - a) % P
    f = (d - c) % P
    g = (d + c) % P
    h = (b + a) % P
    return ((e * f) % P, (g * h) % P, (f * g) % P, (e * h) % P)


def _scalarmult(point: tuple[int, int, int, int], scalar: int) -> tuple[int, int, int, int]:
    acc = (0, 1, 1, 0)
    addend = point
    k = scalar
    while k:
        if k & 1:
            acc = _edwards_add(acc, addend)
        addend = _edwards_add(addend, addend)
        k >>= 1
    return acc


def _encodepoint(point: tuple[int, int, int, int]) -> bytes:
    x, y, z, _ = point
    zinv = pow(z, P - 2, P)
    x = (x * zinv) % P
    y = (y * zinv) % P
    return (y | ((x & 1) << 255)).to_bytes(32, "little")


def _decodepoint(s: bytes) -> tuple[int, int, int, int]:
    if len(s) != 32:
        raise ValueError("Ed25519 point must be 32 bytes")
    val = int.from_bytes(s, "little")
    y = val & ((1 << 255) - 1)
    sign = (val >> 255) & 1
    if y >= P:
        raise ValueError("Invalid Ed25519 y coordinate")
    y2 = (y * y) % P
    u = (y2 - 1) % P
    v = (D * y2 + 1) % P
    v3 = (v * v * v) % P
    v7 = (v3 * v3 * v) % P
    x = (u * v3 * pow((u * v7) % P, (P - 5) // 8, P)) % P
    if (v * x * x) % P != u:
        x = (x * I) % P
    if (v * x * x) % P != u:
        raise ValueError("Point not on Ed25519 curve")
    if x == 0 and sign == 1:
        raise ValueError("Invalid negative zero point")
    if (x & 1) != sign:
        x = P - x
    return (x, y, 1, (x * y) % P)


def _clamp(prefix32: bytes) -> int:
    a = bytearray(prefix32)
    a[0] &= 248
    a[31] &= 63
    a[31] |= 64
    return int.from_bytes(a, "little")


def ed25519_pubkey(seed32: bytes) -> bytes:
    if len(seed32) != 32:
        raise ValueError("Seed must be 32 bytes")
    a = _clamp(hashlib.sha512(seed32).digest()[:32])
    return _encodepoint(_scalarmult(B, a))


def ed25519_sign(seed32: bytes, pub32: bytes, msg: bytes) -> bytes:
    h = hashlib.sha512(seed32).digest()
    a = _clamp(h[:32])
    prefix = h[32:64]
    r = int.from_bytes(hashlib.sha512(prefix + msg).digest(), "little") % L
    r_bytes = _encodepoint(_scalarmult(B, r))
    k = int.from_bytes(hashlib.sha512(r_bytes + pub32 + msg).digest(), "little") % L
    s = (r + k * a) % L
    return r_bytes + s.to_bytes(32, "little")


def ed25519_verify(pub32: bytes, msg: bytes, sig64: bytes) -> bool:
    if len(sig64) != 64:
        return False
    try:
        r_pt = _decodepoint(sig64[:32])
        a_pt = _decodepoint(pub32)
    except ValueError:
        return False
    s = int.from_bytes(sig64[32:], "little")
    if s >= L:
        return False
    k = int.from_bytes(hashlib.sha512(sig64[:32] + pub32 + msg).digest(), "little") % L
    lhs = _encodepoint(_scalarmult(B, s))
    rhs = _encodepoint(_edwards_add(r_pt, _scalarmult(a_pt, k)))
    return lhs == rhs


def _parse_secret_key(raw_text: str) -> tuple[bytes, bytes, bytes]:
    lines = [ln.strip() for ln in raw_text.strip().splitlines() if ln.strip()]
    if not lines:
        raise ValueError("Empty secret key input")
    b64_line = lines[1] if len(lines) >= 2 and lines[0].startswith("untrusted comment:") else lines[0]
    raw = base64.b64decode(b64_line)
    if len(raw) != 158:
        raise ValueError(f"Expected 158-byte minisign secret key, got {len(raw)}")
    if raw[:4] != b"Ed\x00\x00":
        raise ValueError("Password-protected minisign keys are not supported here; use unencrypted -W key")
    keynum = raw[54:62]
    seed32 = raw[62:94]
    pub32 = raw[94:126]
    if ed25519_pubkey(seed32) != pub32:
        raise ValueError("Secret key seed does not match embedded public key")
    return keynum, seed32, pub32


def _parse_public_key(raw_text: str) -> tuple[bytes, bytes]:
    lines = [ln.strip() for ln in raw_text.strip().splitlines() if ln.strip()]
    b64_line = lines[1] if len(lines) >= 2 else lines[0]
    raw = base64.b64decode(b64_line)
    if len(raw) != 42 or raw[:2] != b"Ed":
        raise ValueError("Invalid minisign public key")
    return raw[2:10], raw[10:42]


def _keyid_hex(keynum: bytes) -> str:
    return f"{int.from_bytes(keynum, 'little'):016X}"


def _write_new_secret(path: Path, text: str) -> None:
    """Writes a secret key its owner alone can read, and never over a file.

    A key that is already there may be the one released builds trust, and
    they cannot be given another.
    """
    repository = Path(__file__).resolve().parent.parent
    if repository in path.resolve().parents:
        raise SystemExit(
            f"{path} is inside the repository, where a secret key could be committed. "
            "Name a file outside it, such as ~/.minisign/hushroom-NAME.key."
        )
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0)
    try:
        fd = os.open(path, flags, 0o600)
    except FileExistsError:
        raise SystemExit(
            f"{path} is already there, and a secret key is not written over. "
            "Move it away or name another file."
        ) from None
    with os.fdopen(fd, "wb") as out:
        out.write(text.encode("utf-8"))


def generate_keypair(name: str, secret_out: Path, pub_out: Path) -> None:
    keynum = secrets.token_bytes(8)
    seed32 = secrets.token_bytes(32)
    pub32 = ed25519_pubkey(seed32)
    sk64 = seed32 + pub32
    cksum = hashlib.blake2b(b"Ed" + keynum + sk64, digest_size=32).digest()
    sec_blob = b"Ed\x00\x00B2" + (b"\x00" * 48) + keynum + sk64 + cksum
    pub_blob = b"Ed" + keynum + pub32

    secret_out.parent.mkdir(parents=True, exist_ok=True)
    pub_out.parent.mkdir(parents=True, exist_ok=True)
    _write_new_secret(
        secret_out,
        f"untrusted comment: Hushroom {name} secret key\n"
        f"{base64.b64encode(sec_blob).decode('ascii')}\n",
    )
    # Bytes, so that no system turns the line ends into its own. (Python 3.9,
    # which macOS ships, has no `newline` argument on `write_text`.)
    pub_out.write_bytes(
        (
            f"untrusted comment: minisign public key {_keyid_hex(keynum)}\n"
            f"{base64.b64encode(pub_blob).decode('ascii')}\n"
        ).encode("utf-8")
    )
    print(f"Generated {name} keypair ({_keyid_hex(keynum)}): {pub_out}")


def sign_sums(
    sums_path: Path,
    tag: str,
    secret_text: str,
    pub_path: Path | None,
    comment_prefix: str = "hushroom",
    out_path: Path | None = None,
) -> Path:
    keynum, seed32, pub32 = _parse_secret_key(secret_text)
    if pub_path is not None:
        exp_keynum, exp_pub32 = _parse_public_key(pub_path.read_text(encoding="utf-8"))
        if keynum != exp_keynum or pub32 != exp_pub32:
            raise ValueError(f"Secret key does not match public key in {pub_path}")

    raw_bytes = sums_path.read_bytes().replace(b"\r\n", b"\n")
    sums_path.write_bytes(raw_bytes)

    digest64 = hashlib.blake2b(raw_bytes, digest_size=64).digest()
    sig64 = ed25519_sign(seed32, pub32, digest64)
    trusted = f"{comment_prefix} {tag} {sums_path.name}"
    global_sig64 = ed25519_sign(seed32, pub32, sig64 + trusted.encode("utf-8"))

    if not ed25519_verify(pub32, digest64, sig64):
        raise AssertionError("Self-check failed on data signature")
    if not ed25519_verify(pub32, sig64 + trusted.encode("utf-8"), global_sig64):
        raise AssertionError("Self-check failed on global signature")

    target = out_path or Path(f"{sums_path}.minisig")
    sig_line = base64.b64encode(b"ED" + keynum + sig64).decode("ascii")
    global_line = base64.b64encode(global_sig64).decode("ascii")
    target.write_bytes(
        (
            f"untrusted comment: signature from Hushroom {comment_prefix} key\n"
            f"{sig_line}\n"
            f"trusted comment: {trusted}\n"
            f"{global_line}\n"
        ).encode("utf-8")
    )
    return target


def run_selftest() -> None:
    root = Path(__file__).resolve().parent.parent
    testdata = root / "src/update/testdata"
    keynum, seed32, pub32 = _parse_secret_key((testdata / "stable.key").read_text(encoding="utf-8"))
    exp_keynum, exp_pub32 = _parse_public_key((testdata / "stable.pub").read_text(encoding="utf-8"))
    assert keynum == exp_keynum and pub32 == exp_pub32

    sums = (testdata / "sums.txt").read_bytes().replace(b"\r\n", b"\n")
    digest64 = hashlib.blake2b(sums, digest_size=64).digest()
    sig64 = ed25519_sign(seed32, pub32, digest64)

    expected = [ln.strip() for ln in (testdata / "stable.minisig").read_text(encoding="utf-8").splitlines()]
    trusted = expected[2].removeprefix("trusted comment: ")
    global_sig64 = ed25519_sign(seed32, pub32, sig64 + trusted.encode("utf-8"))
    # RFC 8032 signing is deterministic: must match stable.minisig byte-for-byte.
    assert base64.b64encode(b"ED" + keynum + sig64).decode("ascii") == expected[1], "data sig mismatch"
    assert base64.b64encode(global_sig64).decode("ascii") == expected[3], "global sig mismatch"
    assert ed25519_verify(pub32, digest64, sig64)
    assert ed25519_verify(pub32, sig64 + trusted.encode("utf-8"), global_sig64)
    print("sign_release.py selftest passed (RFC 8032 + minisign BLAKE2b prehash exact vector match)")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    sub.add_parser("selftest", help="Verify against src/update/testdata/stable.minisig")

    kg = sub.add_parser("keygen", help="Generate an unencrypted minisign keypair")
    kg.add_argument("--name", required=True)
    kg.add_argument("--secret-out", type=Path, required=True)
    kg.add_argument("--pub-out", type=Path, required=True)

    sg = sub.add_parser("sign", help="Sign SHA256SUMS.txt into SHA256SUMS.txt.minisig")
    sg.add_argument("--sums", type=Path, required=True)
    sg.add_argument("--tag", required=True)
    sg.add_argument("--key-file", type=Path)
    sg.add_argument("--key-env")
    sg.add_argument("--pub", type=Path)
    sg.add_argument("--comment-prefix", default="hushroom")
    sg.add_argument("--out", type=Path)

    args = parser.parse_args()
    if args.cmd == "selftest":
        run_selftest()
        return 0
    if args.cmd == "keygen":
        generate_keypair(args.name, args.secret_out, args.pub_out)
        return 0
    if args.cmd == "sign":
        if args.key_file:
            sec_text = args.key_file.read_text(encoding="utf-8")
        elif args.key_env:
            sec_text = os.environ.get(args.key_env, "")
            if not sec_text.strip():
                raise SystemExit(f"Environment variable {args.key_env} is empty")
        else:
            raise SystemExit("Pass either --key-file or --key-env")
        out = sign_sums(
            args.sums,
            args.tag,
            sec_text,
            args.pub,
            comment_prefix=args.comment_prefix,
            out_path=args.out,
        )
        print(f"Wrote {out}")
        return 0
    return 1


if __name__ == "__main__":
    sys.exit(main())
