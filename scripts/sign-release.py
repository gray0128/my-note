#!/usr/bin/env python3
"""Pure-Python RFC 8032 Ed25519 release signing helper for my-note.

Zero external dependencies (Python 3.10+ standard library).
Provides `--keygen`, `--pubkey`, `--sign`, `--verify`, and `--selftest`
verified against official RFC 8032 Section 7.1 test vectors.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import os
import secrets
import sys
from pathlib import Path

# RFC 8032 Section 5.1 Ed25519 domain parameters
_B = 256
_Q = 2**255 - 19
_L = 2**252 + 27742317777372353535851937790883648493
_D = (-121665 * pow(121666, _Q - 2, _Q)) % _Q
_I = pow(2, (_Q - 1) // 4, _Q)


def _inv(z: int) -> int:
    return pow(z, _Q - 2, _Q)


def _xrecover(y: int) -> int:
    xx = (y * y - 1) * _inv(_D * y * y + 1) % _Q
    x = pow(xx, (_Q + 3) // 8, _Q)
    if (x * x - xx) % _Q != 0:
        x = (x * _I) % _Q
    if x % 2 != 0:
        x = _Q - x
    return x


_BY = (4 * _inv(5)) % _Q
_BX = _xrecover(_BY)
_B_PT = (_BX % _Q, _BY % _Q, 1, (_BX * _BY) % _Q)
_NEUTRAL = (0, 1, 1, 0)


def _edwards_add(p: tuple[int, int, int, int], q: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    x1, y1, z1, t1 = p
    x2, y2, z2, t2 = q
    a = ((y1 - x1) * (y2 - x2)) % _Q
    b = ((y1 + x1) * (y2 + x2)) % _Q
    c = (2 * _D * t1 * t2) % _Q
    d = (2 * z1 * z2) % _Q
    e = (b - a) % _Q
    f = (d - c) % _Q
    g = (d + c) % _Q
    h = (b + a) % _Q
    return ((e * f) % _Q, (g * h) % _Q, (f * g) % _Q, (e * h) % _Q)


def _edwards_double(p: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    return _edwards_add(p, p)


def _scalar_mult(p: tuple[int, int, int, int], e: int) -> tuple[int, int, int, int]:
    acc = _NEUTRAL
    cur = p
    k = e
    while k > 0:
        if k & 1:
            acc = _edwards_add(acc, cur)
        cur = _edwards_double(cur)
        k >>= 1
    return acc


def _encode_point(p: tuple[int, int, int, int]) -> bytes:
    x, y, z, _ = p
    zi = _inv(z)
    xp = (x * zi) % _Q
    yp = (y * zi) % _Q
    bits = bytearray(yp.to_bytes(32, "little"))
    if xp & 1:
        bits[31] |= 0x80
    return bytes(bits)


def _decode_point(raw: bytes) -> tuple[int, int, int, int] | None:
    if len(raw) != 32:
        return None
    y = int.from_bytes(raw, "little")
    sign = (y >> 255) & 1
    y &= (1 << 255) - 1
    if y >= _Q:
        return None
    u = (y * y - 1) % _Q
    v = (_D * y * y + 1) % _Q
    xx = (u * _inv(v)) % _Q
    if xx == 0:
        if sign == 1:
            return None
        return (0, y, 1, 0)
    x = pow(xx, (_Q + 3) // 8, _Q)
    if (x * x - xx) % _Q != 0:
        x = (x * _I) % _Q
    if (x * x - xx) % _Q != 0:
        return None
    if (x & 1) != sign:
        x = _Q - x
    return (x, y, 1, (x * y) % _Q)


def _is_small_order(raw: bytes) -> bool:
    pt = _decode_point(raw)
    if pt is None:
        return True
    p8 = _edwards_double(_edwards_double(_edwards_double(pt)))
    x, y, z, _ = p8
    return x % _Q == 0 and (y - z) % _Q == 0


def _clamp_scalar(h_first32: bytes) -> int:
    a = bytearray(h_first32)
    a[0] &= 248
    a[31] &= 127
    a[31] |= 64
    return int.from_bytes(a, "little")


def _hint(data: bytes) -> int:
    return int.from_bytes(hashlib.sha512(data).digest(), "little")


def ed25519_pubkey_from_seed(seed: bytes) -> bytes:
    if len(seed) != 32:
        raise ValueError(f"Ed25519 seed must be 32 bytes, got {len(seed)}")
    h = hashlib.sha512(seed).digest()
    a = _clamp_scalar(h[:32])
    return _encode_point(_scalar_mult(_B_PT, a))


def ed25519_sign(seed: bytes, message: bytes) -> bytes:
    if len(seed) != 32:
        raise ValueError(f"Ed25519 seed must be 32 bytes, got {len(seed)}")
    h = hashlib.sha512(seed).digest()
    a = _clamp_scalar(h[:32])
    prefix = h[32:]
    pubkey = _encode_point(_scalar_mult(_B_PT, a))
    r = _hint(prefix + message) % _L
    r_enc = _encode_point(_scalar_mult(_B_PT, r))
    k = _hint(r_enc + pubkey + message) % _L
    s = (r + k * a) % _L
    return r_enc + s.to_bytes(32, "little")


def ed25519_verify(pubkey: bytes, message: bytes, signature: bytes) -> bool:
    if len(pubkey) != 32 or len(signature) != 64:
        return False
    if _is_small_order(pubkey):
        return False
    a_pt = _decode_point(pubkey)
    r_enc = signature[:32]
    r_pt = _decode_point(r_enc)
    if a_pt is None or r_pt is None:
        return False
    s = int.from_bytes(signature[32:], "little")
    if s >= _L:
        return False
    k = _hint(r_enc + pubkey + message) % _L
    lhs = _encode_point(_scalar_mult(_B_PT, s))
    rhs = _encode_point(_edwards_add(r_pt, _scalar_mult(a_pt, k)))
    return secrets.compare_digest(lhs, rhs)


def _decode_b64_exact(raw: str, expected_len: int, label: str) -> bytes:
    try:
        data = base64.b64decode("".join(raw.split()), validate=True)
    except Exception as exc:
        raise ValueError(f"invalid base64 for {label}: {exc}") from exc
    if len(data) != expected_len:
        raise ValueError(f"{label} must decode to {expected_len} bytes, got {len(data)}")
    return data


def _read_seed_from_env(env_name: str) -> bytes:
    raw = os.environ.get(env_name, "").strip()
    if not raw:
        raise ValueError(f"environment variable {env_name!r} is empty or unset")
    return _decode_b64_exact(raw, 32, env_name)


def run_selftest() -> int:
    # RFC 8032 Section 7.1 official test vectors
    vectors = [
        (
            bytes.fromhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60"),
            bytes.fromhex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"),
            b"",
            bytes.fromhex(
                "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155"
                "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
            ),
        ),
        (
            bytes.fromhex("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb"),
            bytes.fromhex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"),
            bytes.fromhex("72"),
            bytes.fromhex(
                "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da"
                "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
            ),
        ),
        (
            bytes.fromhex("c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7"),
            bytes.fromhex("fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025"),
            bytes.fromhex("af82"),
            bytes.fromhex(
                "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac"
                "18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a"
            ),
        ),
    ]

    for idx, (seed, exp_pub, msg, exp_sig) in enumerate(vectors, start=1):
        got_pub = ed25519_pubkey_from_seed(seed)
        if got_pub != exp_pub:
            print(f"[sign-release] FAIL RFC 8032 vec {idx}: pubkey mismatch", file=sys.stderr)
            return 1
        got_sig = ed25519_sign(seed, msg)
        if got_sig != exp_sig:
            print(f"[sign-release] FAIL RFC 8032 vec {idx}: signature mismatch", file=sys.stderr)
            return 1
        if not ed25519_verify(got_pub, msg, got_sig):
            print(f"[sign-release] FAIL RFC 8032 vec {idx}: verify returned False", file=sys.stderr)
            return 1

    # Negative controls: tampered message, tampered sig, non-canonical S >= L, random roundtrip
    seed = secrets.token_bytes(32)
    pub = ed25519_pubkey_from_seed(seed)
    msg = b"sha256sum-manifest-payload\n"
    sig = ed25519_sign(seed, msg)
    assert ed25519_verify(pub, msg, sig)
    assert not ed25519_verify(pub, msg + b"x", sig)
    bad_sig = bytearray(sig)
    bad_sig[0] ^= 0x01
    assert not ed25519_verify(pub, msg, bytes(bad_sig))
    non_canon_s = sig[:32] + (int.from_bytes(sig[32:], "little") + _L).to_bytes(32, "little", signed=False)
    assert not ed25519_verify(pub, msg, non_canon_s)

    print("[sign-release] PASS: RFC 8032 vectors 1..3 + roundtrip + tamper/malleability rejections")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Pure-Python RFC 8032 Ed25519 release signing helper.")
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--keygen", action="store_true", help="Generate a new Ed25519 seed/pubkey pair")
    group.add_argument("--pubkey", action="store_true", help="Print base64 pubkey derived from --key-env")
    group.add_argument("--sign", metavar="FILE", help="Sign exact bytes of FILE")
    group.add_argument("--verify", metavar="FILE", help="Verify signature for exact bytes of FILE")
    group.add_argument("--selftest", action="store_true", help="Verify against RFC 8032 test vectors")
    parser.add_argument("--out", metavar="SIG_FILE", help="Output path for base64 signature (--sign)")
    parser.add_argument("--sig", metavar="SIG_FILE", help="Path to base64 signature file (--verify)")
    parser.add_argument(
        "--key-env",
        default="RELEASE_SIGNING_PRIVATE_KEY_B64",
        help="Environment variable holding base64 32-byte Ed25519 seed",
    )
    parser.add_argument("--pubkey-b64", default="", help="Base64 32-byte Ed25519 public key (--verify)")
    parser.add_argument(
        "--expect-pubkey-b64",
        default="",
        help="Fail signing if derived pubkey does not match this base64 public key",
    )
    args = parser.parse_args()

    if args.selftest:
        return run_selftest()

    try:
        if args.keygen:
            seed = secrets.token_bytes(32)
            pub = ed25519_pubkey_from_seed(seed)
            print(f"RELEASE_SIGNING_PRIVATE_KEY_B64={base64.b64encode(seed).decode('ascii')}")
            print(f"RELEASE_SIGNING_PUBLIC_KEY_B64={base64.b64encode(pub).decode('ascii')}")
            return 0

        if args.pubkey:
            seed = _read_seed_from_env(args.key_env)
            pub = ed25519_pubkey_from_seed(seed)
            print(base64.b64encode(pub).decode("ascii"))
            return 0

        if args.sign:
            if not args.out:
                parser.error("--sign requires --out SIG_FILE")
            seed = _read_seed_from_env(args.key_env)
            pub = ed25519_pubkey_from_seed(seed)
            pub_b64 = base64.b64encode(pub).decode("ascii")
            expected = args.expect_pubkey_b64.strip()
            if expected and not secrets.compare_digest(pub_b64, expected):
                raise ValueError(
                    f"derived public key {pub_b64} does not match expected {expected}"
                )
            data = Path(args.sign).read_bytes()
            sig = ed25519_sign(seed, data)
            out_path = Path(args.out)
            out_path.write_text(base64.b64encode(sig).decode("ascii") + "\n", encoding="ascii")
            print(f"Signed {args.sign} -> {out_path} (pubkey={pub_b64})")
            return 0

        if args.verify:
            if not args.sig or not args.pubkey_b64.strip():
                parser.error("--verify requires --sig SIG_FILE and --pubkey-b64 KEY")
            pub = _decode_b64_exact(args.pubkey_b64, 32, "--pubkey-b64")
            sig = _decode_b64_exact(Path(args.sig).read_text(encoding="ascii"), 64, args.sig)
            data = Path(args.verify).read_bytes()
            if not ed25519_verify(pub, data, sig):
                print(f"[sign-release] FAIL: invalid Ed25519 signature for {args.verify}", file=sys.stderr)
                return 1
            print(f"[sign-release] OK: valid Ed25519 signature for {args.verify}")
            return 0
    except Exception as exc:
        print(f"[sign-release] error: {exc}", file=sys.stderr)
        return 1

    return 1


if __name__ == "__main__":
    raise SystemExit(main())
